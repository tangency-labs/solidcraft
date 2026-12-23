//! Keeps a dropped UV curve inside its domain without moving it off its 3D curve by more
//! than the tolerance the drop has left: a certified form of the boundary fix-up of
//! [`super::p1::fix_boundary_curves`] (not upstream).
//!
//! Upstream: `sm_FixBoundaryCurves` (`source/SMLib/src/SmSurfaceDropLib.cpp`), which this
//! replaces where the surface is a B-spline, a surface of extrusion, or an offset of one.
//!
//! | Rust                            | Upstream               |
//! |---------------------------------|------------------------|
//! | [`fix_boundary_curves_bounded`] | `sm_FixBoundaryCurves` |
//! | [`MoveBound`]                   | none                   |
//!
//! **The defect.** `sm_FixBoundaryCurves` moves both control-polygon neighbours of an
//! interior knot point within the UV tolerance of a domain boundary onto the knot's
//! coordinate, however far they are from it. For a curve running along the boundary that
//! makes it an exact isoline. A curve that only reaches the boundary at a shallow angle is
//! flattened onto it over a whole span instead. That happened to the mated crease edge of
//! the `HoodCorner` sheet thickened by 2 (tangency-labs/solidcraft#15282): it runs into the
//! corner of each face's shrunk surface, and its UV trims came out 4.5e-4 off the 3D curve
//! at a 2e-5 tolerance. Where the drop's own tangent fix-up (`FixBoundaryTangents`) had
//! zeroed the cross-boundary tangent of the short last span only, the flattening was what
//! kept the polygon collinear through the knot.
//!
//! **When it applies.** Upstream's fix-up is made first. It is kept as it is where every
//! span it moved is proved within the budget (below), and the largest of those bounds is
//! reported ([`MoveBound::spent`]) for the drop to add to the deviation it returns: no
//! move is kept unbounded or uncounted. Where the trace already accepted a short span over
//! the tolerance (a negative budget), no move can bring the curve back within it, and the
//! drop already reports a deviation over the tolerance: upstream's fix-up is then kept
//! where every span it moved is proved at all, and that bound is counted the same way, so
//! the reported deviation still bounds the curve. Otherwise the rule below replaces it; for the
//! `HoodCorner` crease the flattened span moved 4.5e-4 at a 2e-5 tolerance. The kernel's
//! cancel token is polled between spans and before each enclosure.
//!
//! **The rule here.** A polygon holding a number that is not finite, or a domain that is
//! empty or not a number, is refused. Then:
//! 1. knot points outside the domain are snapped onto it, and the inner neighbour of an end
//!    knot point on a boundary is clamped into the domain, as upstream does;
//! 2. at an interior knot point within the UV tolerance of a boundary, in the coordinate
//!    across it, upstream's move (both neighbours onto the knot's coordinate: an exact
//!    isoline, collinear through the knot) is made when its bound fits what is left of the
//!    budget of both spans — except where the knot lies strictly inside the domain and both
//!    neighbours, brought into the domain as step 5 brings them (in both coordinates, along
//!    themselves), lie strictly on opposite sides of the knot (an oblique monotone crossing,
//!    which flattening would bend into an S-cusp);
//! 3. otherwise the polygon is made collinear through the knot again, C1 with the knots'
//!    spacing (`(B - K) h_prev = (K - A) h_next` in that coordinate), by moving one
//!    neighbour onto the line through the knot and the other neighbour: the one of the two
//!    choices that stays in the domain and fits the budget, the smaller bound first, and
//!    neither where it would make the polygon turn more through the knot than it does
//!    (tangency-labs/solidcraft#26766: a polygon that is collinear there with legs not in
//!    the knots' ratio, as a trim that took a short end span out of the 3D curve leaves
//!    it, is G1 as it is, and spacing one coordinate by the knots bends it), shrink its leg
//!    to nothing (its span would have no derivative at the knot), or bend its span's other
//!    end, where that leaves its knot along the boundary, into a cusp-scale curve (that
//!    knot's handles did not move, so no later check can restore them);
//! 4. otherwise neither neighbour moves for the collinearity;
//! 5. every control point still outside the domain is brought into it, so the curve (in the
//!    convex hull of its control points) lies in the domain, as upstream's moves left it: an
//!    interior knot point's handle is shortened towards the knot point along itself, so the
//!    stored tangent must keep its direction. A change to either axis can tighten the
//!    bend at the opposite end of the span. All other points are clamped;
//! 6. check both ends of each edited span. Even an exact contact can
//!    acquire a tight bend when flattened. A repair must not introduce
//!    one. A terminal clamp must also avoid tightening an existing bend.
//!    Then prove the total move against the traced polygon span by span.
//!    Every accepted edit must fit the budget. A negative budget signals
//!    that the trace accepted a short span over tolerance. When neither
//!    repair succeeds, keep the original only if every traced span is
//!    proved inside and the shared proposal either failed its geometry
//!    check or only shortened steep crossings. An unchanged span costs
//!    nothing. The drop adds the largest accepted bound ([`MoveBound::spent`])
//!    to the deviation it returns.
//!
//! **The bound.** Moving control point `P_j` of a cubic Bezier span by `delta_j` moves its
//! UV point at `t` by at most `sum_j b_j |delta_j|`, `b_j = max B_j` (1 for the ends, 4/9
//! inside). The drop's deviation is measured on the traced span with points outside the
//! domain clamped into it (`DropPt::test_span_accuracy`), so the moved span `c'` is compared
//! with the clamped traced span `clamp(c)`: both lie in the domain and in the bounding box
//! `X` of the old and new control points, so the segment between their points lies in
//! `X` intersected with the domain, and clamping does not lengthen a distance (the
//! domain is convex):
//! `|S(c'(t)) - S(clamp(c(t)))| <= sup |S_u| sum_j b_j |du_j| + sup |S_v| sum_j b_j |dv_j|`,
//! suprema over that box. They come from the B-spline net's first partials enclosed in
//! rounded interval arithmetic ([`crate::mass::enclosure::partials_over`]); for an offset
//! `S + d n` of a net (the drop runs on offset faces before they are made B-splines),
//! `|d| |N_axis| / |N|` is added (`N = S_u x S_v`; `n_axis` is `N_axis` less its part
//! along `n`, over `|N|`), from the net's second partials with `|N|` proved positive, and
//! only over the net's own domain and over boxes holding no C0 knot of the net inside
//! them (the normal jumps across one). A surface, or an offset's base, that carries a
//! procedural definition is evaluated exactly, not through its net, so it has no bound.
//! Its drop instead preserves the traced Hermite jets and proves the whole UV control
//! polygon inside the domain (`p2::BoundaryPolicy::Preserve`, #17016); it never uses an
//! unbounded boundary flattening. The budget is the drop's 3D tolerance less the largest
//! deviation it measured while tracing (that deviation is sampled, as upstream's span test
//! samples it; only the moves are bounded).
//!
//! Not bounded: the straightening of a dog-leg span that starts or ends on a pole
//! (`sm_AddToCurve`'s pole fix-up, upstream code in
//! [`super::p2::add_to_curve_bounded`]) moves the span before the polygon is fixed up
//! here, and its move is not part of the bound.
//!
//! Deviations: not upstream (above). Used for B-spline surfaces, surfaces of extrusion,
//! and offsets of them; other nonprocedural surfaces keep upstream's
//! [`super::p1::fix_boundary_curves`].

use crate::blend::fillet_section::interval::{round_down, round_up, Ivl};
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::Nurbs;
use crate::error::intersect::IntersectFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::mass::enclosure::partials_over;
use crate::surface::surface::exact_pieces::exact_nurbs_surface_data;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;

use super::p1::propose_boundary_curves;
use core::cell::Cell;

const OP: &str = "intersect::surface_drop_lib::fix_boundary_curves_bounded";

/// A repair replaces the whole polygon. Reject a mismatch before writing
/// even the common prefix, including when restoring an earlier proposal.
pub(super) fn copy_polygon(output: &mut [Point3], input: &[Point3]) -> Result<()> {
    if output.len() != input.len() {
        return Err(SolidError::intersect(
            "intersect::surface_drop_lib::copy_polygon",
            IntersectFailure::PointCountNotTaken { given: input.len() },
        ));
    }
    output.copy_from_slice(input);
    Ok(())
}

/// The bounded fix could not certify a move, including invalid input at
/// the last flush. Neither a seam split nor a fallback may discard it.
pub(in crate::intersect) fn refused_move(error: &SolidError) -> bool {
    matches!(
        error.intersect_failure(),
        Some(
            IntersectFailure::MoveNotProved { .. }
                | IntersectFailure::NotFinite
                | IntersectFailure::EmptyDomain
        )
    )
}

/// A failed projection proof is different from finding no curve. Neither
/// the base tracer nor a coincident-face merge can use a partial boundary.
#[must_use]
pub fn refused_projection(e: &SolidError) -> bool {
    refused_move(e)
        || matches!(
            e.intersect_failure(),
            Some(IntersectFailure::UvPolygonNotInDomain | IntersectFailure::BoundaryFixRefused)
        )
}

/// The largest Bernstein basis value of an interior control point of a cubic Bezier span
/// (`B_1(1/3) = B_2(2/3) = 4/9`), rounded up.
fn interior_basis_max() -> f64 {
    round_up(4.0 / 9.0)
}

/// Why [`MoveBound::speed_over_or_why`] proves no bound over a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedRefusal {
    /// The box runs past the domain of an offset's net (or is empty).
    PastNet,
    /// The box holds a knot line of an offset's net where the net is only C0 (its normal may
    /// jump there).
    C0Knot,
    /// A knot line in the box parts the offset's net: a knot past the degree's multiplicity
    /// whose two rows there are not one ([`MoveBound::speed_over_across_knots`]).
    KnotParts,
    /// A weight of the rows about a knot line in the box is not positive.
    KnotWeights,
    /// The net's legs across a knot line in the box are in no positive ratio: it turns there.
    KnotTurns,
    /// The offset's jump across the knot lines in the box, as proved, is not under the
    /// budget (the net is G1 there only to more than rounding).
    KnotJump,
    /// The net's partials are not proved over the box (its weights not proved positive, or a
    /// bound not finite).
    PartialsUnproved,
    /// An offset's `|S_u x S_v|` is not proved positive over the box.
    NormalUnproved,
}

/// What [`fix_boundary_curves_bounded`] may move a span by: the surface's net, for its
/// partials, and the 3D distance a span may move in all.
pub struct MoveBound {
    net: Nurbs,
    /// `Some((d, domain))` for an offset by `d` of the net, whose bound holds over the
    /// net's own domain only (outside it the offset may evaluate an extension).
    offset: Option<(f64, Extent2d)>,
    /// The 3D distance a span may be moved by, all its moves together: the drop's
    /// tolerance less the deviation it measured while tracing.
    pub budget: f64,
    /// The largest bound of a span's total move in the last fix-up.
    spent: Cell<f64>,
    /// Whether a fix-up refused its curve.
    refused: Cell<bool>,
    /// The pending polygon contains a span proved within tolerance before its fix-up.
    proved_span: Cell<bool>,
    /// `Some((L_u, L_v))` for a plane, or an offset of one ([`MoveBound::of_refit`]): its
    /// partials are constant, so these bound them over every box, and `net` (empty) is not
    /// read.
    exact: Option<(f64, f64)>,
}

type IV3 = V3<Ivl>;

/// An upper bound of `|v|`, rounding included.
fn norm_up(v: IV3) -> f64 {
    let (x, y, z) = (v.x.mag(), v.y.mag(), v.z.mag());
    round_up(round_up(round_up(x * x + y * y) + z * z).sqrt())
}

/// A lower bound of `|v|`, rounding included (0 where a component's enclosure holds 0
/// in every component).
pub(super) fn norm_down(v: IV3) -> f64 {
    let sq = |c: Ivl| {
        if c.lo > 0.0 {
            round_down(c.lo * c.lo)
        } else if c.hi < 0.0 {
            round_down(c.hi * c.hi)
        } else {
            0.0
        }
    };
    let s = round_down(round_down(sq(v.x) + sq(v.y)) + sq(v.z));
    if s > 0.0 {
        round_down(s.sqrt())
    } else {
        0.0
    }
}

fn cross(a: IV3, b: IV3) -> IV3 {
    V3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

/// Whether a knot of multiplicity at least `degree` (the surface is only C0 across it)
/// lies strictly inside `i`. A degree-0 or non-finite knot vector counts as one.
fn has_c0_knot_inside(knots: &[f64], degree: usize, i: Ivl) -> bool {
    if degree == 0 {
        return true;
    }
    let mut run = 0usize;
    let mut last = f64::NAN;
    for &k in knots {
        if !k.is_finite() {
            return true;
        }
        run = if k == last { run + 1 } else { 1 };
        last = k;
        if run >= degree && i.lo < k && k < i.hi {
            return true;
        }
    }
    false
}

/// The distinct inner knots (not the knot vector's first or last value: the net's domain ends)
/// of multiplicity at least `degree` strictly inside `(lo, hi)`, in order (the lines
/// [`has_c0_knot_inside`] finds inside the net's domain).
fn c0_lines_inside(knots: &[f64], degree: usize, lo: f64, hi: f64) -> Vec<f64> {
    let (Some(&first), Some(&end)) = (knots.first(), knots.last()) else {
        return Vec::new();
    };
    let mut out: Vec<f64> = Vec::new();
    let mut run = 0usize;
    let mut last = f64::NAN;
    for &k in knots {
        run = if k == last { run + 1 } else { 1 };
        last = k;
        if run == degree.max(1) && lo < k && k < hi && first < k && k < end {
            out.push(k);
        }
    }
    out
}

fn plus(a: IV3, b: IV3) -> IV3 {
    V3 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
    }
}

impl MoveBound {
    /// The bound of a surface evaluated directly from a B-spline net (`BSpline`, `Sphere`,
    /// `Torus`, `SurfOfRevolution`, `SurfOfExtrusion`), or of an offset of a B-spline or
    /// surface of extrusion (its own parameters are its net's); `None` for any other kind,
    /// a net that does not agree, or a surface (or an offset's base) that carries a
    /// procedural definition: the kernel evaluates that exactly, not its net, so a bound on
    /// the net would not hold for it (as `offset_executive::face` guards). The procedural
    /// drop preserves its traced jets with a whole-polygon domain proof; other surfaces
    /// without a bound keep the unbounded boundary fix-up.
    #[must_use]
    pub fn of(k: &Kernel, surface: &Surface, budget: f64) -> Option<Self> {
        if surface.procedural_definition().is_some() {
            return None;
        }
        let plain = |b: &crate::nurbs::b_spline_surface::BSplineSurface| {
            exact_nurbs_surface_data(b).ok().map(|net| Self {
                net,
                offset: None,
                budget,
                spent: Cell::new(0.0),
                refused: Cell::new(false),
                proved_span: Cell::new(false),
                exact: None,
            })
        };
        let offset_base_net = |s: &Surface| match s.kind() {
            SurfaceKind::BSpline(b) => exact_nurbs_surface_data(b).ok(),
            SurfaceKind::SurfOfExtrusion(_) => s
                .extrusion_base_with_nurb(k)
                .ok()
                .and_then(|b| exact_nurbs_surface_data(&b).ok()),
            _ => None,
        };
        match surface.kind() {
            SurfaceKind::BSpline(b) => plain(b),
            SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) | SurfaceKind::SurfOfRevolution(_) => {
                surface.analytic_base_with_nurb(k).ok().and_then(plain)
            }
            SurfaceKind::SurfOfExtrusion(_) => surface
                .extrusion_base_with_nurb(k)
                .ok()
                .and_then(|b| plain(&b)),
            SurfaceKind::OffsetSurface(o) => {
                if o.base_surface().procedural_definition().is_some() {
                    return None;
                }
                let d = o.offset_distance();
                let domain = o.base_surface().natural_uv_domain_with_nurb(k).ok()?;
                (d.is_finite())
                    .then(|| offset_base_net(o.base_surface()))
                    .flatten()
                    .map(|net| Self {
                        net,
                        offset: Some((d, domain)),
                        budget,
                        spent: Cell::new(0.0),
                        refused: Cell::new(false),
                        proved_span: Cell::new(false),
                        exact: None,
                    })
            }
            _ => None,
        }
    }

    /// The bound for a refit ([`crate::intersect::trace_refit`]): [`MoveBound::of`]; for an
    /// offset sheet's net, the net's own; and for a plane `O + u su X + v sv Y` (an offset of
    /// one is the plane moved along its constant normal, at the same parameters) its exact
    /// bound, `|S_u| = |su| |X|` and `|S_v| = |sv| |Y|` (rounded up) over every box: the
    /// partials are constant, and where the plane clamps a point into its domain they are zero
    /// or one of these. Not used by the drop, whose fix-up on a plane stays upstream's
    /// ([`MoveBound::of`] has none).
    #[must_use]
    pub fn of_refit(k: &Kernel, surface: &Surface) -> Option<Self> {
        if let Some(bound) = Self::of(k, surface, 0.0) {
            return Some(bound);
        }
        // an offset sheet's net (`surface::offset_definition`): the surface evaluates its net,
        // the definition `S + d n` is only kept beside it (for its certified bound), so the
        // net's own bound holds for what a refit moves on it
        if let (Some(_), SurfaceKind::BSpline(b)) = (surface.offset_definition(), surface.kind()) {
            return exact_nurbs_surface_data(b).ok().map(|net| Self {
                net,
                offset: None,
                budget: 0.0,
                spent: Cell::new(0.0),
                refused: Cell::new(false),
                proved_span: Cell::new(false),
                exact: None,
            });
        }
        if surface.procedural_definition().is_some() {
            return None;
        }
        let plane = match surface.kind() {
            SurfaceKind::Plane(p) => p,
            SurfaceKind::OffsetSurface(o) if o.offset_distance().is_finite() => {
                match o.base_surface().kind() {
                    SurfaceKind::Plane(p) => p,
                    _ => return None,
                }
            }
            _ => return None,
        };
        let point = |x: f64| Ivl::new(x, x);
        let speed = |scale: f64, axis: crate::geom::vector3d::Vec3| {
            let n = norm_up(V3 {
                x: point(axis.x),
                y: point(axis.y),
                z: point(axis.z),
            });
            round_up(scale.abs() * n)
        };
        let scale = plane.uv_scale();
        let at = plane.position();
        let (lu, lv) = (speed(scale.x, at.x_axis()), speed(scale.y, at.y_axis()));
        if !(lu.is_finite() && lv.is_finite()) {
            return None;
        }
        // (a plane holds no net of its own: an empty one, never read with `exact` set)
        let net = Nurbs {
            p: 0,
            q: 0,
            nu: 0,
            nv: 0,
            u: Vec::new(),
            v: Vec::new(),
            pw: Vec::new(),
        };
        Some(Self {
            net,
            offset: None,
            budget: 0.0,
            spent: Cell::new(0.0),
            refused: Cell::new(false),
            proved_span: Cell::new(false),
            exact: Some((lu, lv)),
        })
    }

    /// For an offset of a B-spline base that evaluates past its base's domain on the extended
    /// base it holds ([`crate::surface::offset_surface::OffsetSurface::with_extended_base_surface`]):
    /// the bound of that offset of the extension, over the extension's own domain, and the
    /// base's domain (inside it the offset reads the base, [`MoveBound::of`]). `None` where
    /// the surface is not such an offset, holds no extension yet, wraps or clamps instead of
    /// extending (a periodic or singular offset), or the extension is not a B-spline without
    /// a procedural definition.
    #[must_use]
    pub fn of_offset_extension(k: &Kernel, surface: &Surface) -> Option<(Self, Extent2d)> {
        let SurfaceKind::OffsetSurface(o) = surface.kind() else {
            return None;
        };
        if o.is_periodic() != [0, 0] || o.singularities() != 0 {
            return None;
        }
        let d = o.offset_distance();
        if !d.is_finite() {
            return None;
        }
        let base = o.base_surface().natural_uv_domain_with_nurb(k).ok()?;
        o.with_extended_base_surface(|ext| {
            let ext = ext?;
            if ext.procedural_definition().is_some() {
                return None;
            }
            let SurfaceKind::BSpline(b) = ext.kind() else {
                return None;
            };
            let domain = ext.natural_uv_domain_with_nurb(k).ok()?;
            let net = exact_nurbs_surface_data(b).ok()?;
            Some((
                Self {
                    net,
                    offset: Some((d, domain)),
                    budget: 0.0,
                    spent: Cell::new(0.0),
                    refused: Cell::new(false),
                    proved_span: Cell::new(false),
                    exact: None,
                },
                base,
            ))
        })
    }

    /// For an offset, the domain of the net its bound reads (its base's, or its extension's):
    /// [`MoveBound::speed_over`] proves nothing over a box past it. `None` for a B-spline
    /// surface, whose bound reads its own net wherever it is asked.
    #[must_use]
    pub fn offset_domain(&self) -> Option<Extent2d> {
        self.offset.as_ref().map(|(_, d)| *d)
    }

    /// Upper bounds of `|S_u|` and `|S_v|` over the box `[u0, u1] x [v0, v1]` (rounding
    /// included), or `None` where they are not proved ([`MoveBound::lipschitz`]'s cases: a box
    /// outside an offset's net, or holding a C0 knot of it, or weights or `|N|` not proved
    /// positive). Read by [`crate::intersect::trace_refit`] to turn a 3D budget into a UV one.
    #[must_use]
    pub fn speed_over(&self, u: [f64; 2], v: [f64; 2]) -> Option<(f64, f64)> {
        self.speed_over_or_why(u, v).ok()
    }

    /// [`MoveBound::speed_over`], saying why a bound is not proved.
    ///
    /// # Errors
    ///
    /// The [`SpeedRefusal`] (an empty box is [`SpeedRefusal::PastNet`]).
    pub fn speed_over_or_why(
        &self,
        [u0, u1]: [f64; 2],
        [v0, v1]: [f64; 2],
    ) -> core::result::Result<(f64, f64), SpeedRefusal> {
        if !(u0 <= u1 && v0 <= v1) {
            return Err(SpeedRefusal::PastNet);
        }
        self.lipschitz_or_why(Ivl::new(u0, u1), Ivl::new(v0, v1))
    }

    /// [`MoveBound::speed_over_or_why`] over a box that may hold knot lines where an offset's
    /// net is only C0 (a knot of multiplicity its degree: the shell's extended base, whose old
    /// end knots are inside its domain now): the box cut at each such line and bounded piece by
    /// piece, the larger bound of each, valid where the net is proved G1 across every line
    /// ([`MoveBound::knot_line_jump`]), with the offset's jump across the lines in the box, summed
    /// (a segment in the box crosses each line once at most): within that, a segment between
    /// two points of the box is as long in the offset as the bound times its length. A box
    /// without such a line: [`MoveBound::speed_over_or_why`] and no jump.
    ///
    /// # Errors
    ///
    /// The [`SpeedRefusal`]: [`SpeedRefusal::C0Knot`] where a line is not proved G1.
    pub fn speed_over_across_knots(
        &self,
        [u0, u1]: [f64; 2],
        [v0, v1]: [f64; 2],
    ) -> core::result::Result<(f64, f64, f64), SpeedRefusal> {
        let Some((d, _)) = self.offset else {
            return self
                .speed_over_or_why([u0, u1], [v0, v1])
                .map(|(a, b)| (a, b, 0.0));
        };
        if !(u0 <= u1 && v0 <= v1) {
            return Err(SpeedRefusal::PastNet);
        }
        let ul = c0_lines_inside(&self.net.u, self.net.p, u0, u1);
        let vl = c0_lines_inside(&self.net.v, self.net.q, v0, v1);
        if ul.is_empty() && vl.is_empty() {
            return self
                .speed_over_or_why([u0, u1], [v0, v1])
                .map(|(a, b)| (a, b, 0.0));
        }
        let mut jump = 0.0_f64;
        for &kn in &ul {
            let j = self.knot_line_jump(0, kn, [u0, u1], [v0, v1], d.abs())?;
            jump = round_up(jump + j);
        }
        for &kn in &vl {
            let j = self.knot_line_jump(1, kn, [u0, u1], [v0, v1], d.abs())?;
            jump = round_up(jump + j);
        }
        let cuts = |lo: f64, hi: f64, lines: &[f64]| -> Vec<[f64; 2]> {
            let mut out = Vec::new();
            let mut a = lo;
            for &l in lines {
                out.push([a, l]);
                a = l;
            }
            out.push([a, hi]);
            out
        };
        let (mut lu, mut lv) = (0.0_f64, 0.0_f64);
        for bu in cuts(u0, u1, &ul) {
            for bv in cuts(v0, v1, &vl) {
                let (su, sv) =
                    self.lipschitz_or_why(Ivl::new(bu[0], bu[1]), Ivl::new(bv[0], bv[1]))?;
                lu = lu.max(su);
                lv = lv.max(sv);
            }
        }
        if jump.is_finite() {
            Ok((lu, lv, jump))
        } else {
            Err(SpeedRefusal::KnotJump)
        }
    }

    /// The knot lines of an offset's net strictly inside the box where the net is only C0 and
    /// not proved G1 to within `cap` ([`MoveBound::knot_line_jump`] refuses, or proves a jump
    /// of `cap` or more: a crease, or a line that parts the net), as `(direction, knot)`, 0 a
    /// line of constant u. Empty for a B-spline surface.
    #[must_use]
    pub fn unproved_knot_lines(
        &self,
        [u0, u1]: [f64; 2],
        [v0, v1]: [f64; 2],
        cap: f64,
    ) -> Vec<(usize, f64)> {
        let Some((d, _)) = self.offset else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (c, lines) in [
            (0, c0_lines_inside(&self.net.u, self.net.p, u0, u1)),
            (1, c0_lines_inside(&self.net.v, self.net.q, v0, v1)),
        ] {
            for kn in lines {
                if !self
                    .knot_line_jump(c, kn, [u0, u1], [v0, v1], d.abs())
                    .is_ok_and(|j| j < cap)
                {
                    out.push((c, kn));
                }
            }
        }
        out
    }

    /// An upper bound of the jump of the offset by `d_abs` across the net's knot line `kn` of
    /// direction `c` (0 a line of constant u) within the box, where the net is proved G1
    /// across it; the reason where it is not ([`SpeedRefusal`]: a knot line that parts the net,
    /// a weight not positive, legs in no positive ratio, or a normal not proved).
    ///
    /// The knot is of multiplicity the degree `p`, at places `f..f+p` of the knot vector, so
    /// the net runs through row `i = f - 1` there (or of one more, a net joined there, whose
    /// rows `f - 1` and `f` must be one, bit for bit: then the piece before ends on row `i`
    /// and the one after starts on it, and the same holds with row `f + 1` after; more parts
    /// the net), and its partial across
    /// the line is, from before and after, `S_c^- = a sum_j N_j(t) (P_ij - P_(i-1)j)` and
    /// `S_c^+ = b sum_j N_j(t) (P_(i+1)j - P_ij)` along the line (t the other parameter),
    /// `a = p / (kn - u_i) > 0`, `b > 0`, for a polynomial net. For a rational one (positive
    /// weights; a polynomial net stored with weights a rounding off 1 is one), in homogeneous
    /// form `A / w`: `S_c^- = (a / w) sum_j N_j(t) (H_j^- - S d_j^-)`, `H_j^-` the leg of the
    /// homogeneous points `(x w, y w, z w)` and `d_j^-` of the weights, and the same after
    /// with `b`. With `lambda > 0` and `|H_j^- - lambda H_j^+| + max|S| |d_j^- - lambda d_j^+|
    /// <= eps w_min` for every `j` (`w >= w_min`, the row's least weight, and `|S|` on the line
    /// at most its points' largest length, a convex combination of them), `S_c^- = c
    /// S_c^+ + e`, `c = a lambda / b > 0`, `|e| <= a eps` (the `N_j` sum to one); the partial
    /// along the line `S_t` is one on both sides (row i). The
    /// unit normals `n(x) = x / |x|` of `x = S_c^- x S_t` and of `c S_c^+ x S_t` (the same
    /// as of `S_c^+ x S_t`, `c > 0`) differ by at most `2 |x - y| / |x| <= 2 a eps |S_t| /
    /// |x|`, so the offset `S + d n` jumps by at most `d` times that: `|S_t|` bounded above
    /// and `|x|` below over the box's strip before the line (its enclosure takes the span
    /// before the line, whose limit at the line `S_c^-` is). Exactly G1 nets jump by
    /// rounding only. The legs' rounding (a few units in the last place of the points) is
    /// added to `eps`.
    fn knot_line_jump(
        &self,
        c: usize,
        kn: f64,
        [u0, u1]: [f64; 2],
        [v0, v1]: [f64; 2],
        d_abs: f64,
    ) -> core::result::Result<f64, SpeedRefusal> {
        use SpeedRefusal::{KnotParts, KnotTurns, KnotWeights, NormalUnproved};
        let n = &self.net;
        let (kv, p, count, ocount) = if c == 0 {
            (&n.u, n.p, n.nu, n.nv)
        } else {
            (&n.v, n.q, n.nv, n.nu)
        };
        let m = kv.iter().filter(|&&x| x == kn).count();
        if p == 0 || m < p || m > p + 1 {
            return Err(KnotParts);
        }
        let f = kv.iter().position(|&x| x == kn).ok_or(KnotParts)?;
        // the rows the pieces before and after end and start on: one row for a knot of the
        // degree's multiplicity, two for one more (a net joined there), which must be one
        let il = f.checked_sub(1).ok_or(KnotParts)?;
        let ir = if m == p { il } else { f };
        if il == 0 || ir + 1 >= count {
            return Err(KnotParts);
        }
        let before = *kv.get(il).ok_or(KnotParts)?;
        let after = *kv.get(f + m).ok_or(KnotParts)?;
        #[allow(clippy::cast_precision_loss)]
        let pf = p as f64;
        let a = round_up(pf / round_down(kn - before));
        if !(before < kn && kn < after && a.is_finite() && a > 0.0) {
            return Err(KnotParts);
        }
        let at = |row: usize, j: usize| -> Option<[f64; 4]> {
            let idx = if c == 0 {
                row * n.nv + j
            } else {
                j * n.nv + row
            };
            <[f64; 4]>::try_from(n.pw.get(idx * 4..idx * 4 + 4)?).ok()
        };
        // the homogeneous legs (x w, y w, z w) and the weights' steps either side, the row's
        // least weight and its points' largest length (|S| on the line is at most that: S is a
        // convex combination of the row's points)
        let mut legs: Vec<([f64; 3], f64, [f64; 3], f64)> = Vec::new();
        let (mut scale, mut w_min, mut s_max) = (0.0_f64, f64::INFINITY, 0.0_f64);
        for j in 0..ocount {
            let (Some(pm), Some(p0), Some(q0), Some(pp)) =
                (at(il - 1, j), at(il, j), at(ir, j), at(ir + 1, j))
            else {
                return Err(KnotParts);
            };
            if p0 != q0 {
                return Err(KnotParts);
            }
            for q in [pm, p0, pp] {
                if !(q[3] > 0.0 && q[3].is_finite()) {
                    return Err(KnotWeights);
                }
                scale = scale
                    .max(q[0].abs())
                    .max(q[1].abs())
                    .max(q[2].abs())
                    .max(q[3]);
            }
            w_min = w_min.min(p0[3]);
            let e0 = [p0[0] / p0[3], p0[1] / p0[3], p0[2] / p0[3]];
            s_max = s_max.max((e0[0] * e0[0] + e0[1] * e0[1] + e0[2] * e0[2]).sqrt());
            legs.push((
                [p0[0] - pm[0], p0[1] - pm[1], p0[2] - pm[2]],
                p0[3] - pm[3],
                [pp[0] - p0[0], pp[1] - p0[1], pp[2] - p0[2]],
                pp[3] - p0[3],
            ));
        }
        let dot = |x: [f64; 3], y: [f64; 3]| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
        let (num, den) = legs.iter().fold((0.0, 0.0), |(nu, de), (l, _, r, _)| {
            (nu + dot(*l, *r), de + dot(*r, *r))
        });
        let lambda = num / den;
        if !(lambda > 0.0 && lambda.is_finite()) {
            return Err(KnotTurns);
        }
        let mut eps = 0.0_f64;
        for (l, dl, r, dr) in &legs {
            let x = [
                l[0] - lambda * r[0],
                l[1] - lambda * r[1],
                l[2] - lambda * r[2],
            ];
            eps = eps.max(dot(x, x).sqrt() + s_max * (dl - lambda * dr).abs());
        }
        // (the legs' and this sum's rounding: each coordinate a few units in the last place
        // of the points, times 1 + lambda, and with S's share; then over the least weight)
        let eps = round_up(
            round_up(
                eps * (1.0 + 1.0e-12)
                    + 64.0 * f64::EPSILON * scale * (1.0 + s_max) * (1.0 + lambda),
            ) / round_down(w_min),
        );
        // the strip before the line within the box
        let (su_box, sv_box) = if c == 0 {
            (Ivl::new(u0.max(before), kn), Ivl::new(v0, v1))
        } else {
            (Ivl::new(u0, u1), Ivl::new(v0.max(before), kn))
        };
        let part = partials_over(n, su_box, sv_box, 1)
            .ok()
            .flatten()
            .ok_or(SpeedRefusal::PartialsUnproved)?;
        let (su, sv) = (part.at(1, 0), part.at(0, 1));
        let x_lo = norm_down(cross(su, sv));
        let along = if c == 0 { norm_up(sv) } else { norm_up(su) };
        if x_lo.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return Err(NormalUnproved);
        }
        let jump = round_up(d_abs * round_up(round_up(2.0 * round_up(a * eps)) * along) / x_lo);
        if jump.is_finite() {
            Ok(jump)
        } else {
            Err(SpeedRefusal::KnotJump)
        }
    }

    /// Upper bounds of `|S_u|` and `|S_v|` over the box: the net's first partials, and for
    /// an offset `S + d n` also `|d| |N_u| / |N|` and `|d| |N_v| / |N|` (`N = S_u x S_v`,
    /// `n_u` is `N_u` less its part along `n`, over `|N|`), from its second partials;
    /// `None` where they are not proved (a box outside an offset's net, weights or `|N|`
    /// not proved positive, or, for an offset, a box holding a C0 knot of the net inside
    /// it: the normal jumps there, which no bound on its derivatives covers; the net itself
    /// is continuous, so its own bound holds across one).
    fn lipschitz(&self, u: Ivl, v: Ivl) -> Option<(f64, f64)> {
        self.lipschitz_or_why(u, v).ok()
    }

    /// [`MoveBound::lipschitz`], saying why a bound is not proved ([`SpeedRefusal`]).
    fn lipschitz_or_why(&self, u: Ivl, v: Ivl) -> core::result::Result<(f64, f64), SpeedRefusal> {
        if let Some(exact) = self.exact {
            return Ok(exact);
        }
        let order = if self.offset.is_some() { 2 } else { 1 };
        if let Some((_, dom)) = &self.offset {
            if u.lo < dom.u_min() || u.hi > dom.u_max() || v.lo < dom.v_min() || v.hi > dom.v_max()
            {
                return Err(SpeedRefusal::PastNet);
            }
            if has_c0_knot_inside(&self.net.u, self.net.p, u)
                || has_c0_knot_inside(&self.net.v, self.net.q, v)
            {
                return Err(SpeedRefusal::C0Knot);
            }
        }
        let p = partials_over(&self.net, u, v, order)
            .ok()
            .flatten()
            .ok_or(SpeedRefusal::PartialsUnproved)?;
        let (su, sv) = (p.at(1, 0), p.at(0, 1));
        let (mut lu, mut lv) = (norm_up(su), norm_up(sv));
        if let Some((d, _)) = self.offset {
            let (suu, suv, svv) = (p.at(2, 0), p.at(1, 1), p.at(0, 2));
            let n_lo = norm_down(cross(su, sv));
            if n_lo <= 0.0 {
                return Err(SpeedRefusal::NormalUnproved);
            }
            let nu = norm_up(plus(cross(suu, sv), cross(su, suv)));
            let nv = norm_up(plus(cross(suv, sv), cross(su, svv)));
            lu = round_up(lu + round_up(round_up(d.abs() * nu) / n_lo));
            lv = round_up(lv + round_up(round_up(d.abs() * nv) / n_lo));
        }
        if lu.is_finite() && lv.is_finite() {
            Ok((lu, lv))
        } else {
            Err(SpeedRefusal::PartialsUnproved)
        }
    }

    /// The largest bound of a span's total move in the last fix-up (0 before one), for the
    /// drop to add to the deviation it measured, and clears it.
    pub fn spent(&self) -> f64 {
        self.spent.replace(0.0)
    }

    /// Whether a fix-up refused its curve since this was made.
    #[must_use]
    pub fn refused(&self) -> bool {
        self.refused.get()
    }

    /// Protect a proved span from moves on a curve whose other spans used up the budget.
    pub(super) fn note_proved_span(&self) {
        self.proved_span.set(true);
    }

    pub(super) fn clear_proved_span(&self) {
        self.proved_span.set(false);
    }

    /// A bound of how far the surface image of a cubic Bezier span moves from the traced
    /// span `old` (points outside `dom` clamped) to `new` (module docs): 0 where nothing
    /// moves, `None` where the partials are not proved over the box or the bound is not
    /// finite.
    fn span_bound(&self, old: [Point3; 4], new: [Point3; 4], dom: &Extent2d) -> Option<f64> {
        let interior = interior_basis_max();
        let b_max: [f64; 4] = [1.0, interior, interior, 1.0];
        if old == new {
            return Some(0.0);
        }
        // a coordinate that does not move adds exactly nothing
        let term = |b: f64, d: f64| {
            if d == 0.0 {
                0.0
            } else {
                round_up(b * round_up(d.abs()))
            }
        };
        let (mut su, mut sv) = (0.0_f64, 0.0_f64);
        for ((o, n), b) in old.iter().zip(&new).zip(b_max) {
            su = round_up(su + term(b, n.x - o.x));
            sv = round_up(sv + term(b, n.y - o.y));
        }
        if !(su.is_finite() && sv.is_finite()) {
            return None;
        }
        let (mut lo_u, mut hi_u, mut lo_v, mut hi_v) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for p in old.iter().chain(&new) {
            lo_u = lo_u.min(p.x);
            hi_u = hi_u.max(p.x);
            lo_v = lo_v.min(p.y);
            hi_v = hi_v.max(p.y);
        }
        let (lo_u, hi_u) = (lo_u.max(dom.u_min()), hi_u.min(dom.u_max()));
        let (lo_v, hi_v) = (lo_v.max(dom.v_min()), hi_v.min(dom.v_max()));
        if !(lo_u <= hi_u && lo_v <= hi_v) {
            return None;
        }
        let (lu, lv) = self.lipschitz(Ivl::new(lo_u, hi_u), Ivl::new(lo_v, hi_v))?;
        let bound = round_up(round_up(su * lu) + round_up(sv * lv));
        bound.is_finite().then_some(bound)
    }

    /// Certified upper bound of how far the surface image of a cubic Bezier span moves from
    /// `clamp_dom(old(t))` to `new(t)` when proved within `limit`, or `None` otherwise.
    ///
    /// Uses the single-box [`Self::span_bound`] first; only when that returns a finite bound
    /// above a positive `limit` does it bisect the Bezier pair by outward-rounded de Casteljau
    /// subdivision (explicit stack, bounded split count) so varying surface speeds along the
    /// span (for example near a sphere pole) and domain clamping of `old(t)` tighten the proof.
    fn span_bound_within(
        &self,
        k: &Kernel,
        old: [Point3; 4],
        new: [Point3; 4],
        dom: &Extent2d,
        limit: f64,
    ) -> Result<Option<f64>> {
        let Some(coarse) = self.span_bound(old, new, dom) else {
            return Ok(None);
        };
        if coarse == 0.0 || (coarse.is_finite() && coarse <= limit) {
            return Ok(Some(coarse));
        }
        if limit <= 0.0 || !limit.is_finite() {
            return Ok(None);
        }
        let u_moved = old.iter().zip(&new).any(|(o, n)| o.x != n.x);
        let v_moved = old.iter().zip(&new).any(|(o, n)| o.y != n.y);
        let new_in_dom = new.iter().all(|p| {
            dom.u_min() <= p.x && p.x <= dom.u_max() && dom.v_min() <= p.y && p.y <= dom.v_max()
        });
        let init = (
            old.map(|p| Ivl::from(p.x)),
            old.map(|p| Ivl::from(p.y)),
            new.map(|p| Ivl::from(p.x)),
            new.map(|p| Ivl::from(p.y)),
            0u8,
        );
        let mut stack = vec![init];
        let mut splits = 0usize;
        let mut worst = 0.0_f64;
        while let Some((ou, ov, nu, nv, depth)) = stack.pop() {
            k.check_cancelled(OP)?;
            let clamped_ou = clamp_ivl(hull4(ou), dom.u_min(), dom.u_max());
            let clamped_nu = clamp_ivl(hull4(nu), dom.u_min(), dom.u_max());
            let box_u = clamped_ou.hull(clamped_nu);
            let clamped_ov = clamp_ivl(hull4(ov), dom.v_min(), dom.v_max());
            let clamped_nv = clamp_ivl(hull4(nv), dom.v_min(), dom.v_max());
            let box_v = clamped_ov.hull(clamped_nv);
            let Some((lu, lv)) = self.lipschitz(box_u, box_v) else {
                return Ok(None);
            };
            let du = if u_moved {
                let Some(d) = coord_move_bound(ou, nu, clamped_ou, clamped_nu, new_in_dom) else {
                    return Ok(None);
                };
                d
            } else {
                0.0
            };
            let dv = if v_moved {
                let Some(d) = coord_move_bound(ov, nv, clamped_ov, clamped_nv, new_in_dom) else {
                    return Ok(None);
                };
                d
            } else {
                0.0
            };
            let term_u = if du == 0.0 { 0.0 } else { round_up(du * lu) };
            let term_v = if dv == 0.0 { 0.0 } else { round_up(dv * lv) };
            let piece = if term_u == 0.0 && term_v == 0.0 {
                0.0
            } else {
                round_up(term_u + term_v)
            };
            if piece.is_finite() && piece <= limit {
                worst = worst.max(piece);
                continue;
            }
            if depth >= MAX_SPAN_BOUND_DEPTH || splits >= MAX_SPAN_BOUND_SPLITS {
                return Ok(None);
            }
            splits += 1;
            let (ou_l, ou_r) = split_cubic_ivl(ou);
            let (ov_l, ov_r) = split_cubic_ivl(ov);
            let (nu_l, nu_r) = split_cubic_ivl(nu);
            let (nv_l, nv_r) = split_cubic_ivl(nv);
            stack.push((ou_r, ov_r, nu_r, nv_r, depth + 1));
            stack.push((ou_l, ov_l, nu_l, nv_l, depth + 1));
        }
        Ok(Some(worst))
    }
}

/// Maximum midpoint splits in [`MoveBound::span_bound_within`].
const MAX_SPAN_BOUND_SPLITS: usize = 32;

/// Maximum bisection depth in [`MoveBound::span_bound_within`].
const MAX_SPAN_BOUND_DEPTH: u8 = 10;

/// Outward-rounded midpoint `(a + b) / 2`.
fn ivl_mid(a: Ivl, b: Ivl) -> Ivl {
    (a + b).mul_f64(0.5)
}

/// Outward-rounded de Casteljau midpoint split of a cubic Bezier coordinate.
fn split_cubic_ivl(c: [Ivl; 4]) -> ([Ivl; 4], [Ivl; 4]) {
    let q0 = c[0];
    let q1 = ivl_mid(c[0], c[1]);
    let q2 = ivl_mid(c[1], c[2]);
    let q3 = ivl_mid(c[2], c[3]);
    let r1 = ivl_mid(q1, q2);
    let r2 = ivl_mid(q2, q3);
    let s = ivl_mid(r1, r2);
    ([q0, q1, r1, s], [s, r2, q3, c[3]])
}

/// Hull of four intervals.
fn hull4(c: [Ivl; 4]) -> Ivl {
    c[0].hull(c[1]).hull(c[2]).hull(c[3])
}

/// Monotone clamp of an interval into `[lo, hi]` without panicking on unordered or NaN bounds.
fn clamp_ivl(x: Ivl, lo: f64, hi: f64) -> Ivl {
    let clamp_scalar = |v: f64| {
        if v < lo {
            lo
        } else if v > hi {
            hi
        } else {
            v
        }
    };
    Ivl::new(clamp_scalar(x.lo), clamp_scalar(x.hi))
}

/// Upper bound on `|new(t) - clamp(old(t))|` (or `|new(t) - old(t)|` when `new` is not known to
/// lie inside the domain) for one coordinate of a cubic Bezier sub-span.
fn coord_move_bound(
    old: [Ivl; 4],
    new: [Ivl; 4],
    clamped_old: Ivl,
    clamped_new: Ivl,
    new_in_dom: bool,
) -> Option<f64> {
    let interior = interior_basis_max();
    let b_max: [f64; 4] = [1.0, interior, interior, 1.0];
    let mut sum = 0.0_f64;
    let mut max_d = 0.0_f64;
    for ((&o, &n), b) in old.iter().zip(&new).zip(b_max) {
        let d = if o.lo == o.hi && n.lo == n.hi && o.lo == n.lo {
            0.0
        } else {
            (n - o).mag()
        };
        if !d.is_finite() {
            return None;
        }
        if d > max_d {
            max_d = d;
        }
        if d != 0.0 {
            sum = round_up(sum + round_up(b * d));
        }
    }
    if !(sum.is_finite() && max_d.is_finite()) {
        return None;
    }
    let mut best = sum.min(max_d);
    if new_in_dom {
        let clamped_diff = if clamped_old.lo == clamped_old.hi
            && clamped_new.lo == clamped_new.hi
            && clamped_old.lo == clamped_new.lo
        {
            0.0
        } else {
            (clamped_new - clamped_old).mag()
        };
        if !clamped_diff.is_finite() {
            return None;
        }
        best = best.min(clamped_diff);
    }
    Some(best)
}

/// One parameter axis of a UV point (`x` = u, `y` = v).
#[derive(Clone, Copy)]
pub(super) enum Axis {
    U,
    V,
}

/// A knot can move even if neither handle may be projected.
/// Report that edit to the caller of either boundary fix-up.
pub(super) fn clamp_uv(p: &mut Point3, dom: &Extent2d) -> bool {
    let before = (p.x, p.y);
    p.x = dom.u_interval().clamp_value(p.x);
    p.y = dom.v_interval().clamp_value(p.y);
    (p.x, p.y) != before
}

pub(super) fn coord(p: Point3, axis: Axis) -> f64 {
    match axis {
        Axis::U => p.x,
        Axis::V => p.y,
    }
}

pub(super) fn with_coord(mut p: Point3, axis: Axis, c: f64) -> Point3 {
    match axis {
        Axis::U => p.x = c,
        Axis::V => p.y = c,
    }
    p
}

/// Both legs must travel at least as far along the boundary as across it.
pub(super) fn runs_along([a, knot, b]: [Point3; 3], axis: Axis) -> bool {
    let along = match axis {
        Axis::U => Axis::V,
        Axis::V => Axis::U,
    };
    [a, b].into_iter().all(|p| {
        (coord(p, axis) - coord(knot, axis)).abs()
            <= super::p1::RUNS_ALONG * (coord(p, along) - coord(knot, along)).abs()
    })
}

/// An interior knot point's handle `p` brought within `[lo, hi]` across `axis`, the polygon's
/// tangent at the knot point `k_pt` keeping its direction: a handle past a bound is shortened
/// towards `k_pt` along itself until it is on that bound (moving its coordinate across alone
/// turns the tangent, a corner where the curve was smooth). Its coordinate along stays between
/// the knot point's and its own. A knot point on that bound leaves no shorter handle, and the
/// handle is put on the bound, as an exact boundary contact is flattened. A handle within the
/// bounds, or whose coordinate across is not a number, is returned as it is.
/// The flag says whether a shortening kept its direction. A later
/// projection may deliberately replace the rounded component.
pub(super) fn handle_into(
    p: Point3,
    k_pt: Point3,
    axis: Axis,
    (lo, hi): (f64, f64),
) -> (Point3, bool) {
    let c = coord(p, axis);
    let bound = if c < lo {
        lo
    } else if c > hi {
        hi
    } else {
        return (p, true);
    };
    let kc = coord(k_pt, axis);
    // the fraction of the handle kept: in (0, 1) for a knot point strictly inside
    let s = (bound - kc) / (c - kc);
    let on = with_coord(p, axis, bound);
    let q = if s > 0.0 && s < 1.0 {
        let along = match axis {
            Axis::U => Axis::V,
            Axis::V => Axis::U,
        };
        let (ka, pa) = (coord(k_pt, along), coord(p, along));
        let a = Extent1d::from_min_max(ka, pa).clamp_value(ka + s * (pa - ka));
        with_coord(on, along, a)
    } else {
        on
    };
    (q, kc == bound || same_direction(p, k_pt, q))
}

/// An interior knot point's handle `p` brought into `dom` in both coordinates, its tangent at
/// `k_pt` keeping its direction: [`handle_into`] across u, then across v from that handle (which
/// stays inside u, between it and `k_pt`). A handle outside both is shortened by the smaller of
/// the two fractions, onto the nearer bound; a knot point on a bound the handle is past puts it
/// on that bound, as [`handle_into`] does.
fn handle_into_domain(p: Point3, k_pt: Point3, dom: &Extent2d) -> (Point3, bool) {
    let (lo, hi) = (dom.min(), dom.max());
    let (q, u) = handle_into(p, k_pt, Axis::U, (lo.x, hi.x));
    let (r, v) = handle_into(q, k_pt, Axis::V, (lo.y, hi.y));
    (r, u && v)
}

/// [`super::p1::fix_boundary_curves`] with every move bounded as the module docs say;
/// `knots` are the breakpoints (one per knot point of the polygon). Returns whether a
/// boundary adjustment was made (set where upstream sets it).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a polygon of `3k` points (as
/// [`super::p1::fix_boundary_curves`]) or a breakpoint count other than its knot points';
/// [`IntersectFailure::UvPolygonNotInDomain`] if neither repair nor the trace
/// itself can preserve the shape inside the domain, [`IntersectFailure::MoveNotProved`]
/// when a required repair exceeds the budget or lacks a displacement proof.
/// These refusals and invalid numeric inputs set [`MoveBound::refused`].
/// [`SolidError::Cancelled`] when the kernel's cancel token fires (polled between spans and
/// before each enclosure).
pub fn fix_boundary_curves_bounded(
    k: &Kernel,
    ctrl_poly: &mut [Point3],
    knots: &[f64],
    uv_domain: &Extent2d,
    uv_tol_x: f64,
    uv_tol_y: f64,
    bound: &MoveBound,
) -> Result<bool> {
    let num_pts = ctrl_poly.len();
    if num_pts < 4 {
        return Ok(false);
    }
    let num_spans = num_pts / 3;
    if 3 * num_spans >= num_pts {
        return Err(SolidError::invalid_input(
            OP,
            "control polygon of 3k points reads past its end",
        ));
    }
    if knots.len() != num_spans + 1 {
        return Err(SolidError::invalid_input(
            OP,
            "a breakpoint count other than the polygon's knot points",
        ));
    }
    let refuse = |cause: IntersectFailure| {
        bound.refused.set(true);
        SolidError::intersect(OP, cause)
    };
    let (dlo, dhi) = (uv_domain.min(), uv_domain.max());
    if !(dlo.x <= dhi.x && dlo.y <= dhi.y) {
        // the caller's domain (rule 9)
        return Err(refuse(IntersectFailure::EmptyDomain));
    }
    if ctrl_poly
        .iter()
        .any(|p| !(p.x.is_finite() && p.y.is_finite()))
    {
        // the caller's polygon (rule 9)
        return Err(refuse(IntersectFailure::NotFinite));
    }
    let bad = || SolidError::invalid_input(OP, "control point index");
    let (lo, hi) = (uv_domain.min(), uv_domain.max());
    let traced = ctrl_poly.to_vec();

    // 0. The shared boundary fix-up, kept where every span it moved is proved within the budget, or
    // proved at all where the trace already left the tolerance (a negative budget), and it
    // does not flatten a strictly monotone in-domain crossing at an interior knot into an
    // S-bend; the largest of those bounds is counted (module docs). `valid_repair` proves
    // every span of it inside, not only those about a crossing the guards kept.
    let mut upstream = traced.clone();
    let proposal = propose_boundary_curves(&mut upstream, &traced, uv_domain, uv_tol_x, uv_tol_y)?;
    let limit = if bound.proved_span.get() {
        bound.budget.max(0.0)
    } else if bound.budget < 0.0 {
        f64::INFINITY
    } else {
        bound.budget
    };
    let uv_tol = (uv_tol_x, uv_tol_y);
    let valid = |candidate: &[Point3]| valid_repair(Some(k), &traced, candidate, uv_domain, uv_tol);
    let proposal_valid = match proposal {
        Some(edited) if valid(&upstream)? => {
            if let Some(spent) = polygon_bound(k, bound, &traced, &upstream, uv_domain, limit)? {
                copy_polygon(ctrl_poly, &upstream)?;
                bound.spent.set(bound.spent.get().max(spent));
                return Ok(edited.changed);
            }
            true
        }
        _ => false,
    };

    // Reuse the rejected proposal's storage. No partial edits may escape
    // on refusal or cancellation, even when the caller retries in place.
    let output = ctrl_poly;
    copy_polygon(&mut upstream, &traced)?;
    let ctrl_poly = upstream.as_mut_slice();
    let mut changed = false;

    // 1. upstream's knot snaps and end clamps
    for ii in 0..=num_spans {
        let this_pt = 3 * ii;
        let point = ctrl_poly.get_mut(this_pt).ok_or_else(bad)?;
        changed |= clamp_uv(point, uv_domain);
        let knot = *point;
        if ii == 0 || ii == num_spans {
            let n = if ii == 0 { this_pt + 1 } else { this_pt - 1 };
            let next = ctrl_poly.get_mut(n).ok_or_else(bad)?;
            if knot.x < lo.x + uv_tol_x || knot.x > hi.x - uv_tol_x {
                next.x = uv_domain.u_interval().clamp_value(next.x);
                changed = true;
            }
            if knot.y < lo.y + uv_tol_y || knot.y > hi.y - uv_tol_y {
                next.y = uv_domain.v_interval().clamp_value(next.y);
                changed = true;
            }
        }
    }

    // 2.-4. the interior knot points on a boundary
    for ii in 1..num_spans {
        let knot = *ctrl_poly.get(3 * ii).ok_or_else(bad)?;
        let (h_prev, h_next) = match (knots.get(ii - 1), knots.get(ii), knots.get(ii + 1)) {
            (Some(a), Some(b), Some(c)) => (b - a, c - b),
            _ => return Err(bad()),
        };
        for (axis, l, h, tol) in [
            (Axis::U, lo.x, hi.x, uv_tol_x),
            (Axis::V, lo.y, hi.y, uv_tol_y),
        ] {
            let kc = coord(knot, axis);
            if !(kc < l + tol || kc > h - tol) {
                continue;
            }
            // upstream sets the flag whenever the knot is on a boundary
            changed = true;
            fix_interior(
                k,
                ctrl_poly,
                &traced,
                ii,
                axis,
                (l, h),
                (h_prev, h_next),
                uv_domain,
                (uv_tol_x, uv_tol_y),
                bound,
            )?;
        }
    }

    // 5. every control point into the domain: an interior knot point's handles shortened
    // towards it, so its tangent keeps its direction ([`handle_into_domain`]), then every point
    // clamped
    let mut preserves = true;
    for ii in 1..num_spans {
        let k_pt = *ctrl_poly.get(3 * ii).ok_or_else(bad)?;
        for j in [3 * ii - 1, 3 * ii + 1] {
            let p = ctrl_poly.get_mut(j).ok_or_else(bad)?;
            let (q, kept) = handle_into_domain(*p, k_pt, uv_domain);
            preserves &= kept;
            if q != *p {
                *p = q;
                changed = true;
            }
        }
    }
    for p in ctrl_poly.iter_mut() {
        changed |= clamp_uv(p, uv_domain);
    }

    // 6. the total move of every span, against the traced polygon
    let repair_valid =
        preserves && check_flattenings(ctrl_poly, &traced, uv_domain, uv_tol) && valid(ctrl_poly)?;
    if repair_valid {
        if let Some(spent) = polygon_bound(k, bound, &traced, ctrl_poly, uv_domain, bound.budget)? {
            copy_polygon(output, ctrl_poly)?;
            bound.spent.set(bound.spent.get().max(spent));
            return Ok(changed);
        }
    }
    // A valid proposal that needs a projection or an end clamp
    // must pass the movement proof. A steep crossing can stay as traced.
    if (!proposal_valid || proposal.is_some_and(|p| !p.required))
        && polygon_inside(Some(k), &traced, uv_domain)?
    {
        return Ok(false);
    }
    // If either curve was geometrically usable, the reason for
    // refusing it was the movement proof, even if the other failed.
    Err(refuse(if proposal_valid || repair_valid {
        IntersectFailure::MoveNotProved {
            budget: bound.budget,
        }
    } else {
        IntersectFailure::UvPolygonNotInDomain
    }))
}

/// The hull usually decides. A curve can also touch the boundary
/// between knots with both inner controls outside the domain.
fn coordinate_inside(points: [f64; 4], lo: f64, hi: f64) -> bool {
    use crate::surface::bspline_coincide::cubic_at_least;
    points.iter().all(|v| v.is_finite())
        && cubic_at_least(points, lo)
        && cubic_at_least(points.map(|v| -v), -hi)
}

/// A short handle can lose a component when added to a much larger knot
/// coordinate. Compare the stored directions, even for subnormal lengths.
fn same_direction(before: Point3, knot: Point3, after: Point3) -> bool {
    use crate::math::{det, EFF_ZERO_RAD};
    let angle = |p: Point3| det::atan2(p.y - knot.y, p.x - knot.x);
    let turn = (angle(before) - angle(after)).abs();
    turn.min(core::f64::consts::TAU - turn) < EFF_ZERO_RAD
}

/// Check both ends of every stored cubic, including a one-span trim.
/// A clamp can change the terminal tangent even when the next pole stays put.
pub(super) fn valid_repair(
    k: Option<&Kernel>,
    before: &[Point3],
    after: &[Point3],
    dom: &Extent2d,
    uv_tol: (f64, f64),
) -> Result<bool> {
    let spans = after.len() / 3;
    for i in 0..spans {
        let (Some([a, b, c, d]), Some([p, q, r, s])) = (span_of(before, i), span_of(after, i))
        else {
            return Ok(false);
        };
        if invalid_end([a, b, c], [p, q, r], i == 0, dom, uv_tol)
            || invalid_end([d, c, b], [s, r, q], i + 1 == spans, dom, uv_tol)
        {
            return Ok(false);
        }
    }
    polygon_inside(k, after, dom)
}

/// The traced polygon with every handle outside `dom` put on the boundary, `None` where that
/// could move a span by more than `uv_tol` in either parameter, or a knot point is outside.
///
/// A trace that leaves a boundary along it can put a handle a hair past the boundary while the
/// next knot point is already further inside than the tolerance, so no fix-up at a knot point
/// on the boundary sees it (#37891: 7e-9 mm on a cylinder's wall, the curve 1e-9 mm outside).
/// At a smooth interior knot point the handle opposite turns with the moved one, so the curve
/// stays smooth there.
///
/// A cubic whose two handles move by `m1` and `m2` in a parameter moves by at most
/// `4/9 (m1 + m2)` in it, the largest value of either handle's weight being `4/9`.
pub(super) fn nudged_inside(
    traced: &[Point3],
    dom: &Extent2d,
    uv_tol: (f64, f64),
) -> Option<Vec<Point3>> {
    use crate::math::det;
    let mut out = traced.to_vec();
    for (i, &p) in traced.iter().enumerate() {
        let mut q = p;
        if !clamp_uv(&mut q, dom) {
            continue;
        }
        // the knot point the handle belongs to, and the handle on its other side
        let (knot, opposite) = match i % 3 {
            1 => (i - 1, i.checked_sub(2)),
            2 => (i + 1, Some(i + 2)),
            _ => return None,
        };
        *out.get_mut(i)? = q;
        let k_pt = *traced.get(knot)?;
        let Some((j, o)) = opposite.and_then(|j| Some((j, *traced.get(j)?))) else {
            continue;
        };
        let (dx, dy) = (k_pt.x - p.x, k_pt.y - p.y);
        let ahead = Point3::new(k_pt.x + dx, k_pt.y + dy, 0.0);
        let len = det::hypot(dx, dy);
        if len > 0.0 && same_direction(o, k_pt, ahead) {
            let ratio = det::hypot(o.x - k_pt.x, o.y - k_pt.y) / len;
            let turned = out.get_mut(j)?;
            turned.x += ratio * (p.x - q.x);
            turned.y += ratio * (p.y - q.y);
        }
    }
    let within = |axis, tol: f64| {
        (0..traced.len() / 3).all(|s| {
            let (Some([_, a, b, _]), Some([_, p, q, _])) = (span_of(traced, s), span_of(&out, s))
            else {
                return false;
            };
            let moved = |x, y| (coord(x, axis) - coord(y, axis)).abs();
            4.0 / 9.0 * (moved(a, p) + moved(b, q)) <= tol
        })
    };
    (within(Axis::U, uv_tol.0) && within(Axis::V, uv_tol.1)).then_some(out)
}

/// Prove the curve is inside, even if its control polygon is not.
pub(super) fn span_inside(span: [Point3; 4], dom: &Extent2d) -> bool {
    let (lo, hi) = (dom.min(), dom.max());
    coordinate_inside(span.map(|p| p.x), lo.x, hi.x)
        && coordinate_inside(span.map(|p| p.y), lo.y, hi.y)
}

/// Prove all traced spans before undoing a domain-breaking repair.
pub(in crate::intersect) fn polygon_inside(
    k: Option<&Kernel>,
    polygon: &[Point3],
    dom: &Extent2d,
) -> Result<bool> {
    for i in 0..polygon.len() / 3 {
        if let Some(k) = k {
            k.check_cancelled(OP)?;
        }
        if !span_of(polygon, i).is_some_and(|s| span_inside(s, dom)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The largest bound of a span's move from `traced` to `moved`, `None` where a span that
/// moved is not proved within `limit` (a span that did not move needs nothing
/// certified, whatever the limit). Polls the cancel token before each span's enclosure.
fn polygon_bound(
    k: &Kernel,
    bound: &MoveBound,
    traced: &[Point3],
    moved: &[Point3],
    dom: &Extent2d,
    limit: f64,
) -> Result<Option<f64>> {
    let mut spent = 0.0_f64;
    for s in 0..traced.len() / 3 {
        k.check_cancelled(OP)?;
        let (Some(old), Some(new)) = (span_of(traced, s), span_of(moved, s)) else {
            return Err(SolidError::invalid_input(OP, "control point index"));
        };
        match bound.span_bound_within(k, old, new, dom, limit)? {
            Some(b) => spent = spent.max(b),
            None => return Ok(None),
        }
    }
    Ok(Some(spent))
}

/// Whether projecting the handles onto the line through the knot
/// would reverse the tangent or bend a crossing into a cusp-scale curve.
///
/// Keep the displacement estimate `3 d² / (2 |kc - a|)` for a handle at `a` moved across
/// to the knot at `kc`. Also check the bend left at the knot. In a cubic `[_, p, a, k]`
/// after flattening, the tangent runs along the boundary at speed `3 d`, and the second
/// derivative across it is `6 (p - kc)`. The radius there is `3 d² / (2 |p - kc|)`, half
/// the estimate on a straight crossing. Here `d` is the handle's length along the boundary.
/// Compare both radii with the same fraction of the domain extent as before.
///
/// The neighbours are judged as they are kept where they are not flattened: brought into the
/// domain in both coordinates along themselves ([`handle_into_domain`]). Judged as given, a
/// neighbour outside the domain would fail the in-domain test and be flattened, its tangent
/// lost (at a corner, one the other axis' pass shortened onto its own bound only is still
/// outside this one).
///
/// Test #13 measures that radius on the surface, not in (u, v): a move across of `c` is
/// `L_across c` there and a step along of `d` is `L_along d` (`L` the parameter's speed), so
/// the induced radius is `L_along^2 / L_across` times the one in (u, v) and the cusp scale
/// `L_along` times. Where the surface is faster across the knot's coordinate than along it the
/// (u, v) estimate overstates the radius by `L_across / L_along`, which the drop's UV
/// tolerances give: `uv_tol = approx_tol_3d / (L + 1)` per parameter, so `ratio` is
/// `uv_tol_along / uv_tol_across`. The cusp scale is widened by that ratio only on a strongly
/// uneven surface ([`uneven_widening`]); everywhere else the (u, v) estimate stands as upstream.
///
/// On such a surface a knot where one side already lies on the knot's coordinate (`a == kc` or
/// `b == kc`: a span that arrives along the boundary, its tangent across zeroed by
/// [`super::p1::DropPt::fix_boundary_tangents`]) and the other side crosses away from it does
/// not turn back either: that is the corner the drop puts on a C0 knot line of the surface,
/// where the span leaving the line takes the other side's tangent. Only the crossing side can
/// then induce the radius.
pub(super) fn flattening_would_cusp(
    [prev, left, k_pt, right, next]: [Point3; 5],
    axis: Axis,
    dom: &Extent2d,
    (uv_tol_x, uv_tol_y): (f64, f64),
) -> bool {
    // A handle directly across the boundary loses its entire
    // tangent when projected, even if the other leg points forward.
    if [left, right]
        .into_iter()
        .any(|h| collapses_leg(h, k_pt, axis, coord(k_pt, axis)))
    {
        return true;
    }
    let [a_pt, b_pt] = [left, right].map(|p| handle_into_domain(p, k_pt, dom).0);
    let (lo, hi) = (dom.min(), dom.max());
    let (l, h, along_axis) = match axis {
        Axis::U => (lo.x, hi.x, Axis::V),
        Axis::V => (lo.y, hi.y, Axis::U),
    };
    // Flattening leaves only the along-boundary component of each
    // tangent. If both handles lie on the same side of the knot, those
    // tangents would point in opposite directions, even at an exact contact.
    let [start, at, end] = [left, k_pt, right].map(|p| coord(p, along_axis));
    if at < start.min(end) || at > start.max(end) {
        return true;
    }
    let Some(scale) = cusp_scale(axis, dom, (uv_tol_x, uv_tol_y)) else {
        return false;
    };
    let (a, kc, b) = (coord(a_pt, axis), coord(k_pt, axis), coord(b_pt, axis));
    let widen = match axis {
        Axis::U => uneven_widening(uv_tol_y, uv_tol_x),
        Axis::V => uneven_widening(uv_tol_x, uv_tol_y),
    };
    // A flat side (`a == kc` or `b == kc`) counts as not turning back only on a strongly
    // uneven surface (the corner below); elsewhere the crossing must be strict, as upstream.
    let turn = (kc - a) * (b - kc);
    let not_turning_back = if widen.is_some() {
        turn >= 0.0
    } else {
        turn > 0.0
    };
    let monotone_in_domain =
        l < kc && kc < h && l <= a && a <= h && l <= b && b <= h && not_turning_back;
    if !monotone_in_domain {
        return false;
    }
    let along = |p| coord(k_pt, along_axis) - coord(p, along_axis);
    let tight = |d: f64, c: f64| bends_tightly(d, kc - c, scale);
    // The estimate compares with keeping the clipped handles. The proposed flat
    // span uses the original along coordinate. Only judge ends that would move.
    let bends =
        |handle, other| coord(handle, axis) != kc && tight(along(handle), coord(other, axis));
    tight(along(a_pt), a) || tight(along(b_pt), b) || bends(left, prev) || bends(right, next)
}

/// The radius under which [`flattening_would_cusp`] counts a bend across `axis` as a cusp:
/// `1e-4` of the domain's extent along the boundary, widened on a strongly uneven surface
/// ([`uneven_widening`]); `None` where that extent is not finite and positive.
fn cusp_scale(axis: Axis, dom: &Extent2d, (uv_tol_x, uv_tol_y): (f64, f64)) -> Option<f64> {
    let (lo, hi) = (dom.min(), dom.max());
    let (along_dom, widen) = match axis {
        Axis::U => (hi.y - lo.y, uneven_widening(uv_tol_y, uv_tol_x)),
        Axis::V => (hi.x - lo.x, uneven_widening(uv_tol_x, uv_tol_y)),
    };
    let scale = along_dom * 1e-4 * widen.unwrap_or(1.0);
    (along_dom.is_finite() && along_dom > 0.0).then_some(scale)
}

/// Whether a cubic leaving a knot along the boundary by `d`, its next control point `offset`
/// across from the knot, bends there with a radius `3 d² / (2 |offset|)` under `scale`.
fn bends_tightly(d: f64, offset: f64, scale: f64) -> bool {
    3.0 * d * d < 2.0 * offset.abs() * scale
}

/// Whether moving a handle of a knot point across `axis` to `c` shrinks a leg that has a
/// length to nothing: its span would have no derivative at `k_pt`, a turn [`turns_more`]
/// cannot compare.
fn collapses_leg(handle: Point3, k_pt: Point3, axis: Axis, c: f64) -> bool {
    let moved = with_coord(handle, axis, c);
    (moved.x, moved.y) == (k_pt.x, k_pt.y) && (handle.x, handle.y) != (k_pt.x, k_pt.y)
}

/// A cubic leaves its end along d = B - A. Its radius there is
/// 3 |d|² / (2 h), where h is C's distance from that tangent line.
/// Measure one leg in the existing U and V cusp scales so that the
/// axis-aligned cases reduce to the same test as `bends_tightly`.
/// Return the cusp scale divided by the end radius. Values above one
/// indicate tight bends. A stationary end is checked separately.
fn end_bend([a, b, c]: [Point3; 3], dom: &Extent2d, uv_tol: (f64, f64)) -> f64 {
    use crate::math::det;
    let scaled = |axis, d: f64| {
        if d == 0. {
            0.
        } else {
            cusp_scale(axis, dom, uv_tol).map_or(f64::INFINITY, |s| d / s)
        }
    };
    let (x, y) = (b.x - a.x, b.y - a.y);
    let len = det::hypot(x, y);
    if len == 0. {
        return 0.;
    }
    let height = ((x / len) * (c.y - a.y) - (y / len) * (c.x - a.x)).abs();
    (height / len) / (1.5 * det::hypot(scaled(Axis::V, x), scaled(Axis::U, y)))
}

/// Reject a lost tangent or a new tight bend. With `guard_tightening`,
/// compare already-tight bends against the whole traced leg as well.
fn invalid_end(
    before: [Point3; 3],
    after: [Point3; 3],
    guard_tightening: bool,
    dom: &Extent2d,
    uv_tol: (f64, f64),
) -> bool {
    if before == after {
        return false;
    }
    let [a, b, _] = after;
    if (b.x, b.y) == (a.x, a.y) {
        return (before[0].x, before[0].y) != (before[1].x, before[1].y);
    }
    let bend = |points| end_bend(points, dom, uv_tol);
    let next = bend(after);
    if next <= 1.0 {
        return false;
    }
    // Clipping or flattening the tangent alone can cross the limit.
    // Terminal clamps and shorter spacing edits must also avoid
    // tightening a bend that was already below the radius limit.
    let traced = bend(before);
    if guard_tightening || traced <= 1.0 {
        return next > traced;
    }
    // Interior crossings may already bend tightly. Keep the traced
    // direction through the knot and isolate the far pole's effect.
    let prior = bend([a, b, before[2]]);
    next > prior && (a.x == b.x || a.y == b.y || prior <= 1.0)
}

/// The next knot can move the far handle of a span we just flattened.
/// Check the resulting polygon against the crossing we would keep. Restoring
/// the traced handles can affect only the adjacent knots. Step back one to
/// recheck the preceding span. Each restoration removes one flattening.
/// Returns false if the clipped crossing cannot keep its direction.
pub(super) fn check_flattenings(
    polygon: &mut [Point3],
    traced: &[Point3],
    dom: &Extent2d,
    uv_tol: (f64, f64),
) -> bool {
    let mut i = 3;
    while let Some([prev, left, knot, right, next]) = polygon.get_mut(i - 2..=i + 2) {
        let Some([a, _, b]) = traced.get(i - 1..=i + 1) else {
            break;
        };
        let [(a, kept_a), (b, kept_b)] = [*a, *b].map(|p| handle_into_domain(p, *knot, dom));
        let unsafe_flat = |axis| {
            let c = coord(*knot, axis);
            coord(*left, axis) == c
                && coord(*right, axis) == c
                && (coord(a, axis) != c || coord(b, axis) != c)
                && flattening_would_cusp(
                    [
                        *prev,
                        with_coord(*left, axis, coord(a, axis)),
                        *knot,
                        with_coord(*right, axis, coord(b, axis)),
                        *next,
                    ],
                    axis,
                    dom,
                    uv_tol,
                )
        };
        if unsafe_flat(Axis::U) || unsafe_flat(Axis::V) {
            if !kept_a || !kept_b {
                return false;
            }
            *left = a;
            *right = b;
            i = (i - 3).max(3);
        } else {
            i += 3;
        }
    }
    true
}

/// Least `uv_tol_along / uv_tol_across` at which the boundary fix-ups measure their cusp guard
/// on the surface instead of in (u, v). The drop's UV tolerances are `approx_tol_3d / (L + 1)`
/// per parameter (`L` its speed), so the ratio is how much faster the surface is across a
/// boundary than along it. Below this the (u, v) estimate is close enough and ordinary drops
/// keep upstream's flattening exactly; T-5017's shell faces run at 24.
pub(super) const UNEVEN_SURFACE_RATIO: f64 = 4.0;

/// The factor a boundary fix-up widens its cusp scale by, `tol_along / tol_across`, when that
/// reaches [`UNEVEN_SURFACE_RATIO`]; `None` (keep the (u, v) estimate) otherwise.
pub(super) fn uneven_widening(tol_along: f64, tol_across: f64) -> Option<f64> {
    let ratio = tol_along / tol_across;
    (ratio.is_finite() && ratio >= UNEVEN_SURFACE_RATIO).then_some(ratio)
}

/// The four control points of span `s`.
fn span_of(poly: &[Point3], s: usize) -> Option<[Point3; 4]> {
    match poly.get(3 * s..3 * s + 4) {
        Some(&[a, b, c, d]) => Some([a, b, c, d]),
        _ => None,
    }
}

/// The turn of the UV polygon through the knot point `k_pt`, from its leg `a_pt -> k_pt`
/// to its leg `k_pt -> b_pt`, as `(|cross|, dot)` of the two legs: the turn's sine and
/// cosine times the legs' lengths. A leg of no length gives `(0, 0)`.
fn turn_through(a_pt: Point3, k_pt: Point3, b_pt: Point3) -> (f64, f64) {
    let (ax, ay) = (k_pt.x - a_pt.x, k_pt.y - a_pt.y);
    let (bx, by) = (b_pt.x - k_pt.x, b_pt.y - k_pt.y);
    ((ax * by - ay * bx).abs(), ax * bx + ay * by)
}

/// Whether the turn `new` is a larger angle than the turn `old` (each as
/// [`turn_through`] gives it, an angle in `[0, pi]`): the sign of the sine of their
/// difference, `sin(new) cos(old) - cos(new) sin(old)`, which the legs' lengths scale by
/// a positive number. A turn with a leg of no length is no larger and no smaller.
fn turns_more(new: (f64, f64), old: (f64, f64)) -> bool {
    new.0 * old.1 - new.1 * old.0 > 0.0
}

/// The moves of the neighbours of interior knot point `ii` across one boundary (module
/// docs, steps 2 to 4), each tried against the span as traced (`traced`).
#[allow(clippy::too_many_arguments)] // one knot's geometry, the domain and the bound
fn fix_interior(
    k: &Kernel,
    ctrl_poly: &mut [Point3],
    traced: &[Point3],
    ii: usize,
    axis: Axis,
    (l, h): (f64, f64),
    (h_prev, h_next): (f64, f64),
    dom: &Extent2d,
    uv_tol: (f64, f64),
    bound: &MoveBound,
) -> Result<()> {
    let bad = || SolidError::invalid_input(OP, "control point index");
    let this_pt = 3 * ii;
    let (Some(prev_span), Some(next_span)) = (span_of(ctrl_poly, ii - 1), span_of(ctrl_poly, ii))
    else {
        return Err(bad());
    };
    let (Some(old_prev), Some(old_next)) = (span_of(traced, ii - 1), span_of(traced, ii)) else {
        return Err(bad());
    };
    let [k_prev, p_prev, a_pt, k_pt] = prev_span;
    let [_, b_pt, p_next, k_next] = next_span;
    let (kc, a, b) = (coord(k_pt, axis), coord(a_pt, axis), coord(b_pt, axis));
    let set = |poly: &mut [Point3], i: usize, c: f64| -> Result<()> {
        let p = poly.get_mut(i).ok_or_else(bad)?;
        *p = with_coord(*p, axis, c);
        Ok(())
    };
    // the bound of a span moved to `new`, if it fits (the cancel token polled first)
    let fits = |old: [Point3; 4], new: [Point3; 4]| -> Result<Option<f64>> {
        k.check_cancelled(OP)?;
        bound.span_bound_within(k, old, new, dom, bound.budget)
    };
    let with = |span: [Point3; 4], j: usize, c: f64| {
        let mut out = span;
        if let Some(p) = out.get_mut(j) {
            *p = with_coord(*p, axis, c);
        }
        out
    };

    // Apply step 5 to the far handle before choosing a handle edit.
    // Interior handles shorten towards their knot before the clamp.
    let bends = |[start, outer, inner, join]: [Point3; 4],
                 [far, handle, moved]: [Point3; 3],
                 terminal: bool| {
        let handle = if terminal {
            handle
        } else {
            handle_into_domain(handle, far, dom).0
        };
        let clipped = Point3::new(
            dom.u_interval().clamp_value(handle.x),
            dom.v_interval().clamp_value(handle.y),
            handle.z,
        );
        // A spacing edit can restore a shallow arrival that already
        // bends tightly. Only the across coordinate changes.
        let shorter =
            (coord(moved, axis) - kc).abs() < (coord(inner, axis) - coord(join, axis)).abs();
        invalid_end(
            [join, inner, outer],
            [k_pt, moved, clipped],
            shorter,
            dom,
            uv_tol,
        ) || invalid_end(
            [start, outer, inner],
            [far, clipped, moved],
            terminal,
            dom,
            uv_tol,
        )
    };
    // 2. upstream's move: both neighbours onto the knot's coordinate, except where doing so
    // would bend a strictly monotone in-domain crossing into a cusp-scale curve
    let cusp = flattening_would_cusp([p_prev, a_pt, k_pt, b_pt, p_next], axis, dom, uv_tol);
    // Just inside the boundary one handle can already run parallel
    // to it. Flattening the other can introduce a cusp. In that case
    // continue the crossing tangent with the knot spacing instead.
    // A knot on the boundary still needs both handles on its line.
    let one_parallel = (a == kc) != (b == kc);
    let would_bend = one_parallel
        && kc > l
        && kc < h
        && (bends(
            old_prev,
            [k_prev, p_prev, with_coord(a_pt, axis, kc)],
            ii == 1,
        ) || bends(
            [old_next[3], old_next[2], old_next[1], old_next[0]],
            [k_next, p_next, with_coord(b_pt, axis, kc)],
            ii + 1 == ctrl_poly.len() / 3,
        ));
    if !cusp && !would_bend && (kc == l || kc == h || runs_along([a_pt, k_pt, b_pt], axis)) {
        let flat_a = fits(old_prev, with(prev_span, 2, kc))?;
        let flat_b = fits(old_next, with(next_span, 1, kc))?;
        if flat_a.is_some() && flat_b.is_some() {
            set(ctrl_poly, this_pt - 1, kc)?;
            set(ctrl_poly, this_pt + 1, kc)?;
            return Ok(());
        }
    }

    // A cusp with one side on the knot's coordinate is a corner: a span along the boundary
    // meets one crossing away from it. Collinear through the knot would put the crossing side
    // on the coordinate (step 2's flattening) or tilt the side along the boundary onto the
    // crossing's slope, so the corner stays as traced.
    let uneven = match axis {
        Axis::U => uneven_widening(uv_tol.1, uv_tol.0),
        Axis::V => uneven_widening(uv_tol.0, uv_tol.1),
    }
    .is_some();
    if cusp && uneven && (a == kc || b == kc) {
        return Ok(());
    }

    // 3. collinear through the knot again, C1 with the knots' spacing
    if !(h_prev > 0.0 && h_next > 0.0 && h_prev.is_finite() && h_next.is_finite()) {
        return Ok(());
    }
    // Changing only the across coordinate cannot align two legs that
    // reverse along the boundary. Keep the traced direction in that case.
    let along = match axis {
        Axis::U => Axis::V,
        Axis::V => Axis::U,
    };
    let [u, knot, v] = [a_pt, k_pt, b_pt].map(|p| coord(p, along));
    if knot < u.min(v) || knot > u.max(v) {
        return Ok(());
    }
    let inside = |c: f64| c.is_finite() && l <= c && c <= h;
    let new_b = kc + (kc - a) * (h_next / h_prev);
    let new_a = kc - (b - kc) * (h_prev / h_next);
    // the spacing is the polygon's own only where it is C1 at the knot: a move that would
    // make it turn more through the knot than it does is not one towards collinearity; nor
    // may a move leave a span no derivative at the knot or introduce a cusp at either end
    let now = turn_through(a_pt, k_pt, b_pt);
    let move_b = if inside(new_b)
        && inside(a)
        && !turns_more(turn_through(a_pt, k_pt, with_coord(b_pt, axis, new_b)), now)
        && !collapses_leg(b_pt, k_pt, axis, new_b)
        && !bends(
            [old_next[3], old_next[2], old_next[1], old_next[0]],
            [k_next, p_next, with_coord(b_pt, axis, new_b)],
            ii + 1 == ctrl_poly.len() / 3,
        ) {
        fits(old_next, with(next_span, 1, new_b))?
    } else {
        None
    };
    let move_a = if inside(new_a)
        && inside(b)
        && !turns_more(turn_through(with_coord(a_pt, axis, new_a), k_pt, b_pt), now)
        && !collapses_leg(a_pt, k_pt, axis, new_a)
        && !bends(
            old_prev,
            [k_prev, p_prev, with_coord(a_pt, axis, new_a)],
            ii == 1,
        ) {
        fits(old_prev, with(prev_span, 2, new_a))?
    } else {
        None
    };
    match (move_a, move_b) {
        (Some(ca), Some(cb)) if ca < cb => {
            set(ctrl_poly, this_pt - 1, new_a)?;
        }
        (_, Some(_)) => set(ctrl_poly, this_pt + 1, new_b)?,
        (Some(_), None) => set(ctrl_poly, this_pt - 1, new_a)?,
        // 4. nothing fits: no move for the collinearity
        (None, None) => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::p1::fix_boundary_curves;
    use super::*;
    use crate::math::det;
    use crate::nurbs::b_spline_surface::p1::BSplineSurface;
    use crate::nurbs::math::CPoint;

    #[test]
    fn copying_a_different_number_of_controls_leaves_the_polygon_intact() {
        let p = Point3::new(1., 2., 0.);
        let mut output = [Point3::ZERO; 4];
        for n in [3, 5] {
            let error = copy_polygon(&mut output, &vec![p; n]).unwrap_err();
            assert!(matches!(
                error.intersect_failure(),
                Some(IntersectFailure::PointCountNotTaken { given }) if *given == n
            ));
            assert_eq!(output, [Point3::ZERO; 4]);
        }
        copy_polygon(&mut output, &[p; 4]).unwrap();
        assert_eq!(output, [p; 4]);
    }

    /// The plane `S(u, v) = (su u, sv v, 0)` over `[0, 1]^2` as a bilinear B-spline: its
    /// partials are `(su, 0, 0)` and `(0, sv, 0)` everywhere.
    fn plane(su: f64, sv: f64, budget: f64) -> MoveBound {
        let pw = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, 1.0),
                CPoint::new(0.0, sv, 0.0, 1.0),
            ],
            vec![
                CPoint::new(su, 0.0, 0.0, 1.0),
                CPoint::new(su, sv, 0.0, 1.0),
            ],
        ];
        let s =
            BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &pw, &[0., 0., 1., 1.], &[0., 0., 1., 1.])
                .expect("plane");
        MoveBound::of(&Kernel::default(), &Surface::from(s), budget).expect("bound")
    }

    const DOM: Extent2d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);

    /// A two-span polygon whose middle knot is at `knot`, with neighbours `a` and `b`,
    /// mapped to a side of the domain: `side` 0..4 is v = 0, v = 1, u = 0, u = 1, the
    /// polygon given for v = 0 (`x` along, `y` across).
    fn poly(side: usize, a: (f64, f64), knot: (f64, f64), b: (f64, f64)) -> Vec<Point3> {
        let pts = [(0.1, 0.3), (0.2, 0.2), a, knot, b, (0.8, 0.2), (0.9, 0.3)];
        pts.iter().map(|&(x, y)| map(side, x, y)).collect()
    }

    fn map(side: usize, x: f64, y: f64) -> Point3 {
        match side {
            0 => Point3::new(x, y, 0.0),
            1 => Point3::new(x, 1.0 - y, 0.0),
            2 => Point3::new(y, x, 0.0),
            _ => Point3::new(1.0 - y, x, 0.0),
        }
    }

    /// `(along, across)` of a mapped point.
    fn unmap(side: usize, p: Point3) -> (f64, f64) {
        match side {
            0 => (p.x, p.y),
            1 => (p.x, 1.0 - p.y),
            2 => (p.y, p.x),
            _ => (p.y, 1.0 - p.x),
        }
    }

    const TOL: f64 = 1e-6;

    fn bounded(p: &mut [Point3], knots: &[f64], dom: &Extent2d, b: &MoveBound) -> Result<bool> {
        fix_boundary_curves_bounded(&Kernel::default(), p, knots, dom, TOL, TOL, b)
    }

    fn fix(p: &mut [Point3], knots: &[f64], b: &MoveBound) -> bool {
        bounded(p, knots, &DOM, b).expect("fix")
    }

    /// A curve along the boundary (neighbours a little off it) is flattened onto it as
    /// upstream flattens it: an exact isoline, on every side.
    /// The start of a drop on a cylinder's wall (#37891), and the same with the handle further
    /// out than the tolerance allows.
    #[test]
    fn a_handle_a_hair_outside_beside_a_knot_point_inside_is_put_on_the_boundary() {
        let dom = Extent2d::from_bounds(0.0, 0.0, 95.0, 18.028);
        let start = |over: f64| {
            let (knot, step) = ((64.17005613604232, 18.028 - 2.178e-8), 0.00527321668);
            let handle = 18.028 + over;
            vec![
                Point3::new(64.1858237201453, 18.028, 0.0),
                Point3::new(64.18058465811438, 18.028, 0.0),
                Point3::new(knot.0 + step, handle, 0.0),
                Point3::new(knot.0, knot.1, 0.0),
                Point3::new(knot.0 - step, 2.0 * knot.1 - handle, 0.0),
                Point3::new(64.15949179189204, 18.027999883858293, 0.0),
                Point3::new(64.15418096443463, 18.02799964456078, 0.0),
            ]
        };
        let traced = start(7.402849888649143e-9);
        assert!(!polygon_inside(None, &traced, &dom).unwrap());
        let mut fixed = traced.clone();
        assert!(fix_boundary_curves(&mut fixed, &dom, 5e-9, 5e-9).unwrap());
        assert!(polygon_inside(None, &fixed, &dom).unwrap());
        assert_eq!(fixed[2].y, 18.028);
        // smooth at the knot point, and no point of either span moved past the tolerance
        assert!(same_direction(
            fixed[4],
            fixed[3],
            Point3::new(
                2.0 * fixed[3].x - fixed[2].x,
                2.0 * fixed[3].y - fixed[2].y,
                0.0
            ),
        ));
        for s in 0..2 {
            let (a, b) = (span_of(&traced, s).unwrap(), span_of(&fixed, s).unwrap());
            for i in 0..=100 {
                let t = f64::from(i) / 100.0;
                let u = 1.0 - t;
                let w = [u * u * u, 3.0 * t * u * u, 3.0 * t * t * u, t * t * t];
                let at = |c: [Point3; 4]| -> f64 { c.iter().zip(w).map(|(p, w)| p.y * w).sum() };
                assert!((at(a) - at(b)).abs() <= 5e-9);
            }
        }
        // 4/9 of 2e-8 is more than the tolerance
        let mut far = start(2e-8);
        let given = far.clone();
        assert!(fix_boundary_curves(&mut far, &dom, 5e-9, 5e-9).is_err());
        assert_eq!(far, given);
    }

    #[test]
    fn an_isoline_is_snapped_on_every_side() {
        for side in 0..4 {
            let b = plane(10.0, 10.0, 1e-5);
            let mut p = poly(side, (0.4, 1e-7), (0.5, 0.5e-6), (0.6, -1e-7));
            assert!(fix(&mut p, &[0.0, 1.0, 2.0], &b));
            for (i, q) in p.iter().enumerate().take(5).skip(2) {
                let (_, c) = unmap(side, *q);
                assert!((c - 0.5e-6).abs() < 1e-15, "side {side} point {i}: {c}");
            }
        }
    }

    /// A curve reaching the boundary at a shallow angle, whose next span's cross tangent
    /// was zeroed: flattening would move it too far, so the next neighbour goes onto the
    /// line through the previous one and the knot (C1 with the spacing), on every side.
    #[test]
    fn a_shallow_arrival_is_made_collinear_on_every_side() {
        for side in 0..4 {
            let b = plane(100.0, 100.0, 1e-5);
            let (hp, hn) = (9.0, 0.05);
            let mut p = poly(side, (0.45, 9e-6), (0.5, 1e-7), (0.501, 1e-7));
            let before_a = p[2];
            assert!(fix(&mut p, &[0.0, hp, hp + hn], &b));
            assert_eq!(p[2], before_a, "side {side}: the previous neighbour stays");
            let (_, a) = unmap(side, p[2]);
            let (_, k) = unmap(side, p[3]);
            let (_, n) = unmap(side, p[4]);
            assert!(
                ((n - k) * hp - (k - a) * hn).abs() < 1e-9 * hp * (k - a).abs(),
                "side {side}: not C1"
            );
            assert!(n >= 0.0, "side {side}: left the domain");
            // the along coordinate is untouched
            assert_eq!(unmap(side, p[4]).0, 0.501);
        }
    }

    /// tangency-labs/solidcraft#26766: a polygon that runs straight through a knot on the
    /// boundary, its legs there not in the knots' ratio (a trim took a short end span out of
    /// the 3D curve and gave its length to the next span, whose leg at the knot stayed), is
    /// G1 as traced. Spacing a neighbour's across coordinate by the knots would turn the
    /// polygon at the knot by more than the validity check's 1 degree: nothing moves, on
    /// every side.
    #[test]
    fn a_straight_run_with_legs_off_the_knots_ratio_is_not_bent_on_every_side() {
        for side in 0..4 {
            let b = plane(1.0, 1.0, 1e-5);
            // one line of slope 0.1 down to the knot, 5e-7 from the boundary, and on: legs
            // of 37e-6 and 4.67e-6 along (ratio 0.126), knot spans in the ratio 0.185
            let (hp, hn) = (1.111e-4, 2.05e-5);
            let slope = 0.1;
            let (da, db) = (37.0e-6, 4.67e-6);
            let knot = (0.5, 5e-7);
            let mut p = poly(
                side,
                (knot.0 - da, knot.1 + da * slope),
                knot,
                (knot.0 + db, knot.1 - db * slope),
            );
            let traced = p.clone();
            // the knots' spacing asks for the previous neighbour here (the next one's
            // place by it is outside the domain): a turn of 0.032 rad, 1.8 degrees
            let spaced = db * slope * (hp / hn);
            let turn = (slope - spaced / da).abs();
            assert!(turn > 1.5_f64.to_radians(), "side {side}: {turn} rad");
            let _ = fix(&mut p, &[0.0, hp, hp + hn], &b);
            assert_eq!(p, traced, "side {side}: a straight run was bent");
            assert!(!b.refused(), "side {side}");
        }
    }

    /// The turn of a polygon through a knot is compared without its legs' lengths.
    #[test]
    fn a_larger_turn_is_told_from_a_smaller_one() {
        let k = Point3::new(0.0, 0.0, 0.0);
        let a = Point3::new(-1.0, 0.0, 0.0);
        let at = |deg: f64, len: f64| {
            let r = deg.to_radians();
            Point3::new(len * det::cos(r), len * det::sin(r), 0.0)
        };
        for (more, less) in [(10.0, 5.0), (95.0, 85.0), (170.0, 100.0), (5.0, 0.0)] {
            let (big, small) = (
                turn_through(a, k, at(more, 3.0)),
                turn_through(a, k, at(less, 0.2)),
            );
            assert!(turns_more(big, small), "{more} against {less}");
            assert!(!turns_more(small, big), "{less} against {more}");
        }
        let same = turn_through(a, k, at(30.0, 1.0));
        assert!(!turns_more(same, same));
        // a leg of no length turns by no angle that can be compared
        assert!(!turns_more(turn_through(a, k, k), same));
        assert!(!turns_more(same, turn_through(a, k, k)));
    }

    /// Where neither choice fits the budget, nothing moves.
    #[test]
    fn nothing_moves_past_the_budget() {
        let b = plane(100.0, 100.0, 1e-12);
        let mut p = poly(0, (0.45, 9e-6), (0.5, 1e-7), (0.55, 5e-6));
        let before = p.clone();
        assert!(fix(&mut p, &[0.0, 1.0, 2.0], &b));
        assert_eq!(p, before);
    }

    /// Upstream's flatten is kept as upstream makes it only where its move is proved within
    /// the budget, and that bound is counted (reported for the deviation); past the budget
    /// the rule replaces it, never keeping an unbounded move. On every side.
    #[test]
    fn upstreams_flatten_is_kept_only_bounded_and_counted() {
        for side in 0..4 {
            let knots = [0.0, 1.0, 2.0];
            let traced = poly(side, (0.45, 2e-6), (0.5, 1e-7), (0.55, 2e-6));
            let mut upstream = traced.clone();
            assert!(fix_boundary_curves(&mut upstream, &DOM, TOL, TOL).expect("upstream"));
            assert_ne!(traced, upstream);
            // the flatten moves each neighbour 1.9e-6 across, its bound 2 (4/9) 100 1.9e-6
            // = 1.7e-4 at most: within a 1e-3 budget, so kept and counted
            let b = plane(100.0, 100.0, 1e-3);
            let mut p = traced.clone();
            assert!(fix(&mut p, &knots, &b));
            assert_eq!(p, upstream, "side {side}");
            let spent = b.spent();
            assert!(spent > 0.0 && spent <= 1e-3, "side {side}: {spent}");
            // past a 1e-6 budget (CodeRabbit's scale-100 case): neither the flatten nor a
            // collinear move fits, so nothing moves and nothing is spent
            let b = plane(100.0, 100.0, 1e-6);
            let mut p = traced.clone();
            assert!(fix(&mut p, &knots, &b));
            assert_eq!(p, traced, "side {side}");
            assert!(!b.refused(), "side {side}");
            assert_eq!(b.spent(), 0.0);
        }
    }

    /// The cancel token is polled: a cancelled kernel stops the fix-up with `Cancelled`.
    #[test]
    fn a_cancelled_fix_up_returns_cancelled() {
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        k.set_cancel_token(token.clone());
        token.cancel();
        let b = plane(100.0, 100.0, 1e-3);
        let mut p = poly(0, (0.45, 2e-6), (0.5, 1e-7), (0.55, 2e-6));
        let r = fix_boundary_curves_bounded(&k, &mut p, &[0.0, 1.0, 2.0], &DOM, TOL, TOL, &b);
        assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{r:?}");
    }

    /// A plane `O + u su X + v sv Y` has no bound for the drop (its fix-up stays upstream's)
    /// but the exact one for a refit: `|S_u| = 3`, `|S_v| = 0.5` over any box, inside its
    /// domain or past it; an offset of it the same.
    #[test]
    fn a_plane_has_its_exact_bound_for_a_refit() {
        use crate::math::{Vec2, Vec3};
        use crate::surface::offset_surface::OffsetSurface;
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Surface::from(Plane::new(
            Point3::new(1.0, 2.0, 3.0),
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(0.0, 0.0, 7.0),
            Vec2::new(3.0, 0.5),
            &dom,
        ));
        assert!(MoveBound::of(&k, &plane, 1e-3).is_none());
        let b = MoveBound::of_refit(&k, &plane).expect("plane bound");
        assert!(b.offset_domain().is_none());
        for (u, v) in [([0.0, 1.0], [0.0, 1.0]), ([-0.5, 0.1], [0.9, 1.5])] {
            let (lu, lv) = b.speed_over(u, v).expect("speed");
            assert!((3.0..3.0 + 1e-12).contains(&lu), "{lu}");
            assert!((0.5..0.5 + 1e-12).contains(&lv), "{lv}");
            assert_eq!(b.speed_over_across_knots(u, v).map(|s| s.2), Ok(0.0));
            assert!(b.unproved_knot_lines(u, v, 1e-3).is_empty());
        }
        assert!(b.speed_over([1.0, 0.0], [0.0, 1.0]).is_none());
        let off = Surface::from(OffsetSurface::new(&k, 0.25, plane, true, 0).expect("offset"));
        if matches!(off.kind(), SurfaceKind::OffsetSurface(_)) {
            let (lu, lv) = MoveBound::of_refit(&k, &off)
                .expect("offset bound")
                .speed_over([0.0, 1.0], [0.0, 1.0])
                .expect("speed");
            assert!((3.0..3.0 + 1e-12).contains(&lu) && (0.5..0.5 + 1e-12).contains(&lv));
        }
    }

    /// An offset sheet's net (its definition `S + d n` kept beside it) has no bound for the
    /// drop, but a refit reads the net's own: the surface evaluates the net.
    #[test]
    fn an_offset_sheet_net_has_its_net_bound_for_a_refit() {
        use crate::surface::offset_definition::OffsetDefinition;
        let k = Kernel::default();
        let net = |z: f64| {
            let pw = vec![
                vec![CPoint::new(0.0, 0.0, z, 1.0), CPoint::new(0.0, 2.0, z, 1.0)],
                vec![CPoint::new(4.0, 0.0, z, 1.0), CPoint::new(4.0, 2.0, z, 1.0)],
            ];
            BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &pw, &[0., 0., 1., 1.], &[0., 0., 1., 1.])
                .expect("net")
        };
        let mut sheet = Surface::from(net(0.5));
        sheet.set_offset_definition(
            OffsetDefinition::new(Surface::from(net(0.0)), 0.5, 1e-9).expect("definition"),
        );
        assert!(sheet.procedural_definition().is_some());
        assert!(MoveBound::of(&k, &sheet, 1e-3).is_none());
        let (lu, lv) = MoveBound::of_refit(&k, &sheet)
            .expect("net bound")
            .speed_over([0.0, 1.0], [0.0, 1.0])
            .expect("speed");
        assert!((4.0..4.0 + 1e-9).contains(&lu), "{lu}");
        assert!((2.0..2.0 + 1e-9).contains(&lv), "{lv}");
    }

    /// A net carrying a procedural definition is evaluated exactly, not through its net:
    /// it has no bound (nor does an offset of it), so the drop keeps upstream's fix-up.
    #[test]
    fn a_procedural_surface_has_no_bound() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::surface::offset_surface::OffsetSurface;
        use crate::surface::procedural_sweep::ProceduralSweep;
        let k = Kernel::default();
        let line = |a: [f64; 3], b: [f64; 3]| {
            let pw = [
                CPoint::new(a[0], a[1], a[2], 1.0),
                CPoint::new(b[0], b[1], b[2], 1.0),
            ];
            BSplineCurve::from_data(3, 1, 3, 1, &pw, &[0.0, 0.0, 1.0, 1.0]).expect("line")
        };
        let profile = line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        let path = line([0.0, 0.0, 0.0], [0.0, 0.0, 5.0]);
        let (sweep, net) = ProceduralSweep::create_path_exact(
            &profile,
            &path,
            crate::math::Vec3::new(1.0, 0.0, 0.0),
        )
        .expect("sweep");
        let bare = Surface::from(net);
        assert!(MoveBound::of(&k, &bare, 1e-3).is_some());
        let mut swept = bare.clone();
        swept.set_sweep_definition(sweep);
        assert!(swept.procedural_definition().is_some());
        assert!(MoveBound::of(&k, &swept, 1e-3).is_none());
        let off = Surface::from(OffsetSurface::new(&k, 0.5, swept, true, 0).expect("offset"));
        assert!(MoveBound::of(&k, &off, 1e-3).is_none());
    }

    /// An offset of a net with a C0 crease (`S(u, v) = (u, v, |u - 0.5|)`, the review's
    /// case) jumps across it by the normal's turn: no bound is given over a box holding the
    /// crease, so a move across it is never certified, while each side keeps its bound.
    #[test]
    fn an_offset_has_no_bound_across_a_c0_crease() {
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let pw: Vec<Vec<CPoint>> = [(0.0, 0.5), (0.5, 0.0), (1.0, 0.5)]
            .iter()
            .map(|&(u, z)| vec![CPoint::new(u, 0.0, z, 1.0), CPoint::new(u, 1.0, z, 1.0)])
            .collect();
        let net = BSplineSurface::from_data(
            2,
            1,
            1,
            1,
            4,
            3,
            &pw,
            &[0.0, 0.0, 0.5, 1.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0],
        )
        .expect("crease");
        let off = Surface::from(
            OffsetSurface::new(&k, 0.1, Surface::from(net.clone()), true, 0).expect("offset"),
        );
        let b = MoveBound::of(&k, &off, 1.0).expect("bound");
        assert!(b
            .lipschitz(Ivl::new(0.4, 0.6), Ivl::new(0.2, 0.8))
            .is_none());
        assert!(b
            .lipschitz(Ivl::new(0.1, 0.4), Ivl::new(0.2, 0.8))
            .is_some());
        assert!(b
            .lipschitz(Ivl::new(0.6, 0.9), Ivl::new(0.2, 0.8))
            .is_some());
        // a move across the crease is not certified, however large the budget
        let old = [
            Point3::new(0.4, 0.5, 0.0),
            Point3::new(0.45, 0.5, 0.0),
            Point3::new(0.5, 0.5, 0.0),
            Point3::new(0.6, 0.5, 0.0),
        ];
        let mut new = old;
        new[1].x = 0.55;
        assert!(b.span_bound(old, new, &DOM).is_none());
        // the net itself is continuous across it: its bound holds
        let plain = MoveBound::of(&k, &Surface::from(net), 1.0).expect("bound");
        assert!(plain.span_bound(old, new, &DOM).is_some());
    }

    /// A polygon holding a number that is not finite is refused.
    #[test]
    fn a_nan_control_point_is_refused() {
        let b = plane(1.0, 1.0, 1e-5);
        let mut p = poly(0, (0.45, f64::NAN), (0.5, 0.0), (0.55, 0.3));
        let e = bounded(&mut p, &[0.0, 1.0, 2.0], &DOM, &b).unwrap_err();
        assert_eq!(e.intersect_failure(), Some(&IntersectFailure::NotFinite));
        assert!(refused_move(&e));
        assert_eq!(
            crate::error::upstream_status(&e),
            Some(crate::error::SM_ERR)
        );
        assert!(b.refused());
    }

    #[test]
    fn a_steep_contained_crossing_needs_no_budget() {
        // V ordinates on the second span are (1,-1,16,16)/64.
        // Splitting at one half gives two nonnegative control hulls.
        let mut p = poly(
            0,
            (31. / 64., 3. / 64.),
            (0.5, 1. / 64.),
            (33. / 64., -1. / 64.),
        );
        p[5].y = 0.25;
        p[6].y = 0.25;
        let original = p.clone();
        let zero = plane(1., 1., 0.);
        let tol = 1. / 32.;
        let result = fix_boundary_curves_bounded(
            &Kernel::default(),
            &mut p,
            &[0., 1., 2.],
            &DOM,
            tol,
            tol,
            &zero,
        );
        assert!(matches!(result, Ok(false)), "{result:?} {p:?}");
        assert_eq!(p, original);
        assert!(!zero.refused());
        assert_eq!(zero.spent(), 0.);
    }

    /// A neighbour outside the domain never stays there: with the budget for upstream's
    /// flatten, it is made as upstream makes it, its bound counted; without, the curve is
    /// refused. On every side.
    #[test]
    fn an_outside_neighbour_is_moved_in_or_the_curve_refused() {
        for side in 0..4 {
            let b = plane(100.0, 100.0, 1e-2);
            let mut p = poly(side, (0.45, -1e-5), (0.5, 1e-7), (0.55, 5e-6));
            let mut upstream = p.clone();
            assert!(fix_boundary_curves(&mut upstream, &DOM, TOL, TOL).expect("upstream"));
            assert!(fix(&mut p, &[0.0, 1.0, 2.0], &b));
            assert_eq!(p, upstream, "side {side}");
            for (i, q) in p.iter().enumerate() {
                assert!(
                    DOM.contains_point(crate::geom::vector2d::Point2::new(q.x, q.y), 0.0),
                    "side {side} point {i}: {q:?}"
                );
            }
            assert!(b.spent() > 0.0);
            let small = plane(100.0, 100.0, 1e-6);
            let mut p = poly(side, (0.45, -1e-5), (0.5, 1e-7), (0.55, 5e-6));
            let e = bounded(&mut p, &[0.0, 1.0, 2.0], &DOM, &small).unwrap_err();
            assert_eq!(
                e.intersect_failure(),
                Some(&IntersectFailure::MoveNotProved {
                    budget: small.budget
                }),
                "side {side}"
            );
            assert_eq!(
                crate::error::upstream_status(&e),
                Some(crate::error::SM_ERR)
            );
            assert!(small.refused(), "side {side}");
        }
    }

    /// A biquadratic bump over `[0, 1]^2`: curved, so its second partials are not zero.
    fn bump() -> Surface {
        let z = [[0.0, 0.3, 0.0], [0.4, 1.0, 0.2], [0.0, 0.5, 0.1]];
        let pw: Vec<Vec<CPoint>> = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| {
                        CPoint::new(
                            f64::from(i as u8) * 5.0,
                            f64::from(j as u8) * 4.0,
                            z[i][j] * 3.0,
                            1.0,
                        )
                    })
                    .collect()
            })
            .collect();
        let knots = [0., 0., 0., 1., 1., 1.];
        Surface::from(
            BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &pw, &knots, &knots).expect("bump"),
        )
    }

    /// The Lipschitz bounds of a curved net and of an offset of it hold against the
    /// surfaces' own first derivatives on a grid over the box; outside the net's domain an
    /// offset has none.
    #[test]
    fn the_partial_bounds_hold_on_a_curved_net_and_its_offset() {
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let net = bump();
        let off = Surface::from(OffsetSurface::new(&k, 0.8, net.clone(), true, 0).expect("offset"));
        for s in [&net, &off] {
            let b = MoveBound::of(&k, s, 1.0).expect("bound");
            let (lu, lv) = b
                .lipschitz(Ivl::new(0.2, 0.6), Ivl::new(0.3, 0.7))
                .expect("proved");
            for i in 0..=10 {
                for j in 0..=10 {
                    let uv = crate::geom::vector2d::Point2::new(
                        0.2 + 0.04 * f64::from(i),
                        0.3 + 0.04 * f64::from(j),
                    );
                    let (_, du, dv) = s
                        .evaluate_1st_derivatives(&k, uv, true, true)
                        .expect("eval");
                    assert!(
                        du.length() <= lu && dv.length() <= lv,
                        "{uv:?}: {} {} > {lu} {lv}",
                        du.length(),
                        dv.length()
                    );
                }
            }
        }
        let b = MoveBound::of(&k, &off, 1.0).expect("bound");
        assert!(b
            .lipschitz(Ivl::new(0.9, 1.1), Ivl::new(0.3, 0.7))
            .is_none());
    }

    /// With a negative budget (the trace already over the tolerance) upstream's flatten is
    /// kept where it is proved at all, and its bound is counted: the drop's deviation, over
    /// the tolerance already, still bounds the curve. A move with no bound (outside an
    /// offset's net) is still refused.
    #[test]
    fn upstreams_proved_flatten_is_kept_and_counted_past_the_tolerance() {
        for side in 0..4 {
            let b = plane(10.0, 10.0, -1e-3);
            let mut p = poly(side, (0.4, 1e-4), (0.5, 0.0), (0.6, 2e-4));
            let mut up = p.clone();
            let changed = fix_boundary_curves(&mut up, &DOM, TOL, TOL).expect("fix");
            assert!(changed && up != p, "side {side}: upstream flattens");
            assert_eq!(fix(&mut p, &[0.0, 1.0, 2.0], &b), changed);
            assert_eq!(p, up, "side {side}");
            assert!(!b.refused());
            let spent = b.spent();
            assert!(spent > 0.0 && spent.is_finite(), "side {side}: {spent}");
        }
    }

    /// The trace may accept a short span over the tolerance, leaving a negative budget: a
    /// curve that the fix-up does not move is still output, unchanged (on a boundary knot
    /// whose neighbours are already on it, and away from the boundary).
    #[test]
    fn an_unmoved_curve_is_kept_with_a_negative_budget() {
        let b = plane(10.0, 10.0, -1e-6);
        let mut p = poly(0, (0.4, 0.0), (0.5, 0.0), (0.6, 0.0));
        let before = p.clone();
        assert!(fix(&mut p, &[0.0, 1.0, 2.0], &b));
        assert_eq!(p, before);
        assert!(!b.refused());
        let mut q = poly(0, (0.4, 0.2), (0.5, 0.25), (0.6, 0.2));
        let before = q.clone();
        assert!(!fix(&mut q, &[0.0, 1.0, 2.0], &b));
        assert_eq!(q, before);
    }

    /// A domain that is not a number is refused before anything is clamped.
    #[test]
    fn a_nan_domain_is_refused() {
        let b = plane(1.0, 1.0, 1e-5);
        let mut p = poly(0, (0.4, 0.2), (0.5, 0.25), (0.6, 0.2));
        let dom = Extent2d::from_bounds(0.0, f64::NAN, 1.0, 1.0);
        let e = bounded(&mut p, &[0.0, 1.0, 2.0], &dom, &b).unwrap_err();
        assert_eq!(e.intersect_failure(), Some(&IntersectFailure::EmptyDomain));
        assert!(refused_move(&e));
        assert_eq!(
            crate::error::upstream_status(&e),
            Some(crate::error::SM_ERR)
        );
        assert!(b.refused());
    }

    /// The breakpoints must match the polygon.
    #[test]
    fn a_wrong_breakpoint_count_is_refused() {
        let b = plane(1.0, 1.0, 1e-5);
        let mut p = poly(0, (0.45, 0.1), (0.5, 0.0), (0.55, 0.1));
        assert!(bounded(&mut p, &[0.0, 1.0], &DOM, &b).is_err());
    }

    // Both paths must reject a bad clip atomically, in either curve order.
    fn refuses_shortening(mut original: Vec<Point3>) {
        let knots: Vec<_> = (0..=original.len() / 3).map(|i| i as f64).collect();
        for _ in 0..2 {
            let mut curve = original.clone();
            let cause = &IntersectFailure::UvPolygonNotInDomain;
            assert_eq!(
                fix_boundary_curves(&mut curve, &DOM, TOL, TOL)
                    .unwrap_err()
                    .intersect_failure(),
                Some(cause)
            );
            assert_eq!(curve, original);
            let budget = plane(1., 1., 1.);
            assert_eq!(
                bounded(&mut curve, &knots, &DOM, &budget)
                    .unwrap_err()
                    .intersect_failure(),
                Some(cause)
            );
            assert_eq!(curve, original);
            assert!(budget.refused());
            assert_eq!(budget.spent(), 0.);
            original.reverse();
        }
    }

    #[test]
    fn shortening_cannot_rotate_a_nonzero_tangent() {
        for side in [0, 2] {
            let crossing = |y| poly(side, (0.25, -0.25), (0.5, y), (0.75, 0.25));
            // At 2^-56 the along coordinate rounds back to the knot. At
            // three times that distance both components survive but the
            // angle changes by 8 degrees. At 2^-54 the diagonal survives.
            let tiny = det::powi(2., -56);
            refuses_shortening(crossing(tiny));
            refuses_shortening(crossing(3. * tiny));
            let y = det::powi(2., -54);
            let p = crossing(y);
            let (clipped, kept) = handle_into_domain(p[2], p[3], &DOM);
            assert!(kept);
            assert_eq!(unmap(side, clipped), (0.5 - y, 0.));
            // The direction fits but the bend at the shortened end does not.
            refuses_shortening(p);
        }
    }

    #[test]
    fn an_intermediate_shortening_can_be_flattened_on_the_other_axis() {
        // The U clip rounds the V component from 80/9 to 9 ulps.
        // The V projection then sets it to zero on both sides by design.
        let u = |n: f64| 1. + n * f64::EPSILON;
        let mut p = poly(0, (u(-4.), u(22.)), (u(32.), u(32.)), (u(38.), u(32.)));
        p[0] = map(0, 1.1, 1.3);
        p[1] = map(0, 1., u(8.));
        p[5] = map(0, 1.25, 1.25);
        p[6] = map(0, 1.5, 1.5);
        let dom = Extent2d::from_bounds(1., 1., 2., 2.);
        // The shared proposal is sound. A zero budget excludes it, even
        // though the second proposal independently fails its angle check.
        let mut untouched = p.clone();
        let zero = plane(1., 1., 0.);
        let error = bounded(&mut untouched, &[0., 1., 2.], &dom, &zero).unwrap_err();
        assert_eq!(
            error.intersect_failure(),
            Some(&IntersectFailure::MoveNotProved { budget: 0. })
        );
        assert_eq!(untouched, p);
        let mut q = p.clone();
        assert!(fix_boundary_curves(&mut p, &dom, TOL, TOL).unwrap());
        assert!(bounded(&mut q, &[0., 1., 2.], &dom, &plane(1., 1., 1.)).unwrap());
        assert_eq!(p, q);
        assert_eq!(unmap(0, p[2]), (1., p[3].y));
        assert_eq!(p[4].y, p[3].y);
    }

    #[test]
    fn exact_corner_accepts_a_clipped_then_flattened_leg() {
        let x = 1. - 1e-12;
        let mut p = [
            (0.98, 0.99),
            (0.99, 0.995),
            (x - 1e-4, 1. - 1e-9),
            (x, 1.),
            (x + 1e-4, 1. + 1e-9),
            (1., 0.99),
            (0.99, 0.98),
        ]
        .map(|(x, y)| map(0, x, y));
        let mut q = p;
        assert!(fix_boundary_curves(&mut p, &DOM, TOL, TOL).unwrap());
        assert!(fix(&mut q, &[0., 1., 2.], &plane(1., 1., 1.)));
        assert_eq!(p, q);
        assert_eq!(p[4], map(0, 1., 1.));
    }

    #[test]
    fn rounding_is_not_a_projection_onto_the_opposite_leg() {
        refuses_shortening(poly(
            0,
            (0.25, -0.25),
            (0.5, det::powi(2., -56)),
            (0.5, 0.25),
        ));
    }

    #[test]
    fn a_valid_original_survives_an_unrepresentable_crossing() {
        let d = det::powi(2., -33);
        let before = poly(0, (0.5 - d, -d), (0.5, det::powi(2., -56)), (0.75, 0.25));
        assert!(polygon_inside(None, &before, &DOM).unwrap());
        let mut p = before.clone();
        let mut q = p.clone();
        assert!(!fix_boundary_curves(&mut p, &DOM, TOL, TOL).unwrap());
        assert_eq!(p, before);
        let bound = plane(1., 1., 1.);
        assert!(!fix(&mut q, &[0., 1., 2.], &bound));
        assert_eq!(q, before);
        assert!(!bound.refused());
        assert_eq!(bound.spent(), 0.);
    }

    #[test]
    fn shortening_an_interior_handle_can_bend_a_terminal_span() {
        let mut original = poly(0, (0.25, -0.5), (0.5, det::powi(2., -21)), (0.625, 0.25));
        // The first three points are collinear. Clipping the third moves
        // it across by nearly 0.25. A 0.001 leg then gives radius 6e-6.
        original[0] = map(0, 0.25, 0.25);
        original[1] = map(0, 0.25, 0.249);
        refuses_shortening(original.clone());
        // A 0.01 leg clears the first end but the clipped leg at
        // the join is still too short. Retain half that leg instead.
        original[1].y = 0.24;
        refuses_shortening(original.clone());
        original[2].y = -original[3].y;
        assert!(fix_boundary_curves(&mut original, &DOM, TOL, TOL).unwrap());
        assert_eq!(original[2].y, 0.);
    }

    #[test]
    fn clamping_only_the_first_handle_can_tighten_the_end() {
        // With the third pole fixed, the clipped vertical leg gives
        // radius 2.4e-5 for length 0.002, and 0.00146 for length 1/64.
        let curve = |dy| {
            [
                (0., 0.5),
                (-0.01, 0.5 + dy),
                (0.25, 0.6),
                (0.5, 0.7),
                (0.75, 0.8),
                (0.85, 0.85),
                (0.9, 0.9),
            ]
            .map(|(x, y)| map(0, x, y))
        };
        for n in [4, 7] {
            refuses_shortening(curve(0.002)[..n].to_vec());
            let mut original = curve(1. / 64.)[..n].to_vec();
            for _ in 0..2 {
                let mut shared = original.clone();
                let mut limited = original.clone();
                let budget = plane(1., 1., 1.);
                assert!(fix_boundary_curves(&mut shared, &DOM, TOL, TOL).unwrap());
                assert!(fix(&mut limited, &[0., 1., 2.][..=n / 3], &budget));
                let mut clipped = original.clone();
                for p in &mut clipped {
                    p.x = p.x.max(0.);
                }
                assert_eq!(shared, clipped);
                assert_eq!(limited, clipped);
                original.reverse();
            }
        }
    }

    #[test]
    fn shortening_must_respect_an_oblique_terminal_tangent() {
        // The first three points are collinear. Clipping the third
        // induces radii of 4.18e-6 and 1.07e-3 respectively.
        let h = det::powi(2., -22);
        for side in [0, 2] {
            for (d, ok) in [(1. / 1024., false), (1. / 64., true)] {
                let mut original = [
                    (0., 0.5),
                    (d / 4., 0.5 - d),
                    (0.25, -0.5),
                    (0.5, 2. * h),
                    (0.625, 0.25 + 3. * h),
                    (0.8, 0.5),
                    (0.9, 0.75),
                ]
                .map(|(x, y)| map(side, x, y));
                if ok {
                    // This clears the terminal bend, but the edit also
                    // leaves an unsafe bend at the interior knot. Keep the
                    // three terminal poles collinear and clip halfway.
                    refuses_shortening(original.to_vec());
                    original[2] = map(side, (0.5 + 2. * h) / 4., -2. * h);
                }
                for mid in [1., 0.5] {
                    let (mut shared, mut limited) = (original, original);
                    let budget = plane(1., 1., 1.);
                    let left = fix_boundary_curves(&mut shared, &DOM, TOL, TOL);
                    let right = bounded(&mut limited, &[0., mid, 1.5], &DOM, &budget);
                    if ok {
                        assert!(left.unwrap() && right.unwrap());
                        let i = if mid == 1. { 2 } else { 4 };
                        assert_eq!(unmap(side, shared[i]).1, 0.);
                        assert_eq!(unmap(side, limited[i]).1, 0.);
                    } else {
                        let cause = &IntersectFailure::UvPolygonNotInDomain;
                        assert_eq!(left.unwrap_err().intersect_failure(), Some(cause));
                        assert_eq!(right.unwrap_err().intersect_failure(), Some(cause));
                        assert_eq!(shared, original);
                        assert_eq!(limited, original);
                        assert!(budget.refused());
                        assert_eq!(budget.spent(), 0.);
                    }
                    original.reverse();
                }
            }
        }
    }

    #[test]
    fn shortening_must_not_tighten_an_existing_terminal_bend() {
        // Tightening the bend from 7.5e-5 to 6e-6 must still be refused.
        let mut original = poly(0, (0.27, -0.5), (0.5, det::powi(2., -21)), (0.625, 0.25));
        original[0] = map(0, 0.25, 0.25);
        original[1] = map(0, 0.25, 0.249);
        refuses_shortening(original);
    }

    #[test]
    fn clipping_can_tighten_a_leg_at_an_interior_knot() {
        let c = |u| {
            [
                (0.1, 0.5),
                (0.475, 0.001),
                (u, -0.009),
                (0.5, 0.001),
                (0.55, 0.3),
                (0.8, 0.5),
                (0.9, 0.5),
            ]
            .map(|(x, y)| map(0, x, y))
        };
        refuses_shortening(c(0.505).to_vec());
        let mut safe = c(0.515);
        let budget = plane(1., 1., 1.);
        assert!(fix(&mut safe, &[0., 1., 2.], &budget));
        assert_eq!(safe[2].y, 0.);
    }

    #[test]
    fn both_ends_crossing() {
        // Opposite domain boundaries clip both interior handles.
        let h = det::powi(2., -22);
        let mut original = [
            (0.1, 0.6),
            (0.15, 0.5),
            (0.2, 0.3),
            (0.3, 2. * h),
            (0.4, -0.3),
            (0.7, 1.2),
            (0.8, 1. - h),
            (0.9, 0.8),
            (0.95, 0.7),
            (0.97, 0.6),
        ]
        .map(|(x, y)| map(0, x, y));
        // Cutting both legs almost to zero leaves a radius below
        // 5e-13. Crossing the same sides halfway along both legs works.
        refuses_shortening(original.to_vec());
        original[4].y = -2. * h;
        original[5].y = 1. + h;
        let mut limited = original;
        let budget = plane(1., 1., 1.);
        assert!(fix_boundary_curves(&mut original, &DOM, TOL, TOL).unwrap());
        assert!(fix(&mut limited, &[0., 1., 2., 3.], &budget));
        for p in [original, limited] {
            assert_eq!((p[4].y, p[5].y), (0., 1.));
        }
    }

    #[test]
    fn clipping_cannot_erase_a_nonzero_tangent() {
        for side in 0..4 {
            let original = poly(side, (0.5, -0.125), (0.5, 0.), (0.75, 0.125));
            let mut curve = original.clone();
            assert!(fix_boundary_curves(&mut curve, &DOM, TOL, TOL).is_err());
            assert_eq!(curve, original);
            let budget = plane(1., 1., 1.);
            assert!(bounded(&mut curve, &[0., 1., 2.], &DOM, &budget).is_err());
            assert_eq!(curve, original);
            assert!(budget.refused());
            assert_eq!(budget.spent(), 0.);
        }
    }

    #[test]
    fn an_end_clamp_must_not_create_a_stationary_endpoint() {
        let start = Point3::new(0.5, 0., 0.);
        for y in [-0.125, 0.] {
            let original = [
                start,
                Point3::new(0.5, y, 0.),
                Point3::new(0.75, 0.5, 0.),
                Point3::new(1., 0.75, 0.),
            ];
            let mut curve = original;
            let lost = y != 0.;
            assert_eq!(
                fix_boundary_curves(&mut curve, &DOM, TOL, TOL).is_err(),
                lost
            );
            assert_eq!(curve, original);
            assert_eq!(
                bounded(&mut curve, &[0., 1.], &DOM, &plane(1., 1., 1.)).is_err(),
                lost
            );
            assert_eq!(curve, original);
        }
    }

    #[test]
    fn a_cubic_touching_the_boundary_at_one_third_is_inside() {
        // (3t-1)^2 (1+t)/9. The represented coefficients satisfy
        // 2a = -3b, c = 2b and d = 8a exactly.
        let y = [1. / 9., -2. / 27., -4. / 27., 8. / 9.];
        assert!(coordinate_inside(y, 0., 1.));
        let original = [0.1, 0.3, 0.5, 0.7]
            .into_iter()
            .zip(y)
            .map(|(x, y)| Point3::new(x, y, 0.))
            .collect::<Vec<_>>();
        let mut curve = original.clone();
        assert!(!fix_boundary_curves(&mut curve, &DOM, TOL, TOL).unwrap());
        assert!(!bounded(&mut curve, &[0., 1.], &DOM, &plane(1., 1., 0.)).unwrap());
        assert_eq!(curve, original);
        let mut outside = y;
        outside[1] = f64::from_bits(y[1].to_bits() + 1);
        assert!(!coordinate_inside(outside, 0., 1.));
        assert!(coordinate_inside(y.map(|v| -v), -1., 0.));
    }

    #[test]
    fn an_outside_handle_need_not_move_a_proved_interior_curve() {
        let original = poly(0, (0.4, -1e-5), (0.5, 0.2), (0.6, 0.3));
        let mut p = original.clone();
        let bound = plane(1., 1., 1e-8);
        assert!(!bounded(&mut p, &[0., 1., 2.], &DOM, &bound).unwrap());
        assert_eq!(p, original);
        assert_eq!(bound.spent(), 0.);
    }

    #[test]
    fn a_cubic_with_an_exterior_control_is_proved_inside_without_a_move() {
        let original =
            [(0.2, 0.9), (0.4, 1.12), (0.6, 0.5), (0.8, 0.25)].map(|(x, y)| Point3::new(x, y, 0.));
        let mut p = original;
        let bound = plane(1., 1., 1e-8);
        assert!(!bounded(&mut p, &[0., 1.], &DOM, &bound).unwrap());
        assert_eq!(p, original);
        assert_eq!(bound.spent(), 0.);
    }

    #[test]
    fn bounded_shortening_in_v_cannot_push_a_contained_span_out_in_u() {
        let traced = [
            (0.9, 0.25),
            (1.12, 0.9),
            (0.5, -0.004),
            (0.95, 0.00005),
            (0.951, 0.0041),
            (0.75, 0.5),
            (0.5, 0.75),
        ]
        .map(|(x, y)| Point3::new(x, y, 0.));
        for reverse in [false, true] {
            let mut poly = traced;
            if reverse {
                poly.reverse();
            }
            let original = poly;
            let bound = plane(1., 1., 1e-8);
            let changed = fix_boundary_curves_bounded(
                &Kernel::default(),
                &mut poly,
                &[0., 1., 2.],
                &DOM,
                1e-4,
                1e-4,
                &bound,
            )
            .unwrap();
            assert!(!changed);
            assert_eq!(poly, original);
            assert_eq!(bound.spent(), 0.);
        }
    }

    #[test]
    fn a_proved_original_does_not_replace_a_successful_bounded_repair() {
        let mut traced = [
            (0.9, 0.25),
            (1.12, 0.9),
            (0.5, -0.004),
            (0.95, 0.00005),
            (0.951, 0.0041),
            (0.75, 0.5),
            (0.50, 0.75),
            (0.25, 0.9),
            (0.2, 0.99998),
            (0.15, 0.99999),
            (0.1, 0.99998),
            (0.05, 0.75),
            (0., 0.5),
        ]
        .map(|(x, y)| Point3::new(x, y, 0.));
        let mut p = traced;
        let bound = plane(1., 1., 1.);
        let fix = |p: &mut [Point3]| {
            fix_boundary_curves_bounded(
                &Kernel::default(),
                p,
                &[0., 1., 2., 3., 4.],
                &DOM,
                1e-4,
                1e-4,
                &bound,
            )
            .unwrap()
        };
        // A clip from height 5e-5 would leave an interior radius
        // of 5.2e-5. A higher crossing has room for the repair.
        assert!(!fix(&mut p));
        assert_eq!(p, traced);
        assert_eq!(bound.spent(), 0.);
        traced[3].y = 0.00009;
        p = traced;
        assert!(fix(&mut p));
        assert_eq!(p[1].x, 1.);
        assert_eq!(p[2].y, 0.);
        assert_eq!(p[8].y, p[9].y);
        assert_eq!(p[10].y, p[9].y);
        assert!(!bound.refused());
        let spent = bound.spent();
        assert!(spent > 0. && spent <= bound.budget);
    }

    #[test]
    fn a_rejected_boundary_move_leaves_the_original_for_a_retry() {
        let original = poly(0, (0.4, -0.5), (0.5, 0.2), (0.6, 0.3));
        let mut p = original.clone();
        for _ in 0..2 {
            let bound = plane(1., 1., 1e-8);
            let error = bounded(&mut p, &[0., 1., 2.], &DOM, &bound).unwrap_err();
            assert!(matches!(
                error.intersect_failure(),
                Some(IntersectFailure::MoveNotProved { .. })
            ));
            assert_eq!(p, original);
        }
    }

    #[test]
    fn a_steep_crossing_still_allows_collinear_repair() {
        let mut p = vec![
            (0.1, 0.3),
            (0.2, 0.2),
            (0.498, 0.001),
            (0.5, 0.005),
            (0.502, 0.008),
            (0.7, 0.02),
            (0.8, 0.),
            (0.85, 0.02),
            (0.9, 0.2),
            (0.95, 0.3),
        ]
        .into_iter()
        .map(|(x, y)| map(0, x, y))
        .collect::<Vec<_>>();
        let bound = plane(1., 1., 0.001);
        fix_boundary_curves_bounded(
            &Kernel::default(),
            &mut p,
            &[0., 1., 2., 3.],
            &DOM,
            0.01,
            0.01,
            &bound,
        )
        .unwrap();
        assert_ne!(p[2].y, p[3].y);
        assert!((p[2].y + p[4].y - 2. * p[3].y).abs() <= f64::EPSILON);
        let spent = bound.spent();
        assert!(spent > 0. && spent <= bound.budget);
    }

    #[test]
    fn snapping_one_axis_contains_the_crossing_on_the_other() {
        let mut p = poly(0, (0.002, -0.001), (0., 1e-7), (0.003, 0.0010002));
        // The U projection would tighten both ends at the knot.
        refuses_shortening(p.clone());
        p[1].x = 0.;
        p[5].x = 0.;
        assert!(fix_boundary_curves(&mut p, &DOM, 1e-6, 1e-6).unwrap());
        assert_eq!((p[2].x, p[4].x), (0., 0.));
        assert_eq!((p[2].y, p[4].y), (0., 0.0010002));
    }

    #[test]
    fn an_unrelated_outside_handle_preserves_the_boundary_crossing() {
        let mut p = poly(0, (0.502, 0.001), (0.5, 0.005), (0.502, 0.009));
        // A slightly negative first handle is harmless here. The two
        // half-span hulls prove that the entire curve stays inside.
        p[1].x = -1e-5;
        let original = p.clone();
        let k = Kernel::default();
        let knots = [0., 1., 2.];
        let b = plane(1., 1., 0.01);
        fix_boundary_curves_bounded(&k, &mut p, &knots, &DOM, 0.01, 0.01, &b).unwrap();
        assert_eq!(p, original);
        // A clip into the widened V direction would put the end
        // below its directional cusp scale. A longer leg is safe.
        p[0].x = 1e-5;
        p[1].x = -0.01;
        let original = p.clone();
        let err = fix_boundary_curves_bounded(&k, &mut p, &knots, &DOM, TOL, 0.01, &b).unwrap_err();
        assert_eq!(
            err.intersect_failure(),
            Some(&IntersectFailure::UvPolygonNotInDomain)
        );
        assert_eq!(p, original);
        p[0].y = 0.85;
        let b = plane(1., 1., 0.01);
        fix_boundary_curves_bounded(&k, &mut p, &knots, &DOM, TOL, 0.01, &b).unwrap();
        assert_eq!(p[1].x, 0.);
        assert_eq!((p[2].y, p[4].y), (0.001, 0.009));
    }

    #[test]
    fn snapping_one_axis_preserves_the_tangent_on_the_other() {
        let mut p = poly(0, (0.2, 0.004), (0., 0.005), (0.3, 0.006));
        let original = p.clone();
        assert!(!fix_boundary_curves(&mut p, &DOM, 0.01, 0.01).unwrap());
        assert_eq!(original, p);
        p[1].x = 0.;
        p[5].x = 0.;
        assert!(fix_boundary_curves(&mut p, &DOM, 0.01, 0.01).expect("corner"));
        // The knot touches U exactly. After snapping U, flattening V too
        // would collapse both handles onto the knot.
        assert_eq!((p[2].x, p[4].x), (0., 0.));
        assert_eq!((p[2].y, p[4].y), (0.004, 0.006));
    }

    /// An interior knot strictly inside the domain whose traced neighbours stay inside the
    /// domain strictly on opposite sides (an oblique monotone departure or arrival within
    /// `uv_tol` of a boundary) is never flattened where doing so would induce a cusp-scale
    /// bend, even when the budget would cover upstream's flatten; a gentle isoline with tiny
    /// monotone drift and a boundary turn at the same knot still flatten as upstream.
    #[test]
    fn a_monotone_in_domain_crossing_is_not_flattened() {
        for side in 0..4 {
            // Short oblique crossing whose flattened curvature radius is well below 2e-4:
            // knot at 2e-7 inside the boundary, neighbours at 0.0 and 4e-7, along step 1e-6.
            let b = plane(1.0, 1.0, 1e-2);
            let mut p = poly(side, (0.5 - 1e-6, 0.0), (0.5, 2e-7), (0.5 + 1e-6, 4e-7));
            let traced = p.clone();
            let mut unbounded = p.clone();
            assert!(
                !fix_boundary_curves(&mut unbounded, &DOM, TOL, TOL).expect("unbounded"),
                "side {side}: the crossing must report no move"
            );
            assert_eq!(unbounded, traced, "side {side}: unbounded crossing");
            let _ = fix(&mut p, &[0.0, 1.0, 2.0], &b);
            assert_eq!(
                p, traced,
                "side {side}: bounded fix-up must preserve a cusp-scale monotone crossing"
            );
            assert!(!b.refused(), "side {side}");

            // A corner at the knot: the previous side runs along the boundary (its neighbour
            // already on the knot's coordinate, as a span arriving along it is zeroed across
            // it) and the next side leaves it with the same cusp-scale crossing. Upstream
            // flattens the leaving side, and so does the fix-up on an even surface; where the
            // surface is 24 times faster across the boundary than along it (the UV tolerance
            // along 24 times the one across, T-5017's shell) the corner stays as traced.
            let corner_poly = || poly(side, (0.5 - 1e-6, 2e-7), (0.5, 2e-7), (0.5 + 1e-6, 4e-7));
            let corner_traced = corner_poly();
            let mut corner_up = corner_poly();
            assert!(fix_boundary_curves(&mut corner_up, &DOM, TOL, TOL).expect("upstream"));
            assert_ne!(
                corner_up, corner_traced,
                "side {side}: upstream flattens the leaving side"
            );
            let b_even = plane(1.0, 1.0, 1e-2);
            let mut even = corner_poly();
            let _ = fix(&mut even, &[0.0, 1.0, 2.0], &b_even);
            assert_eq!(
                even, corner_up,
                "side {side}: on an even surface the corner flattens as upstream"
            );
            let (tol_x, tol_y) = if side < 2 {
                (24.0 * TOL, TOL)
            } else {
                (TOL, 24.0 * TOL)
            };
            let b_corner = plane(1.0, 1.0, 1e-2);
            let mut corner = corner_poly();
            let _ = fix_boundary_curves_bounded(
                &Kernel::default(),
                &mut corner,
                &[0.0, 1.0, 2.0],
                &DOM,
                tol_x,
                tol_y,
                &b_corner,
            )
            .expect("fix");
            assert_eq!(
                corner, corner_traced,
                "side {side}: the leaving side of a corner keeps its crossing"
            );
            assert!(!b_corner.refused(), "side {side}");

            // Gentle isoline with tiny monotone drift (large flattened curvature radius):
            // still flattened as upstream.
            let b_iso = plane(1.0, 1.0, 1e-2);
            let mut iso: Vec<Point3> = [
                (0.1, 0.0),
                (0.25, 0.0),
                (0.4, 1e-12),
                (0.5, 2e-12),
                (0.6, 3e-12),
                (0.75, 4e-12),
                (0.9, 4e-12),
            ]
            .iter()
            .map(|&(x, y)| map(side, x, y))
            .collect();
            let mut iso_up = iso.clone();
            assert!(fix_boundary_curves(&mut iso_up, &DOM, TOL, TOL).expect("upstream"));
            assert!(fix(&mut iso, &[0.0, 1.0, 2.0], &b_iso));
            assert_eq!(
                iso, iso_up,
                "side {side}: gentle monotone isoline still flattens"
            );

            // At the boundary itself the crossing must stay on the face.
            let mut contact = poly(side, (0.5 - 1e-6, -2e-7), (0.5, 0.0), (0.5 + 1e-6, 2e-7));
            assert!(fix_boundary_curves(&mut contact, &DOM, TOL, TOL).expect("contact"));
            for i in [2, 4] {
                assert_eq!(unmap(side, contact[i]).1, 0.0, "side {side} point {i}");
            }

            // Boundary turn (both neighbours on the same side of the knot): still flattened.
            let b_turn = plane(1.0, 1.0, 1e-2);
            let mut turn = poly(side, (0.45, 4e-7), (0.5, 2e-7), (0.55, 4e-7));
            let mut turn_up = turn.clone();
            assert!(fix_boundary_curves(&mut turn_up, &DOM, TOL, TOL).expect("upstream"));
            assert!(fix(&mut turn, &[0.0, 1.0, 2.0], &b_turn));
            assert_eq!(
                turn, turn_up,
                "side {side}: non-monotone turn still flattens"
            );
        }
    }

    /// The review's corner (`[0, 1]^2`, tolerances 0.01): `A = (-0.0003, -0.000199)` is
    /// outside u = 0 and v = 0 at `K = (0.0001, 0.000001)`, `B = (0.0005, 0.000201)`, slope
    /// 0.5 through K. The U pass shortened A onto u = 0 only, (0, -0.000049), and the V pass's
    /// cusp guard, judging it outside v = 0, let flattening put both handles on K's v: slope
    /// 0. Judged inside both coordinates, `K + 0.005 (A - K) = (0.000098, 0)` (a cusp-scale
    /// crossing), A is kept there on its own direction and B as traced; so is the same crossing
    /// moved along v = 0 to u = 0.5, A outside v only (the same guard, judging A as traced).
    /// Controls: K on v = 0 exactly flattens both handles onto it; a gentle crossing (A
    /// contained 0.001 along) flattens as upstream. Every row with U and V swapped or not,
    /// mirrored to each corner, and the curve reversed or not: unbounded, bounded within an
    /// ample budget (the same polygon, its bound counted), and refused past a small one.
    #[test]
    fn a_corner_handle_outside_both_coordinates_keeps_its_tangent() {
        type Uv = (f64, f64);
        fn run(p: &mut [Point3], b: &MoveBound) -> Result<bool> {
            let k = Kernel::default();
            fix_boundary_curves_bounded(&k, p, &[0.0, 1.0, 2.0], &DOM, 0.01, 0.01, b)
        }
        // (A, K, B, A kept, B kept, whether A keeps its direction), about the corner (0, 0)
        let rows: [(Uv, Uv, Uv, Uv, Uv, bool); 4] = [
            // the review's: A shortened into both coordinates along itself
            (
                (-0.0003, -0.000199),
                (0.0001, 0.000001),
                (0.0005, 0.000201),
                (0.000098, 0.0),
                (0.0005, 0.000201),
                true,
            ),
            // the same on v = 0 alone, away from u = 0
            (
                (0.4996, -0.000199),
                (0.5, 0.000001),
                (0.5004, 0.000201),
                (0.499998, 0.0),
                (0.5004, 0.000201),
                true,
            ),
            // control: an exact contact, both handles flattened onto v = 0
            (
                (-0.0003, -0.0002),
                (0.0001, 0.0),
                (0.0005, 0.0002),
                (0.0, 0.0),
                (0.0005, 0.0),
                false,
            ),
            // control: a gentle crossing, flattened as upstream
            (
                (-0.095, -0.000099),
                (0.005, 0.000001),
                (0.105, 0.000101),
                (0.0, 0.000001),
                (0.105, 0.000001),
                false,
            ),
        ];
        // frame bits: 1 swaps u and v, 2 mirrors u, 4 mirrors v, 8 reverses the curve
        let at = |f: u8, (x, y): Uv| {
            let (x, y) = if f & 1 == 0 { (x, y) } else { (y, x) };
            let x = if f & 2 == 0 { x } else { 1.0 - x };
            let y = if f & 4 == 0 { y } else { 1.0 - y };
            Point3::new(x, y, 0.0)
        };
        let inside = |c: f64| (0.0..=1.0).contains(&c);
        for (row, &(a, k, b, a_kept, b_kept, keeps)) in rows.iter().enumerate() {
            for f in 0..16_u8 {
                let case = format!("row {row} frame {f:04b}");
                let base = [(0.1, 0.3), (0.2, 0.2), a, k, b, (0.8, 0.2), (0.9, 0.3)];
                let mut traced: Vec<Point3> = base.iter().map(|&p| at(f, p)).collect();
                // where A and B are in the curve's order
                let (ia, ib) = if f & 8 == 0 {
                    (2, 4)
                } else {
                    traced.reverse();
                    (4, 2)
                };
                let k_pt = traced[3];
                if keeps {
                    // the guard holds the traced handles, A outside the domain, on each axis
                    for axis in [Axis::U, Axis::V] {
                        let h = [traced[1], traced[2], k_pt, traced[4], traced[5]];
                        assert!(flattening_would_cusp(h, axis, &DOM, (0.01, 0.01)), "{case}");
                    }
                }
                let mut up = traced.clone();
                let changed = fix_boundary_curves(&mut up, &DOM, 0.01, 0.01).expect("unbounded");
                assert!(changed, "{case}");
                for (i, kept) in [(ia, at(f, a_kept)), (ib, at(f, b_kept))] {
                    let q = up[i];
                    assert!(inside(q.x) && inside(q.y), "{case} {i}: {q:?}");
                    // on the boundary exactly where the row puts it there
                    for (got, want) in [(q.x, kept.x), (q.y, kept.y)] {
                        if want == 0.0 || want == 1.0 {
                            assert_eq!(got, want, "{case} {i}");
                        }
                    }
                    // the whole leg through K: the stored tangent there, direction and length
                    let (got, want) = (q - k_pt, kept - k_pt);
                    assert!(
                        (got - want).length() <= 1e-8 * want.length(),
                        "{case} {i}: {q:?} against {kept:?}"
                    );
                }
                let ample = plane(1.0, 1.0, 0.1);
                let mut p = traced.clone();
                assert!(run(&mut p, &ample).expect("bounded"), "{case}");
                assert_eq!(p, up, "{case}");
                assert!(!ample.refused(), "{case}");
                // a kept A moves (0.000398, 0.000199) in both rows: a span bound of 4/9 0.000597
                let spent = ample.spent();
                let counted = if keeps {
                    (2.65e-4..2.66e-4).contains(&spent)
                } else {
                    spent > 0.0 && spent <= 0.1
                };
                assert!(counted, "{case}: {spent}");
                let small = plane(1.0, 1.0, 1e-4);
                let mut p = traced;
                let e = run(&mut p, &small).unwrap_err();
                assert_eq!(
                    e.intersect_failure(),
                    Some(&IntersectFailure::MoveNotProved { budget: 1e-4 }),
                    "{case}"
                );
                assert!(small.refused(), "{case}");
            }
        }
    }

    #[test]
    fn a_knot_snap_alone_reports_a_boundary_change() {
        // Both handles lie to the right of the knot. Flattening
        // would reverse the tangent, so only the knot can move.
        let original = poly(0, (0.6, 0.1), (0.5, -0.02), (0.7, 0.2));
        let mut expected = original.clone();
        expected[3].y = 0.;
        let (mut plain, mut bounded) = (original.clone(), original);
        let a = fix_boundary_curves(&mut plain, &DOM, TOL, TOL).unwrap();
        let b = fix(&mut bounded, &[0., 1., 2.], &plane(1., 1., 1.));
        assert_eq!(plain, expected);
        assert_eq!(bounded, expected);
        assert!(a && b, "plain={a} bounded={b}");
    }

    #[test]
    fn exact_contact_does_not_project_both_handles_onto_the_same_ray() {
        for side in 0..4 {
            let traced = [
                (0.1, 0.2),
                (9.5e-7, 0.1),
                (8e-7, 3e-6),
                (9e-7, 0.),
                (8.5e-7, 3e-6),
                (9.5e-7, 0.1),
                (0.2, 0.2),
            ]
            .map(|(x, y)| map(side, x, y));
            let mut p = traced;
            let b = plane(1., 1., 1e-4);
            fix(&mut p, &[0., 1., 2.], &b);
            assert_eq!(p, traced, "side {side}");
            assert_eq!(b.spent(), 0.);
        }
    }

    #[test]
    fn a_one_sided_crossing_keeps_its_exact_contact() {
        for x in [9.5e-7, 1.1e-6] {
            let mut p = [
                (0.1, 0.2),
                (9.5e-7, 0.1),
                (9e-7, 1e-5),
                (9e-7, 0.),
                (x, 1e-5),
                (9.5e-7, 0.1),
                (0.2, 0.2),
            ]
            .map(|(x, y)| Point3::new(x, y, 0.));
            let mut limited = p;
            fix_boundary_curves_bounded(
                &Kernel::default(),
                &mut limited,
                &[0., 1., 2.],
                &DOM,
                1e-6,
                1e-5,
                &plane(1., 1., 1e-4),
            )
            .unwrap();
            fix_boundary_curves(&mut p, &DOM, 1e-6, 1e-5).unwrap();
            for p in [p, limited] {
                assert_ne!(p[2], p[3], "incoming tangent vanished: {p:?}");
                assert_ne!(p[4], p[3], "outgoing tangent vanished: {p:?}");
                assert_eq!(p[3].y, 0.);
            }
        }
    }

    #[test]
    fn restoring_a_crossing_keeps_the_exact_contact_on_the_other_axis() {
        for side in 0..4 {
            for reverse in [false, true] {
                let mut traced = [
                    (0.1, 0.2),
                    (9.5e-7, 0.1),
                    (8e-7, 3e-6),
                    (9e-7, 0.),
                    (1e-6, 3e-6),
                    (9.5e-7, 0.1),
                    (0.2, 0.2),
                ]
                .map(|(x, y)| map(side, x, y));
                if reverse {
                    traced.reverse();
                }
                let mut p = traced;
                let bound = plane(1., 1., 1e-4);
                assert!(fix(&mut p, &[0., 1., 2.], &bound));
                for i in [2, 4] {
                    assert_eq!(unmap(side, p[i]), (unmap(side, traced[i]).0, 0.));
                }
                let (cross, dot) = turn_through(p[2], p[3], p[4]);
                assert_eq!(cross, 0.);
                assert!(dot > 0.);
                let spent = bound.spent();
                assert!(spent > 0. && spent <= bound.budget);

                // At the intermediate budget only the first projection
                // would fit. It would leave both tangent legs on the same ray.
                for budget in [1e-6, 1e-10] {
                    let small = plane(1., 1., budget);
                    let mut p = traced;
                    fix(&mut p, &[0., 1., 2.], &small);
                    assert_eq!(p, traced);
                    assert_eq!(small.spent(), 0.);
                }
            }
        }
    }

    // The handle displacement is identical on each side. Only the other inner
    // control point changes the radius from 6.75e-5 to 1.35e-4.
    #[test]
    fn a_flattening_is_judged_by_the_radius_it_leaves_at_the_knot() {
        for side in 0..4 {
            let axis = if side < 2 { Axis::V } else { Axis::U };
            let ends = |far: f64| {
                [
                    (0.499_994, 9e-7 - far),
                    (0.499_997, 8e-7),
                    (0.5, 9e-7),
                    (0.500_003, 1e-6),
                    (0.500_006, 9e-7 + far),
                ]
                .map(|(x, y)| map(side, x, y))
            };
            let tol = (TOL, TOL);
            let bends = |far: f64| flattening_would_cusp(ends(far), axis, &DOM, tol);
            assert!(bends(2e-7), "side {side}");
            assert!(!bends(1e-7), "side {side}");
        }
    }

    /// The bounded rule's own pass judges a crossing as upstream's fix-up does. A knot at
    /// v = 1e-7 that turns back (its neighbours 9e-6 and `prev_v` above v = 0) is flattened by
    /// upstream's fix-up by more than the budget, 1e-6, so the rule replaces it and leaves that
    /// knot as it is. The crossing after it (as above, through K = (0.5, 9e-7)) has, as the
    /// previous span's other inner control point, that knot's neighbour: at 9e-6 it is 8.1e-6
    /// across from K, flattening would leave a radius of 1.7e-6 at K, and the crossing is kept (a
    /// check of the rule's guard: that span is tight at K as traced). Control: with it and the
    /// next span's point 1e-7 across from K, the radius left is 1.35e-4 and both neighbours are
    /// flattened onto K's v.
    #[test]
    fn the_bounded_rule_keeps_a_crossing_its_flattening_would_bend() {
        let polygon = |prev_v: f64, next_v: f64| -> Vec<Point3> {
            [
                (0.3, 0.2),
                (0.3, 0.1),
                (0.35, 9e-6),
                (0.4, 1e-7),
                (0.45, prev_v),
                (0.499_997, 8e-7),
                (0.5, 9e-7),
                (0.500_003, 1e-6),
                (0.500_006, next_v),
                (0.500_009, 1.2e-6),
            ]
            .iter()
            .map(|&(u, v)| Point3::new(u, v, 0.0))
            .collect()
        };
        for (prev_v, next_v, kept) in [(9e-6, 1.1e-6, true), (8e-7, 1e-6, false)] {
            let traced = polygon(prev_v, next_v);
            let b = plane(1.0, 1.0, 1e-6);
            let mut p = traced.clone();
            assert!(fix(&mut p, &[0.0, 1.0, 2.0, 3.0], &b), "{kept}");
            assert!(!b.refused(), "{kept}");
            // the knot that turns back is left as traced
            assert_eq!(p[..5], traced[..5], "{kept}");
            for i in [5, 7] {
                let v = if kept { traced[i].y } else { 9e-7 };
                assert!((p[i].y - v).abs() <= 1e-15, "{kept} {i}: {:?}", p[i]);
                assert_eq!(p[i].x, traced[i].x, "{kept} {i}");
            }
        }
    }

    #[test]
    fn a_later_flattening_cannot_leave_a_cusp_at_the_previous_knot() {
        for y in [9e-7, 6e-7] {
            let traced = [
                (0.25, 1e-6),
                (0.35, 9e-7),
                (0.399_997, 8e-7),
                (0.4, 9e-7),
                (0.400_003, 1e-6),
                (0.45, 9e-7),
                (0.5, y),
                (0.55, 3e-7),
                (0.6, 2e-7),
                (0.65, 1e-7),
            ]
            .map(|(x, y)| Point3::new(x, y, 0.0));
            for reverse in [false, true] {
                // A distant knot with handles farther than the budget forces
                // the bounded pass to make its own interior decisions.
                for budget in [None, Some(1e-5), Some(1e-6)] {
                    let mut p = traced.to_vec();
                    p.extend([
                        Point3::new(0.7, 9e-6, 0.0),
                        Point3::new(0.75, 0.01, 0.0),
                        Point3::new(0.8, 0.02, 0.0),
                    ]);
                    if reverse {
                        p.reverse();
                    }
                    if let Some(budget) = budget {
                        let bound = plane(1.0, 1.0, budget);
                        assert!(fix(&mut p, &[0.0, 1.0, 2.0, 3.0, 4.0], &bound));
                        assert!(!bound.refused());
                    } else {
                        assert!(fix_boundary_curves(&mut p, &DOM, TOL, TOL).unwrap());
                    }
                    if reverse {
                        p.reverse();
                    }
                    assert_eq!(p[5].y, y);
                    assert_eq!(p[10].y == 9e-6, budget == Some(1e-6));
                    if y == 9e-7 {
                        assert_eq!(p[4].y, p[3].y);
                    } else {
                        assert_eq!(p[2..=4], traced[2..=4]);
                    }
                }
            }
        }
    }

    #[test]
    fn spacing_cannot_create_a_cusp_at_the_edited_knot() {
        // The last span needs clipping. Re-aiming the first incoming
        // handle would reduce its end radius from 7.2e-4 to 1.7e-6,
        // or tighten an existing bend from 5.2e-6 to 1.6e-10.
        for (dx, y) in [(0.001, 0.01), (0.00001, 0.001)] {
            let mut original = [
                (0.1, 0.9),
                (0.2, 0.9),
                (0.5 - dx, y),
                (0.5, 5e-7),
                (0.5 + dx, 9e-7),
                (0.7, 0.2),
                (0.9, 0.5),
                (0.95, 0.5),
                (1.006, 0.5),
                (0.99999, 0.5),
            ]
            .map(|(x, y)| map(0, x, y));
            for reverse in [false, true] {
                let mut p = original;
                let bound = plane(1., 1., 0.01);
                assert!(fix(&mut p, &[0., 1., 2., 3.], &bound));
                let (edit, clip) = if reverse { (7, 1) } else { (2, 8) };
                assert_eq!(p[clip].x, 1.);
                assert_eq!(p[edit], original[edit]);
                original.reverse();
            }
        }
    }

    /// The outside first handle forces the bounded rule. At K2 (v = 6e-7) the cheaper spacing
    /// edit moves its previous handle from v = 9e-7 to 6.5e-7: the far inner control point of
    /// the span that leaves K1 flat (its handle, as traced, on K1's v, 3e-6 along). That
    /// would bend it at K1 with a radius of 3 (3e-6)² / (2 2.5e-7) = 5.4e-5, under the cusp
    /// scale of 1e-4, and K1's handles never moved, so no recheck could restore them. The
    /// edit is not made: the span leaves K1 as traced.
    #[test]
    fn a_spacing_edit_does_not_bend_the_flat_far_end_of_its_span() {
        for (d, v) in [(3e-6, 9e-7), (1e-6, 8.5e-7)] {
            let mut traced = [
                (1.0 / 65536.0, 0.25),
                (-1.0 / 128.0, 0.25),
                (0.4 - d, 9e-7),
                (0.4, 9e-7),
                (0.4 + d, 9e-7),
                (0.499_999_9, v),
                (0.5, 6e-7),
                (0.500_000_1, 5e-7),
                (0.65, 0.25),
                (0.8, 0.25),
            ]
            .map(|(x, y)| Point3::new(x, y, 0.0));
            // A horizontal clip to length 1/65536 would already
            // create an unsafe terminal bend. Give that leg room
            // while keeping the same compulsory clip.
            refuses_shortening(traced.to_vec());
            traced[0].y = 0.85;
            let mut p = traced;
            let b = plane(1.0, 1.0, 0.01);
            assert!(fix(&mut p, &[0.0, 1.0, 2.0, 4.0], &b));
            assert!(!b.refused());
            assert_eq!(p[1].x, 0.0);
            assert_eq!(p[2..=5], traced[2..=5]);
            // Catch the same move during the final polygon check,
            // including the already tight flat end (3e-5 to 6e-6).
            let mut moved = p;
            moved[5].y = 6.5e-7;
            assert!(!valid_repair(None, &p, &moved, &DOM, (TOL, TOL)).unwrap());
        }
    }

    /// The cheaper spacing edit collapses the outgoing tangent. Moving the
    /// incoming handle instead is safe only when the far handle remains
    /// long enough after clipping. At x = 0.004025 that move would take
    /// the radius from just above the cusp scale to just below it.
    #[test]
    fn a_spacing_edit_does_not_collapse_a_tangent() {
        for (start, slope, rise, inside, expected_v) in [
            (1.0 / 65536.0, 0., 9., false, 8.),
            // The same short leg permits an edit that eases the bend.
            (1.0 / 65536.0, 0., 7., false, 10.),
            (0.004025, 0., 9., true, 8.),
            (0.006, 0., 9., true, 6.),
            // For an oblique leg at 0.00277 the radius would drop
            // from 1.035e-4 to 1.019e-4 across the directional cusp
            // scale (1.031e-4). At 0.0028 it stays above.
            (0.00277, 0.25, 9., true, 8.),
            (0.0028, 0.25, 9., true, 6.),
        ] {
            let expected_v = expected_v / 1024.;
            let mut traced = [
                (start, 0.25),
                (-1.0 / 128.0, 0.25 + start * slope),
                (31.0 / 64.0, 1.0 / 128.0),
                (0.5, 1.0 / 128.0),
                (0.5, rise / 1024.0),
                (0.75, 0.25),
                (0.9, 0.25),
            ]
            .map(|(x, y)| Point3::new(x, y, 0.0));
            if !inside {
                refuses_shortening(traced.to_vec());
                traced[1].x = 0.;
            }
            let k = Kernel::default();
            let b = plane(1.0, 1.0, 0.01);
            let mut p = traced;
            fix_boundary_curves_bounded(&k, &mut p, &[0., 2., 3.], &DOM, 1e-6, 0.01, &b)
                .expect("fix");
            assert_eq!(p, traced);
            assert_ne!(p[4], p[3]);

            // A third span really leaves the domain, forcing the spacing
            // repair even when the first span can be proved inside.
            let mut p = traced.to_vec();
            p.extend(
                [(0.95, 0.25), (1.006, 0.25), (0.99999, 0.25)].map(|(x, y)| Point3::new(x, y, 0.)),
            );
            let b = plane(1.0, 1.0, 0.01);
            fix_boundary_curves_bounded(&k, &mut p, &[0., 2., 3., 4.], &DOM, 1e-6, 0.01, &b)
                .expect("fix");
            assert!(!b.refused());
            assert_eq!(p[8].x, 1.0);
            assert_eq!(p[1].x, 0.0);
            assert_eq!(p[3..7], traced[3..]);
            assert_ne!(p[4], p[3]);
            assert_eq!(
                p[2],
                Point3::new(31.0 / 64.0, expected_v, 0.0),
                "start={start} rise={rise}"
            );
        }
    }

    /// A surface of extrusion (and an offset of one) evaluates on its exact NURB net, so
    /// [`MoveBound::of`] bounds its boundary fix-ups and protects oblique crossings inside
    /// the tolerance band on uneven domains (tangency-labs/solidcraft#32149).
    #[test]
    fn a_surface_of_extrusion_and_its_offset_have_certified_bounds() {
        use crate::curve::curve::Curve;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::vector3d::Vec3;
        use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
        use crate::surface::offset_surface::OffsetSurface;
        use crate::surface::surf_of_extrusion::SurfOfExtrusion;

        let k = Kernel::default();
        let frame = Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Y);
        let arc = BSplineCurve::create_circle_segment(
            3,
            &frame,
            8.0,
            0.0,
            90.0,
            NurbCircleParam::Quadratic,
        )
        .expect("quarter arc");
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 150.0);
        let mut extrusion =
            SurfOfExtrusion::new(&k, Curve::from(arc), Point3::ZERO, Vec3::Z, domain, false)
                .expect("extrusion");
        extrusion.make_nurb(&k).expect("nurb");
        let surface = Surface::from(extrusion);
        let dom = surface.natural_uv_domain_with_nurb(&k).expect("domain");

        let b = MoveBound::of(&k, &surface, 1e-3).expect("extrusion bound");
        let off =
            Surface::from(OffsetSurface::new(&k, -1.0, surface.clone(), false, 0).expect("offset"));
        assert!(MoveBound::of(&k, &off, 1e-3).is_some());

        // Short monotone crossing inside the u_min tolerance band (u in [0, 1], v in [0, 150],
        // so L_u ~ 12.6 vs L_v = 1 -> uv_tol_v / uv_tol_u ~ 6.8 >= UNEVEN_SURFACE_RATIO):
        // bounded fix-up must keep the crossing instead of flattening it into a cusp.
        let tol_u = 1e-5 / (12.6 + 1.0);
        let tol_v = 1e-5 / 2.0;
        let u0 = dom.min().x;
        let v_mid = 0.5 * (dom.min().y + dom.max().y);
        let mut p = vec![
            Point3::new(u0 + 0.01, v_mid - 1.0, 0.0),
            Point3::new(u0 + 0.005, v_mid - 0.5, 0.0),
            Point3::new(u0 + 4e-7, v_mid - 1e-4, 0.0),
            Point3::new(u0 + 2e-7, v_mid, 0.0),
            Point3::new(u0, v_mid + 1e-4, 0.0),
            Point3::new(u0, v_mid + 0.5, 0.0),
            Point3::new(u0, v_mid + 1.0, 0.0),
        ];
        let traced = p.clone();
        let _ = fix_boundary_curves_bounded(&k, &mut p, &[0.0, 1.0, 2.0], &dom, tol_u, tol_v, &b)
            .expect("bounded fix");
        assert_eq!(p, traced, "extrusion crossing must not flatten into a cusp");
        assert!(!b.refused());
    }

    /// #32903: analytic surfaces evaluated directly from their B-spline net (`Sphere`, `Torus`,
    /// `SurfOfRevolution`, `SurfOfExtrusion`) get a `MoveBound` from that net so boundary
    /// flattening cannot pull a dropped UV trim past its tolerance budget.
    #[test]
    fn analytic_nurb_evaluated_surfaces_have_move_bounds() {
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::geom::extent1d::Extent1d;
        use crate::math::Vec3;
        use crate::surface::sphere::{Sphere, SphereOptions};
        use crate::surface::surf_of_extrusion::SurfOfExtrusion;
        use crate::surface::surf_of_revolution::SurfOfRevolution;
        use crate::surface::torus::{Torus, TorusOptions};

        let k = Kernel::default();
        let sphere = Surface::from(
            Sphere::new(
                &k,
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
                10.0,
                SphereOptions::default(),
            )
            .expect("sphere"),
        );
        let sb = MoveBound::of(&k, &sphere, 2e-5).expect("sphere bound");
        let sdom = sphere.natural_uv_domain_with_nurb(&k).expect("sphere dom");
        // Bound holds across interior knots and right up to the poles (order = 1 never divides by |N|).
        let (lu, lv) = sb
            .speed_over([sdom.u_min(), sdom.u_max()], [sdom.v_min(), sdom.v_max()])
            .expect("sphere speed");
        assert!(lu.is_finite() && lu > 0.0 && lv.is_finite() && lv > 0.0);

        let torus = Surface::from(
            Torus::new(
                &k,
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0),
                10.0,
                3.0,
                TorusOptions::default(),
            )
            .expect("torus"),
        );
        assert!(MoveBound::of(&k, &torus, 2e-5).is_some());

        let gen_line = Curve::from(Line::bounded(
            Point3::new(5.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            &Extent1d::from_min_max(0.0, 4.0),
            &crate::curve::line::BoundedLineOptions::default(),
        ));
        let rev = Surface::from(
            SurfOfRevolution::new(
                &k,
                gen_line.clone(),
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent2d::from_bounds(0.0, 0.0, 180.0, 4.0),
                false,
            )
            .expect("revolution"),
        );
        assert!(MoveBound::of(&k, &rev, 2e-5).is_some());

        let ext = Surface::from(
            SurfOfExtrusion::new(
                &k,
                gen_line,
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent2d::from_bounds(0.0, 0.0, 4.0, 3.0),
                false,
            )
            .expect("extrusion"),
        );
        assert!(MoveBound::of(&k, &ext, 2e-5).is_some());
    }

    /// Near a sphere pole where `|S_u|` varies sharply along the span and an interior control
    /// point leaves the domain, de Casteljau bisection in `span_bound_within` certifies the
    /// clamped move within a tight budget that the single-box `span_bound` overestimates, while
    /// still refusing a budget below the true 3D move.
    #[test]
    fn near_pole_sphere_clamp_is_certified_by_span_bisection() {
        use crate::math::Vec3;
        use crate::surface::sphere::{Sphere, SphereOptions};

        let k = Kernel::default();
        let sphere = Surface::from(
            Sphere::new(
                &k,
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
                5.4,
                SphereOptions::default(),
            )
            .expect("sphere"),
        );
        let bound = MoveBound::of(&k, &sphere, 5.5e-6).expect("sphere bound");
        let dom = Extent2d::from_bounds(0.0, 0.99418644, 0.0001463895, 0.99994048);
        let old = [
            Point3::new(0.0, 0.999940475, 0.0),
            Point3::new(0.000488319, 0.999772662, 0.0),
            Point3::new(0.000140881, 0.999604898, 0.0),
            Point3::new(0.000141361, 0.999437184, 0.0),
        ];
        let mut new = old;
        new[1].x = dom.u_max();

        // Single-box bound overestimates the move above budget (5.5e-6).
        let coarse = bound.span_bound(old, new, &dom).expect("coarse bound");
        assert!(coarse > 5.5e-6, "expected coarse > 5.5e-6, got {coarse:e}");

        // Bisection certifies the true clamped move well inside budget.
        let tight = bound
            .span_bound_within(&k, old, new, &dom, 5.5e-6)
            .expect("no error")
            .expect("certified within 5.5e-6");
        assert!(tight <= 5.5e-6 && tight > 0.0, "tight = {tight:e}");

        // Still refuses a budget smaller than the actual 3D move at t = 0.125.
        let eval_cubic = |pts: [Point3; 4], t: f64| {
            let s = 1.0 - t;
            let b = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
            let x = b[0] * pts[0].x + b[1] * pts[1].x + b[2] * pts[2].x + b[3] * pts[3].x;
            let y = b[0] * pts[0].y + b[1] * pts[1].y + b[2] * pts[2].y + b[3] * pts[3].y;
            (x, y)
        };
        let (ox, oy) = eval_cubic(old, 0.125);
        let (nx, ny) = eval_cubic(new, 0.125);
        let p_old = sphere
            .evaluate_point(
                &k,
                crate::geom::vector2d::Point2::new(
                    ox.clamp(dom.u_min(), dom.u_max()),
                    oy.clamp(dom.v_min(), dom.v_max()),
                ),
            )
            .expect("eval old");
        let p_new = sphere
            .evaluate_point(&k, crate::geom::vector2d::Point2::new(nx, ny))
            .expect("eval new");
        let actual = p_old.distance(p_new);
        assert!(
            tight >= actual,
            "certified bound {tight:e} must be >= actual move {actual:e}"
        );
        assert!(
            bound
                .span_bound_within(&k, old, new, &dom, actual * 0.5)
                .expect("no error")
                .is_none(),
            "must refuse budget below actual move {actual:e}"
        );
    }
}
