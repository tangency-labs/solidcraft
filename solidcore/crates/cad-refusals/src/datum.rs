//! Why a datum construction refuses (solidcore-ops' `datum`, re-exported there), and its words.

/// Why a datum construction refuses, typed: what the construction found wrong with its inputs,
/// and the record index it reads where the refusal names one. solidcore-ops maps the kernel's
/// datum failures onto it exhaustively, so a new kernel refusal fails to compile there instead of
/// drifting.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum DatumRefusal {
    /// Two planes are parallel: they meet in no line.
    ParallelPlanes,
    /// Two lines are parallel: they have no closest pair of points.
    ParallelLines,
    /// A line is parallel to a plane: it meets it nowhere.
    LineParallelToPlane,
    /// A line is square to a plane: every plane through it is square to the plane.
    LineSquareToPlane,
    /// Two points coincide.
    CoincidentPoints,
    /// Three points lie on one line.
    CollinearPoints,
    /// A point lies on an axis, where the construction has no one answer.
    PointOnAxis,
    /// Two lines are skew: no plane holds both.
    NotCoplanar,
    /// An edge's curve is not straight. `edge` is the record's edge index, where the call read one.
    NotStraight {
        /// The record's edge index.
        edge: Option<usize>,
    },
    /// An edge's curve is not a circle. `edge` is the record's edge index, where the call read one.
    NotCircular {
        /// The record's edge index.
        edge: Option<usize>,
    },
    /// A reference direction is parallel to the axis it turns about.
    ReferenceAlongAxis,
    /// Two cylinders' axes are not parallel.
    AxesNotParallel,
    /// No plane touches both cylinders on the picked sides: they overlap, one lies inside the
    /// other, or they share an axis.
    NoSharedTangent,
    /// A point lies behind a cone's apex: the cone has no surface at its height.
    BehindApex,
    /// An arc-length solve did not converge.
    ArcLengthNotSolved,
    /// The tolerance needs a curve's length narrower than it is certified: its brackets are no
    /// narrower than `floor` (the pieces' rounding), and `asked` was needed.
    LengthBelowFloor {
        /// The width of bracket the tolerance needs.
        asked: f64,
        /// The narrowest bracket the curve's certified length reaches.
        floor: f64,
    },
    /// A direction has no length.
    NoDirection,
    /// The body has no vertex to choose from.
    NoVertex,
    /// A face has no axis: it is not a cylinder, cone or torus. `face` is the record's face index.
    NoAxis {
        /// The record's face index.
        face: Option<usize>,
    },
    /// A face has no centre: it is not a sphere or torus. `face` is the record's face index.
    NoCentre {
        /// The record's face index.
        face: Option<usize>,
    },
    /// A face's surface is not one of the analytic kinds. `face` is the record's face index.
    NotAnalytic {
        /// The record's face index.
        face: Option<usize>,
    },
    /// A chain of curves is not connected head to tail: curve `after` does not end where curve
    /// `after + 1` starts (within the linear tolerance).
    ChainNotConnected {
        /// The curve whose end is apart from the next one's start.
        after: usize,
    },
    /// A fraction outside 0 (the start) to 1 (the end) of a curve.
    PastEnd {
        /// The fraction asked.
        fraction: f64,
    },
}

impl std::fmt::Display for DatumRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ParallelPlanes => f.write_str("the planes are parallel"),
            Self::ParallelLines => f.write_str("the lines are parallel"),
            Self::LineParallelToPlane => f.write_str("the line is parallel to the plane"),
            Self::LineSquareToPlane => f.write_str("the line is square to the plane"),
            Self::CoincidentPoints => f.write_str("the points coincide"),
            Self::CollinearPoints => f.write_str("the points are on one line"),
            Self::PointOnAxis => f.write_str("the point is on the axis"),
            Self::NotCoplanar => f.write_str("the lines are not in one plane"),
            Self::NotStraight { edge: Some(edge) } => write!(f, "the edge {edge} is not straight"),
            Self::NotStraight { edge: None } => f.write_str("the curve is not straight"),
            Self::NotCircular { edge: Some(edge) } => write!(f, "the edge {edge} is not circular"),
            Self::NotCircular { edge: None } => f.write_str("the curve is not circular"),
            Self::ReferenceAlongAxis => {
                f.write_str("the reference direction is parallel to the axis")
            }
            Self::AxesNotParallel => f.write_str("the cylinders' axes are not parallel"),
            Self::NoSharedTangent => {
                f.write_str("no plane touches both cylinders on the picked sides")
            }
            Self::BehindApex => f.write_str("the point is behind the cone's apex"),
            Self::ArcLengthNotSolved => f.write_str("the arc-length solve did not converge"),
            Self::LengthBelowFloor { asked, floor } => write!(
                f,
                "the tolerance needs the length to {asked}, but it is certified no closer than {floor}"
            ),
            Self::NoDirection => f.write_str("the direction has no length"),
            Self::NoVertex => f.write_str("the body has no vertex"),
            Self::NoAxis { face: Some(face) } => {
                write!(f, "the face {face} is not a cylinder, cone or torus")
            }
            Self::NoAxis { face: None } => {
                f.write_str("the surface is not a cylinder, cone or torus")
            }
            Self::NoCentre { face: Some(face) } => {
                write!(f, "the face {face} is not a sphere or torus")
            }
            Self::NoCentre { face: None } => f.write_str("the surface is not a sphere or torus"),
            Self::NotAnalytic { face: Some(face) } => write!(
                f,
                "the face {face} is not a plane, cylinder, cone, sphere or torus"
            ),
            Self::NotAnalytic { face: None } => {
                f.write_str("the surface is not a plane, cylinder, cone, sphere or torus")
            }
            Self::PastEnd { fraction } => write!(
                f,
                "the fraction {fraction} is outside 0 (the start) to 1 (the end)"
            ),
            Self::ChainNotConnected { after } => write!(
                f,
                "the curve {after} of the chain does not end where the next one starts"
            ),
        }
    }
}
