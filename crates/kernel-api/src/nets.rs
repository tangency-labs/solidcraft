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

    /// The spans along u and v: the knot intervals of non-zero length in the surface's own
    /// domain, which runs from the knot at index `degree` to the one at index `count` (the knots
    /// past them, in an unclamped vector, bound no part of the surface).
    pub fn spans(&self) -> [usize; 2] {
        let along = |knots: &[f64], degree: usize, count: usize| {
            knots.get(degree..=count).map_or(0, |own| own.iter().zip(own.iter().skip(1)).filter(|(a, b)| a < b).count())
        };
        let ([u, v], [p, q], [m, n]) = (&self.knots, self.degree, self.count);
        [along(u, p, m), along(v, q, n)]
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

/// How one face's control net is edited ([`ControlNets::edit_nets`]). Every edit keeps the body's
/// topology (its faces, edges, vertices and loops, in their order) and changes the surfaces of the
/// faces it names; only how a face's new surface is made differs from one edit to the next.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NetEdit {
    /// The face's surface refitted to `degree` along u and v, with `spans` spans of one length
    /// each way over the face's own parameter box. The refit is kept only within
    /// [`EditLimits::tolerance`] of the surface, by the kernel's certified bound.
    Rebuild {
        /// The degrees along u and v, each 1 to the record's most.
        degree: [usize; 2],
        /// The spans along u and v, each at least 1.
        spans: [usize; 2],
    },
}

/// An offset field over a face's normalised `[0, 1] x [0, 1]` parameter box (Edit Face,
/// [`ControlNets::field_face`]): a B-spline displacement kept apart from the surface it was made
/// on, so it can be added to that face again after the face changed upstream. `vectors` holds
/// `count[0] * count[1]` displacements, row by row (the u index first); `knots` are the u and v
/// knots on `[0, 1]`. A side whose rows are zero (one row for G0, two for G1, three for G2) keeps
/// its edge, and the continuity across it to that order.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FaceField {
    pub degree: [usize; 2],
    pub count: [usize; 2],
    pub knots: [Vec<f64>; 2],
    pub vectors: Vec<[f64; 3]>,
}

impl FaceField {
    /// Whether the field moves nothing.
    pub fn is_zero(&self) -> bool {
        self.vectors.iter().all(|v| v.iter().all(|c| *c == 0.0))
    }

    /// The displacement of net point `(i, j)`, `None` past the net.
    pub fn vector(&self, i: usize, j: usize) -> Option<[f64; 3]> {
        if i >= self.count[0] || j >= self.count[1] {
            return None;
        }
        self.vectors.get(i.checked_mul(self.count[1])?.checked_add(j)?).copied()
    }
}

/// What an Edit Face keeps still along one side of a face's box ([`ControlNets::face_field`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldLock {
    /// The side moves with the edit.
    #[default]
    Free,
    /// The side's edge stays where it is (its row of points does not move).
    G0,
    /// The side's edge and the tangent across it stay (two rows do not move).
    G1,
    /// The side's edge, tangent and curvature across it stay (three rows do not move).
    G2,
}

/// The locks on a face's four sides: `u_min` the side at the first u knot (net row 0), `u_max`
/// the last row, `v_min` the first column, `v_max` the last column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FieldLocks {
    pub u_min: FieldLock,
    pub u_max: FieldLock,
    pub v_min: FieldLock,
    pub v_max: FieldLock,
}

/// One control point moved by an Edit Face: its `(u, v)` index in the face's net and the
/// displacement, in the body's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointMove {
    pub at: [usize; 2],
    pub by: [f64; 3],
}

/// Control points moved together by one displacement, each by its weight of it: what an Edit Face
/// adds to its field for a move that follows an expression ([`ControlNets::field_plus`]).
#[derive(Clone, Debug, PartialEq)]
pub struct WeightedMove {
    /// Each point's `(u, v)` index in the field's net and its weight: 1 moves it all the way.
    pub points: Vec<([usize; 2], f64)>,
    /// The displacement, in the body's units.
    pub by: [f64; 3],
}

/// How a falloff's weight goes from 1 at the picked points to 0 past its radius.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FalloffShape {
    /// Flat at the picks and at the radius's edge.
    #[default]
    Smooth,
    /// Straight down.
    Linear,
}

/// The points around the picked ones move too, by a weight that falls with the steps between them
/// on the net ([`ControlNets::soft_points`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Falloff {
    /// The most steps from a pick a point moves at: 0 moves the picks alone.
    pub radius: u32,
    pub shape: FalloffShape,
}

/// One face's edit: its index in the body's record and the edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceEdit {
    pub face: usize,
    pub edit: NetEdit,
}

/// What an edit keeps across the edges it touches beyond position ([`EditLimits::continuity`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Continuity {
    /// An edge that is tangent (G1) or curvature continuous (G2) before stays at least as
    /// smooth, as the kernel's continuity check reads it at its default tolerances; an edit
    /// that would lose that order is refused ([`NetEditRefused::ContinuityLost`]).
    #[default]
    Keep,
    /// Position only. Every edge stays shut: a held edge is exactly where it was; a free, seam
    /// or inner edge is one curve of its uses; a followed edge moves by at most its face's
    /// certified bound (the bound holds at every parameter of the face's box, its boundary
    /// included) and stays on the unpicked neighbour's surface within the body's tolerance.
    /// Tangency and curvature are not kept: an edge that loses them is not refused. They are
    /// still measured: each edge between two faces, and each closed face's seam, reports how far
    /// it moved and the largest angle between its faces' normals after the edit
    /// ([`EdgeEdited::angle_after_deg`]), as under [`Continuity::Keep`].
    G0,
}

/// The limits of an edit ([`ControlNets::edit_nets`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditLimits {
    /// The farthest (in the body's units) an edited face may move from its surface at any
    /// parameter, by the kernel's certified bound: positive and finite.
    pub tolerance: f64,
    pub continuity: Continuity,
    /// Each edited face keeps its u, v, and sense, as it keeps its edges. Without it, as the
    /// edits saved before were made, a face that a sheet's shell uses backward comes back with
    /// its u and v swapped and its sense turned (the same surface, read the other way round).
    pub keep_directions: bool,
}

/// A net's degrees and control-point counts along u and v.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NetShape {
    pub degree: [usize; 2],
    pub count: [usize; 2],
}

/// One edited face: its net before and after, and the kernel's certified bound of how far its
/// surface moved at any parameter.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FaceEdited {
    pub face: usize,
    pub before: NetShape,
    pub after: NetShape,
    pub bound: f64,
}

/// How an edge of an edited face went into the result ([`EdgeEdited::kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeEdit {
    /// An open edge of a sheet, used by the edited face alone: it is the face's new boundary.
    Free,
    /// A closed face's own seam, used twice by it: its two boundary rows made one again.
    Seam,
    /// An edge between two edited faces: one curve, both faces' boundary rows set to it.
    Inner,
    /// An edge between an edited face and one that is not edited, which takes the edited face's
    /// new boundary on its own surface (within the body's tolerance): only its trim is made
    /// again.
    Followed,
    /// An edge between an edited face and one that is not edited, which the edited face's new
    /// net holds exactly where it was: the edge does not move.
    Held,
}

impl EdgeEdit {
    /// The kind's stable code, for a reply a client reads.
    pub const fn code(self) -> &'static str {
        match self {
            EdgeEdit::Free => "free",
            EdgeEdit::Seam => "seam",
            EdgeEdit::Inner => "inner",
            EdgeEdit::Followed => "followed",
            EdgeEdit::Held => "held",
        }
    }
}

/// One edge of an edited face: its index in the body's record and how it went into the result.
///
/// `moved_at_most` bounds how far the faces' boundary along it moved: the certified bound of the
/// edited faces it bounds, 0 where it was held. The edge's stored curve lay within its own
/// tolerance of that boundary before the edit, and is that boundary after (within the tolerance
/// the edge then carries), so the stored curve itself moved at most `moved_at_most` plus the
/// edge's tolerance before the edit.
///
/// `angle_after_deg` is the largest angle between the normals of its two uses after the edit, in
/// degrees, at the stations measured, under either [`Continuity`]: the two faces of an edge
/// between two faces, or the two sides of a closed face's own seam (one face, two uses). `None`
/// for a free edge (one use) and for an edge no station measured.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EdgeEdited {
    pub edge: usize,
    pub kind: EdgeEdit,
    pub moved_at_most: f64,
    pub angle_after_deg: Option<f64>,
}

/// What an edit did: each edited face in the order the edit asked for them, and each edge of one
/// in record order. Kept with a saved model, so a reopened design keeps each rebuild's certified
/// bounds without proving them again.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NetEdited {
    pub faces: Vec<FaceEdited>,
    pub edges: Vec<EdgeEdited>,
}

/// The continuity an edge would reach, as [`NetEditRefused::ContinuityLost`] names it.
fn reached(after: Option<u8>) -> String {
    after.map_or_else(|| "not even G0 (apart)".to_owned(), |order| format!("G{order}"))
}

/// Why a kernel does not make a control-net edit ([`ControlNets::edit_nets`]). Nothing is changed
/// when an edit is refused.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum NetEditRefused {
    /// The face's net is not one an edit takes: no such face, a face not on a B-spline surface of
    /// its own, a trimmed face, periodic or unclamped knots, a body with no exact faces.
    #[error("face {face}: {why}")]
    Net { face: usize, why: NetRefused },
    /// The face is on a rational surface, which the edit does not take yet: an Edit Face field
    /// that is not on the rational net's own. Rebuild Surface takes rational faces.
    #[error("face {face} is on a rational surface, which this edit does not take yet")]
    Rational { face: usize },
    /// The kernel could not certify the face's refit within the tolerance: `bound` is its
    /// certified bound of how far the face moved, an upper bound (the largest distance between
    /// matching Bézier control points, or for a face on a rational surface the farthest Bézier
    /// point of the difference over the face's weights, with rounding allowed), which can exceed
    /// the tolerance though every point of the refit lies within it. It is neither the distance the face moved
    /// nor the best a fit at these degrees and spans could do.
    #[error("face {face}'s refit could not be certified within the tolerance: its certified bound is {bound:.3e}")]
    PastTolerance { face: usize, bound: f64 },
    /// An edge between two edited faces has another degree or span count along it on each, or
    /// each face holds another of its edges exactly on knots spaced differently along it, so
    /// their boundary rows cannot be one curve.
    #[error("edge {edge} between faces {} and {} has another degree, span count or knot spacing along it on each face", faces[0], faces[1])]
    SpansDiffer { edge: usize, faces: [usize; 2] },
    /// An edge between an edited face and face `neighbour`, which is not edited: the refitted
    /// boundary leaves the neighbour's surface, and the new net cannot hold the old edge exactly.
    /// Edit the neighbour too (if it is a B-spline face), or pick spans that hold the edge.
    #[error("edge {edge} leaves face {neighbour}, which is not edited, and the new net cannot hold it where it is")]
    HeldEdge { edge: usize, neighbour: usize },
    /// An edge between two edited faces (or a closed face's seam, the face twice) one of whose ends
    /// two held edges put at different points (one face's two held edges: the face twice): the
    /// edge's row cannot be one curve of both faces with each held edge exactly where it was.
    /// Pick spans that move those held edges, or edit one face.
    #[error("edge {edge} between faces {} and {} ends where two held edges put its end at different points", faces[0], faces[1])]
    CornerHeld { edge: usize, faces: [usize; 2] },
    /// A side of the face holds more than one edge, and the new net cannot hold that side where it
    /// was, so a vertex in the middle of the side would move off the faces beside it.
    #[error("a side of face {face} holds several edges (edge {edge} among them), and the new net cannot hold that side where it is")]
    SideSplit { face: usize, edge: usize },
    /// An edge that was tangent or curvature continuous would come out less smooth
    /// ([`Continuity::Keep`]); orders are 0 (position), 1 (tangent) and 2 (curvature), angles the
    /// largest between the faces' normals at the stations measured, in degrees. `after` is `None`
    /// where not even G0 was met at a station: the faces would come apart there.
    #[error("edge {edge} would go from G{before} to {} (normals {angle_before_deg:.3}° apart before, {angle_after_deg:.3}° after)", reached(*.after))]
    ContinuityLost { edge: usize, before: u8, after: Option<u8>, angle_before_deg: f64, angle_after_deg: f64 },
    /// An offset field ([`ControlNets::field_face`]) moves a side of face `face`, whose control net
    /// is no longer the one the field was made on, and another face uses that side's edge (or the
    /// face uses it twice), so the neighbour's points that move with it cannot be named. An edge of
    /// this face alone follows the new net. Make the edit again on the face as it is now.
    #[error("face {face}'s control net changed since its edit was made, and the edit moves one of its sides")]
    NetChanged { face: usize },
    /// The fit would sample more points, or its certified bound cut the surfaces into more patch
    /// points, than the kernel takes, for one face or for the whole edit.
    #[error("the fit or its certificate would take {samples} points, more than the {max} it takes")]
    TooManySamples { samples: usize, max: usize },
    /// An argument the kernel refuses: a degree, span count or tolerance out of range, no face, a
    /// face named twice.
    #[error("{0}")]
    Argument(&'static str),
    /// The kernel has no control-net edits.
    #[error("this kernel does not edit control nets")]
    Unsupported,
    /// The kernel failed: why.
    #[error("the edit failed: {0}")]
    Failed(String),
    /// The work stopped before it gave an answer (cancelled, or out of fuel): not a refusal of the
    /// faces, so a caller passes it on as the kernel's stopped work rather than as an answer.
    #[error("the edit was stopped: {0}")]
    Stopped(String),
}

impl NetEditRefused {
    /// The refusal's stable code, for a reply a client reads (`past_tolerance`, `held_edge`, ...);
    /// a face's net refusal by its own code ([`NetRefused::code`]).
    pub const fn code(&self) -> &'static str {
        match self {
            NetEditRefused::Net { why, .. } => why.code(),
            NetEditRefused::Rational { .. } => "rational",
            NetEditRefused::PastTolerance { .. } => "past_tolerance",
            NetEditRefused::SpansDiffer { .. } => "spans_differ",
            NetEditRefused::HeldEdge { .. } => "held_edge",
            NetEditRefused::CornerHeld { .. } => "corner_held",
            NetEditRefused::SideSplit { .. } => "side_split",
            NetEditRefused::ContinuityLost { .. } => "continuity_lost",
            NetEditRefused::NetChanged { .. } => "net_changed",
            NetEditRefused::TooManySamples { .. } => "too_many_samples",
            NetEditRefused::Argument(_) => "argument",
            NetEditRefused::Unsupported => "unsupported",
            NetEditRefused::Failed(_) => "failed",
            NetEditRefused::Stopped(_) => "stopped",
        }
    }
}

/// What a conversion to NURBS did to one face ([`ControlNets::convert_to_nurbs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceConverted {
    /// The face, by its index in the body's record.
    pub face: usize,
    /// What its surface was (`plane`, `cylinder`, `cone`, `sphere`, `torus`, `spline`, ...).
    pub was: &'static str,
    /// What it is now (`spline` or `rational_spline`); `was` for a face that was on a B-spline
    /// surface already and is left as it is.
    pub now: &'static str,
}

impl FaceConverted {
    /// Whether the face was on a B-spline surface already, and is unchanged.
    pub fn already(&self) -> bool {
        self.was == self.now
    }
}

/// Why a kernel made no conversion to NURBS ([`ControlNets::convert_to_nurbs`]).
/// A face is named as people count it, from 1, with its index beside it, as `face_numbers` in the
/// design crate words it.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ConvertRefused {
    /// No face was asked for.
    #[error("no face was asked for")]
    NoFaces,
    /// The body has no face of that index.
    #[error("the body has no face {number} (index {face}; it has {faces})", number = .face.saturating_add(1))]
    NoFace { face: usize, faces: usize },
    /// The face is a blend or a sweep by its definition: its net only stands in for that
    /// definition, so it is not the face's exact surface.
    #[error("face {number} (index {face}) is a {kind} by its definition, which has no exact NURBS form", number = .face.saturating_add(1))]
    Definition { face: usize, kind: &'static str },
    /// The face's surface has no exact NURBS form the kernel holds.
    #[error("face {number} (index {face}) is a {kind} surface with no exact NURBS form", number = .face.saturating_add(1))]
    NoForm { face: usize, kind: &'static str },
    /// The converted body fails tests of the kernel's check that the body passed, so the next
    /// operation on it would be refused: the tests, by the kernel's names.
    #[error(
        "the converted body would fail the kernel's check, and the next feature on it would be refused ({0}): convert fewer faces, or repair the body first"
    )]
    Check(String),
    /// The body has no exact faces (a mesh body).
    #[error("the body has no exact faces")]
    NoRecord,
    /// The kernel does not convert faces.
    #[error("this kernel does not convert faces to NURBS")]
    Unsupported,
    /// The kernel's failure, in its words.
    #[error("{0}")]
    Failed(String),
    /// The work was stopped (cancelled, out of fuel), in the kernel's words.
    #[error("{0}")]
    Stopped(String),
}

impl ConvertRefused {
    /// The refusal's stable code, for a reply a client reads.
    pub const fn code(&self) -> &'static str {
        match self {
            ConvertRefused::NoFaces => "no_faces",
            ConvertRefused::NoFace { .. } => "no_face",
            ConvertRefused::Definition { .. } => "definition",
            ConvertRefused::NoForm { .. } => "no_form",
            ConvertRefused::Check(_) => "check",
            ConvertRefused::NoRecord => "no_record",
            ConvertRefused::Unsupported => "unsupported",
            ConvertRefused::Failed(_) => "failed",
            ConvertRefused::Stopped(_) => "stopped",
        }
    }
}

/// The most control points a given net has along u or v ([`ControlNets::sheet_from_net`]): a
/// face of more cannot be picked (the spline ray-pick bound).
pub const MAX_NET_LINE_POINTS: usize = 16_384;

/// A tensor-product B-spline surface given as data ([`ControlNets::sheet_from_net`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NetInput {
    /// The degrees along u and v.
    pub degree: [usize; 2],
    /// The full knot vectors along u and v, each count + degree + 1 long; `None`: clamped
    /// uniform (`degree + 1` zeros, `i / (count − degree)`, `degree + 1` ones).
    pub knots: Option<[Vec<f64>; 2]>,
    /// `points[i][j]`: the control point of u index `i` and v index `j`.
    pub points: Vec<Vec<[f64; 3]>>,
    /// Each point's weight, laid out as `points`, for a rational surface.
    pub weights: Option<Vec<Vec<f64>>>,
}

/// A side of a face's parameter box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BoxSide {
    UMin,
    UMax,
    VMin,
    VMax,
}

impl BoxSide {
    /// The side's stable code, for a reply a client reads.
    pub const fn code(self) -> &'static str {
        match self {
            BoxSide::UMin => "u_min",
            BoxSide::UMax => "u_max",
            BoxSide::VMin => "v_min",
            BoxSide::VMax => "v_max",
        }
    }
}

/// An interior knot repeated `degree` times or more along `direction` (0: u, 1: v): the surface
/// may be only position-continuous across it (a crease).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetCrease {
    pub direction: usize,
    pub value: f64,
    pub multiplicity: usize,
}

/// What a sheet made on a given net is ([`ControlNets::sheet_from_net`]), read back from what
/// was built.
#[derive(Clone, Debug, PartialEq)]
pub struct NetSheet {
    /// Whether the surface is rational.
    pub rational: bool,
    /// The face's degrees, control-point counts and knots along u and v (after clamping).
    pub degree: [usize; 2],
    pub count: [usize; 2],
    pub knots: [Vec<f64>; 2],
    /// Whether the knots given along u and v were not clamped at the domain's ends, so the
    /// face's net there is the clamped net of the same surface (knot insertion: no refit, the
    /// same surface up to rounding).
    pub clamped_input: [bool; 2],
    /// Whether the face closes on itself along u and along v (a seam edge used twice).
    pub closed: [bool; 2],
    /// The sides of the face's box collapsed to a point: no edge runs along them.
    pub poles: Vec<BoxSide>,
    /// The face's creases ([`NetCrease`]).
    pub creases: Vec<NetCrease>,
    /// How many of the body check's findings are kinks, which a sheet may have.
    pub kink_findings: usize,
    pub edges: usize,
    pub vertices: usize,
}

/// Why a kernel does not make a sheet on a given net ([`ControlNets::sheet_from_net`]). Nothing is
/// made when one is refused; `why` is the kernel's sentence for it.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum NetSheetRefused {
    /// The net, its knots, degrees or weights are not a surface the kernel takes: `code` is the
    /// stable code of the reason (`too_many_points`, `count`, `degree`, `knot_count`, `knots`,
    /// `empty_domain`, `point`, `weight`, `ragged`, `knots_too_close`, `split_knot`).
    #[error("{why}")]
    Net { code: &'static str, why: String },
    /// The surface spans no area: its control points lie on one point or one curve.
    #[error("{0}")]
    Degenerate(String),
    /// The control net collapses to a point inside the surface (an internal pole).
    #[error("{0}")]
    InternalPole(String),
    /// The kernel's body check fails the sheet other than by kinks: the checks that fail.
    #[error("{0}")]
    Invalid(String),
    /// The kernel makes no sheets from nets.
    #[error("this kernel does not make surfaces from control nets")]
    Unsupported,
    /// The kernel failed: why.
    #[error("the sheet failed: {0}")]
    Failed(String),
    /// The work stopped before it gave an answer (cancelled, or out of fuel): not a refusal of the
    /// net, so a caller passes it on as the kernel's stopped work rather than as an answer.
    #[error("the sheet was stopped: {0}")]
    Stopped(String),
}

impl NetSheetRefused {
    /// The refusal's stable code, for a reply a client reads.
    pub const fn code(&self) -> &'static str {
        match self {
            NetSheetRefused::Net { code, .. } => code,
            NetSheetRefused::Degenerate(_) => "degenerate",
            NetSheetRefused::InternalPole(_) => "internal_pole",
            NetSheetRefused::Invalid(_) => "invalid_sheet",
            NetSheetRefused::Unsupported => "unsupported",
            NetSheetRefused::Failed(_) => "failed",
            NetSheetRefused::Stopped(_) => "stopped",
        }
    }
}

/// What [`ControlNets::own_surfaces`] did, by face of the body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnSurfaces {
    /// The faces put on a surface of their own.
    pub made: Vec<usize>,
    /// The trimmed B-spline faces left on their whole surface: the face has a hole, an edge that
    /// is not proved to follow a parameter line of it within its tolerance, or a whole direction of
    /// a surface on periodic (or other unclamped) knots, which no net edit takes.
    pub left: Vec<usize>,
}

/// A face split along a parameter line of its surface ([`ControlNets::split_at_parameter`]).
#[derive(Clone, Debug)]
pub struct ParameterSplit<B> {
    /// The body, the pieces sharing the line as an edge; its history is over the body split.
    pub body: B,
    /// For each face of the result, the face it came from.
    pub from: Vec<usize>,
    /// For each face of the result, for a piece of the face split: whether it lies past the line
    /// (at the larger parameters). `None` for every other face, and where it can't be told.
    pub past: Vec<Option<bool>>,
}

/// Why a face is not split along a parameter line.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ParameterSplitRefused {
    /// The face's net does not read: no such face, a face not on a B-spline surface of its own, a
    /// body with no exact faces.
    #[error("{0}")]
    Net(NetRefused),
    /// The value is not strictly between the face's ends that way.
    #[error("the value must lie strictly between {} and {}, the ends of the face", ends[0], ends[1])]
    Outside { ends: [f64; 2] },
    /// The line cuts nothing off the face.
    #[error("the line there does not cross the face")]
    NoCut,
    /// The kernel has no such split.
    #[error("this kernel does not split a face along its parameter lines")]
    Unsupported,
    /// The kernel failed: why.
    #[error("the split failed: {0}")]
    Failed(String),
    /// The work stopped before it gave an answer (cancelled, or out of fuel).
    #[error("the split was stopped: {0}")]
    Stopped(String),
}

impl ParameterSplitRefused {
    /// The refusal's stable code, for a reply a client reads.
    pub const fn code(&self) -> &'static str {
        match self {
            ParameterSplitRefused::Net(why) => why.code(),
            ParameterSplitRefused::Outside { .. } => "knot_outside",
            ParameterSplitRefused::NoCut => "no_cut",
            ParameterSplitRefused::Unsupported => "unsupported",
            ParameterSplitRefused::Failed(_) => "failed",
            ParameterSplitRefused::Stopped(_) => "stopped",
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

    /// The control net an Edit Face moves on face `face` of `body` ([`ControlNets::face_field`]):
    /// a B-spline face's own, as [`ControlNets::face_net`] reads it, or, since Edit Face is asked
    /// for, an analytic face's exact NURBS form over the face, which the edit then keeps
    /// (`same_sense` `None`). A kernel that edits B-spline faces only reads their nets.
    ///
    /// # Errors
    /// As [`ControlNets::face_net`]; an analytic face with no exact NURBS form over it by its kind.
    fn edit_net(&self, body: &Self::Form, face: usize, max_points: usize) -> Result<FaceNet, NetRefused> {
        self.face_net(body, face, max_points)
    }

    /// The findings on the control net of the B-spline surface face `face` of `body` lies on:
    /// nearly coincident control points, uneven crease runs, and the knots that can be removed
    /// within `tolerance` (in the body's units) with the kernel's certified bound. Read-only.
    ///
    /// # Errors
    /// As [`ControlNets::face_net`].
    fn check_net(&self, body: &Self::Form, face: usize, max_points: usize, tolerance: f64) -> Result<NetCheck, NetRefused>;

    /// `body` with the control nets of the faces `edits` names edited, each face at most once:
    /// the same faces, edges, vertices and loops in the same order, each edited face on its new
    /// surface within `limits.tolerance` of its old one by the kernel's certified bound, and every
    /// edge of an edited face either taken by its other face, held exactly where it was, or the
    /// edit refused ([`EdgeEdit`]). The faces that are not edited keep their surfaces; only the
    /// trims of those beside an edited face are made again. With the result, what was done to
    /// each face and edge.
    ///
    /// A kernel without net edits refuses every edit ([`NetEditRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`NetEditRefused`]: a face the edit does not take, a bound past the tolerance, an edge
    /// neither taken, held nor shared, a lost continuity, an argument out of range.
    fn edit_nets(&self, body: &Self::Form, edits: &[FaceEdit], limits: &EditLimits) -> Result<(Self::Form, NetEdited), NetEditRefused> {
        let _ = (body, edits, limits);
        Err(NetEditRefused::Unsupported)
    }

    /// `body` with the faces `faces` names (indices into its record; a repeat is one) on their
    /// exact NURBS forms: a plane, cylinder, cone, sphere or torus face put on the B-spline surface
    /// it is, the same faces, edges, vertices and loops in the same order, every point where it
    /// was. A face [`ControlNets::edit_net`] reads a net of is on that net after, untrimmed, its
    /// points at the same indices, but for a plane with an edge that does not run along the net's
    /// side at its own pace within its tolerance (an arc cut from a longer arc), or whose net the
    /// kernel's check refuses (two edges that run on smoothly at a corner): that
    /// plane, and a face with no such net (a plane with a hole, or of five edges, a round face that
    /// is only a part of its surface), keeps its own box and trims, and an edit of its net is refused ([`NetRefused::Trimmed`]). A face on a B-spline surface already is left as it is. With the
    /// result, what was done to each face, in the order asked.
    ///
    /// A kernel without the conversion refuses it ([`ConvertRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`ConvertRefused`]: no faces, no such face, a blend or sweep face, a face with no exact
    /// NURBS form, a result that fails a test of the kernel's check the body passed, a mesh body,
    /// the kernel's failure.
    fn convert_to_nurbs(&self, body: &Self::Form, faces: &[usize]) -> Result<(Self::Form, Vec<FaceConverted>), ConvertRefused> {
        let _ = (body, faces);
        Err(ConvertRefused::Unsupported)
    }

    /// `body` with face `face` split along the line where its parameter `along` (`u` or `v`, as
    /// [`ControlNets::face_net`] reads its knots) is `value`: a row of the surface's own net, so it
    /// lies on the surface by rounding only, not a fitted intersection. The pieces share it as
    /// an edge and lie on the whole surface still ([`ControlNets::own_surfaces`] gives each its
    /// own). The other faces stay as they are.
    ///
    /// A kernel without it refuses every split ([`ParameterSplitRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`ParameterSplitRefused`].
    fn split_at_parameter(
        &self,
        body: &Self::Form,
        face: usize,
        along: NetDirection,
        value: f64,
    ) -> Result<ParameterSplit<Self::Form>, ParameterSplitRefused> {
        let _ = (body, face, along, value);
        Err(ParameterSplitRefused::Unsupported)
    }

    /// A sheet body of one face on the B-spline surface `net` gives, over the surface's whole
    /// natural box: its sides are its edges, a side collapsed to a point has none, a closed
    /// direction has one seam edge used twice, and the face faces the surface's natural normal
    /// (`∂S/∂u × ∂S/∂v`). A polynomial net's knots and points are the face's exactly; a rational
    /// one's are `[x·w, y·w, z·w, w]`; unclamped knots are clamped first (knot
    /// insertion, no refit), so the face's net is then the clamped net of the same surface up to
    /// rounding. The sheet
    /// passes the kernel's body check; kinks (a crease at a knot) are allowed. With the sheet,
    /// what it is.
    ///
    /// A kernel without it refuses every net ([`NetSheetRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`NetSheetRefused`]: a net that is not a surface the kernel takes (sizes past
    /// [`MAX_NET_POINTS`] or [`MAX_NET_LINE_POINTS`] among them), a surface of no area, an
    /// internal pole, a sheet that fails the body check otherwise.
    fn sheet_from_net(&self, net: &NetInput) -> Result<(Self::Form, NetSheet), NetSheetRefused> {
        let _ = net;
        Err(NetSheetRefused::Unsupported)
    }

    /// `body` with face `face` (its index in the body's record) displaced in place by `field`
    /// over the face's own parameter box (Edit Face): the same faces, edges, vertices and loops,
    /// faces and edges in the same order (vertices are numbered as the record lists them). The
    /// face must be on a B-spline surface of its own and be that surface's whole box; an analytic
    /// face is refused (not supported yet). A side the field does not move keeps its edge exactly;
    /// a side it moves is followed by the face across it.
    /// `keep_directions` is as [`EditLimits::keep_directions`].
    ///
    /// A kernel without field edits refuses ([`NetEditRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`NetEditRefused`]: a face the edit does not take, a field that does not fit its knots, a
    /// moved side the faces across it cannot follow.
    fn field_face(&self, body: &Self::Form, face: usize, field: &FaceField, keep_directions: bool) -> Result<Self::Form, NetEditRefused> {
        let _ = (body, face, field, keep_directions);
        Err(NetEditRefused::Unsupported)
    }

    /// The offset field of face `face` of `body` (its index in the body's record) with the control
    /// points `moves` names moved and every other point still: the field an Edit Face keeps,
    /// over the face's normalised parameter box, at the face's own degrees and knots. A point
    /// `locks` holds may not move.
    ///
    /// A kernel without field edits refuses ([`NetEditRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`NetEditRefused`]: a face the edit does not take, a move outside the net, not finite, or
    /// held by a lock.
    fn face_field(&self, body: &Self::Form, face: usize, moves: &[PointMove], locks: FieldLocks) -> Result<FaceField, NetEditRefused> {
        let _ = (body, face, moves, locks);
        Err(NetEditRefused::Unsupported)
    }

    /// `field` with each of `moves` added: its points displaced by its displacement, each by its
    /// weight of it. No moves give the field back as it is.
    ///
    /// A kernel without field edits refuses ([`NetEditRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`NetEditRefused`]: a field that is not its net, a point outside it, a weight or
    /// displacement that is not finite.
    fn field_plus(&self, field: &FaceField, moves: &[WeightedMove]) -> Result<FaceField, NetEditRefused> {
        let _ = (field, moves);
        Err(NetEditRefused::Unsupported)
    }

    /// `body` with each of its faces `cut` that is a trimmed B-spline face, and whose edges all
    /// follow parameter lines of its surface round one box of it, on the surface over that box:
    /// the same points at the same parameters, a control net of the face's own that the net edits
    /// take. The same faces, edges, vertices and loops in the same order, every edge on its curve;
    /// nothing moves. `None` for the body when no face was put on such a surface. Every other
    /// trimmed B-spline face of `cut` stays a trim and is listed in [`OwnSurfaces::left`]; a face
    /// not in `cut` stays as it is. Which faces an operation cut is in its history
    /// ([`crate::history::History`]), not to be read off their geometry.
    ///
    /// A kernel without net edits refuses ([`NetEditRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`NetEditRefused`]: a face the body does not have, a net the kernel cannot cut, or a result
    /// it does not take.
    fn own_surfaces(&self, body: &Self::Form, cut: &[usize]) -> Result<(Option<Self::Form>, OwnSurfaces), NetEditRefused> {
        let _ = (body, cut);
        Err(NetEditRefused::Unsupported)
    }

    /// The points a move of `picks` with `falloff` takes on a net of `count` points, each with its
    /// weight: 1 at a pick, less at each step from the nearest one. The points of each of `ties`
    /// are one point ([`FaceNet::ties`]), so a closed face has no end at its seam. A point `locks`
    /// holds stays, and so do the points tied to it, unless it is a pick.
    ///
    /// A kernel without field edits refuses ([`NetEditRefused::Unsupported`]).
    ///
    /// # Errors
    /// [`NetEditRefused`]: no picks, or one outside the net.
    fn soft_points(
        &self,
        count: [usize; 2],
        ties: &[Vec<[usize; 2]>],
        picks: &[[usize; 2]],
        falloff: Falloff,
        locks: FieldLocks,
    ) -> Result<Vec<([usize; 2], f64)>, NetEditRefused> {
        let _ = (count, ties, picks, falloff, locks);
        Err(NetEditRefused::Unsupported)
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
        // u: one interval, 0 to 1; v: 0 to 0.5 and 0.5 to 1
        assert_eq!(net.spans(), [1, 2]);
    }

    /// A full circle as four rational quadratic quarter arcs has 9 points and each inner knot
    /// twice: 4 spans, a repeated knot bounding no span of its own. A periodic cubic of 4 spans
    /// has 7 points on the 11 knots -3..=7: its domain is 0 to 4, so the 3 intervals before and
    /// after it are not spans. A knot vector shorter than its count says has none.
    #[test]
    fn spans_are_the_intervals_of_the_surface_s_own_domain() {
        let mut net = FaceNet {
            rational: true,
            trimmed: false,
            same_sense: Some(true),
            degree: [2, 3],
            count: [9, 7],
            knots: [vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0], (-3..=7).map(f64::from).collect()],
            clamped: [true, false],
            periodic: [false, true],
            domain: [[0.0, 4.0], [0.0, 4.0]],
            points: vec![[0.0; 3]; 63],
            weights: Some(vec![1.0; 63]),
            ties: Vec::new(),
            editable: Err(NetRefused::Periodic),
        };
        assert_eq!(net.spans(), [4, 4]);
        net.knots[0].truncate(5);
        assert_eq!(net.spans(), [0, 4]);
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

    #[test]
    fn edit_refusals_and_edge_kinds_have_their_own_codes() {
        let all = [
            NetEditRefused::Rational { face: 0 },
            NetEditRefused::PastTolerance { face: 0, bound: 0.5 },
            NetEditRefused::SpansDiffer { edge: 1, faces: [0, 2] },
            NetEditRefused::NetChanged { face: 4 },
            NetEditRefused::HeldEdge { edge: 1, neighbour: 3 },
            NetEditRefused::CornerHeld { edge: 1, faces: [0, 2] },
            NetEditRefused::SideSplit { face: 0, edge: 1 },
            NetEditRefused::ContinuityLost { edge: 1, before: 2, after: Some(0), angle_before_deg: 0.0, angle_after_deg: 3.0 },
            NetEditRefused::TooManySamples { samples: 10, max: 5 },
            NetEditRefused::Argument("no face"),
            NetEditRefused::Unsupported,
            NetEditRefused::Failed("why".into()),
            NetEditRefused::Stopped("cancelled".into()),
        ];
        let mut codes: Vec<&str> = all.iter().map(NetEditRefused::code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        // a face's net refusal keeps its own code, so a client reads one word for one cause
        assert_eq!(NetEditRefused::Net { face: 2, why: NetRefused::Trimmed }.code(), "trimmed");
        assert!(NetEditRefused::PastTolerance { face: 4, bound: 0.25 }.to_string().contains("face 4"));
        let kinds = [EdgeEdit::Free, EdgeEdit::Seam, EdgeEdit::Inner, EdgeEdit::Followed, EdgeEdit::Held];
        let mut kind_codes: Vec<&str> = kinds.iter().map(|k| k.code()).collect();
        kind_codes.sort_unstable();
        kind_codes.dedup();
        assert_eq!(kind_codes.len(), kinds.len());
        assert_eq!(Continuity::default(), Continuity::Keep, "an edit keeps what smoothness it found unless told otherwise");
    }

    #[test]
    fn net_sheet_refusals_have_their_own_codes() {
        let all = [
            NetSheetRefused::Degenerate("flat".into()),
            NetSheetRefused::InternalPole("pinched".into()),
            NetSheetRefused::Invalid("checks".into()),
            NetSheetRefused::Unsupported,
            NetSheetRefused::Failed("why".into()),
            NetSheetRefused::Stopped("cancelled".into()),
        ];
        let mut codes: Vec<&str> = all.iter().map(NetSheetRefused::code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        // a net's own reason keeps its code and its sentence
        let net = NetSheetRefused::Net { code: "split_knot", why: "along u: the interior knot 0.5 is repeated 2 times".into() };
        assert_eq!(net.code(), "split_knot");
        assert!(net.to_string().contains("0.5"));
        let sides = [BoxSide::UMin, BoxSide::UMax, BoxSide::VMin, BoxSide::VMax];
        let mut side_codes: Vec<&str> = sides.iter().map(|s| s.code()).collect();
        side_codes.sort_unstable();
        side_codes.dedup();
        assert_eq!(side_codes.len(), 4);
    }

    /// solidcraft#32946's review: an edge that would not even meet (G0) says so; it is not read
    /// as G0. The code is the same either way.
    #[test]
    fn continuity_lost_names_an_edge_that_would_come_apart() {
        let lost = |after| NetEditRefused::ContinuityLost { edge: 3, before: 1, after, angle_before_deg: 0.0, angle_after_deg: 2.0 };
        let apart = lost(None).to_string();
        assert!(apart.contains("from G1 to not even G0"), "{apart}");
        let g0 = lost(Some(0)).to_string();
        assert!(g0.contains("from G1 to G0 ("), "{g0}");
        assert_eq!(lost(None).code(), lost(Some(0)).code());
    }
}
