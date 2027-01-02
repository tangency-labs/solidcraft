//! A fillet's radius law (`SmFilletLaw` and its kinds): constant, linear, B-spline, and the
//! law of control radii (`radii`). The surface intersector names it.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use crate::blend::fillet_section::section::GN_SHORT_PIECES;
use crate::blend::round_room;
use crate::blend::round_room::RoundRefusal;
use crate::error::blend::trace::defect;
use crate::error::blend::BlendFailure;
use crate::error::{Failure, SM_ERR_NULL_POINTER};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::object;
use crate::geom::vector3d::Point3;
use crate::math::det;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_fit::p1::ParamMethod;

mod arc_length;
mod hold_line;
mod radii;

pub use arc_length::ArcLengthMap;
pub use hold_line::{HoldPoint, HoldRefusal, HOLD_END_SLACK, HOLD_SAMPLES};

/// Why an evaluation asked for one derivative has it: it returns the point and the
/// derivative.
pub const ONE_DERIVATIVE: &str =
    "an evaluation asked for one derivative returns the point and the derivative";

/// The kind of a fillet law (CO-PORTED from unit `blend.fillet_executive_p1`): the
/// data of `SmFilletLaw` and its subclasses the variable-radius solver reads.
#[derive(Debug, Clone)]
pub enum FilletLawKind {
    /// `SmFilletLaw` itself.
    Base,
    /// `SmLinearFilletLaw`: the radius runs linearly from `start_radius` to
    /// `end_radius` (`m_dStartValue`, `m_dEndValue`).
    Linear {
        /// `GetStartRadius`.
        start_radius: f64,
        /// `GetEndRadius`.
        end_radius: f64,
    },
    /// `SmBSplineFilletLaw`: the radius is the x coordinate of `law_curve`
    /// (`m_pLawCurve`).
    BSpline {
        /// `GetLawCurve`.
        law_curve: BSplineCurve,
        /// `m_pExtendedLaw` (`GetExtendedCurve`): the extension of `law_curve` the
        /// evaluation creates once a parameter leaves the curve's domain
        /// (`blend::fillet_executive::p1`).
        extended_law: Option<BSplineCurve>,
    },
}

/// Which round a variable-radius law builds: what its radius measures (not upstream, which
/// builds the rolling ball only).
///
/// Both put the section's centre in the plane square to the edge at each point of it, the
/// same distance from both faces; they differ in the section that centre carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoundSection {
    /// The envelope of balls of radius `r(s)` rolled along the edge touching both faces:
    /// each section is the circle along which the envelope touches its ball, tilted from
    /// the plane square to the edge where the radius changes. The radius is the round's
    /// curvature across it and a ball of that radius touches it without cutting in.
    #[default]
    RollingBall,
    /// The circle of radius `r(s)` in the plane square to the edge at `s`, tangent there to
    /// both faces' sections: the section definition, whose cross-sections are circles in
    /// planes square to the spine (brep-bench's variable round). A section square to the edge
    /// cuts the round in that circle exactly.
    SquareToEdge,
}

/// Where the trace of a variable-radius round stops past the ends of a curved edge whose
/// law falls outward there (not upstream). Both rounds are the same between the edge's ends;
/// they differ in how far the surface runs on before the end faces trim it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunOn {
    /// Both ends run on by one share of the edge, the larger that keeps every falling end
    /// at a tenth of its radius or more.
    #[default]
    Held,
    /// Each end runs on by itself and stops where its own radius reaches a tenth of the
    /// end's, or where the trace turns back (#32976): it reaches further at the end where
    /// the radius grows. Builds rounds the held run-on is too short for, and the reverse.
    PerEnd,
    /// As [`Self::Held`], but on an edge that nearly closes on itself (a rim with a notch,
    /// #29650) the trace and the edge's extension stop half of the way to where its two ends
    /// meet.
    ShortOfOtherEnd,
    /// As [`Self::ShortOfOtherEnd`], and a point whose foot is on the edge's extension past one
    /// end, but which lies nearer the edge's other end, takes its station past that one.
    NearerEnd,
}

impl RunOn {
    /// Whether the edge's own run-on stops short of its other end.
    #[must_use]
    pub const fn stops_short(self) -> bool {
        matches!(self, Self::ShortOfOtherEnd | Self::NearerEnd)
    }
}

/// The pieces the short proofs of one fillet have enclosed (not upstream, #32976), counted across
/// its laws, its edges and its tries: every law of the fillet carries a clone of one counter. Its
/// rounds are solved one after another, so what is left at each proof is the same on every machine.
#[derive(Debug, Clone, Default)]
pub struct ProofWork(Arc<AtomicUsize>);

impl ProofWork {
    /// The pieces left of [`GN_SHORT_PIECES`].
    fn left(&self) -> usize {
        GN_SHORT_PIECES.saturating_sub(self.0.load(Ordering::Relaxed))
    }

    /// Counts `pieces` more.
    fn count(&self, pieces: usize) {
        self.0.fetch_add(pieces, Ordering::Relaxed);
    }
}

/// Not upstream: whether a law omitted a joint, by its smooth-fit construction or as rounding
/// ([`slope_rounding`]). The laws of one fillet and their clones share it, so a refused fillet
/// can try the existing split construction (#39682). A smooth fit records the omitted joint
/// even when evaluating its rounded controls cancels the slope difference, and apart from a jump
/// that the fork's limit takes for a corner ([`Self::jump`]).
#[derive(Debug, Clone, Default)]
pub struct RoundingLetBy {
    /// A slope jumped by more than the fork's limit at a joint omitted.
    jump: Arc<AtomicBool>,
    /// A joint of a smooth fit was omitted, whatever its slopes.
    smooth: Arc<AtomicBool>,
}

impl RoundingLetBy {
    /// Whether some law sharing this omitted such a joint.
    #[must_use]
    pub fn any(&self) -> bool {
        self.jump() || self.smooth.load(Ordering::Relaxed)
    }

    /// Whether the slope jumped at such a joint by more than the fork's limit for a corner. Where
    /// it did not, the joints omitted are those of a smooth fit alone.
    #[must_use]
    pub fn jump(&self) -> bool {
        self.jump.load(Ordering::Relaxed)
    }

    fn note_jump(&self) {
        self.jump.store(true, Ordering::Relaxed);
    }

    fn note_smooth(&self) {
        self.smooth.store(true, Ordering::Relaxed);
    }
}

/// A fillet law (`SmFilletLaw`, CO-PORTED from unit `blend.fillet_executive_p1`,
/// whose [`FilletLaw::evaluate`](crate::blend::fillet_executive::p1) lives in that
/// unit): the radius along the filleted edge and the extended edge curve it keeps.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // independent switches of one round, not exclusive states
pub struct FilletLaw {
    /// The law's class and its data.
    pub kind: FilletLawKind,
    /// `m_vEdgeMap`: the subset of the radius function that maps to the edge
    /// (`[0, 1]` by default).
    pub edge_map: Extent1d,
    /// `m_dEdgeArcLength` (`SetEdgeArcLength`).
    pub edge_arc_length: f64,
    /// `m_pExtended`: the extended edge curve.
    pub extended: Option<BSplineCurve>,
    /// Not upstream: the round the law builds ([`RoundSection::RollingBall`] by default).
    pub section: RoundSection,
    /// Not upstream: the law was read off its edge, each radius at the edge's own parameter
    /// ([`FilletLaw::measured_along_its_edge`]).
    pub measured: bool,
    /// Not upstream: where the round's trace stops past the edge ([`RunOn::Held`] by default).
    pub run_on: RunOn,
    /// Not upstream: the law stays on its edge's own parameter even where it has no corner
    /// inside that edge ([`FilletLaw::along_arc_length`] declines it): a piece of a chain
    /// whose law has a corner on some piece.
    pub keeps_parameter: bool,
    /// Not upstream: the round is one only tried since #32976, so its surface's proof takes the
    /// short way ([`Self::proves_shortly`]).
    pub short_proof: bool,
    /// Not upstream: the work of the fillet's short proofs; `None`: each proof counts by itself.
    pub proof_work: Option<ProofWork>,
    /// Not upstream: the round is not built as one face, or was refused as one
    /// ([`Self::dividing_at_rounding`]): the law keeps the fork's limit for a corner,
    /// without [`slope_rounding`], including a fitted law. Fitting along a closed edge
    /// ([`Self::along_arc_length`]) also sets it: where the law's slopes differ at the
    /// vertex one face need not close on itself, even though the interior joins are smooth.
    /// (Not where the closed edge's law could only be fitted at its own knots.)
    /// The existing split construction and its edge checks decide which pieces can be kept.
    ///
    /// It says only where the round is divided. Whether the law itself has a corner, and so
    /// which parameter it is read by, does not depend on it ([`Self::own_corner_parameters`]).
    pub divides_at_rounding: bool,
    /// Not upstream: what tells the fillet that a joint was omitted as smooth or rounding.
    pub rounding_let_by: RoundingLetBy,
    /// Not upstream: the law was fitted along its edge's arc length
    /// ([`FilletLaw::along_arc_length`]) to a law without corners, so its pieces join with one
    /// slope: a slope read off either side of one of its knots differs by rounding alone. On a
    /// piece halved down to a few hundred-thousandths of the edge that rounding is above what
    /// [`FilletLaw::corner_parameters`] takes for a corner (a control radius rounds by about
    /// 1e-16, and the slope divides that by the piece's length).
    pub joins_smoothly: bool,
    /// Not upstream: fitted along its edge ([`FilletLaw::along_arc_length`]), the law reads the
    /// radius at a joint of its pieces from each side of it ([`Self::with_joints_read_apart`]).
    pub joints_read_apart: bool,
    /// Not upstream: the knots of this fitted law ([`Self::joins_smoothly`]) that are the knots
    /// of the law it was fitted from, where a round divided at rounding
    /// ([`Self::divides_at_rounding`]) is divided, and nowhere else. Only those inside the edge.
    /// Empty for a law that was not fitted, or fitted from one without knots there, or on a closed
    /// edge without them: its own joints are then looked at.
    pub divided_at: Vec<f64>,
}

impl FilletLaw {
    /// A law of `kind` with the default edge map `[0, 1]`, no arc length and no
    /// extended edge curve (`SmFilletLaw::SmFilletLaw`).
    #[must_use]
    pub fn new(kind: FilletLawKind) -> Self {
        Self {
            kind,
            edge_map: Extent1d::from_raw(0.0, 1.0),
            edge_arc_length: 0.0,
            extended: None,
            section: RoundSection::RollingBall,
            measured: false,
            run_on: RunOn::Held,
            keeps_parameter: false,
            short_proof: false,
            proof_work: None,
            divides_at_rounding: false,
            rounding_let_by: RoundingLetBy::default(),
            joins_smoothly: false,
            joints_read_apart: false,
            divided_at: Vec::new(),
        }
    }

    /// This law dividing its round at rounding where `divides` ([`Self::divides_at_rounding`]),
    /// and telling `let_by` where it does not.
    #[must_use]
    pub fn dividing_at_rounding(mut self, divides: bool, let_by: &RoundingLetBy) -> Self {
        self.divides_at_rounding = divides;
        self.rounding_let_by = let_by.clone();
        self
    }

    /// This law reading the radius at a joint of its fitted pieces from each side of it, as every
    /// fitted law did before solidcraft#44624. The two readings differ by rounding, and a round
    /// divided at rounding ([`Self::divides_at_rounding`]) is then divided at such a joint, where a
    /// law read once there has none. Some rounds build only so. Such a law tells of a joint let by
    /// ([`RoundingLetBy`]) only where its slope jumps, so a round refused without one is not made
    /// again in strips, which took over a minute of some refusals.
    #[must_use]
    pub const fn with_joints_read_apart(mut self, apart: bool) -> Self {
        self.joints_read_apart = apart;
        self
    }

    /// This law building the round `section` ([`RoundSection`]).
    #[must_use]
    pub fn with_section(mut self, section: RoundSection) -> Self {
        self.section = section;
        self
    }

    /// This law with the round's trace stopped past the edge as `run_on` says ([`RunOn`]).
    #[must_use]
    pub const fn with_run_on(mut self, run_on: RunOn) -> Self {
        self.run_on = run_on;
        self
    }

    /// Whether the round's surface is proved with coarser pieces and a limit on the work
    /// ([`crate::blend::fillet_section::section::GnSectionFsg::proving_shortly`], #32976): a
    /// round that runs on in another way than [`RunOn::Held`], or along a chain that was refused
    /// before. A round tried before is proved as it was.
    #[must_use]
    pub fn proves_shortly(&self) -> bool {
        self.short_proof || self.run_on != RunOn::Held
    }

    /// This law counting its short proofs in `work`, the whole fillet's.
    #[must_use]
    pub fn with_proof_work(mut self, work: &ProofWork) -> Self {
        self.proof_work = Some(work.clone());
        self
    }

    /// The pieces a short proof of this law's round may still enclose.
    #[must_use]
    pub fn proof_pieces_left(&self) -> usize {
        self.proof_work
            .as_ref()
            .map_or(GN_SHORT_PIECES, ProofWork::left)
    }

    /// Counts the pieces a short proof of this law's round enclosed.
    pub fn count_proof_pieces(&self, pieces: usize) {
        if let Some(work) = &self.proof_work {
            work.count(pieces);
        }
    }

    /// This law staying on its edge's parameter ([`Self::keeps_parameter`]).
    #[must_use]
    pub fn keeping_parameter(mut self) -> Self {
        self.keeps_parameter = true;
        self
    }

    /// `IsLinearLaw`: a linear law, or a B-spline law of degree 1.
    ///
    /// # Errors
    ///
    /// Those of the law curve's `GetDegree`.
    pub fn is_linear_law(&self) -> Result<bool> {
        Ok(match &self.kind {
            FilletLawKind::Base => false,
            FilletLawKind::Linear { .. } => true,
            FilletLawKind::BSpline { law_curve, .. } => law_curve.degree()? == 1,
        })
    }

    /// `GetExtendedEdgeCurve`.
    #[must_use]
    pub const fn extended_edge_curve(&self) -> Option<&BSplineCurve> {
        self.extended.as_ref()
    }

    /// `SetExtendedEdgeCurve`.
    pub fn set_extended_edge_curve(&mut self, curve: Option<BSplineCurve>) {
        self.extended = curve;
    }

    /// `GetCornerParameters` (the fork's 6eecf04, not upstream): the parameters inside the
    /// fillet edge's interval `curve_interval` where the radius has a corner, ascending.
    /// For a B-spline law (`SmBSplineFilletLaw`), an interior knot of the law curve inside
    /// the edge map where its slope from the left and from the right differ, taken to the
    /// edge by the inverse of the map `Evaluate` applies (running from the interval's end
    /// when `reverse`); none for the other laws (the base's default). The fillet's centre
    /// curve and rails turn at such a parameter.
    ///
    /// The slope is the law curve's `x'` alone, as the fork's: the radius is the law
    /// curve's x at the curve parameter the edge map gives (`Evaluate`), its `y` not read,
    /// so a jump in `x'` is a corner of the radius the fillet is built with, and nothing
    /// else is.
    ///
    /// Deviation from the fork: an edge interval or edge map that is not finite or has no
    /// length is refused, where the fork returns no corners. And a jump no larger than rounding
    /// makes between two spans as short as those beside the knot ([`slope_rounding`]) is no
    /// corner, where the fork takes every jump over `1e-12` as one. A law fitted from a
    /// smooth law along an open edge's arc length ([`Self::joins_smoothly`]) has no interior
    /// corners unless a split was requested ([`Self::divides_at_rounding`]): neither rounding
    /// of its control radii nor a jump of the edge's curvature creates one. Closed edges
    /// retain the split and its checks that the pieces stay on their edges. A split requested
    /// of a law fitted from one with knots inside is at those knots ([`Self::divided_at`]).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an edge interval or edge map that is not finite or
    /// has no length; those of the law curve's `GetKnots` and `Evaluate`.
    pub fn corner_parameters(&self, curve_interval: &Extent1d, reverse: bool) -> Result<Vec<f64>> {
        let corners =
            self.corners_where(curve_interval, reverse, self.divides_at_rounding, |_| true)?;
        Ok(corners.into_iter().map(|(at, _)| at).collect())
    }

    /// Not upstream: the corners of the law itself, those of [`Self::corner_parameters`] with a
    /// jump that is only rounding let by, whether or not the round is to be divided there
    /// ([`Self::divides_at_rounding`]). A law without one is smooth and is read along its edge's
    /// arc length ([`Self::along_arc_length`]) by every try of its round alike.
    ///
    /// # Errors
    ///
    /// Those of [`Self::corner_parameters`].
    pub fn own_corner_parameters(
        &self,
        curve_interval: &Extent1d,
        reverse: bool,
    ) -> Result<Vec<f64>> {
        let corners = self.corners_where(curve_interval, reverse, false, |_| true)?;
        Ok(corners.into_iter().map(|(at, _)| at).collect())
    }

    /// Not upstream: whether a corner of the law ([`Self::corner_parameters`]) lies within
    /// `tol` of the edge parameter `t`. Only the knots there have their slopes evaluated: two
    /// evaluations of the law curve at such a knot and none elsewhere, where
    /// `corner_parameters` makes two at every knot. A trace asks this at each of its steps.
    ///
    /// # Errors
    ///
    /// Those of [`Self::corner_parameters`].
    pub fn has_corner_within(
        &self,
        curve_interval: &Extent1d,
        reverse: bool,
        t: f64,
        tol: f64,
    ) -> Result<bool> {
        let near = self.corners_where(curve_interval, reverse, self.divides_at_rounding, |at| {
            (t - at).abs() <= tol
        })?;
        Ok(!near.is_empty())
    }

    /// The corners of [`Self::corner_parameters`] whose edge parameter `wanted` takes, each with
    /// its knot of the law curve; the slopes at the other knots are not evaluated. `divides`:
    /// the round is divided at rounding ([`Self::divides_at_rounding`]).
    fn corners_where(
        &self,
        curve_interval: &Extent1d,
        reverse: bool,
        divides: bool,
        wanted: impl Fn(f64) -> bool,
    ) -> Result<Vec<(f64, f64)>> {
        for (ivl, what) in [
            (
                curve_interval,
                "a law's corners need a finite edge interval with length",
            ),
            (
                &self.edge_map,
                "a law's corners need a finite edge map with length",
            ),
        ] {
            if !(ivl.min().is_finite() && ivl.max().is_finite() && ivl.length() > 0.0) {
                return Err(SolidError::invalid_input(OP_CORNERS, what));
            }
        }
        let FilletLawKind::BSpline { law_curve, .. } = &self.kind else {
            return Ok(Vec::new());
        };
        let map_length = self.edge_map.length();
        let (knots, _) = law_curve.knots(None)?;
        let ivl = law_curve.natural_interval();
        let mut corners = Vec::new();
        let degree = law_curve.degree()?;
        let mut distinct = knots.clone();
        distinct.dedup();
        // each knot with a span on both sides of it
        for spans in distinct.windows(3) {
            let &[before, law_t, after] = spans else {
                continue;
            };
            if law_t <= ivl.min()
                || law_t >= ivl.max()
                || law_t <= self.edge_map.min()
                || law_t >= self.edge_map.max()
            {
                continue;
            }
            // the edge parameter of the knot (the inverse of the map in Evaluate)
            let t = (law_t - self.edge_map.min()) / map_length;
            let at = if reverse {
                curve_interval.max() - t * curve_interval.length()
            } else {
                curve_interval.min() + t * curve_interval.length()
            };
            if !wanted(at) {
                continue;
            }
            // The defining law is smooth here. Record the omitted joint before its slopes are
            // read: reconstructing them can cancel the very rounding being omitted. They only
            // tell whether the fork's limit takes the joint for a corner.
            // A requested strip build still uses the original classifier below.
            let omitted = self.joins_smoothly && !divides;
            if omitted {
                // (a law with its joints read apart is the one from before smooth fits were told:
                // its round was made in strips only where a slope jumped)
                if !self.joints_read_apart {
                    self.rounding_let_by.note_smooth();
                }
                if self.rounding_let_by.jump() {
                    continue;
                }
            }
            // The strips of a law fitted from one with knots inside meet at those knots. The
            // fit's other joints are its own: next to such a knot they can be so close that
            // rounding alone would cut slivers there.
            if self.joins_smoothly && divides && !self.divided_at.is_empty() {
                if self.divided_at.contains(&law_t) {
                    corners.push((at, law_t));
                }
                continue;
            }
            // slopes in the lower and the upper interval at the knot
            let left = law_curve.evaluate(law_t, 1, false, false)?;
            let right = law_curve.evaluate(law_t, 1, true, false)?;
            let (Some(radius), Some(left), Some(right)) = (left.first(), left.get(1), right.get(1))
            else {
                return Err(defect(OP_CORNERS, ONE_DERIVATIVE));
            };
            let (radius, d_left, d_right) = (radius.x, left.x, right.x);
            let rounding = if divides {
                0.0
            } else {
                slope_rounding(degree, radius, d_left, law_t - before)
                    + slope_rounding(degree, radius, d_right, after - law_t)
            };
            let (jump, limit) = (
                (d_left - d_right).abs(),
                EFF_ZERO * (1.0 + d_left.abs() + d_right.abs()),
            );
            if omitted || jump <= limit + rounding {
                if jump > limit {
                    self.rounding_let_by.note_jump();
                }
                continue;
            }
            corners.push((at, law_t));
        }
        if reverse {
            corners.reverse();
        }
        Ok(corners)
    }
}

/// How far rounding can take the slope of a law of `degree` at the end of a span of length
/// `span`, where the radius is `radius` and the slope `slope`.
///
/// The slope there is `degree (Q - P) / span`, `P` and `Q` the control radii at that end. Both
/// are at most `R = |radius| + |slope| span` in size, and each carries up to two roundings of
/// half an epsilon from the sum that made it and as much again from its product in the
/// evaluation: `2 epsilon R` each, `4 epsilon R` for the two.
fn slope_rounding(degree: usize, radius: f64, slope: f64, span: f64) -> f64 {
    let size = radius.abs() + slope.abs() * span;
    4.0 * degree as f64 * f64::EPSILON * size / span
}

const OP_CORNERS: &str = "blend::fillet_standard_solver::p1::FilletLaw::corner_parameters";

const OP_EVAL: &str = "blend::fillet_executive::p1::FilletLaw::evaluate";

/// A missing thing the executive built: a [`BlendFailure::Defect`] keeping the upstream
/// `NER` status `SM_ERR_NULL_POINTER`.
pub fn null_defect(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// `TOPO_BASE_TYPE`.
const TOPO_BASE_TYPE: i64 = 16000;

/// `SmFilletLaw_TYPE` (`TOPO_BASE_TYPE + 39`).
pub const FILLET_LAW_TYPE: i64 = TOPO_BASE_TYPE + 39;

/// `SmLinearFilletLaw_TYPE` (`TOPO_BASE_TYPE + 40`).
pub const LINEAR_FILLET_LAW_TYPE: i64 = TOPO_BASE_TYPE + 40;

/// `SmBSplineFilletLaw_TYPE` (`TOPO_BASE_TYPE + 41`).
pub const BSPLINE_FILLET_LAW_TYPE: i64 = TOPO_BASE_TYPE + 41;

impl FilletLaw {
    /// `GetLawCurve`: the B-spline radius function (`None` for the other kinds).
    #[must_use]
    pub const fn law_curve(&self) -> Option<&BSplineCurve> {
        match &self.kind {
            FilletLawKind::BSpline { law_curve, .. } => Some(law_curve),
            _ => None,
        }
    }

    /// `GetExtendedCurve`: the extension of the law curve the last out-of-domain
    /// evaluation created (`None` before that, and for the other kinds).
    #[must_use]
    pub const fn extended_curve(&self) -> Option<&BSplineCurve> {
        match &self.kind {
            FilletLawKind::BSpline { extended_law, .. } => extended_law.as_ref(),
            _ => None,
        }
    }

    /// `GetType`: the run-time type code of the law's class.
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        match &self.kind {
            FilletLawKind::Base => FILLET_LAW_TYPE,
            FilletLawKind::Linear { .. } => LINEAR_FILLET_LAW_TYPE,
            FilletLawKind::BSpline { .. } => BSPLINE_FILLET_LAW_TYPE,
        }
    }

    /// `GetTypeString`.
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        match &self.kind {
            FilletLawKind::Base => "SmFilletLaw_TYPE",
            FilletLawKind::Linear { .. } => "SmLinearFilletLaw_TYPE",
            FilletLawKind::BSpline { .. } => "SmBSplineFilletLaw_TYPE",
        }
    }

    /// `IsKindOf`: the law's own type, `SmFilletLaw_TYPE` or `SmObject_TYPE`.
    #[must_use]
    pub const fn is_kind_of(&self, t: i64) -> bool {
        t == self.type_code() || t == FILLET_LAW_TYPE || object::is_kind_of(t)
    }

    /// `Evaluate(dParameter, crCurveInterval, bReverseOrientation, dValues)`: the
    /// fillet radius at `parameter` of the edge interval `interval` and its first two
    /// derivatives with respect to that parameter (`reverse`: the law runs from the
    /// interval's end to its start).
    ///
    /// A linear law evaluates anywhere. A B-spline law maps the parameter through the
    /// edge map onto the law curve; a parameter within `SM_EFF_ZERO * (1 + |min| +
    /// |max|)` outside the curve's domain snaps to the end, a parameter further out
    /// continues the curve as its end span's polynomial (to twice the overshoot and at
    /// least a tenth of the domain) and keeps the extension for later evaluations. Inside the
    /// curve's domain it evaluates the curve itself even once an extension exists (not
    /// upstream, which then evaluates the extension everywhere, reproducing the curve only to
    /// rounding).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for the base law and for a zero-length `interval` of a B-spline law;
    /// [`SolidError::RoundRefused`] ([`RoundRefusal::LawRadiusUnusable`]) where a B-spline
    /// law continued past its curve gives a radius or slope that is not finite; the errors of [`BSplineCurve::create_continued_curve`]
    /// and [`BSplineCurve::evaluate`].
    pub fn evaluate(
        &mut self,
        parameter: f64,
        interval: &Extent1d,
        reverse: bool,
    ) -> Result<[f64; 3]> {
        self.evaluate_side(parameter, interval, reverse, true)
    }

    /// [`Self::evaluate`] with the flag upstream sets (`from_left`, `true`) for a B-spline
    /// law's evaluation at a knot of its curve passed as given (not upstream:
    /// [`Self::along_arc_length`] reads both sides). The flag set reads the span above the
    /// knot, unset the span below it (as [`Self::corner_parameters`] reads them).
    ///
    /// # Errors
    ///
    /// As [`Self::evaluate`].
    pub fn evaluate_side(
        &mut self,
        parameter: f64,
        interval: &Extent1d,
        reverse: bool,
        from_left: bool,
    ) -> Result<[f64; 3]> {
        let edge_map = self.edge_map;
        match &mut self.kind {
            FilletLawKind::Base => Err(SolidError::blend(OP_EVAL, BlendFailure::LawHasNoValue)),
            FilletLawKind::Linear {
                start_radius,
                end_radius,
            } => Ok(linear_evaluate(
                *start_radius,
                *end_radius,
                &edge_map,
                parameter,
                interval,
                reverse,
            )),
            FilletLawKind::BSpline {
                law_curve,
                extended_law,
            } => bspline_evaluate(
                law_curve,
                extended_law,
                &edge_map,
                parameter,
                interval,
                reverse,
                from_left,
            ),
        }
    }

    /// `SmVariableRadiusFS::GetFilletRadius`: the radius [`FilletLaw::evaluate`] gives at
    /// `parameter`. A corner's law interval can be narrowed to its setback
    /// (`FilletCorner::adjust_vertex_law_intervals`), so a station of the edge itself can
    /// be past the law's curve.
    ///
    /// Deviation: upstream's `SER` inside that `double` function returns a failed
    /// evaluation's `SmStatus` (1001, 1007) as the radius; this returns the error instead
    /// (#21908), as the solvers' other law evaluations do.
    ///
    /// # Errors
    /// Those of [`FilletLaw::evaluate`], among them [`RoundRefusal::LawRadiusUnusable`]
    /// for a law continued past its curve to a radius the solver cannot use (#2706).
    pub fn fillet_radius(
        &mut self,
        parameter: f64,
        interval: &Extent1d,
        reverse: bool,
    ) -> Result<f64> {
        let [radius, _, _] = self.evaluate(parameter, interval, reverse)?;
        Ok(radius)
    }
}

/// `SmLinearFilletLaw::Evaluate`.
fn linear_evaluate(
    start_value: f64,
    end_value: f64,
    edge_map: &Extent1d,
    parameter: f64,
    interval: &Extent1d,
    reverse: bool,
) -> [f64; 3] {
    // Map dParameter into domain of Law which is contained in the edge map.
    let d_min = interval.min();
    let d_max = interval.max();
    let t_norm = if reverse {
        (d_max - parameter) / (d_max - d_min)
    } else {
        (parameter - d_min) / (d_max - d_min)
    };
    let t = edge_map.min() + t_norm * (edge_map.max() - edge_map.min());

    // evaluate function, 1st, and 2nd derivatives at param = dParameter
    let value = start_value + t * (end_value - start_value);
    let end_map_value = start_value + edge_map.max() * (end_value - start_value);
    let start_map_value = start_value + edge_map.min() * (end_value - start_value);
    let mut deriv1 = (end_map_value - start_map_value) / interval.length();
    let deriv2 = 0.0;

    // negate 1st derivatives for reversed orientations
    if reverse {
        deriv1 = -deriv1;
    }

    [value, deriv1, deriv2]
}

/// `SmBSplineFilletLaw::Evaluate`.
fn bspline_evaluate(
    law_curve: &BSplineCurve,
    extended_law: &mut Option<BSplineCurve>,
    edge_map: &Extent1d,
    parameter: f64,
    interval: &Extent1d,
    reverse: bool,
    from_left: bool,
) -> Result<[f64; 3]> {
    if interval.length() == 0.0 {
        return Err(SolidError::blend(OP_EVAL, BlendFailure::LawIntervalEmpty));
    }

    // select function to evaluate
    let law = extended_law.as_ref().unwrap_or(law_curve);

    // Compute the scale difference between the parameters of the map and the curve.
    let ivl = law.natural_interval();
    let crv_ivl_size = interval.length();
    let map_ivl_size = edge_map.length();
    let param_scale = crv_ivl_size / map_ivl_size;

    // Map parameter to unitized range accounting for bReverseOrientation
    let d_min = interval.min();
    let d_max = interval.max();

    let t = if reverse {
        (d_max - parameter) / (d_max - d_min)
    } else {
        (parameter - d_min) / (d_max - d_min)
    };

    // Map parameter back to interval of the curve.
    let mut law_t = edge_map.evaluate(t);

    // Not upstream: within the law curve's own domain (its ends snapped within the parameter
    // tolerance, as below) the law is its curve. An extension an earlier evaluation past the
    // domain cached continues the curve there, but evaluated inside the domain it only
    // reproduces the curve to rounding (3e-15 where the curve is 0), which upstream reads
    // once the extension exists.
    let curve_ivl = law_curve.natural_interval();
    if extended_law.is_some() {
        let curve_tol = EFF_ZERO * (1.0 + curve_ivl.min().abs() + curve_ivl.max().abs());
        let mut on_curve = None;
        if curve_ivl.contains_value(law_t, 0.0) {
            on_curve = Some(law_t);
        } else if law_t < curve_ivl.min() && law_t + curve_tol > curve_ivl.min() {
            on_curve = Some(curve_ivl.min());
        } else if law_t > curve_ivl.max() && law_t - curve_tol < curve_ivl.max() {
            on_curve = Some(curve_ivl.max());
        }
        if let Some(at) = on_curve {
            return law_values(law_curve, at, param_scale, reverse, from_left);
        }
    }

    // when parameter is beyond current range
    let mut new_extension = None;
    if !ivl.contains_value(law_t, 0.0) {
        // select param space tolerance
        let scaled_tol = EFF_ZERO * (1.0 + ivl.min().abs() + ivl.max().abs());

        // Try to snap to begin point.
        if law_t < ivl.min() && law_t + scaled_tol > ivl.min() {
            law_t = ivl.min();
        }

        // Try to snap to end point.
        if law_t > ivl.max() && law_t - scaled_tol < ivl.max() {
            law_t = ivl.max();
        }

        // when parameter is still beyond current range
        if !ivl.contains_value(law_t, 0.0) {
            // create an extension of the curve to the requested param point
            // But extend farther than requested, so that we won't have to do this too often.
            // This doubles the extension distance:
            let mut ext_param = if law_t < ivl.min() {
                law_t - (ivl.min() - law_t)
            } else {
                law_t + (law_t - ivl.max())
            };
            // But never do a really tiny extension: it might get snapped to the end,
            // and therefor not extended at all.  [Fillet 308]
            let len = ivl.length();
            if ext_param < ivl.min() {
                if ext_param > ivl.min() - len / 10.0 {
                    ext_param = ivl.min() - len / 10.0;
                }
            } else if ext_param < ivl.max() + len / 10.0 {
                ext_param = ivl.max() + len / 10.0;
            }

            // precise extension (otherwise it adds another length of sIvl);
            // C-infinity works better than G1_G2.  [B551]
            // The law is the function x(t) of its parameter, so it is continued as one and
            // never wrapped round as a closed curve (#2706: upstream's CreateExtendedCurve
            // tests the curve for G1 closure, which fails on a law that is one point).
            new_extension = Some(law.create_continued_curve(ext_param)?);
        } // end need to extend fillet-radius function check after snapping to endPoints
    } // end need to extend fillet-radius function check

    if let Some(extension) = new_extension {
        // save and use the extended curve (the previous one is dropped)
        *extended_law = extension;
        if extended_law.is_none() {
            // create_extended_curve found the parameter inside the NURB's own bounds
            // (Ok(None)), which needs natural_interval and those bounds to disagree;
            // upstream would dereference the NULL curve here
            return Err(null_defect(
                OP_EVAL,
                "continuing the radius law past its curve gave no curve: the continuation is \
                 asked only for a parameter outside the law curve's natural interval, which \
                 lies inside its NURB bounds, so it always builds one",
            ));
        }
    }
    let law = extended_law.as_ref().unwrap_or(law_curve);
    let values = law_values(law, law_t, param_scale, reverse, from_left)?;

    // A law continued past its curve's ends is its end span's polynomial (#2706). Where
    // that overflows, the radius is one the solver cannot use: it is refused, naming the
    // station, rather than passed on. A continued radius that is finite is passed on even
    // when it is zero or below: past the edge's ends the solver only traces the round's
    // run-on, which the end faces trim away, and the round of a law positive along its
    // edge builds whatever its continuation does out there.
    let continued = !curve_ivl.contains_value(law_t, 0.0);
    if continued && !values.iter().all(|v| v.is_finite()) {
        let [radius, _, _] = values;
        return Err(round_room::refused(
            OP_EVAL,
            RoundRefusal::LawRadiusUnusable {
                at: (parameter - d_min) / (d_max - d_min),
                radius,
            },
        ));
    }
    Ok(values)
}

/// The radius and its first two derivatives by the edge parameter, from `law` at `law_t`
/// (`param_scale`: the edge interval's length over the edge map's; `reverse`: the law runs
/// from the interval's end).
fn law_values(
    law: &BSplineCurve,
    law_t: f64,
    param_scale: f64,
    reverse: bool,
    from_left: bool,
) -> Result<[f64; 3]> {
    let pv = law.evaluate(law_t, 2, from_left, true)?;
    let x = |i: usize| {
        pv.get(i).map(|v| v.x).ok_or_else(|| {
            SolidError::blend(
                OP_EVAL,
                BlendFailure::Defect {
                    why: "the radius law's evaluation returned fewer than the value and two \
                          derivatives it was asked for, which a B-spline evaluation always \
                          returns",
                },
            )
        })
    };

    let value = x(0)?;
    let mut deriv1 = x(1)? / param_scale;
    if reverse {
        deriv1 = -deriv1;
    }
    let deriv2 = x(2)? / (param_scale * param_scale);

    Ok([value, deriv1, deriv2])
}

impl FilletLaw {
    /// `SmLinearFilletLaw(dStartValue, dEndValue, pOptEdgeMap)`: a radius running
    /// linearly from `start_value` to `end_value`. The edge map is `edge_map` when
    /// given, and `[0, 1]` when absent or shorter than `SM_EFF_ZERO`.
    #[must_use]
    pub fn linear(start_value: f64, end_value: f64, edge_map: Option<&Extent1d>) -> Self {
        let mut law = Self::new(FilletLawKind::Linear {
            start_radius: start_value,
            end_radius: end_value,
        });
        if let Some(map) = edge_map {
            law.edge_map = *map;
        }
        if law.edge_map.length() < EFF_ZERO {
            law.edge_map = Extent1d::from_raw(0.0, 1.0);
        }
        law
    }

    /// `SmBSplineFilletLaw(pCurve, crEdgeMap)`: the radius is the x coordinate of
    /// `law_curve` (which the law takes over), and `edge_map` is the part of the
    /// curve's parameter range that maps onto the edge; `[0, 1]` when it is shorter
    /// than `SM_EFF_ZERO`.
    #[must_use]
    pub fn bspline(law_curve: BSplineCurve, edge_map: &Extent1d) -> Self {
        let mut law = Self::new(FilletLawKind::BSpline {
            law_curve,
            extended_law: None,
        });
        law.edge_map = *edge_map;
        if law.edge_map.length() < EFF_ZERO {
            law.edge_map = Extent1d::from_raw(0.0, 1.0);
        }
        law
    }

    /// `SmBSplineFilletLaw(crContext, dStartRadius, dEndRadius, dOuterRadius,
    /// dAngleSpan, dStartDeriv, dEndDeriv, pOptEdgeMap)`: an elliptical cosine/sine
    /// blend from `start_radius` to `end_radius` under an arc of `outer_radius`
    /// spanning `angle_span`, as a degree-2 B-spline interpolating 101 samples
    /// `(radius, angle, 0)` at chord-length parameters. An outer radius not above
    /// both end radii becomes their sum. `start_deriv` and `end_deriv` are unused, as
    /// upstream.
    ///
    /// # Errors
    ///
    /// Those of the interpolation (upstream keeps a law with a null curve; no input is
    /// known to make it fail).
    #[allow(clippy::too_many_arguments)] // upstream's constructor
    pub fn bspline_elliptical(
        start_radius: f64,
        end_radius: f64,
        mut outer_radius: f64,
        angle_span: f64,
        start_deriv: f64,
        end_deriv: f64,
        edge_map: Option<&Extent1d>,
    ) -> Result<Self> {
        let _ = (start_deriv, end_deriv);
        let mut map = Extent1d::from_raw(0.0, 1.0);
        if let Some(m) = edge_map {
            map = *m;
        }
        if map.length() < EFF_ZERO {
            map = Extent1d::from_raw(0.0, 1.0);
        }

        if outer_radius <= end_radius || outer_radius <= start_radius {
            // SE(SM_ERR) only logs
            outer_radius = end_radius + start_radius;
        }

        // Change from Hermite to Elliptical cosine/sine blending. In the case where
        // the dTotalAngle is 90 degrees it will produce an ellipse in the box case.
        let ivl = Extent1d::from_min_max(0.0, 1.0);

        let b = outer_radius - end_radius;
        let a = outer_radius - start_radius;
        let mut points = Vec::new();
        let mut params = Vec::new();
        for i in 0..=100u32 {
            let t = ivl.evaluate(f64::from(i) / 100.0);
            let t_ang = t * angle_span;
            let tan = det::tan(t_ang);
            let val = tan * a / b;
            let t_ang2 = det::atan(val);
            let x = a * det::cos(t_ang2);
            let y = b * det::sin(t_ang2);
            let rad = outer_radius - (x * x + y * y).sqrt();
            points.push(Point3::new(rad, t_ang, 0.0));
            params.push(t);
        }

        let law_curve = BSplineCurve::interpolate_points(
            &points,
            Some(&params),
            2,
            None,
            None,
            false,
            ParamMethod::ChordLength,
        )?;
        let mut law = Self::new(FilletLawKind::BSpline {
            law_curve,
            extended_law: None,
        });
        law.edge_map = map;
        Ok(law)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A linear law of radii 1, 2 and `last` turns at its middle by `2 (last - 3)`. Fitted
    /// smoothly it has no corner there, and says whether the fork's limit (`1e-12` of the slopes)
    /// would have one: a round refused is divided at such a jump whatever refused it. The laws of
    /// one fillet share the record, and a jump told once stays told.
    #[test]
    fn a_jump_let_by_is_told_from_a_joint_of_a_smooth_fit() {
        let edge = Extent1d::from_min_max(0.0, 10.0);
        let law = |last: f64, let_by: &RoundingLetBy| {
            let knots = [0.0, 0.0, 0.5, 1.0, 1.0];
            let mut law = FilletLaw::of_radii(1, &knots, &[1.0, 2.0, last], false)
                .unwrap()
                .dividing_at_rounding(false, let_by);
            law.joins_smoothly = true;
            law
        };
        let let_by = RoundingLetBy::default();
        assert!(!let_by.any() && !let_by.jump());
        for (last, jumps) in [(3.0, false), (3.0 + 1.0e-11, true), (3.0, true)] {
            let law = law(last, &let_by);
            assert!(law.corner_parameters(&edge, false).unwrap().is_empty());
            assert!(let_by.any(), "to {last}");
            assert_eq!(let_by.jump(), jumps, "to {last}");
        }
        // read apart, a law whose slope does not jump tells of nothing
        for (last, jumps) in [(3.0, false), (3.0 + 1.0e-11, true)] {
            let let_by = RoundingLetBy::default();
            let law = law(last, &let_by).with_joints_read_apart(true);
            assert!(law.corner_parameters(&edge, false).unwrap().is_empty());
            assert_eq!(let_by.any(), jumps, "read apart, to {last}");
        }
    }
}
