//! A face's control net, read for a client to show ([`ControlNets::face_net`]): the control points
//! of the B-spline surface a face lies on, their weights, the knots and degrees that place the
//! surface on them, which points are one point (a closed surface's seam, a pole), whether the face
//! is trimmed on its surface, and whether an edit of the net would take it. General to any kernel
//! that holds B-spline surfaces; what is drawn of it is the application's.
//!
//! The net is `count[0]` points along u by `count[1]` along v. `points[i * count[1] + j]` is the
//! point of the i-th u index and the j-th v index: row `i` holds the points of u index `i`.

use crate::Backend;

/// The most control points [`ControlNets::face_net`] reads of one face: a net larger than this is
/// refused ([`NetRefused::TooLarge`]) rather than sent to a client to draw.
pub const MAX_NET_POINTS: usize = 1 << 16;

/// The control net of the B-spline surface a face lies on ([`ControlNets::face_net`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceNet {
    /// Whether the surface is rational: then `weights` holds each point's weight.
    pub rational: bool,
    /// Whether the face is less than its surface's whole natural box. The net is the whole
    /// surface's all the same.
    pub trimmed: bool,
    /// Whether the face's normal in its shell is its surface's natural normal (`∂S/∂u × ∂S/∂v`);
    /// `None` for a face no shell uses.
    pub same_sense: Option<bool>,
    /// The degrees along u and v.
    pub degree: [usize; 2],
    /// The number of control points along u and v.
    pub count: [usize; 2],
    /// The knot vectors along u and v, each `count + degree + 1` long.
    pub knots: [Vec<f64>; 2],
    /// Whether each knot vector is clamped (its first and last `degree + 1` knots each one value).
    pub clamped: [bool; 2],
    /// Whether each knot vector is periodic (unclamped, its knots one period apart at both ends).
    pub periodic: [bool; 2],
    /// The surface's natural parameter box, `[[u0, u1], [v0, v1]]`.
    pub domain: [[f64; 2]; 2],
    /// The control points, Euclidean, row by row (u index major), in the body's frame.
    pub points: Vec<[f64; 3]>,
    /// Each point's weight, in the order of `points`, for a rational surface; `None` otherwise.
    pub weights: Option<Vec<f64>>,
    /// The groups of points that are one point, each `[u index, v index]`: a closed surface's
    /// seam twins, a pole's row. A point in no group stands alone.
    pub ties: Vec<Vec<[usize; 2]>>,
    /// `Ok` when a control-net edit takes this face as it is; else why it does not
    /// ([`NetRefused::Trimmed`], [`NetRefused::Periodic`], [`NetRefused::Unclamped`]).
    pub editable: Result<(), NetRefused>,
}

impl FaceNet {
    /// The point of u index `i` and v index `j`; `None` past the net.
    pub fn point(&self, i: usize, j: usize) -> Option<[f64; 3]> {
        let [rows, cols] = self.count;
        if i >= rows || j >= cols {
            return None;
        }
        i.checked_mul(cols).and_then(|row| row.checked_add(j)).and_then(|n| self.points.get(n)).copied()
    }
}

/// Why a kernel does not read a face's control net, or why an edit of it would not take the face
/// ([`FaceNet::editable`]).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NetRefused {
    /// The body has no face of that index.
    #[error("the body has no face {face} (it has {faces})")]
    NoFace {
        /// The face asked for.
        face: usize,
        /// How many faces the body has.
        faces: usize,
    },
    /// The face is not on a B-spline surface of its own: a plane, an analytic surface, a blend or
    /// a sweep by its definition. `kind` names the surface (`plane`, `cylinder`, `blend`, ...).
    #[error("the face is a {kind} surface, not a B-spline surface, so it has no control net")]
    NotSpline {
        /// The kind of surface the face is on.
        kind: &'static str,
    },
    /// The face is trimmed on its surface: its net reads, but an edit of it takes untrimmed faces
    /// only.
    #[error("the face is trimmed on its surface")]
    Trimmed,
    /// The surface's knots are periodic (unclamped, wrapping round): its net reads, but an edit of
    /// it takes clamped nets only.
    #[error("the surface's knots are periodic")]
    Periodic,
    /// The surface's knots are not clamped at both ends, so the net's outer lines are not the
    /// surface's boundary curves: its net reads, but an edit of it takes clamped nets only.
    #[error("the surface's knots are not clamped")]
    Unclamped,
    /// The net has more control points than a client is sent.
    #[error("the control net has {count} control points, more than the {max} shown")]
    TooLarge {
        /// The net's control points.
        count: usize,
        /// The most that are read.
        max: usize,
    },
    /// The body has no exact faces (a mesh body).
    #[error("the body has no exact faces")]
    NoRecord,
    /// The surface's knots or points are not a surface the kernel reads.
    #[error("the face's surface could not be read")]
    Unreadable,
}

impl NetRefused {
    /// The refusal's stable code, for a reply a client reads (`not_spline`, `trimmed`, ...).
    pub const fn code(&self) -> &'static str {
        match self {
            NetRefused::NoFace { .. } => "no_face",
            NetRefused::NotSpline { .. } => "not_spline",
            NetRefused::Trimmed => "trimmed",
            NetRefused::Periodic => "periodic",
            NetRefused::Unclamped => "unclamped",
            NetRefused::TooLarge { .. } => "too_large",
            NetRefused::NoRecord => "no_record",
            NetRefused::Unreadable => "unreadable",
        }
    }
}

/// Two control points that nearly coincide ([`NetCheck::near`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NearPair {
    /// The first point, `[u index, v index]` (the lower).
    pub a: [usize; 2],
    /// The second point.
    pub b: [usize; 2],
    /// How far apart they are.
    pub distance: f64,
    /// Their midpoint, in the body's frame.
    pub midpoint: [f64; 3],
    /// How far the surface moves at most when the two are joined at their midpoint (half their
    /// distance, for a polynomial surface); `None` for a rational surface.
    pub join_bound: Option<f64>,
}

/// Which way a crease run's gaps (slips left out) go along it ([`GapLaw`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapTrend {
    /// No step that counts: an even crease.
    Steady,
    /// Never shrinking: the crease softens along the run.
    Rising,
    /// Never growing: the crease sharpens along the run.
    Falling,
    /// Shrinking and growing again: the crease comes and goes.
    Turning,
}

/// The monotonic law a crease run's gaps keep, slips left out (no fitted curve: a hard stretch
/// and then any smooth fade is a design).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GapLaw {
    pub trend: GapTrend,
    /// The first gap kept.
    pub start: f64,
    /// The last gap kept.
    pub end: f64,
    /// The first and last index along the run of the hard stretch (gaps about 0) at its start or
    /// end, if any.
    pub hard: Option<[usize; 2]>,
}

/// One gap of a crease run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunGap {
    /// The index along the run.
    pub index: usize,
    /// The distance along the run from its start.
    pub position: f64,
    /// The distance between the two lines' points there.
    pub gap: f64,
}

/// A gap off its run's law.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GapOutlier {
    /// The index along the run.
    pub index: usize,
    /// The point of the two that is off its line's course, `[u index, v index]`.
    pub point: [usize; 2],
    pub gap: f64,
    /// The gap the law expects there (between its kept neighbours' gaps).
    pub law_gap: f64,
    /// `|gap - law_gap|`.
    pub off: f64,
    /// The part along the run of the gap's difference from its neighbours'.
    pub along: f64,
    /// The part across the run.
    pub across: f64,
    /// Whether the point slipped along the run rather than across it.
    pub along_run: bool,
}

/// Which index two neighbouring lines of a net differ in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetDirection {
    /// Two u indices: the run goes along v.
    U,
    /// Two v indices: the run goes along u.
    V,
}

/// A stretch where two neighbouring lines of the net nearly meet, but unevenly ([`NetCheck::creases`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CreaseRun {
    pub direction: NetDirection,
    /// The two lines' indices, `[k, k + 1]`.
    pub lines: [usize; 2],
    /// The first and last index along the run.
    pub run: [usize; 2],
    pub gaps: Vec<RunGap>,
    /// The monotonic law of the gaps that are not outliers.
    pub law: GapLaw,
    pub outliers: Vec<GapOutlier>,
    /// How often the gaps (outliers left out) turn from shrinking to growing or back.
    pub turns: usize,
    /// The knot value a crease would take there.
    pub parameter: f64,
    /// The multiplicity of a sharp crease there (the degree that way).
    pub multiplicity: usize,
    /// The midpoint of the run's middle gap, in the body's frame.
    pub midpoint: [f64; 3],
}

/// A knot value removed from a knot vector, and how many times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RemovedKnot {
    pub value: f64,
    pub times: usize,
}

/// Why a net's knots were not checked for removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnotSkip {
    /// A rational surface: the kernel's certified bound takes polynomial surfaces only.
    Rational,
    /// A knot vector not clamped.
    Unclamped,
    /// The tolerance is not a positive number.
    Tolerance,
    /// The kernel's certified bound of the removal is past the tolerance.
    PastTolerance,
    /// The kernel refused the removal or its bound.
    Failed,
}

impl KnotSkip {
    /// The reason's stable code, for a reply a client reads.
    pub const fn code(self) -> &'static str {
        match self {
            KnotSkip::Rational => "rational",
            KnotSkip::Unclamped => "unclamped",
            KnotSkip::Tolerance => "tolerance",
            KnotSkip::PastTolerance => "past_tolerance",
            KnotSkip::Failed => "failed",
        }
    }
}

/// Which knots of a net can be removed within a tolerance ([`NetCheck::knots`]).
#[derive(Clone, Debug, PartialEq)]
pub enum KnotCheck {
    /// These knots (u, then v) can be removed together; the surface stays within `bound` of
    /// itself, the kernel's certified bound, within the tolerance.
    Removable {
        removed: [Vec<RemovedKnot>; 2],
        /// The control points along u and v after the removal.
        count: [usize; 2],
        bound: f64,
    },
    /// No knot can be removed within the tolerance.
    NoneRemovable,
    /// The knots were not checked.
    Skipped(KnotSkip),
}

/// The findings on a face's control net ([`ControlNets::check_net`]): what a client turns into
/// hints. Every number is from the control points and knots themselves (no mesh).
#[derive(Clone, Debug, PartialEq)]
pub struct NetCheck {
    /// The net checked.
    pub net: FaceNet,
    /// The net's typical spacing: the median distance between neighbouring points.
    pub spacing: f64,
    /// The largest distance of a nearly coincident pair.
    pub near_limit: f64,
    /// The largest gap of a crease run.
    pub crease_limit: f64,
    /// The nearly coincident pairs, by index (not those of a crease run, nor points that are one
    /// point).
    pub near: Vec<NearPair>,
    /// Whether more pairs nearly coincide than are listed.
    pub near_truncated: bool,
    /// The uneven crease runs.
    pub creases: Vec<CreaseRun>,
    pub knots: KnotCheck,
}

/// Which control points of a net a move takes ([`ControlNets::move_net`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetPicks {
    /// These points, each `[u index, v index]`.
    Points(Vec<[usize; 2]>),
    /// Every point of these u indices.
    Rows(Vec<usize>),
    /// Every point of these v indices.
    Columns(Vec<usize>),
}

/// How a soft selection's weight falls from 1 at the picks ([`NetFalloff`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetFalloffShape {
    /// Straight down to 0 past the radius.
    Linear,
    /// Flat at the picks and at the radius's edge.
    Smooth,
}

/// A soft selection: the points within `radius` index steps of the picks move too, by a weight
/// that falls by `shape`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetFalloff {
    /// The most index steps from a pick a point moves at: 0 moves the picks alone.
    pub radius: u32,
    pub shape: NetFalloffShape,
}

/// A move of a face's control points ([`ControlNets::move_net`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NetMove {
    /// The face, by its index in the body's record.
    pub face: usize,
    pub picks: NetPicks,
    /// How far the picked points move, in the body's frame and units.
    pub offset: [f64; 3],
    pub falloff: Option<NetFalloff>,
}

/// Why a move of control points was refused ([`ControlNets::move_net`]).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum NetMoveRefused {
    /// The face's net cannot be edited: not a B-spline face, trimmed, periodic, ...
    #[error("{0}")]
    Net(NetRefused),
    /// A pick past the net, no picks, or an offset that is not finite or too large.
    #[error("the picked control points or the offset are not valid for this net")]
    Argument,
    /// The kernel refused the move (a seam that cannot follow it, a neighbour it cannot rebuild).
    #[error("the control points could not be moved: {0}")]
    Refused(String),
    /// This kernel does not move control points.
    #[error("this kernel does not move control points")]
    Unsupported,
}

/// What a move of control points did ([`ControlNets::move_net`]), for a client's reply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetMoved {
    /// The moved face, by its index in the body's record (the same before and after).
    pub face: usize,
    /// How many of the face's control points moved (a tied group counted once per point).
    pub moved_points: usize,
    /// The farthest any control point moved, in the body's units.
    pub largest_move: f64,
    /// Every face whose record the move changed, ascending: the moved face, and a neighbour whose
    /// edge or pcurves followed a moved boundary row.
    pub changed_faces: Vec<usize>,
}

impl NetMoveRefused {
    /// The refusal's stable code, for a reply a client reads.
    pub const fn code(&self) -> &'static str {
        match self {
            NetMoveRefused::Net(why) => why.code(),
            NetMoveRefused::Argument => "argument",
            NetMoveRefused::Refused(_) => "refused",
            NetMoveRefused::Unsupported => "unsupported",
        }
    }
}

/// A kernel's control nets ([`crate::OpKind::ControlNets`]).
pub trait ControlNets: Backend {
    /// The control net of the B-spline surface face `face` of `body` lies on (its index in the
    /// body's record), at most `max_points` points.
    ///
    /// # Errors
    /// [`NetRefused`]: no such face, a face not on a B-spline surface of its own, a net of more
    /// than `max_points` points, a body with no exact faces, a surface the kernel does not read.
    fn face_net(&self, body: &Self::Form, face: usize, max_points: usize) -> Result<FaceNet, NetRefused>;

    /// The findings on the control net of the B-spline surface face `face` of `body` lies on:
    /// nearly coincident control points, uneven crease runs, and the knots that can be removed
    /// within `tolerance` (in the body's units) with the kernel's certified bound. Read-only.
    ///
    /// # Errors
    /// As [`ControlNets::face_net`].
    fn check_net(&self, body: &Self::Form, face: usize, max_points: usize, tolerance: f64) -> Result<NetCheck, NetRefused>;

    /// `body` with the control points `mv` picks on its face moved by its offset (and the points
    /// around them by their falloff weight), the points tied to a moved one moving with it, and
    /// what the move did. The body keeps its faces and edges, each in its place; the edges and
    /// neighbours a moved boundary row touches follow it. A kernel that does not move control
    /// points refuses ([`NetMoveRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`NetMoveRefused`]: a face whose net cannot be edited, picks past the net, an offset not
    /// finite, a neighbour that cannot follow the move, a kernel that does not move points.
    fn move_net(&self, body: &Self::Form, mv: &NetMove) -> Result<(Self::Form, NetMoved), NetMoveRefused> {
        let _ = (body, mv);
        Err(NetMoveRefused::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_is_found_by_its_u_and_v_index_and_none_past_the_net() {
        let net = FaceNet {
            rational: false,
            trimmed: false,
            same_sense: Some(true),
            degree: [1, 1],
            count: [2, 3],
            knots: [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 0.5, 1.0, 1.0]],
            clamped: [true, true],
            periodic: [false, false],
            domain: [[0.0, 1.0], [0.0, 1.0]],
            points: (0..6).map(|n| [f64::from(n), 0.0, 0.0]).collect(),
            weights: None,
            ties: Vec::new(),
            editable: Ok(()),
        };
        assert_eq!(net.point(1, 2), Some([5.0, 0.0, 0.0]), "row 1 holds u index 1");
        assert_eq!(net.point(0, 1), Some([1.0, 0.0, 0.0]));
        assert_eq!(net.point(2, 0), None);
        assert_eq!(net.point(0, 3), None);
        assert_eq!(net.point(usize::MAX, usize::MAX), None);
    }

    #[test]
    fn refusals_have_their_own_codes_and_say_control_net() {
        let all = [
            NetRefused::NoFace { face: 3, faces: 2 },
            NetRefused::NotSpline { kind: "plane" },
            NetRefused::Trimmed,
            NetRefused::Periodic,
            NetRefused::Unclamped,
            NetRefused::TooLarge { count: 10, max: 5 },
            NetRefused::NoRecord,
            NetRefused::Unreadable,
        ];
        let mut codes: Vec<&str> = all.iter().map(NetRefused::code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        assert!(NetRefused::NotSpline { kind: "plane" }.to_string().contains("control net"));
        assert!(all.iter().all(|r| !r.to_string().contains("pole")), "the glossary's words");
    }

    /// A kernel with no move of its own refuses one with its own code, and every move refusal
    /// has a code of its own.
    #[test]
    fn a_kernel_without_a_move_refuses_it() {
        struct Reader;
        impl crate::Backend for Reader {
            type Form = ();
            type Error = crate::BackendError;
            const ID: crate::BackendId = crate::BackendId("reader");
            fn version(&self) -> &'static str {
                "0"
            }
            fn supports(&self, _: crate::OpKind) -> crate::Support {
                crate::Support::No
            }
            fn import(&self, _: &crate::record::brep::Brep) -> Result<(), crate::BackendError> {
                Ok(())
            }
            fn export(&self, _: &()) -> Result<crate::Exported, crate::BackendError> {
                Err(crate::BackendError::Invalid("no record".into()))
            }
        }
        impl ControlNets for Reader {
            fn face_net(&self, _: &(), _: usize, _: usize) -> Result<FaceNet, NetRefused> {
                Err(NetRefused::NoRecord)
            }
            fn check_net(&self, _: &(), _: usize, _: usize, _: f64) -> Result<NetCheck, NetRefused> {
                Err(NetRefused::NoRecord)
            }
        }
        let mv = NetMove { face: 0, picks: NetPicks::Rows(vec![1]), offset: [0.0, 0.0, 1.0], falloff: None };
        assert_eq!(Reader.move_net(&(), &mv).err(), Some(NetMoveRefused::Unsupported));
        let all = [NetMoveRefused::Argument, NetMoveRefused::Refused("why".into()), NetMoveRefused::Unsupported];
        let mut codes: Vec<&str> = all.iter().map(NetMoveRefused::code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        assert_eq!(NetMoveRefused::Net(NetRefused::Trimmed).code(), "trimmed");
    }
}
