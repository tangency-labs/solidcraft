//! A surface extended past one side of its parameter box by a distance measured across that
//! side, exactly: [`Surface::extended_by_distance`].
//!
//! Not upstream: upstream's extension (`CreateExtendedSurface` on `N_SrfExtendByDist`) estimates
//! its distance, fits a rational curvature-continuous extension by least squares and ends by
//! removing knots within a tolerance, which can move the source's own part. It is not ported;
//! every surface extension in the kernel is this exact one.
//!
//! **The construction.** The surface's B-spline form (an analytic kind's only once proved on
//! its label, [`AnalyticSupport::check`]) is worked on its homogeneous net `(H, w)`, one row of
//! control points along the extended direction at a time:
//!
//! - **Natural:** the boundary span's polynomial continued (on the homogeneous rows, so a
//!   rational row continues as the same rational curve: a conic stays on its conic). An
//!   ellipse closes, so a side whose edge row is proved one ellipse's arc is held within the
//!   turn that row leaves open, as an analytic's is ([`ExtendRefusal::OverATurn`],
//!   solidcore#3481); a row not proved so goes on as before.
//! - **Tangent:** the boundary piece mirrored: the extension at `b + s` is `L C(b - s)`, `L` the
//!   linear map of `R^4` that fixes the hyperplane through the end point lifted from the
//!   Euclidean mirror plane (normal to the row's last leg) and reverses the row's homogeneous end
//!   derivative. For a polynomial row it is the Euclidean mirror; on every row the homogeneous
//!   surface is C1 across the side, so the surface is (where `w > 0`). A row whose end has no
//!   tangent (its last leg is no longer than its rounding: a pole) is mirrored through its end
//!   point, `2 P_n - C(b - s)`, which is C1 on the homogeneous row too. An extension longer than
//!   the surface's parameter range mirrors in steps, each step the last. The mirror is made in
//!   each row's local frame (translated by its end point), so its rounding bound is that of the
//!   rows' own extent, not of the part's distance from the origin. Straight rows (degree 1,
//!   every leg on one line and pointing one way) would mirror onto their own lines, with
//!   weights that can grow so that the length tends to a limit: they are extended as Ruled
//!   instead, the same lines. This is decided from the rows, so a side extended before as
//!   Ruled, with a leg more on the same line, is straight too. Where several sides are
//!   extended in turn it is decided on the source, since a side extended past the rows'
//!   reach is in Ruled's product form. Degree 1 rows that bend are mirrored.
//! - **Curvature:** the Tangent construction with the extension's second row solved from the C2
//!   condition on the homogeneous rows (linear, in closed form): the homogeneous surface is C2
//!   across the side, so the surface is curvature continuous.
//! - **Ruled:** each row continued past its end by the homogeneous line `H_n + s D`, `D = (p
//!   / h) (rho H_n - H_(n-1))` (`h` the last span's length), with ONE `rho` for every row:
//!   the rows' largest end weight ratio `w_(n-1) / w_n` (1 for polynomial rows). It is
//!   written as one degree-`p` span by degree elevation of the line, joined at multiplicity
//!   `p` (the joint point the source's own). A line in homogeneous space projects to a
//!   straight line, so at a fixed parameter along the side the result is straight in `s`:
//!   ruled. Across the side the homogeneous derivative is `H_u + mu H` with one `mu = (p /
//!   h) (rho - 1)` for the whole side, the same tangent as `H_u` once projected: the surface
//!   is C1 there exactly (`S_s = (D W - H D_w) / W^2 = S_u`), on polynomial and rational
//!   rows alike, its direction the side's end tangent. Every weight is `w_n (1 + (i e / h)
//!   (rho - rho_j)) >= w_n`. Where every row has the same ratio (every polynomial row; a
//!   rational net whose weights are a product along and across the side, as a revolution's
//!   or an extrusion's) the weights stay `w_n`: each row is the 3D segment `P_n + s T`
//!   along its end tangent `T = C'(b)`, equally spaced, reaching any distance. Where the
//!   ratios differ (a variable round's sections) a row with a ratio below the largest has
//!   growing weights and its line ends at a finite point: the length across saturates, a
//!   bounded reach. Past that reach (an ask this form refuses as not exact, #2878) the
//!   extension is the ruled surface `S + s S_u` itself, in the homogeneous form `(H W + s
//!   (H_u W - H W_u), W^2)` (`H`, `W` the side's homogeneous points and weight along it,
//!   `H_u`, `W_u` their derivatives along the rows): its weight does not change along `s`,
//!   so every row is straight and reaches any distance, C1 at the joint. Where `W` divides
//!   `H_u W - H W_u` (the surface a ball rolls out at a corner, #42251) that is `(H + s D,
//!   W)` with `D` the quotient, on the source's own net and of its degree. Elsewhere it is of degree
//!   `2q` along the side, so the source is written in that form too, its homogeneous points
//!   times `W`: the same surface and parameters, with [`Extended::source`] the rounding of
//!   that product, not 0. Where that form has no B-spline (not clamped across the side, a
//!   knot across it of full multiplicity, a degree `2q` past [`MAX_DEGREE`]) or does not
//!   reach the ask either, the refusal stands, naming the longest distance found.
//!
//! **Knots.** The source's net and knots are kept bit for bit (but for the Ruled product
//! form past its reach, above): the end knot stays at multiplicity `p` as the joint, and the extension's
//! spans follow it. No knot is removed. A candidate whose ends make the knot fixup merge
//! or spread a span is unproved. The solve can then name a distance from a net that keeps
//! its knots.
//!
//! **Weights.** Every weight control point of the result is positive, which proves `w > 0` on
//! it. An extension whose weights are not is refused ([`SolidError::ExtendRefused`]) naming a
//! distance that works: the length of an ask, backing off from the longest positive one found
//! by bisection, whose length was measured (asking for it succeeds). Positivity need not be
//! monotone in the ask, so it is a long workable distance, not proved the longest.
//!
//! **The distance.** The extension parameter is solved (bracketed, then Illinois false
//! position) so that the length across the side at its middle
//! ([`Surface::length_across_side`]) is the distance: until the length's certified enclosure
//! lies within `max(1e-9 d, its truncation and rounding parts)` of `d`, as the measure reports
//! them (no resolution term: the stop is exact). A stored net that cannot place its length
//! that near `d` (one ulp of its points moves the length by more, [`Across::resolution`], as
//! at a part far from the origin) is refused as not exact, naming the longest length it does
//! reach, which a caller may ask for. The truncation (series cutoff) part is
//! at most `1e-9 d` and the rounding part at
//! most `1e-6 d` (owner); the extension's own rounding bound ([`Extended::extension`]) is a
//! rounding part too, held to `1e-6 d`. An extension whose length at `d` cannot be measured
//! so (a leaf that did not converge, a rounding part past `1e-6 d`, an extension bound past
//! it, as a Curvature mirror's, whose C2 rows carry the rounding of the rows before them) is
//! refused as not exact ([`ExtendRefusal::NotExact`]), naming the longest distance found
//! whose length does meet it (by bisection on the extension parameter: that need not be
//! monotone either, so it is a long workable distance, not proved the longest).
//!
//! **Analytic kinds.** Natural on a plane, cone, sphere or torus is the same analytic widened
//! ([`Surface::continued`]). So is Tangent, Curvature or Ruled across a side whose B-spline form
//! is of degree 1 across it (a plane; a cone or cylinder along its rulings): a straight row's
//! mirror, its C2 condition and its tangent line are its own continuation.
//!
//! **Blends.** A procedural blend is extended by its definition, not its net (`blend`).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::math::det;
use std::cell::Cell;

use crate::error::surface::SurfaceFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR};
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::scaled_zero2;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::EFF_ZERO_PARAM;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::bezier::product_matrix;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::knots::MAX_DEGREE;
use crate::nurbs::math::gamma;
use crate::nurbs::math::{CPoint, RealMatrix, NOW};
use crate::nurbs::srf_basic::{Direction, Surface as Net};
use crate::nurbs::srf_tool::p1::{extract_iso_crv, insert_knot};
use crate::surface::implicit::AnalyticSupport;
use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use crate::surface::side::{Across, BoxSide};
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "surface::extend::Surface::extended_by_distance";

/// The relative accuracy the across length is measured to: each leaf's polygon within this
/// of its chord, so the truncation part is at most this of the length, inside [`STOP`].
const REL: f64 = 0.5 * STOP;
/// The stop on the across length, relative to the distance: the truncation part must reach
/// it, and the enclosure lie within it of the distance where it is narrower.
const STOP: f64 = 1e-9;
/// The most the rounding part of the across length may be, relative to the distance.
const ROUNDING: f64 = 1e-6;
/// Asks that scale the extension parameter until it brackets the distance.
const BRACKET_TRIES: usize = 60;
/// Illinois steps inside the bracket.
const SOLVE_TRIES: usize = 200;
/// Asks backing off from the longest with positive weights, to name the longest distance
/// proved to work.
const BACK_OFFS: usize = 30;
/// Halvings that find the longest extension with positive weights.
const BISECTIONS: usize = 60;

/// Growth steps of [`Local::least_step`] (each closes the rounding shortfall; two do).
const LEAST_STEP_TRIES: usize = 8;
/// A budget on one Tangent or Curvature extension's mirror steps: a limit on its size, not on
/// any convergence. The step count follows from the ask: about `log2(e / range) + 1` for
/// Tangent (each step mirrors the whole piece, doubling it), `ceil(e / h)` for Curvature (one
/// span of the last span's length `h` a step).
const MAX_STEPS: usize = 4096;
/// A budget on the net points one Tangent or Curvature extension adds to its source (32 MB of
/// them): each Tangent step doubles the net, so [`MAX_STEPS`] does not bound its size. It is
/// checked before a step, so an extension adds at most this many and as many as its source has.
const MAX_MIRROR_POINTS: usize = 1 << 20;

/// How a surface continues past its side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Continuity {
    /// The surface itself, continued: its boundary span's polynomial.
    Natural,
    /// Tangent continuous: the boundary piece mirrored.
    Tangent,
    /// Curvature continuous: the mirror with its second row from the C2 condition.
    Curvature,
    /// Tangent continuous and ruled: each row continued by a homogeneous line along its end
    /// tangent (a straight segment in 3D), a degree-`p` span by degree elevation of the line.
    Ruled,
}

/// Why an extension is refused ([`SolidError::ExtendRefused`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExtendRefusal {
    /// A weight of the extension would not be positive within the distance asked; the refusal
    /// names the longest distance whose weights are.
    WeightVanishes,
    /// A sphere's latitude would run past its pole; the refusal names the arc to the pole.
    PastPole,
    /// A cone would run past its apex; the refusal names the slant length to it, less its
    /// rounding.
    PastApex,
    /// A sweep or tube angle, or a Natural continuation on the ellipse of a side's edge row,
    /// would run over a full turn; the refusal names the arc to the full turn (for a row, the
    /// length across the side there; none where the row already makes the turn).
    OverATurn,
    /// The length across the side at the distance could not be measured to the stop (a leaf
    /// too short to cut again before it converged, a rounding part or an extension bound past
    /// `1e-6` of the distance): the refusal names the longest distance found that is, if
    /// any.
    NotExact,
    /// A curve made longer keeping its control polygon's proportions
    /// ([`crate::nurbs::crv_basic::Curve::extend_keeping_proportion`]) whose growth in arc
    /// length is not certified within its tolerance of the length asked: the stretch that
    /// reaches it was not bracketed or not found, or the arc lengths' certified enclosures
    /// were not narrow enough. Names no distance.
    LengthNotMet,
    /// A trimmed edge moved across its surface past its radius of curvature on the surface:
    /// its offset's geodesics cross and the offset folds over itself
    /// ([`crate::topology::brep::trim_extend::curved`]). A shorter distance may not fold.
    /// Names no distance.
    Folds,
    /// A trimmed edge's offset, or a geodesic carrying a neighbour to it, runs out of the
    /// surface's parameter box past a side that is not continued
    /// ([`crate::topology::brep::trim_extend::curved`]). A shorter distance may stay on it.
    /// Names no distance.
    LeavesSurface,
    /// A trimmed face's grown trim runs past the sides its surface was continued across
    /// ([`crate::topology::brep::trim_extend::curved`]). A shorter distance may not. Names no
    /// distance.
    PastContinuation,
    /// A trimmed face's grown trim crosses the face's own outline
    /// ([`crate::topology::brep::trim_extend::curved`]). A shorter distance may not. Names no
    /// distance.
    CrossesOutline,
    /// A face pulled back from its edge (a negative extension) as far as its far side or past
    /// it: the moved edge passes a neighbouring edge's far end, the neighbours meet each other
    /// before it, or it crosses the face's other edges
    /// ([`crate::topology::brep::trim_extend::shrink`]). Names the longest distance that builds,
    /// where one does.
    PastFarSide,
    /// A trimmed edge moved across its surface crosses itself, though nowhere past its radius of
    /// curvature: it runs along both sides of a narrow place no wider than twice the distance
    /// ([`crate::topology::brep::trim_extend::shrink`]). Names the longest distance that builds,
    /// where one does.
    CrossesItself,
    /// Of several trimmed edges moved together, one has nothing left between the edges moved
    /// beside it, which run along it to its other end. A shorter distance may leave some of it.
    /// Names no distance.
    EdgeGone,
}

/// An extended surface and its certified bounds.
#[derive(Debug, Clone)]
pub struct Extended {
    /// The extension: the same analytic surface widened, or a B-spline surface.
    pub surface: Surface,
    /// (a) How far the result over the source's box is from the source: 0, proved (the
    /// result's net and knots there are the source's, bit for bit; an analytic's label and
    /// form are the source's). Ruled past the reach of rows whose end weight ratios differ
    /// writes the source in its product form (module docs): the same surface and parameters,
    /// this the certified 3D bound of that product's rounding.
    pub source: f64,
    /// How far the extension's part past the side is from the construction's definition (the
    /// continued polynomial, the mirror, the C2 row): a certified bound on the 3D distance,
    /// from the rounding of making its net. 0 for an analytic widened, its label exact.
    pub extension: f64,
    /// (b) The length across the side, at its middle, from the side to the result's end: its
    /// certified enclosure and the enclosure's parts.
    pub across: Across,
    /// The face box `dom` on the result's parameters (an analytic widened may reparametrise).
    pub dom: Extent2d,
    /// The side of the result's parameter box each side of the source's is on, in
    /// [`BoxSide::ALL`]'s order (an analytic widened may reverse a direction).
    pub sides: [BoxSide; 4],
}

impl Extended {
    /// The side of the result's box that side `s` of the source's is on.
    #[must_use]
    pub fn side_of(&self, s: BoxSide) -> BoxSide {
        BoxSide::ALL
            .iter()
            .position(|&x| x == s)
            .and_then(|i| self.sides.get(i))
            .copied()
            .unwrap_or(s)
    }
}

impl Surface {
    /// Whether a face on this surface is extended by growing its trim within it
    /// ([`crate::topology::brep::trim_extend::extend_trim`]) rather than by continuing the
    /// surface past its box ([`Surface::extended_by_distance`]): the surface goes on past every
    /// trim as itself, its own continuation of every order. A plane.
    #[must_use]
    pub fn reaches_past_trims(&self) -> bool {
        matches!(self.kind(), SurfaceKind::Plane(_))
    }

    /// Whether `dom` is exactly the box of the surface's NURBS form, as
    /// [`Surface::extended_by_distance`] needs a spline's face box to be: every bound equal.
    ///
    /// # Errors
    ///
    /// Those of the natural box query.
    pub fn is_whole_box(&self, k: &Kernel, dom: &Extent2d) -> Result<bool> {
        let n = self.natural_uv_domain_with_nurb(k)?;
        Ok(n.min().x == dom.min().x
            && n.min().y == dom.min().y
            && n.max().x == dom.max().x
            && n.max().y == dom.max().y)
    }
}

impl Surface {
    /// The surface continued `distance` past side `side` of its face box `dom` (in its NURBS
    /// parameters) as `how` says, exactly (module docs): the result with (a) its bound against
    /// the source and (b) its across length's enclosure, within `max(1e-9 distance, the
    /// enclosure's width)` of `distance`, its truncation part at most `1e-9 distance` and its
    /// rounding part at most `1e-6 distance`. A B-spline extension is past the side of the
    /// surface's B-spline form, which `dom`'s side must be (the face its whole box there).
    ///
    /// `None` where the distance is below the side's resolution ([`below_resolution`]): the
    /// shortest extension the side's knot can carry is proved past it, so no extension is
    /// made and the surface is used as it is. The same rule holds for an analytic widened on
    /// its own parameters (Natural, or straight across the side) where the face box ends at
    /// its form's end.
    ///
    /// # Errors
    ///
    /// - `InvalidInput`: a distance not finite and positive; a side not the form's end; a
    ///   form moved off its analytic label; a form not clamped at the side;
    /// - `Unsupported`: a kind with no exact B-spline form here (a curve bounded, STEP or
    ///   in-volume surface); an offset surface is the offset of its base extended
    ///   (`offset_extended`), with its base's errors; a procedural blend is extended by its
    ///   definition (`blend`: across its section continued, along its spine by a span of its
    ///   construction), refused for a G^n section across, a net cut across or turned, or a
    ///   side that is not its definition's end station;
    /// - [`SolidError::ExtendRefused`]: a weight would not be positive, with a distance whose
    ///   weights are ([`ExtendRefusal::WeightVanishes`]); Natural past the full turn of the
    ///   ellipse a side's edge row is proved an arc of, with the length across to it
    ///   ([`ExtendRefusal::OverATurn`]); the length at the distance not
    ///   measurable to the stop, with the longest distance found that is
    ///   ([`ExtendRefusal::NotExact`]);
    /// - `NotConverged`: the distance not bracketed or not met;
    /// - those of [`Surface::continued`], [`Surface::length_across_side`] and knot insertion.
    pub fn extended_by_distance(
        &self,
        k: &Kernel,
        dom: &Extent2d,
        side: BoxSide,
        how: Continuity,
        distance: f64,
    ) -> Result<Option<Extended>> {
        self.extended_by_distance_at(k, dom, dom, side, how, distance)
    }

    /// [`Surface::extended_by_distance`] with the length across measured at the middle of
    /// `at`'s side (the same side coordinate as `dom`'s) rather than `dom`'s: where earlier
    /// sides grew the box, `at` is the face's own extent along the side, so the distance is
    /// met at the face, not where the surface has grown ([`Surface::extended_sides`]).
    pub fn extended_by_distance_at(
        &self,
        k: &Kernel,
        dom: &Extent2d,
        at: &Extent2d,
        side: BoxSide,
        how: Continuity,
        distance: f64,
    ) -> Result<Option<Extended>> {
        self.extended_by_distance_from(k, dom, at, side, how, distance, None)
    }

    /// [`Surface::extended_by_distance_at`] with the bound of a procedural blend's extension
    /// measured on `from`: the surface as it stood before the sides of this side's direction
    /// grew ([`Surface::extended_sides`] extends the two sides of a direction in turn). Its
    /// net is this surface's over its own box, bit for bit, so its bound holds there; the
    /// bound past this side grows from it ([`blend::blend_extended`]), not from the bound the
    /// opposite side's extension proved, which already grew once. `None`: this surface.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn extended_by_distance_from(
        &self,
        k: &Kernel,
        dom: &Extent2d,
        at: &Extent2d,
        side: BoxSide,
        how: Continuity,
        distance: f64,
        from: Option<&Surface>,
    ) -> Result<Option<Extended>> {
        if !(distance.is_finite() && distance > 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "the distance is not finite and positive",
            ));
        }
        if let SurfaceKind::OffsetSurface(o) = self.kind() {
            return offset_extended(k, o, dom, at, side, how, distance, from);
        }
        if let SurfaceKind::ProceduralBlend(pb) = self.kind() {
            let from = match from.map(Surface::kind) {
                Some(SurfaceKind::ProceduralBlend(source)) => source,
                _ => pb,
            };
            return blend::blend_extended(k, pb, from, dom, at, side, distance);
        }
        let analytic = AnalyticSupport::of(self).is_some();
        let form = crate::blend::fillet_section::station::as_b_spline(k, self)?.ok_or(
            SolidError::Unsupported {
                operation: OP,
                reason: "the surface has no exact B-spline form",
            },
        )?;
        // the caller's surface's own NURB (a B-spline whose data was never read or set has none)
        let net = form.gw_nurb().ok_or_else(|| {
            Failure::new(OP, SurfaceFailure::NoNurb)
                .with_status(SM_ERR)
                .into_error()
        })?;
        let degree = if side.is_u() { net.p() } else { net.q() };
        let local = Local::of(net, side);
        // straight rows: the mirror and Ruled are the same lines, and Ruled's form of them is
        // not held back by growing weights
        let how = match &local {
            Ok(source) if how == Continuity::Tangent && source.is_straight() => Continuity::Ruled,
            _ => how,
        };
        let fixed = side.at(dom);
        let measured = |grown: Option<Local>| -> Result<Option<Made>> {
            let Some(grown) = grown.filter(Local::is_positive) else {
                return Ok(None);
            };
            // a net that overflowed is no extension to measure: unproved, not refused
            if !grown.is_finite() {
                return Ok(Some((None, f64::INFINITY)));
            }
            let bound = grown.bound();
            let out = grown.surface(side)?;
            let Some(made) = extension_surface(net, &out) else {
                return Ok(Some((None, f64::INFINITY)));
            };
            Ok(Some((Some(Surface::from(made)), bound)))
        };
        let made = |source: &Local, e: f64| measured(source.extended(how, e)?);
        // a length past the measure's leaf budget is no measurement, as a leaf not converged
        let across = |m: &Option<Surface>| match m
            .as_ref()
            .map(|s| s.length_across_side(k, at, side, REL))
        {
            None | Some(Err(SolidError::NotConverged { .. })) => Ok(None),
            Some(Ok(a)) => Ok(Some(a)),
            Some(Err(e)) => Err(e),
        };
        if analytic && (how == Continuity::Natural || degree == 1) {
            // the one rule on every path: a distance the side's least step is proved past
            // is below its resolution, the side left as it is (where the face box ends at
            // the form's end, the step its knot can carry; inside the form the widening
            // moves the box alone and has no such step). Where the form gives no local
            // view of the side (not clamped there), there is no such step to test, and the
            // widening needs none.
            if let Ok(source) = &local {
                let end = if side.is_high() {
                    source.end()?
                } else {
                    -source.end()?
                };
                if fixed == end
                    && below_least_step(&|e| made(source, e), &across, source, distance)?
                {
                    return Ok(None);
                }
            }
            // proved once, by the continuation
            return widened(k, self, dom, side, distance).map(Some);
        }
        let source = local?;
        let end = if side.is_high() {
            source.end()?
        } else {
            -source.end()?
        };
        if analytic {
            AnalyticSupport::check(k, self)?;
        }
        if fixed != end {
            return Err(SolidError::invalid_input(
                OP,
                "the side is not the end of the surface's B-spline form",
            ));
        }
        // Natural keeps each row on its last span's conic, and an ellipse closes: past the
        // turn a side's edge row leaves open, the sheet would run over its own start
        // (solidcore#3481). Refused there, as an analytic's turn is (`continued`), naming the
        // length across at the turn; where that is not proved, the ask goes on as before. A
        // distance below the side's resolution is no extension, as on every path.
        if how == Continuity::Natural {
            let named = match turn_across(k, net, &source, at, side)? {
                Some(Turn::Closed) => Some(None),
                Some(Turn::Across(lower, upper)) if distance > upper => Some(Some(lower)),
                _ => None,
            };
            if let Some(named) = named {
                if below_least_step(&|e| made(&source, e), &across, &source, distance)? {
                    return Ok(None);
                }
                return Err(SolidError::ExtendRefused {
                    operation: OP,
                    refusal: ExtendRefusal::OverATurn,
                    distance: named,
                });
            }
        }
        let solved = match solve(&|e| made(&source, e), &across, &source, distance, None) {
            // past the rows' reach: the ruled surface itself (#2878), or the refusal naming
            // the longer of the two forms' distances
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::NotExact,
                distance: named,
                ..
            }) if how == Continuity::Ruled => {
                // on the source's own net where its weights divide out (#42251), else in the
                // product form
                let leg = source.ruled_leg()?;
                if leg.is_none() && !source.has_product_form() {
                    return Err(not_exact(named));
                }
                let ruled = |e: f64| {
                    measured(Some(match &leg {
                        Some(leg) => source.ruled_divided(leg, e)?,
                        None => source.ruled_product(e)?,
                    }))
                };
                match solve(&ruled, &across, &source, distance, None) {
                    Err(SolidError::ExtendRefused {
                        refusal: ExtendRefusal::NotExact,
                        distance: reached,
                        ..
                    }) => Err(not_exact(match (named, reached) {
                        (Some(x), Some(y)) => Some(x.max(y)),
                        (x, y) => x.or(y),
                    })),
                    other => other,
                }
            }
            other => other,
        };
        let Some(((surface, extension), enclosure)) = solved? else {
            return Ok(None);
        };
        let surface = surface.ok_or_else(op_err)?;
        // a bound that is not finite certifies nothing of the extension (its net's rounding
        // ran away, as near a vanishing weight): not exact (the solve met none such)
        if !extension.is_finite() {
            return Err(not_exact(None));
        }
        // (a): the source's net and knots, bit for bit, over its box; the Ruled product form
        // writes the source of degree 2 q across, within its rounding bound (#2878)
        let SurfaceKind::BSpline(b) = surface.kind() else {
            return Err(SolidError::port_invariant(
                OP,
                "the extension is not a B-spline",
            ));
        };
        let out = b.gw_nurb().ok_or_else(|| {
            SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the extension has no NURB, though the continuation built it from a NURB",
                },
            )
        })?;
        let regraded = if side.is_u() {
            out.q() != net.q()
        } else {
            out.p() != net.p()
        };
        if !regraded && !keeps(net, out, side)? {
            return Err(SolidError::port_invariant(
                OP,
                "the extension moved the source's net",
            ));
        }
        Ok(Some(Extended {
            surface,
            source: if regraded {
                source.product_source_bound()?
            } else {
                0.0
            },
            extension,
            across: enclosure,
            dom: *dom,
            sides: BoxSide::ALL,
        }))
    }
}

impl Surface {
    /// `how`, for side `side` of this surface: Ruled for Tangent where the form's rows are
    /// straight (module docs), `how` itself anywhere else. Read on the source where several
    /// sides are extended in turn: a side extended as Ruled past the rows' reach is in the
    /// product form, whose rows across are not each straight, though its lines are.
    pub(super) fn continuity_at(
        &self,
        k: &Kernel,
        side: BoxSide,
        how: Continuity,
    ) -> Result<Continuity> {
        if how != Continuity::Tangent {
            return Ok(how);
        }
        let form = crate::blend::fillet_section::station::as_b_spline(k, self)?;
        let straight = form
            .as_ref()
            .and_then(|f| f.gw_nurb())
            .and_then(|net| Local::of(net, side).ok())
            .is_some_and(|source| source.is_straight());
        Ok(if straight { Continuity::Ruled } else { how })
    }
}

/// Where Natural closes a full turn on a side's edge rows ([`turn_across`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Turn {
    /// The rows close within the side's least step: no extension clears the turn.
    Closed,
    /// The length across the side at the turn: its certified enclosure `(lower, upper)`,
    /// converged, `0 < lower <= upper < inf`.
    Across(f64, f64),
    /// Rows that are arcs of circles, all turning alike, whose turn is out of the continuation's
    /// reach: the lengths across the side that the turn leaves `open` (less its rounding) and that
    /// the continuation comes short of ([`CircleArc::reach`]).
    Open { open: f64, reach: f64 },
}

impl Surface {
    /// Where Natural closes a full turn on the edge rows of side `side` of the form's box
    /// `dom`, the length measured at `at`'s middle ([`turn_across`]), on a B-spline's own net.
    /// On a revolution of one circle arc, past an end of the arc, [`Turn::Open`]: past one arc of
    /// equal end weights the continuation comes no farther than the point opposite the arc's
    /// middle, so its turn is never in reach until the other end is carried on, and then what is
    /// left was taken already (#19788). So is a B-spline whose rows are such arcs with the turn
    /// out of their reach: the same round once it was carried on at both ends, for a second round
    /// beside it. `None` for any other kind (an analytic's turn is its label's,
    /// [`Surface::continued`]) and where the side is not its form's clamped end.
    pub(super) fn natural_turn_across(
        &self,
        k: &Kernel,
        dom: &Extent2d,
        at: &Extent2d,
        side: BoxSide,
    ) -> Result<Option<Turn>> {
        let (b, revolved) = match self.kind() {
            SurfaceKind::BSpline(b) => (b, false),
            SurfaceKind::SurfOfRevolution(_) if round_the_axis(self, side) == Some(false) => {
                let SurfaceKind::SurfOfRevolution(rev) = self.kind_with_nurb(k)? else {
                    return Ok(None);
                };
                (rev.base(), true)
            }
            _ => return Ok(None),
        };
        let Some(net) = b.gw_nurb() else {
            return Ok(None);
        };
        let Ok(source) = Local::of(net, side) else {
            return Ok(None);
        };
        let end = if side.is_high() {
            source.end()?
        } else {
            -source.end()?
        };
        if side.at(dom) != end {
            return Ok(None);
        }
        if !revolved {
            if let Some(turn) = turn_across(k, net, &source, at, side)? {
                return Ok(Some(turn));
            }
        }
        source.open_circle(net, at, side)
    }
}

/// Where Natural closes a full turn on the side's edge rows of `source`
/// ([`Local::natural_turn`]), the length across measured at `at`'s middle. `None` where it is
/// not proved: no edge row is one ellipse's arc, the turn is past the continuation's reach,
/// the extension there is not made or its length not measured to a converged enclosure. The
/// probe's own failures are that too (it decides nothing the ask did not), but for a
/// cancellation or an unported path.
fn turn_across(
    k: &Kernel,
    net: &Net,
    source: &Local,
    at: &Extent2d,
    side: BoxSide,
) -> Result<Option<Turn>> {
    let probe = || -> Result<Option<Turn>> {
        let Some(e) = source.natural_turn()? else {
            return Ok(None);
        };
        if e < source.least_step()? {
            return Ok(Some(Turn::Closed));
        }
        let Some(grown) = source.extended(Continuity::Natural, e)? else {
            return Ok(None);
        };
        if !grown.is_finite() {
            return Ok(None);
        }
        let out = grown.surface(side)?;
        let Some(made) = extension_surface(net, &out) else {
            return Ok(None);
        };
        let a = Surface::from(made).length_across_side(k, at, side, REL)?;
        let (lower, upper) = (a.enclosure.lower, a.enclosure.upper);
        Ok((a.converged && lower > 0.0 && upper.is_finite()).then_some(Turn::Across(lower, upper)))
    };
    match probe() {
        Err(e) if e.is_unported() || e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// An offset surface extended: the offset, by the same distance, of its base extended past
/// the same side by the same rule ([`Surface::extended_by_distance`] on the base, over the
/// same parameters: an offset surface is parametrised by its base). Exact by construction:
/// the result is the offset surface of that base, so its bounds are the base's: (a) over the
/// source's box (0, or the base's own for the Ruled product form), the extension's
/// construction bound, and the length across the side measured on the base (the offset's own
/// length across differs from it by the offset's curvature term, which this does not
/// measure). `from`, the offset as it stood before this direction's sides grew, is measured
/// on its base, as the offset is.
#[allow(clippy::too_many_arguments)]
fn offset_extended(
    k: &Kernel,
    o: &OffsetSurface,
    dom: &Extent2d,
    at: &Extent2d,
    side: BoxSide,
    how: Continuity,
    distance: f64,
    from: Option<&Surface>,
) -> Result<Option<Extended>> {
    let from = from.map(|f| match f.kind() {
        SurfaceKind::OffsetSurface(fo) => fo.base_surface(),
        _ => f,
    });
    let Some(base) = o
        .base_surface()
        .extended_by_distance_from(k, dom, at, side, how, distance, from)?
    else {
        return Ok(None);
    };
    let surface = Surface::from(OffsetSurface::new(
        k,
        o.offset_distance(),
        base.surface,
        true,
        SS_UNKNOWN,
    )?);
    Ok(Some(Extended { surface, ..base }))
}

/// Natural on an analytic: the same surface widened, its face box on its own parameters and
/// the across length measured there.
fn widened(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    side: BoxSide,
    distance: f64,
) -> Result<Extended> {
    let grown = s.continued(k, dom, side, distance)?;
    let map = |uv: Point2| -> Result<Point2> {
        grown.convert_uv_from_step_to_nurbs(k, s.convert_uv_from_nurbs_to_step(k, uv)?)
    };
    let (a, b) = (map(dom.min())?, map(dom.max())?);
    let on = Extent2d::from_bounds(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y));
    // the side each side of the face maps to: the one of the same direction nearer its middle
    let mut sides = BoxSide::ALL;
    for (to, from) in sides.iter_mut().zip(BoxSide::ALL) {
        let mid = map(from.point(dom, 0.5))?;
        let at = if from.is_u() { mid.x } else { mid.y };
        let (lo, hi) = if from.is_u() {
            (BoxSide::UMin, BoxSide::UMax)
        } else {
            (BoxSide::VMin, BoxSide::VMax)
        };
        *to = if (at - hi.at(&on)).abs() <= (at - lo.at(&on)).abs() {
            hi
        } else {
            lo
        };
    }
    let to = BoxSide::ALL
        .iter()
        .position(|&x| x == side)
        .and_then(|i| sides.get(i))
        .copied()
        .ok_or_else(op_err)?;
    // Keep the existing stored-net resolution allowance unchanged. Use the general
    // integrator where it certifies the distance; where its position-sized resolution
    // cannot, the analytic's local chord/arc can, at the same construction.
    let mut across = grown.length_across_side(k, &on, to, REL)?;
    if !matches!(says(Some(&across), 0.0, distance), Says::Met) {
        let mut local = analytic::widened_across(k, (s, dom, side), (&grown, &on, to))?;
        local.resolution = across.resolution;
        if !matches!(says(Some(&local), 0.0, distance), Says::Met) {
            return Err(not_exact(None));
        }
        across = local;
    }
    // the widened's length across is the distance, checked as any extension's is
    Ok(Extended {
        surface: grown,
        source: 0.0,
        extension: 0.0,
        across,
        dom: on,
        sides,
    })
}

/// Whether the across length `b` of an extension whose construction bound is `extension` is
/// measured to the stop at the distance `d`: every leaf converged, its truncation part at most
/// `1e-9 d`, and its rounding part and the extension's rounding bound each at most `1e-6 d`
/// (owner).
pub fn exact(b: &Across, extension: f64, d: f64) -> bool {
    b.converged
        && b.truncation <= STOP * d
        && b.rounding <= ROUNDING * d
        && extension <= ROUNDING * d
}

/// What an ask's across length proves of the distance `d`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Says {
    /// Measured to the stop, its enclosure within `max(1e-9 d, its parts)` of `d`.
    Met,
    /// Proved short of `d` (its enclosure below it), by its middle less `d`.
    Short(f64),
    /// Proved past `d` (its enclosure above it), by its middle less `d`.
    Past(f64),
    /// Its enclosure holds `d` but it is not measured to the stop, or it is no measurement
    /// (no length, a leaf not converged, an extension bound not finite).
    Unproved,
}

/// How near `d` an across length `b` counts as at `d`: the stop, or the enclosure's own
/// truncation and rounding parts where wider. Nothing else widens it: a stored net whose
/// length cannot come within it of `d` (its points' ulp moves the length by more, as at a part
/// far from the origin) does not meet `d`, and the solve refuses naming the length it does
/// reach ([`ExtendRefusal::NotExact`]).
pub(super) fn stop_allowance(b: &Across, d: f64) -> f64 {
    (STOP * d).max(b.truncation + b.rounding)
}

/// What the across length `b` (none: no measurement) of an extension whose bound is
/// `extension` proves of the distance `d`.
fn says(b: Option<&Across>, extension: f64, d: f64) -> Says {
    let Some(b) = b else {
        return Says::Unproved;
    };
    if !b.converged || !extension.is_finite() {
        return Says::Unproved;
    }
    let (lower, upper) = (b.enclosure.lower, b.enclosure.upper);
    let tol = stop_allowance(b, d);
    if exact(b, extension, d) && lower >= d - tol && upper <= d + tol {
        Says::Met
    } else if upper < d {
        Says::Short(b.enclosure.mid() - d)
    } else if lower > d {
        Says::Past(b.enclosure.mid() - d)
    } else {
        Says::Unproved
    }
}

/// The distance an ask works for, when its length is measured to the stop at its own lower
/// bound: asking for that distance is met by this very extension.
fn workable(b: Option<&Across>, extension: f64) -> Option<f64> {
    let b = b?;
    let l = b.enclosure.lower;
    (l > 0.0 && matches!(says(Some(b), extension, l), Says::Met)).then_some(l)
}

/// The one rule every exact path applies at a side's least step (owner, 2026-11-05): the side
/// extended by [`Local::least_step`], the shortest extension its knot can carry (the kernel's
/// parameter resolution, about `1.2e-8` of the parameter), measures `at_least` across with
/// construction bound `extension`. A distance `d` that extension is proved past is below the
/// resolution: no extension can be built for it, and the honest answer is none, the side left
/// unchanged ([`SideExtension::Unchanged`]). A distance it does not prove past is extended
/// as asked (at that step when it meets it).
///
/// [`SideExtension::Unchanged`]: sides::SideExtension::Unchanged
pub(super) fn below_resolution(at_least: Option<&Across>, extension: f64, d: f64) -> bool {
    matches!(says(at_least, extension, d), Says::Past(_))
}

/// Whether the side's least step ([`Local::least_step`]), made and measured, is proved
/// past `d` ([`below_resolution`]).
fn below_least_step(
    made: &dyn Fn(f64) -> Result<Option<Made>>,
    across: &dyn Fn(&Option<Surface>) -> Result<Option<Across>>,
    source: &Local,
    d: f64,
) -> Result<bool> {
    Ok(match made(source.least_step()?)? {
        Some(s) => below_resolution(across(&s.0)?.as_ref(), s.1, d),
        None => false,
    })
}

fn not_exact(distance: Option<f64>) -> SolidError {
    SolidError::ExtendRefused {
        operation: OP,
        refusal: ExtendRefusal::NotExact,
        distance,
    }
}

/// The extension parameter solved for the distance `d`: bracketed by scaling the ask by `d`
/// over what it gave, then Illinois false position on the enclosures' middles. An ask whose
/// weights are not positive bounds the bracket; when even the longest positive one runs short,
/// the extension is refused naming a distance that works. An ask whose length holds `d` but
/// is not measured to the stop ([`Says::Unproved`]) bounds the bracket too, when a shorter
/// ask measured to the stop reaches `d`; otherwise the extension is refused as not exact,
/// naming the longest such ask's distance.
///
/// No ask is below the shortest extension the side's knot can carry
/// ([`Local::least_step`], for every continuity's new end knot): every halving and
/// scaling stops there. A `d` that step is proved past is below the side's resolution
/// ([`below_resolution`]): `None`, no extension. At that step a length not proved short of
/// `d` otherwise meets it, with its own measured enclosure and bound.
///
/// `first` is the first ask, where the caller knows one near the answer; else the source's whole
/// parameter range is made and measured for it.
fn solve(
    made: &dyn Fn(f64) -> Result<Option<Made>>,
    across: &dyn Fn(&Option<Surface>) -> Result<Option<Across>>,
    source: &Local,
    d: f64,
    first: Option<f64>,
) -> Result<Option<(Made, Across)>> {
    if below_least_step(made, across, source, d)? {
        return Ok(None);
    }
    let least = source.least_step()?;
    // the first ask: the parameter range times d over the source's length across it
    let range = source.range()?;
    let mut ask = match first {
        Some(e) => e.min(range).max(least),
        None => match &made(range)? {
            Some(s) => {
                let l = across(&s.0)?.map_or(0.0, |b| b.enclosure.mid());
                if l > 0.0 && l.is_finite() {
                    (range * d / l).max(least)
                } else {
                    range
                }
            }
            None => range,
        },
    };
    // the longest ask below `e` found measured to the stop at its own length, by halving
    // (`made` and the measure at each), stopping early at one that reaches d: its ask, its
    // length's lower bound and its middle
    let longest_workable = |e: f64| -> Result<Option<(f64, f64, f64)>> {
        let (mut lo, mut hi) = (0.0_f64, e);
        let mut found: Option<(f64, f64, f64)> = None;
        for _ in 0..BISECTIONS {
            let m = (0.5 * (lo + hi)).max(least);
            if !(m > lo && m < hi) {
                break;
            }
            let at = match made(m)? {
                Some(s) => {
                    let b = across(&s.0)?;
                    workable(b.as_ref(), s.1).map(|l| (l, b.map_or(0.0, |b| b.enclosure.mid())))
                }
                None => None,
            };
            if let Some((l, mid)) = at {
                lo = m;
                found = Some((m, l, mid));
                if l >= d {
                    break;
                }
            } else {
                hi = m;
            }
        }
        Ok(found)
    };
    // the longest ask known to give positive weights, and the shortest known not to
    let (good, bad) = (Cell::new(0.0_f64), Cell::new(f64::INFINITY));
    // an ask, or the longest positive one below it when its weights are not: the ask made,
    // its surface and its across length
    let try_ask = |e: f64| -> Result<Option<Asked>> {
        let e = if e >= bad.get() {
            0.5 * (good.get() + bad.get())
        } else {
            e
        }
        .max(least);
        if let Some(s) = made(e)? {
            good.set(good.get().max(e));
            let b = across(&s.0)?;
            return Ok(Some((e, s, b)));
        }
        bad.set(e);
        // the longest positive ask, by halving between it and the last good one
        let (mut lo, mut hi) = (good.get(), e);
        for _ in 0..BISECTIONS {
            let m = (0.5 * (lo + hi)).max(least);
            if !(m > lo && m < hi) {
                break;
            }
            if made(m)?.is_some() {
                lo = m;
            } else {
                hi = m;
            }
        }
        good.set(lo);
        bad.set(hi);
        let longest = if lo > 0.0 { made(lo)? } else { None };
        let Some(s) = longest else {
            return Err(SolidError::ExtendRefused {
                operation: OP,
                refusal: ExtendRefusal::WeightVanishes,
                distance: None,
            });
        };
        let b = across(&s.0)?;
        if matches!(says(b.as_ref(), s.1, d), Says::Met | Says::Past(_)) {
            return Ok(Some((lo, s, b)));
        }
        // not proved to reach d at the longest positive ask: near the failing weight the net
        // runs far from the curve and its length may not be measurable there. The asks
        // backing off from it are measured: one measured to the stop that reaches d bounds
        // the solve from above (so asking for a distance this names succeeds); else the
        // refusal names the longest workable one. Weight positivity need not be monotone in
        // the ask, so this is a long workable distance, not proved the longest.
        let mut longest = workable(b.as_ref(), s.1);
        let mut reaching: Option<Asked> = None;
        let mut back = 0.5;
        for _ in 0..BACK_OFFS {
            let ask = (lo * (1.0 - back)).max(least);
            if let Some(s) = made(ask)? {
                let b = across(&s.0)?;
                if let Some(l) = workable(b.as_ref(), s.1) {
                    longest = Some(longest.map_or(l, |x| x.max(l)));
                    let tighter = reaching
                        .as_ref()
                        .and_then(|r| r.2.as_ref())
                        .is_none_or(|r| l < r.enclosure.lower);
                    // reaching d: past it, or meeting it to the stop (a back-off from a
                    // longest positive ask a few ulps off the one a distance was named
                    // from measures that distance to the stop, not always past it)
                    let meets = matches!(says(b.as_ref(), s.1, d), Says::Met);
                    if (l >= d || meets) && tighter {
                        reaching = Some((ask, s, b));
                    }
                }
            }
            back *= 0.5;
        }
        if let Some(r) = reaching {
            return Ok(Some(r));
        }
        // none of the back-offs measured: the longest workable ask below the longest positive
        if longest.is_none() {
            if let Some((m, l, _)) = longest_workable(lo)? {
                if l >= d {
                    if let Some(s) = made(m)? {
                        let b = across(&s.0)?;
                        return Ok(Some((m, s, b)));
                    }
                }
                longest = Some(l);
            }
        }
        Err(SolidError::ExtendRefused {
            operation: OP,
            refusal: ExtendRefusal::WeightVanishes,
            distance: longest,
        })
    };
    // an ask whose length is not measured to the stop: the longest ask below it that is, by
    // halving (`made` and the measure at each). Reaching d, it bounds the bracket from above;
    // short of d, the extension is refused naming its distance.
    let unproved = |e: f64| -> Result<(f64, f64)> {
        match longest_workable(e)? {
            Some((m, l, mid)) if l >= d => Ok((m, mid - d)),
            other => Err(not_exact(other.map(|(_, l, _)| l))),
        }
    };
    // (ask, f) running short of d and past it
    let (mut short, mut past): (Try, Try) = (None, None);
    // the longest short ask's distance measured to the stop: what a length that saturates
    // short of d reaches
    let mut reach: Option<f64> = None;
    let mut overshoot = 1e-6;
    for _ in 0..BRACKET_TRIES {
        let asked = match try_ask(ask) {
            // the asks grew past the net's budget with every length short of d (it saturates):
            // refused, naming the longest reached, or the longest workable below the last ask
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::NotExact,
                distance: None,
                ..
            }) if past.is_none() => {
                let named = match (reach, short) {
                    (None, Some((e, _))) => longest_workable(e)?.map(|(_, l, _)| l),
                    (r, _) => r,
                };
                return Err(not_exact(named));
            }
            other => other?,
        };
        let Some((made_ask, s, b)) = asked else {
            break;
        };
        ask = made_ask;
        let f = match says(b.as_ref(), s.1, d) {
            Says::Met => return finish(s, b),
            Says::Past(_) | Says::Unproved if ask <= least && reaches(b.as_ref(), s.1, d) => {
                return finish(s, b)
            }
            Says::Short(f) => {
                short = Some((ask, f));
                if let Some(l) = workable(b.as_ref(), s.1) {
                    reach = Some(reach.map_or(l, |r| r.max(l)));
                }
                f
            }
            Says::Past(f) => {
                past = Some((ask, f));
                f
            }
            Says::Unproved => {
                let (x, f) = unproved(ask)?;
                past = Some((x, f));
                ask = x;
                f
            }
        };
        if short.is_some() && past.is_some() {
            break;
        }
        // scaled by d over what it gave, overshooting by a margin that doubles each try so a
        // ratio creeping to 1 still crosses d
        let got = f + d;
        overshoot *= 2.0;
        let push = 1.0 + overshoot;
        ask = if got > 0.0 {
            if got < d {
                ask * d / got * push
            } else {
                ask * d / got / push
            }
        } else {
            2.0 * ask
        };
        if !ask.is_finite() {
            break;
        }
    }
    let (Some((mut lo, mut flo)), Some((mut hi, mut fhi))) = (short, past) else {
        // every ask short of d, the length saturating (a ruled extension whose rows' end
        // weight ratios differ): refused, naming the longest reached
        if past.is_none() && reach.is_some() {
            return Err(not_exact(reach));
        }
        return Err(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(BRACKET_TRIES).unwrap_or(u32::MAX),
        });
    };
    let mut moved = Moved::Neither;
    // the bracket closed on two neighbouring asks, one short of d and one past it, none
    // meeting it: the net's lengths jump over d (its points' ulp moves the length by more
    // than the stop)
    let mut closed = false;
    for _ in 0..SOLVE_TRIES {
        let x = hi - fhi * (hi - lo) / (fhi - flo);
        let x = if x > lo.min(hi) && x < lo.max(hi) {
            x
        } else {
            0.5 * (lo + hi)
        };
        if !(x > lo.min(hi) && x < lo.max(hi)) {
            closed = true;
            break;
        }
        let Some((x, s, b)) = try_ask(x)? else {
            break;
        };
        let (x, f) = match says(b.as_ref(), s.1, d) {
            Says::Met => return finish(s, b),
            Says::Short(f) => {
                if let Some(l) = workable(b.as_ref(), s.1) {
                    reach = Some(reach.map_or(l, |r| r.max(l)));
                }
                (x, f)
            }
            Says::Past(f) => (x, f),
            Says::Unproved => unproved(x)?,
        };
        if f < 0.0 {
            (lo, flo) = (x, f);
            if moved == Moved::Lo {
                fhi *= 0.5;
            }
            moved = Moved::Lo;
        } else {
            (hi, fhi) = (x, f);
            if moved == Moved::Hi {
                flo *= 0.5;
            }
            moved = Moved::Hi;
        }
    }
    if closed {
        return Err(not_exact(reach));
    }
    Err(SolidError::NotConverged {
        operation: OP,
        iterations: u32::try_from(SOLVE_TRIES).unwrap_or(u32::MAX),
    })
}

/// Whether the across length `b` of an extension whose bound is `extension` is measured
/// (every leaf converged, the bound finite) and proved to reach `d`: its enclosure's lower
/// end at `d` within its [`stop_allowance`]. At the side's least step a length
/// that reaches `d` is the shortest the side carries; one whose enclosure merely holds `d`
/// may be short of it, and is not accepted there.
fn reaches(b: Option<&Across>, extension: f64, d: f64) -> bool {
    b.is_some_and(|b| {
        b.converged && extension.is_finite() && b.enclosure.lower >= d - stop_allowance(b, d)
    })
}

/// A met ask's extension and its length (met implies a length).
fn finish(s: Made, b: Option<Across>) -> Result<Option<(Made, Across)>> {
    let b = b.ok_or_else(op_err)?;
    Ok(Some((s, b)))
}

/// An ask made: the ask, its extension and its across length (none: not measured).
type Asked = (f64, Made, Option<Across>);

/// Which end of the Illinois bracket moved last.
#[derive(PartialEq)]
enum Moved {
    Neither,
    Lo,
    Hi,
}

/// An extension made: its surface (none when its net overflowed) and the bound on its part
/// past the side.
pub type Made = (Option<Surface>, f64);

/// An ask and its across length's middle less the distance.
type Try = Option<(f64, f64)>;

/// A homogeneous point `(w x, w y, w z, w)`.
type H = [f64; 4];

fn lin(a: f64, x: H, b: f64, y: H) -> H {
    [
        a * x[0] + b * y[0],
        a * x[1] + b * y[1],
        a * x[2] + b * y[2],
        a * x[3] + b * y[3],
    ]
}

fn sub(x: H, y: H) -> H {
    lin(1.0, x, -1.0, y)
}

/// The smallest product magnitude whose fused remainder ([`leg_rounding`]) is a normal
/// number: below it the remainder may underflow to 0 and read as exact when it is not.
const EXACT_PRODUCT_FLOOR: f64 = f64::MIN_POSITIVE / (f64::EPSILON * f64::EPSILON);

/// A bound on how far `l`, [`lin`]`(a, x, -1, y)`'s coordinate `fl(fl(a x) - y)`, is from
/// `a x - y`: the product's rounding `|a x - fl(a x)|`, which its fused remainder gives
/// exactly (the product past [`EXACT_PRODUCT_FLOOR`], or `a` or `x` zero), and the
/// difference's, none where it is exact by Sterbenz's lemma (`y / 2 <= a x <= 2 y`, of one
/// sign) or a zero operand, else one rounding of `l`. `0` for a leg computed exactly: rows
/// straight in that coordinate, or equal end weights (`a` 1, a difference of exactly 0).
/// `None` where the remainder is not exact: a product not finite, or below the floor.
fn leg_rounding(a: f64, x: f64, y: f64, l: f64) -> Option<f64> {
    let ax = a * x;
    let product = if ax == 0.0 {
        if a == 0.0 || x == 0.0 {
            0.0
        } else {
            return None;
        }
    } else if ax.is_finite() && ax.abs() >= EXACT_PRODUCT_FLOOR {
        a.mul_add(x, -ax).abs()
    } else {
        return None;
    };
    let exact_difference = ax == 0.0
        || y == 0.0
        || (ax.is_sign_negative() == y.is_sign_negative()
            && ax.abs() <= 2.0 * y.abs()
            && y.abs() <= 2.0 * ax.abs());
    Some(if exact_difference {
        product
    } else {
        product + gamma(1) * l.abs()
    })
}

fn dot4(x: H, y: H) -> f64 {
    x[0] * y[0] + x[1] * y[1] + x[2] * y[2] + x[3] * y[3]
}

/// A surface's net seen from the side it is extended past: rows of homogeneous points along
/// the extended direction, the side at the rows' high end (a low side reversed: the knots
/// negated, the rows read backwards, both exact).
#[derive(Debug, Clone)]
pub struct Local {
    rows: Vec<Vec<H>>,
    knots: Vec<f64>,
    p: usize,
    rational: bool,
    /// A bound on how far each extension point's homogeneous coordinates are from the exact
    /// construction's (0 for the source's own points, which are kept bit for bit).
    err: f64,
    /// A bound on how far each extension point's weight is from the exact construction's:
    /// 0 on a polynomial net (its weights are 1 in the construction and stored as none, so
    /// the surface's are exactly 1 whatever the rows' fourth coordinate rounded to); on a
    /// rational one [`Self::err`] where a construction does not bound the weights alone.
    err_w: f64,
    /// The degree across the rows (the other direction's): `q + 1` consecutive rows make a
    /// point of the surface.
    q: usize,
    /// The 3D bound of a construction made in a local frame ([`Self::natural`]), which
    /// [`Self::bound`] returns in place of the one from [`Self::err`].
    frame: Option<f64>,
    /// The knots across the rows (the other direction's), of degree [`Self::q`].
    across: Vec<f64>,
}

/// How much of `H_u W - H W_u`'s terms may be left once `W` is divided out of it and `W` still
/// be taken to divide it ([`Local::ruled_leg`]): the rounding of a net made to a few ulps.
const DIVIDES: f64 = 1.0e-11;

/// The direction in which a side is continued by straight lines on its own net
/// ([`Local::ruled_leg`]).
struct RuledLeg {
    /// The direction's homogeneous points, one a row, each of weight 0.
    rows: Vec<[f64; 3]>,
    /// A bound on how far each coordinate of the direction is from the exact one's, anywhere
    /// along the side.
    off: f64,
}

/// One row's end for [`Local::ruled_leg`], about a point of the side.
struct End {
    /// The row's last point.
    at: H,
    /// The derivative along the row there, and the size of the terms it is the difference of.
    along: H,
    along_size: H,
    /// Bounds on how far the coordinates of `at` and `along` are from the exact ones for having
    /// been moved to that point.
    lost: H,
    along_lost: H,
}

/// `h` about the point `centre` (whose weight is 0, so that `h` keeps its own): `H - c W`, and a
/// bound on the rounding of each coordinate, half an ulp of the product and of the difference.
fn about(h: &H, centre: &H) -> (H, H) {
    let from = centre.map(|c| c * h[3]);
    let moved = lin(1.0, *h, -1.0, from);
    let lost = lin(1.0, moved.map(f64::abs), 1.0, from.map(f64::abs))
        .map(|size| gamma(1) * size * (1.0 + gamma(4)));
    (moved, [lost[0], lost[1], lost[2], 0.0])
}

fn op_err() -> SolidError {
    SolidError::port_invariant(OP, "an index past the net")
}

impl Local {
    /// The rows of `net` at `side`, as the continuation's source.
    pub fn of(net: &Net, side: BoxSide) -> Result<Self> {
        let cpts = net.cpts();
        let rational = net.is_rational();
        let h = |c: &CPoint| -> H {
            if c.w == NOW {
                [c.x, c.y, c.z, 1.0]
            } else {
                [c.x, c.y, c.z, c.w]
            }
        };
        let (q, across) = if side.is_u() {
            (net.q(), net.v_knots())
        } else {
            (net.p(), net.u_knots())
        };
        let (rows, knots, p): (Vec<Vec<H>>, &[f64], usize) = if side.is_u() {
            let cols = cpts.first().map_or(0, Vec::len);
            let rows = (0..cols)
                .map(|j| cpts.iter().filter_map(|r| r.get(j)).map(h).collect())
                .collect();
            (rows, net.u_knots(), net.p())
        } else {
            let rows = cpts.iter().map(|r| r.iter().map(h).collect()).collect();
            (rows, net.v_knots(), net.q())
        };
        let mut l = Self {
            rows,
            knots: knots.to_vec(),
            p,
            rational,
            err: 0.0,
            err_w: 0.0,
            q,
            frame: None,
            across: across.to_vec(),
        };
        if !side.is_high() {
            l.reverse();
        }
        if l.p == 0 || l.rows.iter().any(|r| r.len() <= l.p) {
            return Err(SolidError::invalid_input(
                OP,
                "the net is too small to extend",
            ));
        }
        // clamped at the side: the end knot p + 1 times
        let b = l.end()?;
        let clamped = l.knots.iter().rev().take(l.p + 1).all(|&x| x == b);
        if !clamped {
            return Err(SolidError::invalid_input(
                OP,
                "the surface's form is not clamped at the side",
            ));
        }
        Ok(l)
    }

    fn reverse(&mut self) {
        for r in &mut self.rows {
            r.reverse();
        }
        self.knots = self.knots.iter().rev().map(|x| -x).collect();
    }

    fn end(&self) -> Result<f64> {
        self.knots.last().copied().ok_or_else(op_err)
    }

    fn start(&self) -> Result<f64> {
        self.knots.first().copied().ok_or_else(op_err)
    }

    fn range(&self) -> Result<f64> {
        Ok(self.end()? - self.start()?)
    }

    /// The ask that goes `d` past the side at the speed the source's middle row leaves it with;
    /// `None` where that row stands still there or the speed is no number.
    fn ask_at_speed(&self, d: f64) -> Option<f64> {
        let row = self.rows.get(self.rows.len() / 2)?;
        let [.., before, end] = row.as_slice() else {
            return None;
        };
        let at = |x: &H| Vec3::new(x[0] / x[3], x[1] / x[3], x[2] / x[3]);
        let span = self.end().ok()? - self.before_end(0).ok()?;
        let speed = self.p as f64 / span * (before[3] / end[3]) * at(end).distance(at(before));
        let ask = d / speed;
        (ask.is_finite() && ask > 0.0).then_some(ask)
    }

    /// The shortest extension the side's end knot `b` can carry (its last span `[c, b]`).
    /// Every continuity's new end knot is `b + e` (the mirror's `2b - (b - e)` too; a mirror
    /// step snapped onto a knot, [`Self::reflection`], ends at `2b - x`, within the merge scale
    /// of that), and it must survive the knot fixup every B-spline surface's knots go through
    /// ([`BSplineSurface::from_gw_nurb`], [`fixup_knot_vector`] at [`EFF_ZERO_PARAM`]): a
    /// knot nearer its neighbour than the ends' scaled zero is merged onto it (the new span
    /// gone, the end knot repeated past `p + 1`), and a span shorter than `EFF_ZERO_PARAM`
    /// is spread, moving the joint knot `b` (the source's net no longer kept). The span as
    /// the fixup computes it, `fl(b + e) - b`, is at least both. `e` is also at least
    /// `(b - c) EPSILON`, so Natural's de Casteljau parameter `1 + e / (b - c)` is past 1.
    /// A solver asks nothing shorter. A target this step is proved past is below the side's
    /// resolution: no extension ([`below_resolution`]).
    ///
    /// [`fixup_knot_vector`]: crate::nurbs::nurbs_crv::fixup_knot_vector
    pub fn least_step(&self) -> Result<f64> {
        let a = self.start()?;
        let b = self.end()?;
        let c = self.before_end(0)?;
        if !(a.is_finite() && b.is_finite() && b > c) {
            return Err(op_err());
        }
        let mut e = EFF_ZERO_PARAM.max((b - c) * f64::EPSILON);
        for _ in 0..LEAST_STEP_TRIES {
            let end = b + e;
            let span = end - b;
            // the fixup's own tests, on the knots as they will be (the ends' scaled zero
            // is even in sign, so a low side's negated knots give the same)
            let need = merge_scale(a, end);
            if span >= need && 1.0 + e / (b - c) > 1.0 {
                return Ok(e);
            }
            // short by rounding (or by the end's own scaled zero): grow by the shortfall,
            // and at least by the rounding of `b + e`
            e += (need - span).max(end.abs() * f64::EPSILON);
        }
        Err(op_err())
    }

    /// The point a mirror step of `e` reflects the end at, and whether it was moved: `b - e`,
    /// not before the start, and moved onto a knot of the piece when it lies within the knot
    /// fixup's merge scale ([`merge_scale`], at the new end `2 b - refl`) of one without being
    /// on it. "On the knot" is exact float equality, by intent: it is the exact reflection, and
    /// any other value is a different point.
    ///
    /// A reflection beside a knot would make a span of that scale between the knot's image and
    /// the new end, which the fixup merges (the end knot repeated past `p + 1` copies, #3093),
    /// so such an ask never built a valid net; on the knot the mirror adds no knot and no such
    /// span. The window is the fixup's own merge scale: a step whose reflection lies beyond it
    /// of every knot is bit for bit what it was, and one within it changes the reflection by
    /// less than it (in parameter), the new end `2 b - x` with it. A length solved on the
    /// parameter then has a plateau at a snapped ask (every ask in the window gives the one
    /// extension): a target length inside it is unreachable, and the solve ends in its own
    /// [`ExtendRefusal::NotExact`] naming a length that works. The extension of `e` stays a
    /// prefix of that of a longer `e'`, and Curvature's last-span step, `b - (b - c)` off `c`
    /// by an ulp, lands on `c`.
    fn reflection(&self, e: f64) -> Result<(f64, bool)> {
        let a = self.start()?;
        let b = self.end()?;
        let refl = (b - e).max(a);
        let need = merge_scale(a, 2.0 * b - refl);
        // the knots are sorted: the nearest below `refl` and the first at or past it
        let at = self.knots.partition_point(|&x| x < refl);
        if self.knots.get(at) == Some(&refl) {
            return Ok((refl, false));
        }
        let below = at.checked_sub(1).and_then(|i| self.knots.get(i)).copied();
        let above = self.knots.get(at).copied().filter(|&x| x < b);
        let near = [below, above]
            .into_iter()
            .flatten()
            .filter(|&x| (x - refl).abs() < need)
            .min_by(|&x, &y| (x - refl).abs().total_cmp(&(y - refl).abs()));
        Ok(near.map_or((refl, false), |x| (x, true)))
    }

    /// The knot `back` places before the end's `p + 1` copies (`u_n` for 0).
    fn before_end(&self, back: usize) -> Result<f64> {
        self.knots
            .iter()
            .rev()
            .nth(self.p + 1 + back)
            .copied()
            .ok_or_else(op_err)
    }

    /// As a B-spline net.
    fn surface(mut self, side: BoxSide) -> Result<Net> {
        if !side.is_high() {
            self.reverse();
        }
        let c = |x: &H| {
            if self.rational {
                CPoint::new(x[0], x[1], x[2], x[3])
            } else {
                CPoint::new(x[0], x[1], x[2], NOW)
            }
        };
        let across = std::mem::take(&mut self.across);
        if side.is_u() {
            let len = self.rows.first().map_or(0, Vec::len);
            let net: Vec<Vec<CPoint>> = (0..len)
                .map(|i| self.rows.iter().filter_map(|r| r.get(i)).map(c).collect())
                .collect();
            Net::new(net, self.p, self.q, self.knots, across)
        } else {
            let net: Vec<Vec<CPoint>> = self
                .rows
                .iter()
                .map(|r| r.iter().map(c).collect())
                .collect();
            Net::new(net, self.q, self.p, across, self.knots)
        }
    }

    /// As a net extended in its own u, for knot insertion.
    fn as_net(&self) -> Result<Net> {
        let len = self.rows.first().map_or(0, Vec::len);
        let net: Vec<Vec<CPoint>> = (0..len)
            .map(|i| {
                self.rows
                    .iter()
                    .filter_map(|r| r.get(i))
                    .map(|x| CPoint::new(x[0], x[1], x[2], x[3]))
                    .collect()
            })
            .collect();
        let cols = self.rows.len();
        // a linear other direction over [0, 1] when the rows are two or more, else constant
        let (q, v) = if cols >= 2 {
            let mut v = vec![0.0; cols + 2];
            // clamped linear: 0, 0, uniform interior, 1, 1
            for (i, x) in v.iter_mut().enumerate() {
                *x = (i.saturating_sub(1)).min(cols - 1) as f64;
            }
            (1, v)
        } else {
            (0, vec![0.0, 1.0])
        };
        Net::new(net, self.p, q, self.knots.clone(), v)
    }

    /// The rows with `t` inserted until it has multiplicity `p`, from a copy (knot insertion:
    /// exact for the curve, to rounding for its points).
    fn with_knot(&self, t: f64) -> Result<Self> {
        let mult = self.knots.iter().filter(|&&x| x == t).count();
        if mult >= self.p {
            return Ok(self.clone());
        }
        let net = insert_knot(&self.as_net()?, t, self.p - mult, Direction::U)?;
        let cpts = net.cpts();
        let cols = self.rows.len();
        let rows = (0..cols)
            .map(|j| {
                cpts.iter()
                    .filter_map(|r| r.get(j))
                    .map(|c| [c.x, c.y, c.z, c.w])
                    .collect()
            })
            .collect();
        // each inserted point a convex combination of two, `p - mult` times over: the
        // points' rounding, gamma_(3 (p - mult)) of the largest coordinate, on top of theirs
        let err = self.err + gamma(3 * (self.p - mult)) * self.size();
        // the weights the same way, of the largest weight: a weight's combination is made of
        // weights alone
        let err_w = if self.rational {
            self.err_w + gamma(3 * (self.p - mult)) * self.weight_size()
        } else {
            0.0
        };
        Ok(Self {
            rows,
            knots: net.u_knots().to_vec(),
            p: self.p,
            rational: self.rational,
            err,
            err_w,
            q: self.q,
            frame: None,
            across: self.across.clone(),
        })
    }

    /// Whether every coordinate is finite.
    fn is_finite(&self) -> bool {
        self.rows.iter().flatten().flatten().all(|x| x.is_finite())
    }

    /// The largest weight (0 on a polynomial net).
    fn weight_size(&self) -> f64 {
        if !self.rational {
            return 0.0;
        }
        self.rows
            .iter()
            .flatten()
            .fold(0.0_f64, |m, x| m.max(x[3].abs()))
    }

    /// The largest homogeneous coordinate.
    fn size(&self) -> f64 {
        self.rows
            .iter()
            .flatten()
            .flatten()
            .fold(0.0_f64, |m, x| m.max(x.abs()))
    }

    /// A bound on the 3D distance of the surface of these rows from the exact construction's,
    /// from the homogeneous bounds [`Self::err`] and [`Self::err_w`]: `S = sum N H / sum N
    /// w`, so a change of at most `err` in each point coordinate and `err_w` in each weight
    /// moves it at most `(sqrt 3 err + |S| err_w) / w_min` (a polynomial net's weights are
    /// exactly 1: `sqrt 3 err`, whatever the part's position).
    fn bound(&self) -> f64 {
        self.bound_about(Vec3::ZERO)
    }

    /// [`Self::bound`] with the points measured from `origin`: the same homogeneous
    /// rounding, sized on the local coordinates rather than where the part sits.
    fn bound_about(&self, origin: Vec3) -> f64 {
        if let Some(b) = self.frame {
            return b;
        }
        if self.err == 0.0 && self.err_w == 0.0 {
            return 0.0;
        }
        let (mut wmin, mut pmax) = (f64::INFINITY, 0.0_f64);
        for x in self.rows.iter().flatten() {
            let w = if self.rational { x[3] } else { 1.0 };
            wmin = wmin.min(w);
            pmax = pmax.max(
                ((x[0] - origin.x * w).abs()
                    + (x[1] - origin.y * w).abs()
                    + (x[2] - origin.z * w).abs())
                    / w.abs(),
            );
        }
        let err_w = if self.rational { self.err_w } else { 0.0 };
        // the rounding of this bound itself, a few ulps
        (2.0 * self.err + pmax * err_w) / wmin * (1.0 + gamma(8))
    }

    /// The rounding of the Ruled product form ([`Self::ruled_product`]), relative to the
    /// product's size: `2 gamma_(6 i) + gamma_(q + 6)`, from the `i` insertions of the Bezier
    /// cut, a convex combination each (`gamma_6` of the larger, on each factor), then the
    /// Bernstein product's sum of at most `q + 1` terms, its coefficient of exact integers
    /// rounding three times, each term twice more.
    fn product_rounding(&self) -> Result<f64> {
        let inserted: usize = interior_knots(&self.across, self.q)?
            .iter()
            .map(|&(_, mult)| self.q.saturating_sub(mult))
            .sum();
        Ok(2.0 * gamma(6 * inserted) + gamma(self.q + 6))
    }

    /// How many net points the rows hold.
    fn points(&self) -> usize {
        self.rows
            .iter()
            .fold(0, |n, r| usize::saturating_add(n, r.len()))
    }

    /// Whether every weight is positive.
    fn is_positive(&self) -> bool {
        !self.rational
            || self
                .rows
                .iter()
                .flatten()
                .all(|x| x[3] > 0.0 && x[3].is_finite())
    }

    /// Whether every row is straight: degree 1, and its points on one line, each leg pointing
    /// the way of the whole row. A row of one leg always is, even one shrunk to a point; a row
    /// that an extension already continued as Ruled is too, its new leg on the old one's line
    /// up to rounding, which the tolerance (64 roundings of the row's largest coordinate)
    /// takes. A row that bends, or turns back on its line, is not.
    fn is_straight(&self) -> bool {
        let at = |x: &H| {
            let w = if self.rational { x[3] } else { 1.0 };
            Vec3::new(x[0] / w, x[1] / w, x[2] / w)
        };
        self.p == 1
            && self.rows.iter().all(|row| {
                if row.len() == 2 {
                    return true;
                }
                let points: Vec<Vec3> = row.iter().map(at).collect();
                let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
                    return false;
                };
                let whole = last - first;
                let size = points.iter().fold(0.0_f64, |m, x| {
                    m.max(x.x.abs()).max(x.y.abs()).max(x.z.abs())
                });
                let tol = 64.0 * f64::EPSILON * size;
                whole.length() > tol
                    && points
                        .iter()
                        .zip(points.iter().skip(1))
                        .all(|(&from, &to)| {
                            let run = to - from;
                            run.dot(whole) > 0.0
                                && run.cross(whole).length() <= tol * whole.length()
                        })
            })
    }

    /// Whether Ruled has a form past the rows' reach: their end weight ratios differ past
    /// rounding (equal ratios reach any distance) and the product form has a B-spline.
    fn has_product_form(&self) -> bool {
        if !self.rational || self.q == 0 || 2 * self.q > MAX_DEGREE {
            return false;
        }
        let ratios = || self.rows.iter().map(|r| end_ratio(r).unwrap_or(f64::NAN));
        let rho = ratios().fold(f64::NEG_INFINITY, f64::max);
        let least = ratios().fold(f64::INFINITY, f64::min);
        rho - least > gamma(4) * rho.abs() && interior_knots(&self.across, self.q).is_ok()
    }

    /// [`Extended::source`] of the Ruled product form, a bound on the 3D distance of the
    /// source written in that form from the source, as [`Self::bound`]: `err (sqrt 3 + |S|) /
    /// w_min`, with the form's weights at least the least weight times the least end weight
    /// (Bezier points are convex combinations of net points, and a product's Bernstein
    /// coefficients convex combinations of its factors' products).
    fn product_source_bound(&self) -> Result<f64> {
        let a = self.product_rounding()?;
        // each coordinate of a product is at most `s w`, `s` the largest of `H`, `w` of `W`
        let w = self
            .rows
            .iter()
            .filter_map(|r| r.last())
            .fold(0.0_f64, |m, x| m.max(x[3].abs()));
        let m = self.size() * w;
        let (mut wmin, mut pmax) = (f64::INFINITY, 0.0_f64);
        for x in self.rows.iter().flatten() {
            wmin = wmin.min(x[3]);
            pmax = pmax.max((x[0].abs() + x[1].abs() + x[2].abs()) / x[3].abs());
        }
        let wend = self
            .rows
            .iter()
            .filter_map(|r| r.last())
            .fold(f64::INFINITY, |m, x| m.min(x[3]));
        Ok(a * m * (2.0 + pmax) / (wmin * wend) * (1.0 + gamma(8)))
    }

    /// The extension by the parameter `e`, or `None` when a weight is not positive.
    fn extended(&self, how: Continuity, e: f64) -> Result<Option<Self>> {
        if !(e.is_finite() && e > 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "the extension is not positive",
            ));
        }
        // a new end knot the knot fixup merges onto the side's or spreads (a span of no
        // length, or the joint moved), whatever the continuity
        if e < self.least_step()? {
            return Err(SolidError::invalid_input(
                OP,
                "the extension is shorter than the side's knot can carry",
            ));
        }
        let grown = match how {
            Continuity::Natural => self.natural(e)?,
            Continuity::Ruled => self.ruled(e)?,
            Continuity::Tangent | Continuity::Curvature => {
                self.mirrored_by(how == Continuity::Curvature, e)?
            }
        };
        Ok(Some(grown).filter(Self::is_positive))
    }

    /// The source's rows and knots, the end knot down to multiplicity `p` as the joint, then
    /// the extension's points `ext[j]` (after the joint point) and knots `knots` (after the
    /// joint).
    fn joined(&self, ext: Vec<Vec<H>>, knots: &[f64]) -> Result<Self> {
        let keep = self.knots.len().checked_sub(1).ok_or_else(op_err)?;
        let mut all: Vec<f64> = self.knots.iter().take(keep).copied().collect();
        all.extend_from_slice(knots);
        let rows = self
            .rows
            .iter()
            .zip(ext)
            .map(|(r, x)| r.iter().copied().chain(x).collect())
            .collect();
        Ok(Self {
            rows,
            knots: all,
            p: self.p,
            rational: self.rational,
            err: self.err,
            err_w: self.err_w,
            q: self.q,
            frame: None,
            across: self.across.clone(),
        })
    }

    /// Each row's origin: its end point (any point would do: it is exact by choice), for a
    /// construction made in a local frame ([`Self::natural`], [`Self::mirrored_by`]).
    fn row_origins(&self) -> Result<Vec<[f64; 3]>> {
        self.rows
            .iter()
            .map(|r| {
                let x = r.last().ok_or_else(op_err)?;
                let w = if self.rational { x[3] } else { 1.0 };
                if !(w.is_finite() && w > 0.0) {
                    return Err(SolidError::invalid_input(
                        OP,
                        "a weight that is not positive",
                    ));
                }
                Ok([x[0] / w, x[1] / w, x[2] / w])
            })
            .collect()
    }

    /// Tangent (`curvature` false) or Curvature past the side by `e`: mirror steps, each
    /// mirroring at most the last piece, made in the rows' local frame, as [`Self::natural`]'s. Each
    /// row is translated by its own origin ([`Self::row_origins`], `H' = H - w O_j`, weights
    /// unchanged), so the mirror's rounding, its gain and the C2 row's are relative to the
    /// rows' local size, not to the part's distance from the origin; the translations round
    /// once each, the way back not amplified. The source's rows are kept as they are, and the
    /// 3D bound ([`Self::bound`]) is that of the local construction ([`Self::frame`]), as
    /// [`Self::natural`]'s.
    fn mirrored_by(&self, curvature: bool, e: f64) -> Result<Self> {
        let origins = self.row_origins()?;
        let mut local = self.clone();
        let mut moved = 0.0_f64;
        for (r, o) in local.rows.iter_mut().zip(&origins) {
            for x in r.iter_mut() {
                let w = x[3];
                for (v, &oc) in x.iter_mut().zip(o) {
                    // the difference rounds by one ulp of its result; the product `w O` too,
                    // unless the weight is exactly 1 (a polynomial net)
                    *v -= w * oc;
                    let product = if self.rational { (w * oc).abs() } else { 0.0 };
                    moved = moved.max(v.abs() + product);
                }
            }
        }
        local.err = self.err + gamma(2) * moved;
        let mut cur = local;
        let mut left = e;
        let mut steps = 0;
        while left > 0.0 {
            steps += 1;
            if steps > MAX_STEPS {
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "the extension needs more mirror steps than its budget",
                });
            }
            // a step can double the net: one that could pass the budget is not made
            if cur.points().saturating_sub(self.points()) > MAX_MIRROR_POINTS / 2 {
                return Err(not_exact(None));
            }
            // Curvature mirrors at most the last Bezier span a step, so its C2 point is
            // that span's end and the extension is continuous in e; Tangent mirrors
            // the whole piece (a prefix family in e either way)
            let most = if curvature {
                cur.end()? - cur.before_end(0)?
            } else {
                cur.range()?
            };
            let least = cur.least_step()?;
            let b = cur.end()?;
            let wanted = left.min(most);
            // a reflection beside a knot is put on it (`reflection`): the step is
            // then the distance to that knot
            let (mut refl, snapped) = cur.reflection(wanted)?;
            let mut step = if snapped { b - refl } else { wanted };
            // what is left of the ask must be nothing or at least a least step: a
            // shorter remainder would be a sliver span the knot fixup merges or
            // spreads (the joint moved, the net not kept). The ask is split in two
            // instead, the remainder two least steps (a snap moves a reflection by
            // less than the merge scale, at most a least step, so it stays one;
            // halves would mirror back onto the joint just left, the same
            // coincidence), or refused naming the length reached so far: never a
            // short surface
            let sliver = |step: f64| left - step > 0.0 && left - step < least;
            if sliver(step) {
                let (r, _) = cur.reflection(left - 2.0 * least)?;
                let first = b - r;
                if left < 3.0 * least || first < least || sliver(first) {
                    return Err(not_exact(Some(e - left + step)));
                }
                (refl, step) = (r, first);
            }
            cur = cur.mirrored(refl, curvature)?;
            left -= step;
        }
        // the extension's points back in the part's frame, after the source's rows as they are
        let (mut wmin, mut pmax, mut back) = (f64::INFINITY, 0.0_f64, 0.0_f64);
        for x in cur.rows.iter().flatten() {
            let w = if self.rational { x[3] } else { 1.0 };
            wmin = wmin.min(w);
            pmax = pmax.max((x[0].abs() + x[1].abs() + x[2].abs()) / w.abs());
        }
        let mut rows = Vec::new();
        for ((src, grown), o) in self.rows.iter().zip(&cur.rows).zip(&origins) {
            let mut row = src.clone();
            for x in grown.get(src.len()..).ok_or_else(op_err)? {
                let mut x = *x;
                let w = x[3];
                for (v, &oc) in x.iter_mut().zip(o) {
                    back = back.max(v.abs() + (w * oc).abs());
                    *v += w * oc;
                }
                row.push(x);
            }
            rows.push(row);
        }
        let diam = origin_diameter(&origins, self.q);
        let mut out = cur;
        out.rows = rows;
        out.frame = Some(frame_bound(out.err, out.err_w, pmax + diam, back, wmin));
        Ok(out)
    }

    /// Natural: the last span's Bezier points (from a copy with its start knot at multiplicity
    /// `p`) continued past `b` by de Casteljau at `t = 1 + e / (b - c)`: the points
    /// `blossom(1^(p-i), t^i)` are the polynomial's Bezier points over `[b, b + e]`.
    ///
    /// In a local frame: each row is translated by its own origin `O_j` (its end point), `H'
    /// = H - w O_j` (the weights unchanged), continued, and its new points translated back,
    /// `H = H' + w O_j`; the source's rows are kept as they are. Translation commutes with the
    /// continuation (both are linear in the homogeneous points and keep the weights), so the
    /// construction is the same; only its rounding changes. The continuation amplifies its
    /// input's and its own rounding by `a^p` (`a = |1 - t| + |t|`), which is now relative to
    /// the rows' local size, not to their absolute coordinates; the translations round once
    /// each, the way back not amplified. The 3D bound ([`Self::bound`]) is then that of the
    /// local construction ([`Self::frame`]).
    fn natural(&self, e: f64) -> Result<Self> {
        let b = self.end()?;
        let c = self.before_end(0)?;
        let p = self.p;
        let origins = self.row_origins()?;
        // the rows translated: one product and one difference a coordinate
        let mut local = self.clone();
        let mut moved = 0.0_f64;
        for (r, o) in local.rows.iter_mut().zip(&origins) {
            for x in r.iter_mut() {
                let w = x[3];
                for (v, &oc) in x.iter_mut().zip(o) {
                    moved = moved.max(v.abs() + (w * oc).abs());
                    *v -= w * oc;
                }
            }
        }
        local.err = self.err + gamma(2) * moved;
        let span = if c > local.start()? {
            local.with_knot(c)?
        } else {
            local.clone()
        };
        let t = 1.0 + e / (b - c);
        let ext_local: Vec<Vec<H>> = span
            .rows
            .iter()
            .map(|r| {
                let mut level: Vec<H> = r.iter().rev().take(p + 1).rev().copied().collect();
                let mut out = Vec::new();
                while level.len() > 1 {
                    level = level
                        .iter()
                        .zip(level.iter().skip(1))
                        .map(|(x, y)| lin(1.0 - t, *x, t, *y))
                        .collect();
                    if let Some(&last) = level.last() {
                        out.push(last);
                    }
                }
                out
            })
            .collect();
        // de Casteljau past the span: each level `(1 - t) x + t y` scales the errors and the
        // points by `a = |1 - t| + |t|` and rounds by gamma_3 of that, over p levels (the
        // rounding of t itself only reparametrises the continuation, its points stay on it)
        let a = (1.0 - t).abs() + t.abs();
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let amp = det::powi(a, p as i32);
        let err_local = amp * (span.err + gamma(3 * p + 3) * span.size());
        // the weights' own: not translated, combined of weights alone (none on a polynomial
        // net, its weights stored as exactly 1)
        let err_local_w = if self.rational {
            amp * (span.err_w + gamma(3 * p + 3) * span.weight_size())
        } else {
            0.0
        };
        // the local frame's extent: its points' largest l1 size over their weight, the
        // smallest weight (the source's rows and the new ones), and the new rows translated
        // back, each coordinate one product and one sum
        let (mut wmin, mut pmax, mut back) = (f64::INFINITY, 0.0_f64, 0.0_f64);
        for x in local
            .rows
            .iter()
            .flatten()
            .chain(ext_local.iter().flatten())
        {
            let w = if self.rational { x[3] } else { 1.0 };
            wmin = wmin.min(w);
            pmax = pmax.max((x[0].abs() + x[1].abs() + x[2].abs()) / w.abs());
        }
        let ext: Vec<Vec<H>> = ext_local
            .into_iter()
            .zip(&origins)
            .map(|(r, o)| {
                r.into_iter()
                    .map(|mut x| {
                        let w = x[3];
                        for (v, &oc) in x.iter_mut().zip(o) {
                            back = back.max(v.abs() + (w * oc).abs());
                            *v += w * oc;
                        }
                        x
                    })
                    .collect()
            })
            .collect();
        let diam = origin_diameter(&origins, self.q);
        let knots = vec![b + e; p + 1];
        let mut out = self.joined(ext, &knots)?;
        out.err = err_local;
        out.err_w = err_local_w;
        // `S = sum N (H' + w O_j) / sum N w`: an error of at most `err_local` in each local
        // point coordinate and `err_local_w` in each weight moves it at most `sqrt 3
        // err_local + |S - O_j| err_local_w`, with `|S - O_j| <= pmax + diam` for every row j
        // at the point; the way back's rounding `gamma_2 back` in each coordinate moves it at
        // most `sqrt 3` of that over the weight
        out.frame = Some(frame_bound(err_local, err_local_w, pmax + diam, back, wmin));
        Ok(out)
    }

    /// The extension parameter at which [`Self::natural`] closes a full turn on one of the
    /// side's edge rows (the first and the last row, the surface's own edges where its form
    /// is clamped across), the shorter of the two ([`row_turn`]); `None` where neither
    /// reaches one: rows that are not rational quadratics, a form not clamped across.
    fn natural_turn(&self) -> Result<Option<f64>> {
        let (Some(&lo), Some(&hi)) = (self.across.first(), self.across.last()) else {
            return Ok(None);
        };
        let copies = |t: f64| self.across.iter().filter(|&&x| x == t).count();
        if !self.rational || self.p != 2 || copies(lo) != self.q + 1 || copies(hi) != self.q + 1 {
            return Ok(None);
        }
        let h = self.end()? - self.before_end(0)?;
        let mut turn: Option<f64> = None;
        for row in [self.rows.first(), self.rows.last()].into_iter().flatten() {
            if let Some(e) = row_turn(&bezier_pieces(row, &self.knots, self.p)?, h) {
                turn = Some(turn.map_or(e, |t| t.min(e)));
            }
        }
        Ok(turn)
    }

    /// How far round their circles the side's rows go on, measured at `at`'s middle, where the
    /// length across the side is ([`Surface::length_across_side`]): the row there an arc of a
    /// circle, and both edge rows arcs that turn with it ([`CircleArc::turns_with`]), so one
    /// extension carries all three the same angle on whatever their radii. `None` where that is
    /// not proved.
    fn open_circle(&self, net: &Net, at: &Extent2d, side: BoxSide) -> Result<Option<Turn>> {
        let (Some(first), Some(last)) = (self.rows.first(), self.rows.last()) else {
            return Ok(None);
        };
        if !self.rational || self.p != 2 {
            return Ok(None);
        }
        let middle = side.point(at, 0.5);
        let (along, t) = if side.is_u() {
            (Direction::U, middle.y)
        } else {
            (Direction::V, middle.x)
        };
        let mut row: Vec<H> = extract_iso_crv(net, t, along)?
            .cpts()
            .iter()
            .copied()
            .map(CPoint::to_array)
            .collect();
        if !side.is_high() {
            row.reverse();
        }
        let arc = |row: &[H]| -> Result<Option<CircleArc>> {
            Ok(CircleArc::of(&bezier_pieces(row, &self.knots, self.p)?))
        };
        let (Some(middle), Some(first), Some(last)) = (arc(&row)?, arc(first)?, arc(last)?) else {
            return Ok(None);
        };
        Ok(
            (middle.turns_with(&first) && middle.turns_with(&last)).then(|| Turn::Open {
                open: middle.radius * middle.open,
                reach: middle.radius * middle.reach(),
            }),
        )
    }

    /// Ruled: each row continued by the homogeneous line `H_n + s D`, `D = (p / h) (rho
    /// H_n - H_(n-1))` with one `rho`, the rows' largest `w_(n-1) / w_n` (module docs),
    /// written by degree elevation over `[b, b + e]`: the points `H_n + (i e / h) (rho H_n -
    /// H_(n-1))`, all four coordinates. Its bound: the points' rounding, each coordinate's from
    /// that coordinate's terms (the weight's too, alone), and where a leg coordinate `rho
    /// H_n - H_(n-1)` is computed exactly (rows straight in it, or equal end weights, make it
    /// exactly 0), from that leg as computed: only `t`'s and the point's roundings are left
    /// (#13714); where it is not, from the leg's own rounding ([`leg_rounding`]) carried out
    /// to `t`, where that is smaller than its terms' (#30027).
    fn ruled(&self, e: f64) -> Result<Self> {
        let b = self.end()?;
        let h = b - self.before_end(0)?;
        let p = self.p;
        #[allow(clippy::cast_precision_loss)]
        let pf = p as f64;
        let c = e / h;
        let mut ends = Vec::new();
        for row in &self.rows {
            let mut back = row.iter().rev();
            let (Some(&pn), Some(&pn1)) = (back.next(), back.next()) else {
                return Err(op_err());
            };
            ends.push((pn, pn1));
        }
        // one rho for every row (any one keeps the surface C1); the largest keeps every
        // weight at least its row's end weight: w_n (1 + (i e / h) (rho - rho_j))
        let rho = if self.rational {
            ends.iter()
                .fold(f64::NEG_INFINITY, |m, (pn, pn1)| m.max(pn1[3] / pn[3]))
        } else {
            1.0
        };
        // How far that rho is from the rows' largest ratio itself (module docs): one division's
        // rounding, read off the fused remainder `w_(n-1) - rho w_n` (exact, a division's
        // residual) of each row whose ratio rounds to it, the largest ratio among them; 0
        // where those divide exactly (and on polynomial rows). Each leg coordinate is off its
        // construction's by this times `|H_n|` besides its own rounding.
        #[allow(clippy::float_cmp)] // the same division as rho's, not a tolerance
        let rho_off = if self.rational {
            ends.iter()
                .filter(|(pn, pn1)| pn1[3] / pn[3] == rho)
                .map(|(pn, pn1)| {
                    // (the residual is exact only past underflow: below the floor, one
                    // division's relative rounding instead)
                    let off = ((-rho).mul_add(pn[3], pn1[3]) / pn[3]).abs() * (1.0 + gamma(2));
                    let exact =
                        pn[3].abs() >= EXACT_PRODUCT_FLOOR && pn1[3].abs() >= EXACT_PRODUCT_FLOOR;
                    if exact && off.is_finite() {
                        off
                    } else {
                        gamma(1) * rho.abs()
                    }
                })
                .fold(0.0_f64, f64::max)
        } else {
            0.0
        };
        let (mut err, mut err_w, mut ext) = (0.0_f64, 0.0_f64, Vec::new());
        for (pn, pn1) in ends {
            let leg = lin(rho, pn, -1.0, pn1);
            let q: Vec<H> = (1..=p)
                .map(|i| {
                    #[allow(clippy::cast_precision_loss)]
                    let t = c * i as f64;
                    lin(1.0, pn, t, leg)
                })
                .collect();
            // rounding, coordinate by coordinate: the leg (a product and a difference), t (two
            // products) and the point (a product and a sum), gamma_6 of that coordinate's
            // terms. A leg coordinate computed exactly carries no rounding of its own, so its
            // size is the computed one (never more than the sum of its terms'): a coordinate
            // the rows run straight in, or equal end weights, give exactly 0. Taking every
            // coordinate's terms at the largest coordinate's size instead made the bound of a
            // side extended after another the grown net's size times `p e / h`, growing as
            // the distance squared (#13714)
            // A leg coordinate whose product rounds carries that rounding, which its fused
            // remainder gives exactly ([`leg_rounding`]), out to `t` and no more: the bound is
            // that times `p e / h` and the rest as for an exact leg, or the terms' where they
            // are smaller. Taking the leg's rounding at its terms' size instead held a side of
            // a short rational arc far from the origin (a 1e-4 round at 17000, ruled 3000:
            // `p e / h` about 4e7) to `gamma_6` of the part's size times that, a bound of
            // 4.9e-3 against the distance's 3e-3 allowance; its own rounding (and rho's)
            // bounds it by 5.0e-4 (#30027). The rounding of rho itself (`rho_off`) is carried
            // out the same way, on both bounds (the terms' `gamma_6` counts the leg's, `t`'s
            // and the point's roundings, not the division that made rho).
            let coordinate = |((pj, p1j), lj): ((&f64, &f64), &f64)| {
                let terms = gamma(6) * (pj.abs() + c * pf * (rho.abs() * pj.abs() + p1j.abs()))
                    + c * pf * rho_off * pj.abs() * (1.0 + gamma(3));
                leg_rounding(rho, *pj, *p1j, *lj).map_or(terms, |r| {
                    let leg = r + rho_off * pj.abs();
                    terms.min(
                        c * pf * leg * (1.0 + gamma(3)) + gamma(6) * (pj.abs() + c * pf * lj.abs()),
                    )
                })
            };
            let coordinates = || pn.iter().zip(pn1.iter()).zip(leg.iter());
            err = coordinates().fold(err, |m, x| m.max(coordinate(x)));
            // the weight coordinate the same way, of the weights alone
            err_w = coordinates()
                .next_back()
                .map_or(err_w, |x| err_w.max(coordinate(x)));
            ext.push(q);
        }
        let knots = vec![b + e; p + 1];
        let mut out = self.joined(ext, &knots)?;
        out.err = self.err.max(err);
        out.err_w = if self.rational {
            self.err_w.max(err_w)
        } else {
            0.0
        };
        Ok(out)
    }

    /// Ruled past the rows' reach on the source's own net (#42251): the direction `D = (H_u W -
    /// H W_u) / W` of the ruled surface `(H + s D, W)`, where the side's weight `W` divides that
    /// product. `None` where it does not, or the curves across are not already in Bezier pieces
    /// (then their quotients would not join on the source's knots).
    ///
    /// Each piece is a long division in Bernstein form, from both ends to the middle (`W > 0`,
    /// so its end coefficients divide) and once more on what is left. What is left then, with
    /// the rounding of finding it, bounds how far `W D` is from the product, so `D` from the
    /// quotient by that over `W`'s least coefficient ([`RuledLeg::off`]).
    ///
    /// The product is the same about any point `c`, its points `H - c W`, so it is worked out
    /// about a point of the side: far from the origin the terms of the derivative would cancel
    /// and lose of the distance's size at each step. The one rounding of moving the points there
    /// is carried through apart.
    fn ruled_leg(&self) -> Result<Option<RuledLeg>> {
        let q = self.q;
        if !self.rational || q == 0 || 2 * q > MAX_DEGREE || !self.is_positive() {
            return Ok(None);
        }
        let Ok(joints) = interior_knots(&self.across, q) else {
            return Ok(None);
        };
        if joints.iter().any(|&(_, mult)| mult != q) {
            return Ok(None);
        }
        let h = self.end()? - self.before_end(0)?;
        #[allow(clippy::cast_precision_loss)]
        let speed = self.p as f64 / h;
        let &[x, y, z, w] = self
            .rows
            .get(self.rows.len() / 2)
            .and_then(|row| row.last())
            .ok_or_else(op_err)?;
        let centre = [x / w, y / w, z / w, 0.0];
        let mut ends = Vec::new();
        for row in &self.rows {
            let mut back = row.iter().rev();
            let (Some(pn), Some(pn1)) = (back.next(), back.next()) else {
                return Err(op_err());
            };
            let (pn, lost) = about(pn, &centre);
            let (pn1, lost1) = about(pn1, &centre);
            // the derivative, with the size of the terms it is the difference of
            ends.push(End {
                at: pn,
                along: lin(speed, pn, -speed, pn1),
                along_size: lin(speed, pn.map(f64::abs), speed, pn1.map(f64::abs)),
                lost,
                along_lost: lin(speed, lost, speed, lost1),
            });
        }
        let pm = product_matrix(q, q)?;
        // what is left of a coefficient: at most `q + 1` pairs of terms and two steps' `q + 1`
        // more, each term of three roundings, and the derivative's four (its speed's two, a
        // product and a difference)
        let unit = gamma(4 * q + 12);
        let mut leg = RuledLeg {
            rows: vec![[0.0; 3]; ends.len()],
            off: 0.0,
        };
        for (piece, first) in ends
            .windows(q + 1)
            .step_by(q)
            .zip((0..ends.len()).step_by(q))
        {
            let least = piece.iter().fold(f64::INFINITY, |m, end| m.min(end.at[3]));
            for axis in 0..3 {
                // the product's coefficients, each with the size of its terms
                let mut rest = Vec::new();
                let mut moved = 0.0_f64;
                for k in 0..=2 * q {
                    let (mut sum, mut size, mut lost) = (0.0_f64, 0.0_f64, 0.0_f64);
                    for i in k.saturating_sub(q)..=k.min(q) {
                        let c = pm.get(k, i)?;
                        let (Some(a), Some(b)) = (piece.get(i), piece.get(k - i)) else {
                            return Err(op_err());
                        };
                        let of = |h: &H| h.get(axis).copied().ok_or_else(op_err);
                        sum += c * of(&a.along)? * b.at[3] - c * of(&a.at)? * b.along[3];
                        size += c.abs()
                            * (of(&a.along_size)? * b.at[3] + of(&a.at)?.abs() * b.along_size[3]);
                        lost += c.abs()
                            * (of(&a.along_lost)? * b.at[3] + of(&a.lost)? * b.along_size[3]);
                    }
                    moved = moved.max(lost * (1.0 + unit));
                    rest.push((sum, size));
                }
                let largest = rest.iter().fold(0.0_f64, |m, (_, size)| m.max(*size));
                let mut quotient = vec![0.0_f64; q + 1];
                for _ in 0..2 {
                    let step = divided(&rest, piece, &pm, q)?;
                    for (k, (left, size)) in rest.iter_mut().enumerate() {
                        for i in k.saturating_sub(q)..=k.min(q) {
                            let (Some(d), Some(end)) = (step.get(i), piece.get(k - i)) else {
                                return Err(op_err());
                            };
                            let term = pm.get(k, i)? * d * end.at[3];
                            *left -= term;
                            *size += term.abs();
                        }
                    }
                    for (total, d) in quotient.iter_mut().zip(step) {
                        *total += d;
                    }
                }
                // (the two steps' sum rounds once more, of the terms' size)
                let off = rest
                    .iter()
                    .fold(0.0_f64, |m, (left, size)| m.max(left.abs() + unit * size));
                if !(off + moved).is_finite() || off > DIVIDES * largest + moved {
                    return Ok(None);
                }
                leg.off = leg.off.max((off + moved) / least * (1.0 + gamma(4)));
                for (row, d) in leg.rows.iter_mut().skip(first).zip(quotient) {
                    *row.get_mut(axis).ok_or_else(op_err)? = d;
                }
            }
        }
        Ok(Some(leg))
    }

    /// The source continued by the parameter `e` along `leg` ([`Self::ruled_leg`]): the points
    /// `H_n + (i e / p) D`, every weight the row's end weight bit for bit. Its bound: `leg`'s,
    /// carried out to `e`, and the points' rounding (`t`, a product and a sum).
    fn ruled_divided(&self, leg: &RuledLeg, e: f64) -> Result<Self> {
        let b = self.end()?;
        #[allow(clippy::cast_precision_loss)]
        let pf = self.p as f64;
        let mut err = 0.0_f64;
        let mut ext = Vec::new();
        for (row, d) in self.rows.iter().zip(&leg.rows) {
            let pn = *row.last().ok_or_else(op_err)?;
            for (x, d) in pn.iter().zip(d) {
                err = err.max(gamma(6) * (x.abs() + e * d.abs()));
            }
            let along = [d[0], d[1], d[2], 0.0];
            ext.push(
                (1..=self.p)
                    .map(|i| {
                        #[allow(clippy::cast_precision_loss)]
                        let t = e * i as f64 / pf;
                        lin(1.0, pn, t, along)
                    })
                    .collect(),
            );
        }
        let mut out = self.joined(ext, &vec![b + e; self.p + 1])?;
        out.err = self.err.max((err + e * leg.off) * (1.0 + gamma(4)));
        Ok(out)
    }

    /// Ruled past the reach of rows whose end weight ratios differ (#2878): the ruled surface
    /// `S + s S_u` past the joint, in the homogeneous form `(H W + s (H_u W - H W_u), W^2)`
    /// (module docs), and the source written in that form, its homogeneous points times `W`.
    /// The curves across are cut into Bezier pieces and multiplied piece by piece, so the
    /// result is of degree `2 q` across. The weights past the joint are the joint's, bit for
    /// bit. The caller has checked [`Self::has_product_form`].
    ///
    /// Its bound: with `a` of [`Self::product_rounding`] and `m = s w` (`s` the largest
    /// homogeneous coordinate, `w` the largest weight of the last two columns), the joint's
    /// `H W` is within `a m`, and `|H_u|`, `|W_u|` are at most `2 p / h` of `s`, `w`, so `X2 =
    /// H_u W - H W_u` is at most `4 p m / h` within `a + gamma_4` of that (`H_u`'s and `X2`'s
    /// differences); the point `X1 + (i e / p) X2` adds `gamma_4` (`t`, its product and sum).
    fn ruled_product(&self, e: f64) -> Result<Self> {
        let b = self.end()?;
        let h = b - self.before_end(0)?;
        let (p, q) = (self.p, self.q);
        #[allow(clippy::cast_precision_loss)]
        let pf = p as f64;
        let n = self.rows.first().map_or(0, Vec::len);
        if n < 2 || q == 0 {
            return Err(op_err());
        }
        let joints = interior_knots(&self.across, q)?;
        let column = |i: usize| -> Result<Vec<H>> {
            self.rows
                .iter()
                .map(|r| r.get(i).copied().ok_or_else(op_err))
                .collect()
        };
        let end = column(n - 1)?;
        let before = column(n - 2)?;
        let derivative: Vec<H> = end
            .iter()
            .zip(&before)
            .map(|(x, y)| lin(pf / h, *x, -pf / h, *y))
            .collect();
        let hu = bezier_pieces(&derivative, &self.across, q)?;
        let end = bezier_pieces(&end, &self.across, q)?;
        let w: Vec<f64> = end.iter().map(|x| x[3]).collect();
        let wu: Vec<f64> = hu.iter().map(|x| x[3]).collect();
        let pm = product_matrix(q, q)?;
        let written = (0..n)
            .map(|i| times(&bezier_pieces(&column(i)?, &self.across, q)?, &w, &pm, q))
            .collect::<Result<Vec<Vec<H>>>>()?;
        // past the joint: X1 + s X2, X1 = H W (the last column), X2 = H_u W - H W_u, whose
        // weight is exactly 0
        let x1 = written.last().ok_or_else(op_err)?;
        let x2 = times(&hu, &w, &pm, q)?
            .iter()
            .zip(&times(&end, &wu, &pm, q)?)
            .map(|(x, y)| {
                let d = sub(*x, *y);
                [d[0], d[1], d[2], 0.0]
            })
            .collect::<Vec<H>>();
        let ext: Vec<Vec<H>> = x1
            .iter()
            .zip(&x2)
            .map(|(x, y)| {
                (1..=p)
                    .map(|i| {
                        #[allow(clippy::cast_precision_loss)]
                        let t = e * i as f64 / pf;
                        lin(1.0, *x, t, *y)
                    })
                    .collect()
            })
            .collect();
        let rows = (0..x1.len())
            .map(|j| {
                written
                    .iter()
                    .map(|c| c.get(j).copied().ok_or_else(op_err))
                    .collect::<Result<Vec<H>>>()
            })
            .collect::<Result<Vec<Vec<H>>>>()?;
        let a = self.product_rounding()? + gamma(8);
        let wmax = self
            .rows
            .iter()
            .flat_map(|r| r.iter().rev().take(2))
            .fold(0.0_f64, |m, x| m.max(x[3].abs()));
        let m = self.size() * wmax;
        let form = Self {
            rows,
            knots: self.knots.clone(),
            p,
            rational: true,
            err: 0.0,
            err_w: 0.0,
            q: 2 * q,
            frame: None,
            across: product_knots(&self.across, &joints, q)?,
        };
        let mut out = form.joined(ext, &vec![b + e; p + 1])?;
        out.err = self.err * wmax + a * m * (1.0 + 4.0 * pf * e / h);
        // the bound holds every homogeneous coordinate, the weights' included
        out.err_w = out.err;
        Ok(out)
    }

    /// One mirror step reflecting the end at `refl` (from [`Self::reflection`], `a <= refl <
    /// b`): the piece over `[refl, b]` (from a copy with `refl` at multiplicity `p`) mapped by
    /// each row's `L` and reversed; for Curvature its second row then from the C2 condition.
    /// The new end knot is `2 b - refl`.
    fn mirrored(&self, refl: f64, curvature: bool) -> Result<Self> {
        let b = self.end()?;
        let a = self.start()?;
        let p = self.p;
        let piece_src = if refl > a {
            self.with_knot(refl)?
        } else {
            self.clone()
        };
        let inner: Vec<f64> = self
            .knots
            .iter()
            .copied()
            .filter(|&x| x > refl && x < b)
            .collect();
        let len = inner.len() + p + 1;
        // the extension's knots after the joint: the inner knots mirrored, then the new end
        let mut knots: Vec<f64> = inner.iter().rev().map(|&x| 2.0 * b - x).collect();
        knots.extend(std::iter::repeat_n(2.0 * b - refl, p + 1));
        let mut ext = Vec::new();
        let mut err = 0.0_f64;
        for (row, src) in self.rows.iter().zip(&piece_src.rows) {
            let (Some(&pn), Some(&pn1)) = (row.last(), row.iter().rev().nth(1)) else {
                return Err(op_err());
            };
            let piece: Vec<H> = src.iter().rev().take(len).copied().collect();
            let (map, amp, round) = mirror(pn, pn1);
            // the piece read from b backwards, without the joint point; the first after it
            // on the last leg's line, so its image is exactly `2 pn - x` (L fixes pn and
            // reverses the leg): the tangent across the joint carries no rounding of L
            let mut q = Vec::new();
            for (i, x) in piece.iter().skip(1).enumerate() {
                let m = x.iter().fold(0.0_f64, |m, c| m.max(c.abs()));
                if i == 0 {
                    q.push(lin(2.0, pn, -1.0, *x));
                    let pm = pn.iter().fold(0.0_f64, |m, c| m.max(c.abs()));
                    err = err.max(piece_src.err + gamma(2) * (2.0 * pm + m));
                } else {
                    q.push(map(*x));
                    err = err.max(amp * piece_src.err + round * m);
                }
            }
            ext.push(q);
        }
        if curvature && p >= 2 {
            // the C2 condition across the joint on the homogeneous rows
            let h1 = b - self.before_end(0)?;
            let h2 = b - self.before_end(1)?;
            let (Some(&v1), Some(&v2)) = (knots.first(), knots.get(1)) else {
                return Err(op_err());
            };
            let (g1, g2) = (v1 - b, v2 - b);
            // the mirrored points' bound, every row's: a row's second point carries its own
            // row's errors, not those of the rows solved before it
            let mirrored = err;
            for (row, q) in self.rows.iter().zip(ext.iter_mut()) {
                let mut back = row.iter().rev();
                let (Some(&pn), Some(&pn1), Some(&pn2)) = (back.next(), back.next(), back.next())
                else {
                    return Err(op_err());
                };
                let Some(&q1) = q.first() else {
                    return Err(op_err());
                };
                // Q2 = Q1 + g2 [(g1 / h1) ((Pn - Pn1) / h1 - (Pn1 - Pn2) / h2) + (Q1 - Pn) / g1]
                let second = lin(1.0 / h1, sub(pn, pn1), -1.0 / h2, sub(pn1, pn2));
                let step = lin(g1 / h1, second, 1.0 / g1, sub(q1, pn));
                if let Some(q2) = q.get_mut(1) {
                    *q2 = lin(1.0, q1, g2, step);
                }
                // its rounding: gamma_12 of its terms' magnitudes, and q1's and the rows'
                // errors carried by the formula's coefficients
                let m = [pn, pn1, pn2, q1]
                    .iter()
                    .flatten()
                    .fold(0.0_f64, |m, c| m.max(c.abs()));
                let gain = 1.0 + g2 * (2.0 * g1 / h1 * (1.0 / h1 + 1.0 / h2) + 2.0 / g1);
                err = err.max(gain * (mirrored + self.err) + gamma(12) * gain * m);
            }
        }
        let mut out = self.joined(ext, &knots)?;
        out.err = self.err.max(err);
        // the mirror's map mixes the weight into the points: its weights bounded by `err`
        out.err_w = if self.rational { out.err } else { 0.0 };
        Ok(out)
    }
}

/// Rows of different origins mix at a point: the q + 1 rows of a span across, so the largest l1
/// distance between two origins within q + 1 consecutive rows.
fn origin_diameter(origins: &[[f64; 3]], q: usize) -> f64 {
    let mut diam = 0.0_f64;
    for (i, oi) in origins.iter().enumerate() {
        for oj in origins.iter().skip(i + 1).take(q) {
            let dist = (oi[0] - oj[0]).abs() + (oi[1] - oj[1]).abs() + (oi[2] - oj[2]).abs();
            diam = diam.max(dist);
        }
    }
    diam
}

/// The 3D bound of a construction made in a local frame: `S = sum N (H' + w O_j) / sum N w`, an
/// error of at most `err` in each local point coordinate and `err_w` in each weight moves it at
/// most `sqrt 3 err + |S - O_j| err_w`, with `|S - O_j| <= reach` (the local points' largest l1
/// size over their weight, and the origins' diameter) for every row `j` at the point; the way
/// back's rounding `gamma_2 back` in each coordinate moves it at most `sqrt 3` of that; all over
/// the least weight `wmin`.
fn frame_bound(err: f64, err_w: f64, reach: f64, back: f64, wmin: f64) -> f64 {
    ((2.0 * err + reach * err_w) * (1.0 + gamma(4)) + 2.0 * gamma(2) * back) / wmin
        * (1.0 + gamma(8))
}

/// The map of the mirror at a row's end `pn` with the point `pn1` before it: the linear map of
/// `R^4` fixing the hyperplane `n . x = 0` (`n = (w_n nu, -H_n . nu)`, `nu = w_(n-1) H_n -
/// w_n H_(n-1)`, the last leg scaled by `w_n w_(n-1)`, so the hyperplane holds `pn` and lifts
/// the Euclidean plane through its point normal to the leg) and reversing `D = pn - pn1`:
/// `x - 2 D (n . x) / (n . D)`, with `n . D = nu . nu`. A leg no longer than its rounding
/// leaves no tangent: the point reflection `2 pn - x` there.
fn mirror(pn: H, pn1: H) -> (impl Fn(H) -> H, f64, f64) {
    let (wn, w1) = (pn[3], pn1[3]);
    let nu = [
        w1 * pn[0] - wn * pn1[0],
        w1 * pn[1] - wn * pn1[1],
        w1 * pn[2] - wn * pn1[2],
    ];
    let rounding = |i: usize| {
        let (a, b) = (
            pn.get(i).copied().unwrap_or(0.0),
            pn1.get(i).copied().unwrap_or(0.0),
        );
        gamma(3) * ((w1 * a).abs() + (wn * b).abs())
    };
    let tangent = nu.iter().enumerate().any(|(i, x)| x.abs() > rounding(i));
    let nd = nu[0] * nu[0] + nu[1] * nu[1] + nu[2] * nu[2];
    let n: H = [
        wn * nu[0],
        wn * nu[1],
        wn * nu[2],
        -(pn[0] * nu[0] + pn[1] * nu[1] + pn[2] * nu[2]),
    ];
    let d = sub(pn, pn1);
    let reflect = tangent && nd > 0.0;
    // how much L can grow an error (`1 + 2 |D| |n|_1 / nd` in the largest coordinate), and its
    // rounding per unit of the point's largest coordinate: the map's own (a 4-term dot, a
    // division, a product and a difference) and that of n and nd, gamma_12 of the same gain
    let (amp, round) = if reflect {
        let dm = d.iter().fold(0.0_f64, |m, c| m.max(c.abs()));
        let n1: f64 = n.iter().map(|c| c.abs()).sum();
        let gain = 1.0 + 2.0 * dm * n1 / nd;
        (gain, gamma(12) * gain)
    } else {
        (1.0, gamma(2) * 3.0)
    };
    let map = move |x: H| {
        if reflect {
            lin(1.0, x, -2.0 * dot4(n, x) / nd, d)
        } else {
            lin(2.0, pn, -1.0, x)
        }
    };
    (map, amp, round)
}

/// The scale below which the knot fixup merges two knots of a vector from `a` to `end` (or
/// spreads a span): the ends' scaled zero, at least `EFF_ZERO_PARAM`
/// ([`fixup_knot_vector`](crate::nurbs::nurbs_crv::fixup_knot_vector)).
fn merge_scale(a: f64, end: f64) -> f64 {
    EFF_ZERO_PARAM.max(scaled_zero2(&a, &end))
}

/// The surface of `out`, an extension of `net`: `None` where one of its spans is one the knot
/// fixup would merge or spread, unless `net` already carries so short a span of its own. A
/// spline keeps such breaks as it was built with them, and its extension keeps them too, on
/// its own knots (moving a knot without the control points makes another surface).
fn extension_surface(net: &Net, out: &Net) -> Option<BSplineSurface> {
    if knot_fixup_preserves(out.u_knots()) && knot_fixup_preserves(out.v_knots()) {
        return Some(BSplineSurface::from_gw_nurb(out));
    }
    (knots_carried(net.u_knots(), out.u_knots()) && knots_carried(net.v_knots(), out.v_knots()))
        .then(|| BSplineSurface::keeping_knots(out))
}

/// Whether the knots `out` of an extension can stand as they are: the fixup leaves them
/// ([`knot_fixup_preserves`]), or `source` has a distinct span shorter than the fixup's scale
/// and none of `out`'s is shorter than the shortest of those (a span of the source, or its
/// mirror image, each within the rounding of its two ends).
fn knots_carried(source: &[f64], out: &[f64]) -> bool {
    if knot_fixup_preserves(out) {
        return true;
    }
    let (Some((&a, &b)), Some((&first, &last))) = (
        source.first().zip(source.last()),
        out.first().zip(out.last()),
    ) else {
        return false;
    };
    let own = source
        .windows(2)
        .filter_map(|pair| match pair {
            [x, y] if y > x => Some(y - x),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    if own >= merge_scale(a, b) {
        return false;
    }
    let floor = own - 4.0 * f64::EPSILON * first.abs().max(last.abs());
    out.iter().all(|knot| knot.is_finite())
        && out.windows(2).all(|pair| match pair {
            [x, y] => x.to_bits() == y.to_bits() || (y > x && y - x >= floor),
            _ => false,
        })
}

/// Every distinct span must survive both knot fixup passes at the scale of the final ends.
/// The two tests use the same floating-point subtraction and scale as the fixup. Check the
/// actual result knots, including any interior spans made by the extension.
fn knot_fixup_preserves(knots: &[f64]) -> bool {
    let Some((&first, &last)) = knots.first().zip(knots.last()) else {
        return false;
    };
    let scale = merge_scale(first, last);
    knots.iter().all(|knot| knot.is_finite())
        && knots.windows(2).all(|pair| match pair {
            [a, b] => a.to_bits() == b.to_bits() || b - a >= scale,
            _ => false,
        })
}

/// The row's `w_(n-1) / w_n`.
fn end_ratio(row: &[H]) -> Option<f64> {
    let mut back = row.iter().rev();
    let (pn, pn1) = (back.next()?, back.next()?);
    Some(pn1[3] / pn[3])
}

/// (#2878) The distinct interior knots of `knots` with their multiplicities, for the curves
/// across cut into continuous Bezier pieces of degree `q`: refused unless clamped at both ends
/// with no interior knot past multiplicity `q`, as [`Local::has_product_form`] checks first.
fn interior_knots(knots: &[f64], q: usize) -> Result<Vec<(f64, usize)>> {
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return Err(op_err());
    };
    let copies = |t: f64| knots.iter().filter(|&&x| x == t).count();
    if copies(lo) != q + 1 || copies(hi) != q + 1 {
        return Err(SolidError::invalid_input(
            OP,
            "the surface's form is not clamped across the side",
        ));
    }
    let mut out: Vec<(f64, usize)> = Vec::new();
    for &t in knots.iter().filter(|&&x| x > lo && x < hi) {
        match out.last_mut() {
            Some((x, mult)) if *x == t => *mult += 1,
            _ => out.push((t, 1)),
        }
    }
    if out.iter().any(|&(_, mult)| mult > q) {
        return Err(SolidError::invalid_input(
            OP,
            "the surface's form is not continuous across the side",
        ));
    }
    Ok(out)
}

/// (#2878) The curve of degree `q` over the clamped `knots` cut into its Bezier pieces: their
/// points in order, `q + 1` a piece, consecutive pieces sharing their joint point.
fn bezier_pieces(curve: &[H], knots: &[f64], q: usize) -> Result<Vec<H>> {
    let pw = curve
        .iter()
        .map(|x| CPoint::new(x[0], x[1], x[2], x[3]))
        .collect();
    let mut out = Vec::new();
    for (i, piece) in Curve::new(pw, q, knots.to_vec())?
        .decompose_bez()?
        .iter()
        .enumerate()
    {
        let points = piece.cpts().iter().copied().map(CPoint::to_array);
        out.extend(points.skip(usize::from(i > 0)));
    }
    Ok(out)
}

/// The extension parameter, over a last span of knot length `h`, at which the Natural continuation
/// of a rational quadratic row, in Bezier pieces `pts` ([`bezier_pieces`]), has turned with the row
/// a full turn on the last piece's conic: `Some(0)` where the row already has (to the rounding of
/// its turn); `None` where that is not proved: the conic not an ellipse, a piece of the row not one
/// arc of it turning the same way (to the rounding of the map below: a spiral, a row that only
/// meets it, a cusp), or the turn past the continuation's reach.
///
/// The affine map of the conic's plane taking the last piece's points to `(c, -s)`, `(1 / c, 0)`
/// and `(c, s)`, `c = cos a = w1 / sqrt(w0 w2)` its normalised middle weight, takes the conic to
/// the unit circle, where its turn is an angle. A piece is on that circle when its image is a
/// circle's arc: its ends on it, its middle point where their tangents meet and its normalised
/// middle weight the cosine of half the angle between its ends; its weights positive, it turns that
/// angle the short way, and the row's turn is the sum. The map is made on differences of the
/// row's points, so its rounding bound grows with their distance from the origin only linearly.
///
/// On the last piece's own parameter `t`, the normalised piece's ratio is `rho = sqrt(w2 / w0) t /
/// (1 - t)` and its angle from its middle `phi`, `tan(phi / 2) = tan(a / 2) (rho - 1) / (rho + 1)`:
/// `rho = (T cos x + sin x) / (T cos x - sin x)` with `T = tan(a / 2)`, `x = phi / 2`, which runs
/// from minus infinity (at `phi = a`, the piece's end) up to 0 over `phi` in `(a, 2 pi - a)`. The
/// continuation, `t` past 1, takes `rho` from minus infinity up to `-sqrt(w2 / w0)` (at `t`
/// infinite, never past it): it reaches the angle `a + 2 pi - turn` where that `rho` is below it.
fn row_turn(pts: &[H], h: f64) -> Option<f64> {
    let n = pts.len();
    let [a0, a1, a2] = [
        *pts.get(n.checked_sub(3)?)?,
        *pts.get(n.checked_sub(2)?)?,
        *pts.get(n.checked_sub(1)?)?,
    ];
    let euclid = |x: &H| (x[3] > 0.0).then(|| Vec3::new(x[0] / x[3], x[1] / x[3], x[2] / x[3]));
    let c = a1[3] / det::sqrt(a0[3] * a2[3]);
    // an arc of a parabola or a hyperbola, or a weight not positive: the conic never closes
    if !(c > 0.0 && c < 1.0) {
        return None;
    }
    let (half, s) = (det::acos(c), det::sqrt(1.0 - c * c));
    // the frame's own rounding: `c` from three weights, `s` from `1 - c c`
    let dc = gamma(4) * c;
    let ds = (gamma(4) + 2.0 * c * dc) / s;
    let o = euclid(&a0)?;
    let (u, v) = (euclid(&a1)? - o, euclid(&a2)? - o);
    let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
    let gram = uu * vv - uv * uv;
    // each point's coordinates from its homogeneous ones, and each difference: at most
    // `gamma_3` of the row's largest coordinate apart from the exact ones
    let size = pts.iter().filter_map(euclid).fold(0.0_f64, |m, x| {
        m.max(x.x.abs()).max(x.y.abs()).max(x.z.abs())
    });
    let d_in = gamma(3) * size;
    // each point mapped, with a bound on its distance from the exact image: the differences',
    // every dot product's (`e1`), the Cramer numerators' and the Gram determinant's (`eta`),
    // the quotients', and the frame's
    let map = |x: &H| -> Option<([f64; 2], f64)> {
        let d = euclid(x)? - o;
        let l = u.length().max(v.length()).max(d.length());
        let e1 = 4.0 * d_in * l + 3.0 * d_in * d_in + gamma(3) * l * l;
        let eta = 4.0 * l * l * e1 + 2.0 * e1 * e1 + 2.0 * gamma(3) * l * l * l * l;
        (gram > eta).then_some(())?;
        let (du, dv) = (d.dot(u), d.dot(v));
        let (a, b) = ((du * vv - dv * uv) / gram, (dv * uu - du * uv) / gram);
        let ab = eta * (1.0 + a.abs() + b.abs()) / (gram - eta) + gamma(2) * (a.abs() + b.abs());
        // on the conic's plane, to that rounding
        let off = (d - u * a - v * b).length();
        let plane = 2.0 * d_in * (1.0 + a.abs() + b.abs())
            + ab * (u.length() + v.length())
            + gamma(4) * (d.length() + a.abs() * u.length() + b.abs() * v.length());
        if !(ab < 1.0 && off <= plane) {
            return None;
        }
        let q = [c + a * (1.0 / c - c), s * (2.0 * b + a - 1.0)];
        let err = ab * ((1.0 / c - c).abs() + 3.0 * s)
            + dc * (1.0 + a.abs() * (1.0 / (c * c) + 1.0))
            + ds * (2.0 * b + a - 1.0).abs()
            + gamma(4) * (q[0].abs() + q[1].abs() + a.abs() / c);
        Some((q, err))
    };
    // `p . q` (or `p x q`) and how far it may be from the exact images' (their rounding and
    // its own)
    let err = |(p, ep): ([f64; 2], f64), (q, eq): ([f64; 2], f64)| {
        let (np, nq) = (p[0].abs() + p[1].abs(), q[0].abs() + q[1].abs());
        ep * nq + eq * np + ep * eq + gamma(4) * (np * nq + 1.0)
    };
    let dot =
        |x: ([f64; 2], f64), y: ([f64; 2], f64)| (x.0[0] * y.0[0] + x.0[1] * y.0[1], err(x, y));
    let (mut turn, mut turn_err) = (0.0, 0.0);
    for piece in pts.windows(3).step_by(2) {
        let [w0, w1, w2] = [piece.first()?[3], piece.get(1)?[3], piece.get(2)?[3]];
        let [x0, x1, x2] = [
            map(piece.first()?)?,
            map(piece.get(1)?)?,
            map(piece.get(2)?)?,
        ];
        // on the unit circle: its ends on it, its middle point where their tangents meet
        // (`x . q = 1`), its normalised middle weight the cosine of half its angle
        let (k, cos) = (w1 / det::sqrt(w0 * w2), dot(x0, x2));
        let on = [dot(x0, x0), dot(x2, x2), dot(x1, x0), dot(x1, x2)];
        let on_circle = w0 > 0.0
            && w1 > 0.0
            && w2 > 0.0
            && on.iter().all(|&(at, e)| (at - 1.0).abs() <= e)
            && (k * k - 0.5 * (1.0 + cos.0)).abs() <= gamma(16) * k * k + 0.5 * cos.1;
        on_circle.then_some(())?;
        // its weights positive, the arc the short way between its ends, the way the last
        // piece turns (a piece turning back, at a cusp, is no turn)
        let (p, q) = (x0.0, x2.0);
        let sin = (p[0] * q[1] - p[1] * q[0], err(x0, x2));
        (sin.0 > sin.1).then_some(())?;
        turn += det::atan2(sin.0, cos.0);
        turn_err += sin.1 + cos.1 + gamma(4) * std::f64::consts::PI;
    }
    let room = 2.0 * std::f64::consts::PI - turn;
    if room <= turn_err + gamma(pts.len()) * turn {
        return Some(0.0);
    }
    let x = 0.5 * (half + room);
    let (sx, cx) = det::sin_cos(x);
    let t_half = det::tan(0.5 * half);
    let rho = (t_half * cx + sx) / (t_half * cx - sx);
    let r = rho / det::sqrt(a2[3] / a0[3]);
    // at or past `t` infinite (r = -1): beyond the continuation's reach
    (r < -1.0).then_some(())?;
    Some(-h / (1.0 + r))
}

/// A rational quadratic row that is one arc of a circle, as its continuation past the end sees it.
#[derive(Debug, Clone, Copy)]
struct CircleArc {
    radius: f64,
    /// The angle the row leaves open, less its rounding.
    open: f64,
    /// Half the angle of its last piece.
    half: f64,
    /// `sqrt(w2 / w0)` of the last piece's end weights.
    scale: f64,
}

impl CircleArc {
    /// The row in Bezier pieces `pts` ([`bezier_pieces`]): `None` where a piece is not an arc of
    /// the last piece's circle turning the same way, to 1e-8 of the radius, or the row makes the
    /// whole turn.
    ///
    /// A piece is a circle's arc of half angle `a` where its normalised middle weight is `cos a`,
    /// its legs are as long as each other and its chord is `2 cos a` legs; the circle's centre
    /// then lies `r / cos a` from the middle point, through the middle of the chord.
    fn of(pts: &[H]) -> Option<Self> {
        let euclid = |x: &H| (x[3] > 0.0).then(|| Vec3::new(x[0] / x[3], x[1] / x[3], x[2] / x[3]));
        // the arc, and its centre and the normal it turns about
        let arc = |piece: &[H]| -> Option<(Self, Vec3, Vec3)> {
            let [a, b, c] = piece else {
                return None;
            };
            let cos = b[3] / det::sqrt(a[3] * c[3]);
            let scale = det::sqrt(c[3] / a[3]);
            let (a, b, c) = (euclid(a)?, euclid(b)?, euclid(c)?);
            let (leg, other) = ((b - a).length(), (c - b).length());
            let chord = 0.5 * (c - a).length();
            let arc = cos > 0.0
                && cos < 1.0
                && (leg - other).abs() <= CIRCLE * leg
                && (chord - cos * leg).abs() <= CIRCLE * leg;
            arc.then_some(())?;
            let (half, radius) = (det::acos(cos), chord / det::sqrt(1.0 - cos * cos));
            let to_centre = ((a + c) * 0.5 - b).unitize().ok()?;
            let normal = (b - a).cross(c - b).unitize().ok()?;
            let open = 2.0 * (std::f64::consts::PI - half) - CIRCLE;
            let arc = Self {
                radius,
                open,
                half,
                scale,
            };
            Some((arc, b + to_centre * (radius / cos), normal))
        };
        let mut pieces = pts.windows(3).step_by(2).rev();
        let (mut row, centre, normal) = arc(pieces.next()?)?;
        for piece in pieces {
            let (on, c, n) = arc(piece)?;
            let same = (on.radius - row.radius).abs() <= CIRCLE * row.radius
                && (c - centre).length() <= CIRCLE * row.radius
                && (n - normal).length() <= CIRCLE;
            same.then_some(())?;
            row.open -= 2.0 * on.half;
        }
        (row.open > 0.0 && (row.radius * row.open).is_finite()).then_some(row)
    }

    /// The angle past the row's end that Natural comes short of, however long it is made. At
    /// `t` on the last piece's conic the point stands `x` from the piece's middle, with
    /// `tan(x / 2) = tan(a / 2) (s t - (1 - t)) / (s t + (1 - t))`, `s` its [`Self::scale`]
    /// ([`row_turn`]'s map): `t` infinite is as far as that goes. An extension is one Bezier
    /// piece, which turns less than half round while its middle weight is positive.
    fn reach(&self) -> f64 {
        let s = self.scale;
        let end = 2.0 * det::atan2(det::tan(0.5 * self.half) * (s + 1.0), s - 1.0);
        (end - self.half).min(std::f64::consts::PI)
    }

    /// Whether `other`, a row of the same net, turns the same angle as this one at every parameter
    /// past the end, and leaves the same angle open.
    fn turns_with(&self, other: &Self) -> bool {
        (self.half - other.half).abs() <= CIRCLE
            && (self.scale - other.scale).abs() <= CIRCLE * self.scale
            && (self.open - other.open).abs() <= CIRCLE
    }
}

/// How far from one circle's, relative to its radius, the arcs of [`CircleArc::of`] may be.
const CIRCLE: f64 = 1e-8;

/// (#2878) The product of the curve `a` and the scalar curve `w`, both in Bezier pieces of
/// degree `q` ([`bezier_pieces`]), in Bezier pieces of degree `2 q`; `pm` is the Bernstein
/// [`product_matrix`] of `q` and `q`.
fn times(a: &[H], w: &[f64], pm: &RealMatrix, q: usize) -> Result<Vec<H>> {
    let span = a.len().saturating_sub(1);
    let (Some(0), Some(pieces)) = (span.checked_rem(q), span.checked_div(q)) else {
        return Err(op_err());
    };
    if a.is_empty() || a.len() != w.len() {
        return Err(op_err());
    }
    let mut out = Vec::new();
    for piece in 0..pieces {
        let base = piece * q;
        // a joint is the previous piece's last point
        for k in usize::from(piece > 0)..=2 * q {
            let mut c = [0.0_f64; 4];
            for i in k.saturating_sub(q)..=k.min(q) {
                let (Some(&ai), Some(&wj)) = (a.get(base + i), w.get(base + k - i)) else {
                    return Err(op_err());
                };
                c = lin(1.0, c, pm.get(k, i)? * wj, ai);
            }
            out.push(c);
        }
    }
    Ok(out)
}

/// (#42251) The Bernstein coefficients of degree `q` that times the weights of `piece` give the
/// first and the last coefficients of `rest` (of degree `2 q`, the sums; their sizes are not
/// read): long division from each end to the middle; `pm` is the Bernstein [`product_matrix`] of
/// `q` and `q`.
fn divided(rest: &[(f64, f64)], piece: &[End], pm: &RealMatrix, q: usize) -> Result<Vec<f64>> {
    let mut out = vec![0.0_f64; q + 1];
    let low = q / 2;
    // each coefficient with the one of `rest` it leads: `k` from the low end, `q + k` from the
    // high end
    let order = (0..=low)
        .map(|k| (k, k, 0))
        .chain((low + 1..=q).rev().map(|k| (k, q + k, q)));
    for (k, at, end) in order {
        let (Some(&(mut left, _)), Some(lead)) = (rest.get(at), piece.get(end)) else {
            return Err(op_err());
        };
        let known = if end == 0 { 0..k } else { k + 1..q + 1 };
        for i in known {
            let (Some(d), Some(end)) = (out.get(i), piece.get(at - i)) else {
                return Err(op_err());
            };
            left -= pm.get(at, i)? * d * end.at[3];
        }
        let slot = out.get_mut(k).ok_or_else(op_err)?;
        *slot = left / (pm.get(at, k)? * lead.at[3]);
    }
    Ok(out)
}

/// (#2878) The knots across of [`times`]' result: the ends `2 q + 1` times, each interior
/// knot `joints` gives `2 q` times, from the clamped `knots`.
fn product_knots(knots: &[f64], joints: &[(f64, usize)], q: usize) -> Result<Vec<f64>> {
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return Err(op_err());
    };
    let mut out = vec![lo; 2 * q + 1];
    for &(t, _) in joints {
        out.extend(std::iter::repeat_n(t, 2 * q));
    }
    out.extend(std::iter::repeat_n(hi, 2 * q + 1));
    Ok(out)
}

/// Whether `out` holds `net`'s points and knots over its box, bit for bit, on side `side`'s
/// direction, and `net`'s other knots.
pub fn keeps(net: &Net, out: &Net, side: BoxSide) -> Result<bool> {
    let (ka, kb, oa, ob) = if side.is_u() {
        (net.u_knots(), out.u_knots(), net.v_knots(), out.v_knots())
    } else {
        (net.v_knots(), out.v_knots(), net.u_knots(), out.u_knots())
    };
    if oa != ob {
        return Ok(false);
    }
    // the source's knots but its end's last copy, at the kept end of the result's
    let keep = ka.len().checked_sub(1).ok_or_else(op_err)?;
    let shift = kb.len().checked_sub(ka.len()).ok_or_else(op_err)?;
    let knots_kept = if side.is_high() {
        ka.iter().take(keep).eq(kb.iter().take(keep))
    } else {
        ka.iter().skip(1).eq(kb.iter().skip(shift + 1))
    };
    if !knots_kept {
        return Ok(false);
    }
    let (a, b) = (net.cpts(), out.cpts());
    let same = |x: &CPoint, y: &CPoint| x.x == y.x && x.y == y.y && x.z == y.z && x.w == y.w;
    let points_kept = if side.is_u() {
        let shift = b.len().checked_sub(a.len()).ok_or_else(op_err)?;
        let skip = if side.is_high() { 0 } else { shift };
        a.iter()
            .zip(b.iter().skip(skip))
            .all(|(ra, rb)| ra.len() == rb.len() && ra.iter().zip(rb).all(|(x, y)| same(x, y)))
    } else {
        a.iter().zip(&b).all(|(ra, rb)| {
            let shift = rb.len().saturating_sub(ra.len());
            let skip = if side.is_high() { 0 } else { shift };
            ra.iter().zip(rb.iter().skip(skip)).all(|(x, y)| same(x, y))
        })
    };
    Ok(points_kept && a.len() <= b.len())
}

mod analytic;
mod ball;
mod blend;
pub mod local_iso;
mod measure;
mod sides;
mod uniform;
mod zone;
pub use analytic::{ConeForm, TorusForm};
pub use sides::round_the_axis;
pub use sides::{AxisRun, ExtendedSides, SideExtension};

#[cfg(any(test, feature = "test-support"))]
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    dead_code,
    missing_docs,
    reason = "test support: test code, built outside `cfg(test)` only for the unit tests of the layer crates above"
)]
pub mod test_support;
#[cfg(test)]
pub(crate) mod tests;
