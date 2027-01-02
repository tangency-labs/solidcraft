//! Why a development refuses, in solidcore's terms: a surface that does not lie flat (its
//! Gaussian curvature is not zero), a surface or a curve outside the exact class, a depth that
//! takes the neutral surface past its axis or its apex.
//!
//! Upstream: none. The development ([`crate::develop`]) is solidcore's own; SMLib has no
//! counterpart, so no failure stands for an upstream status.
//!
//! | Rust                         | Status difftest compares   |
//! |------------------------------|----------------------------|
//! | [`DevelopFailure`] of the wrong kind or out of range | `SM_ERR_INVALID_INPUT` |
//! | [`DevelopFailure`] of a degenerate development | `SM_ERR` |
//!
//! Deviations: not upstream. No failure names an entity: the kernel's development takes a
//! surface by value, and the caller that read it off a face names the face (ops'
//! `DevelopRefusal`).

use super::{ErrorKind, Failure, Reason, SM_ERR, SM_ERR_INVALID_INPUT};

/// Why a development refuses. Exhaustive on purpose: a caller that maps each refusal to its own
/// fails to compile when one is added, so none drifts to a status.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DevelopFailure {
    /// The surface's Gaussian curvature is not zero, so no map of it onto the plane keeps
    /// lengths (Gauss's Theorema Egregium): a sphere or a torus. `curvature` is a value it takes
    /// (a sphere's `1 / R²`; a torus's at its outer equator, `1 / (r (R + r))`).
    NotDevelopable {
        /// A Gaussian curvature the surface takes (1/mm²), not zero.
        curvature: f64,
    },
    /// The surface is not a plane, a right circular cylinder or a right circular cone, whose
    /// developments are closed forms: its development is the certified class's.
    NotExactClass,
    /// The image in the flat of a segment of the surface's parameters is neither a line nor a
    /// circular arc (a line across both of a cone's parameters is a spiral): its development is
    /// the certified class's.
    NoExactImage,
    /// A cylinder's radius is not above 0.
    Radius {
        /// The radius.
        radius: f64,
    },
    /// A cone's half angle is not in `(0, π/2)` in size.
    HalfAngle {
        /// The half angle (radians).
        half_angle: f64,
    },
    /// A plane's axes have no area between them (one has no length, or they are parallel).
    DegenerateAxes,
    /// A surface's frame is not orthonormal.
    FrameNotOrthonormal,
    /// The depth takes a cylinder's neutral surface onto or past its axis: `radius + depth` is
    /// not above 0.
    NeutralRadius {
        /// The neutral radius, `radius + depth`.
        radius: f64,
    },
    /// The point lies on or past the apex of the cone's neutral surface: `r + depth cos α` is not
    /// above 0 there, `r` the cone's radius at the point.
    PastApex {
        /// The neutral surface's radius at the point, `r + depth cos α`.
        radius: f64,
    },
    /// The parameter point lies behind the source cone's apex, off the cone: its radius there,
    /// `r(v) = r0 + v tan α`, is below 0.
    BehindApex {
        /// The source cone's radius at the point, `r(v)`.
        radius: f64,
    },
    /// The flat point is a cone's apex, the flat's origin: no angle round the axis is its. Or a
    /// flat curve reaches it, or comes nearer to it than the bound asked, where the fold turns
    /// without limit.
    AtApex,
    /// A flat curve to fold onto a cone meets the ray from the apex away from the anchor, or comes
    /// nearer to it than the bound asked: a flat point there has two places on the cone, one each
    /// way round.
    BehindApexCut,
    /// A curve to fold lies out of the flat: `off` is its farthest coordinate from it.
    OffFlat {
        /// The coordinate, along the flat's normal.
        off: f64,
    },
    /// An edge to be laid onto another has no length: its two ends are one point.
    EdgeNoLength,
    /// Two images of one edge, to be laid end on end, differ in length by more than their
    /// images' stated bounds and the rounding of their ends allow.
    EdgesDiffer {
        /// The length of the edge that is moved.
        from: f64,
        /// The length of the edge it is laid onto.
        to: f64,
        /// The most the lengths may differ by: the images' bounds and the ends' rounding.
        allowed: f64,
    },
    /// Two images of one edge, laid where their faces lie, are not one curve: the distance
    /// compared, or the proved bound on it, is `gap`, past what their bounds, placements and
    /// rounding allow.
    ImagesApart {
        /// The distance compared (two points, a point and a segment), or the bound on the
        /// images' distance a comparison by data or sagitta gives.
        gap: f64,
        /// The most they may lie apart: the images' bounds and the comparison's rounding.
        allowed: f64,
    },
    /// A flat line to lay a tangent surface along is not a ruling of the surface: its far end lies
    /// `off` from the ruling through its near end, past the `allowed` slack and rounding.
    NotRuling {
        /// The far end's distance from the ruling through the near end.
        off: f64,
        /// The most it may lie off: the caller's slack and the rounding of the distance.
        allowed: f64,
    },
    /// An input number is not finite.
    NotFinite,
    /// A start pose's direction box holds no unit vector: a heading needs one.
    NoUnitDirection,
    /// The face has no loop, or a loop has no edge: there is no boundary to lay flat.
    NoLoops,
    /// A loop's developed image does not close: walked once round, it ends a proved distance from
    /// its start or heads a proved amount off it. The loop goes round a part of the surface that
    /// does not lie flat in one piece (a band round a cone or a cylinder): a cut makes a face that
    /// does.
    LoopOpen {
        /// The loop's index in the face.
        index: usize,
        /// The least distance proved between the loop's developed end and its start.
        gap: f64,
        /// The least length proved of the difference of the two unit headings.
        turn: f64,
    },
    /// Two consecutive edges of a loop do not join within the loop's room: the gap between one
    /// edge's end and the next edge's start is past what the join may widen the loop by, and a
    /// connector is not a loop's own join. `edge` is the edge whose start the gap lies before (the
    /// closing gap is `edge` = the loop's edge count); `gap` is infinite when the join is not proved.
    VertexGap {
        /// The loop's index in the face.
        loop_index: usize,
        /// The index of the edge the gap lies before.
        edge: usize,
        /// The proved gap's length on the surface's flat image, or infinity.
        gap: f64,
    },
    /// The flat point's preimage on the surface is proved only within `bound`, not `target`: the
    /// point lies off the surface's development, or the guess is too far from it.
    NoCertifiedInverse {
        /// The best distance proved.
        bound: f64,
        /// The distance asked.
        target: f64,
    },
    /// The surface or the curve has no B-spline form the certified class reads (a `Surface::Spline`
    /// or `RationalSpline` with finite points, positive weights and fitting knots; a `Curve2`
    /// likewise).
    NotSpline,
    /// The surface's straight lines run along neither of its parameters as one straight piece each
    /// (degree 1 on two rows of controls), so they can't be read off it.
    NoRulings,
    /// The surface is curved both ways, so that lengths on it change when it is laid flat.
    Stretches {
        /// By about what share of themselves, at most.
        share: f64,
    },
    /// A coefficient of the Gaussian curvature's numerator on one knot cell is not zero within its
    /// enclosure: the surface does not lie flat there.
    CurvatureNotZero {
        /// The cell's knot spans (u, v).
        cell: [usize; 2],
        /// The coefficient's powers (s, t) in the cell's scaled parameters.
        coefficient: [usize; 2],
        /// The coefficient (the middle of its enclosure).
        value: f64,
        /// Its enclosure's half width.
        bound: f64,
    },
    /// Two pieces of the surface meet along a knot line with tangent planes not proved the same: a
    /// crease. A fold is two faces.
    Crease {
        /// The knot's direction: 0 a u knot, 1 a v knot.
        direction: usize,
        /// The knot.
        knot: f64,
    },
    /// The curve leaves the knot cells the flat certificate covers between these parameters, or a
    /// surface's domain runs past its knots there: past them it is no face's, and is not extended.
    OffSurface {
        /// The curve's parameters.
        t: [f64; 2],
    },
    /// The curve's speed or the surface's normal is not proved non-zero between these parameters
    /// (an apex, an edge of regression, a stationary point of the curve).
    Singular {
        /// The curve's parameters.
        t: [f64; 2],
    },
    /// A pcurve of a loop crosses the straight parameter segment from the anchor to a hole's start,
    /// or leaves an end of it tangent to the segment: the segment is not inside the face.
    SegmentCrossesLoop {
        /// The parameters of the pcurve's piece that meets the segment.
        t: [f64; 2],
    },
    /// The depth takes the neutral surface onto or past the source's centres of curvature between
    /// these parameters: `1 - depth κ` is not proved above 0.
    PastFocal {
        /// The curve's parameters.
        t: [f64; 2],
    },
    /// The curve touches a knot line of the surface, runs within rounding of it, or starts, ends or
    /// turns within rounding of it, between these parameters: it is not proved on one piece.
    KnotLine {
        /// The curve's parameters.
        t: [f64; 2],
    },
    /// The lift of a flat point reaches `reach` in parameters from its guess, past the verification
    /// box's half width `delta`, so no preimage is proved inside the box.
    NoCertifiedReach {
        /// The reach proved, in parameters.
        reach: f64,
        /// The box's half width, in parameters.
        delta: f64,
    },
    /// No net within the span budget is proved within `target` of the developed curve; `bound` is
    /// the best proved, on the span between these parameters.
    NotCertified {
        /// The span's parameters.
        t: [f64; 2],
        /// The best bound proved there.
        bound: f64,
        /// The bound asked.
        target: f64,
    },
}

impl DevelopFailure {
    /// The status the failure is compared with (a comparison detail; there is no upstream
    /// counterpart): `SM_ERR_INVALID_INPUT` for input of the wrong kind or out of range, `SM_ERR`
    /// for input whose development is degenerate.
    pub(crate) const fn comparison_status(&self) -> i32 {
        match self.kind() {
            ErrorKind::InvalidInput | ErrorKind::OutsideDomain => SM_ERR_INVALID_INPUT,
            _ => SM_ERR,
        }
    }

    /// The failure's stable [`ErrorKind`]: [`ErrorKind::InvalidInput`] for a surface or a curve
    /// that is not of the kind asked and for numbers out of range; [`ErrorKind::OutsideDomain`]
    /// for a depth or a point past the neutral surface's axis or apex, or behind the source's
    /// apex; [`ErrorKind::Degenerate`] for a plane with no area between its axes, the apex itself
    /// and an edge with no length; [`ErrorKind::InvalidInput`] also for two images of one edge
    /// that differ in length or are not one curve, and for a flat line that is no ruling.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::NotDevelopable { .. }
            | Self::NotExactClass
            | Self::NoExactImage
            | Self::Radius { .. }
            | Self::HalfAngle { .. }
            | Self::FrameNotOrthonormal
            | Self::NotFinite
            | Self::NoUnitDirection
            | Self::NoLoops
            | Self::LoopOpen { .. }
            | Self::VertexGap { .. }
            | Self::EdgesDiffer { .. }
            | Self::ImagesApart { .. }
            | Self::NotRuling { .. }
            | Self::NotSpline
            | Self::NoRulings
            | Self::Stretches { .. }
            | Self::CurvatureNotZero { .. }
            | Self::Crease { .. }
            | Self::OffFlat { .. }
            | Self::SegmentCrossesLoop { .. } => ErrorKind::InvalidInput,
            Self::NeutralRadius { .. }
            | Self::PastApex { .. }
            | Self::BehindApex { .. }
            | Self::BehindApexCut
            | Self::OffSurface { .. }
            | Self::PastFocal { .. } => ErrorKind::OutsideDomain,
            Self::DegenerateAxes | Self::AtApex | Self::EdgeNoLength | Self::Singular { .. } => {
                ErrorKind::Degenerate
            }
            Self::KnotLine { .. } => ErrorKind::Unsupported,
            Self::NotCertified { .. }
            | Self::NoCertifiedInverse { .. }
            | Self::NoCertifiedReach { .. } => ErrorKind::NotConverged,
        }
    }
}

impl core::fmt::Display for DevelopFailure {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotDevelopable { curvature } => write!(
                f,
                "the surface does not lie flat: its Gaussian curvature is {curvature}, not 0"
            ),
            Self::NotExactClass => f.write_str(
                "the surface is not a plane, right circular cylinder or right circular cone",
            ),
            Self::NoExactImage => {
                f.write_str("the curve's image in the flat is neither a line nor a circular arc")
            }
            Self::Radius { radius } => write!(f, "the cylinder's radius {radius} is not above 0"),
            Self::HalfAngle { half_angle } => write!(
                f,
                "the cone's half angle {half_angle} is not between 0 and a quarter turn"
            ),
            Self::DegenerateAxes => f.write_str("the plane's axes span no area"),
            Self::FrameNotOrthonormal => f.write_str("the surface's frame is not orthonormal"),
            Self::NeutralRadius { radius } => write!(
                f,
                "the depth takes the neutral cylinder to radius {radius}, not above 0"
            ),
            Self::PastApex { radius } => write!(
                f,
                "the point lies past the neutral cone's apex: its radius there is {radius}"
            ),
            Self::BehindApex { radius } => write!(
                f,
                "the point lies behind the cone's apex: its radius there is {radius}"
            ),
            Self::AtApex => f.write_str("the point is the cone's apex, which has no angle"),
            Self::BehindApexCut => {
                f.write_str("the flat curve runs behind the cone's apex, seen from the anchor")
            }
            Self::OffFlat { off } => write!(f, "the curve to fold lies {off} out of the flat"),
            Self::EdgeNoLength => f.write_str("the edge to lay onto another has no length"),
            Self::EdgesDiffer { from, to, allowed } => write!(
                f,
                "the edge of length {from} cannot be laid onto the one of length {to}: they may \
                 differ by {allowed}"
            ),
            Self::ImagesApart { gap, allowed } => write!(
                f,
                "two images of one edge lie {gap} apart where their faces are laid, past {allowed}"
            ),
            Self::NotRuling { off, allowed } => write!(
                f,
                "the flat line is not a ruling: its far end lies {off} off the ruling through its \
                 near end, past {allowed}"
            ),
            Self::NotFinite => f.write_str("an input number is not finite"),
            Self::NoUnitDirection => f.write_str("the start direction holds no unit vector"),
            Self::NoLoops => f.write_str("the face has no loop with an edge to lay flat"),
            Self::LoopOpen { index, gap, turn } => write!(
                f,
                "loop {index} does not close when laid flat: it ends {gap} from its start and \
                 heads {turn} off it"
            ),
            Self::VertexGap {
                loop_index,
                edge,
                gap,
            } => write!(
                f,
                "loop {loop_index} does not join its edge {edge}: the gap {gap} is past the room of the join"
            ),
            Self::NoCertifiedInverse { bound, target } => write!(
                f,
                "the flat point's place on the surface is proved only within {bound}, not {target}"
            ),
            Self::NotSpline => f.write_str("the surface or curve has no B-spline form to read"),
            Self::NoRulings => f.write_str(
                "the surface's straight lines run along neither of its parameters in one piece",
            ),
            Self::Stretches { share } => write!(
                f,
                "the surface does not lie flat: lengths on it change by up to {share} of themselves"
            ),
            Self::CurvatureNotZero {
                cell,
                coefficient,
                value,
                bound,
            } => write!(
                f,
                "the surface does not lie flat on knot cell {cell:?}: the Gaussian curvature's \
                 coefficient {coefficient:?} is {value}, past its bound {bound}"
            ),
            Self::Crease { direction, knot } => write!(
                f,
                "the surface creases along its {} knot line {knot}",
                if *direction == 0 { "u" } else { "v" }
            ),
            Self::OffSurface { t: [a, b] } => write!(
                f,
                "the curve leaves the certified surface between {a} and {b}"
            ),
            Self::Singular { t: [a, b] } => write!(
                f,
                "the curve's speed or the surface's normal vanishes between {a} and {b}"
            ),
            Self::NoCertifiedReach { reach, delta } => write!(
                f,
                "the lift reaches {reach} in parameters, past the box's half width {delta}"
            ),
            Self::SegmentCrossesLoop { t: [a, b] } => write!(
                f,
                "a loop crosses the segment from the anchor between {a} and {b}"
            ),
            Self::PastFocal { t: [a, b] } => write!(
                f,
                "the depth passes the surface's centres of curvature between {a} and {b}"
            ),
            Self::KnotLine { t: [a, b] } => write!(
                f,
                "the curve runs on a knot line of the surface between {a} and {b}"
            ),
            Self::NotCertified {
                t: [a, b],
                bound,
                target,
            } => write!(
                f,
                "the developed curve is proved only within {bound} between {a} and {b}, not {target}"
            ),
        }
    }
}

impl crate::SolidError {
    /// [`crate::SolidError::Failed`] for a development that refuses with `failure`.
    #[must_use]
    #[cold]
    #[inline(never)]
    pub fn develop(operation: &'static str, failure: DevelopFailure) -> Self {
        Failure::new(operation, failure).into_error()
    }

    /// The development refusal behind this error, for a [`crate::SolidError::Failed`] with a
    /// [`Reason::Develop`].
    #[must_use]
    pub fn develop_failure(&self) -> Option<&DevelopFailure> {
        match self {
            Self::Failed(f) => match &f.reason {
                Reason::Develop(d) => Some(d),
                _ => None,
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SolidError;

    #[test]
    fn a_develop_failure_reads_back_with_its_kind() {
        let e = SolidError::develop("develop::test", DevelopFailure::NotExactClass);
        assert_eq!(e.develop_failure(), Some(&DevelopFailure::NotExactClass));
        assert_eq!(e.kind(), ErrorKind::InvalidInput);
        let past = SolidError::develop("develop::test", DevelopFailure::PastApex { radius: -1.0 });
        assert_eq!(past.kind(), ErrorKind::OutsideDomain);
        let differ = DevelopFailure::EdgesDiffer {
            from: 1.0,
            to: 2.0,
            allowed: 0.0,
        };
        assert_eq!(differ.kind(), ErrorKind::InvalidInput);
        assert_eq!(DevelopFailure::EdgeNoLength.kind(), ErrorKind::Degenerate);
        assert_eq!(
            DevelopFailure::BehindApex { radius: -1.0 }.kind(),
            ErrorKind::OutsideDomain
        );
    }
}
