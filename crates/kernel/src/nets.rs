//! A face's control net, read for a client to show ([`face_net`]): the control points of the
//! B-spline surface a face lies on, their weights, the knots and degrees that place the surface on
//! them, which points are one point (a closed surface's seam, a pole), whether the face is trimmed
//! on its surface, and whether an edit of the net would take it (`scx_local::surface_net`).
//!
//! The net is `count[0]` points along u by `count[1]` along v. `points[i * count[1] + j]` is the
//! point of the i-th u index and the j-th v index: row `i` holds the points of u index `i`.
//!
//! The findings on a net ([`check_net`]: near points, uneven crease runs, removable knots) are
//! scx's (`scx_local::face_net_check`).
//!
//! A sheet made on a net given as data ([`sheet_from_net`], Surface from Net) is
//! `scx_make::nurbs_sheet`'s.

use scx_local::{LocalError, LocalRefusal, NetRefusal, NetUnsupported};
use scx_nurbs_surface::ParamAxis;
use scx_nurbs_surface::offset_field::{FieldError, Lock, Locks, OffsetField};
use scx_surface::Surface;

/// The most control points [`face_net`] reads of one face: a net larger than this is
/// refused ([`NetRefused::TooLarge`]) rather than sent to a client to draw.
pub const MAX_NET_POINTS: usize = 1 << 16;

/// The control net of the B-spline surface a face lies on ([`face_net`]).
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
    /// The body has no face of that index. `face` is the index the caller gave (a command's
    /// `face.index`), so the message repeats it as given and is not counted from 1 (decision 98).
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
    /// The kernel cannot do this yet (a gap of the scx port, named in `why`).
    #[error("{why}")]
    Unported {
        /// The refusal, with the gap's tag.
        why: String,
    },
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
            NetRefused::Unported { .. } => "unported",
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

/// The findings on a face's control net ([`check_net`]): what a client turns into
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

/// The interface's words for an edit refusal scx gives.
fn unsupported(u: NetUnsupported) -> NetRefused {
    match u {
        NetUnsupported::Holes(_) | NetUnsupported::Trimmed { .. } => NetRefused::Trimmed,
        NetUnsupported::NotNurbs(_) => NetRefused::NotSpline { kind: "analytic" },
        NetUnsupported::Periodic { .. } => NetRefused::Periodic,
        _ => NetRefused::Unclamped,
    }
}

/// The name of the kind of surface face `face` lies on, for [`NetRefused::NotSpline`].
fn kind(body: &scx_brep::Brep, face: scx_brep::FaceId) -> &'static str {
    match body.face(face).map(|f| f.surface()) {
        Some(Surface::Plane(_)) => "plane",
        Some(Surface::Cylinder(_)) => "cylinder",
        Some(Surface::Cone(_)) => "cone",
        Some(Surface::Sphere(_)) => "sphere",
        Some(Surface::Torus(_)) => "torus",
        Some(Surface::Nurbs(_)) => "spline",
        _ => "procedural",
    }
}

/// Face `face` of `body` (its index in the body's face order) read by scx (`read`), with scx's
/// refusals in the interface's words: [`face_net`] and [`check_net`] read alike.
fn read_face<T>(
    body: &crate::Body,
    face: usize,
    read: impl FnOnce(&scx_brep::Brep, scx_brep::FaceId) -> Result<T, LocalError>,
) -> Result<T, NetRefused> {
    if body.is_mesh() {
        return Err(NetRefused::NoRecord);
    }
    let held = body.scx_held().map_err(|_| NetRefused::NoRecord)?;
    let faces = held.ids().faces.len();
    let Some(&id) = held.ids().faces.get(face) else { return Err(NetRefused::NoFace { face, faces }) };
    let brep = held.brep();
    read(brep, id).map_err(|e| match e {
        LocalError::Refused(LocalRefusal::NoFace(_)) => NetRefused::NoFace { face, faces },
        LocalError::Refused(LocalRefusal::Net(NetRefusal::TooLarge { count, max })) => NetRefused::TooLarge { count, max },
        LocalError::Unsupported(scx_local::LocalCause::Net(NetUnsupported::NotNurbs(_))) => NetRefused::NotSpline { kind: kind(brep, id) },
        _ => NetRefused::Unreadable,
    })
}

/// The net scx read, as the interface gives it.
fn net_of(read: &scx_local::SurfaceNet) -> FaceNet {
    let s = &read.surface;
    let net = s.points();
    let (rows, cols) = (net.nrows(), net.ncols());
    let domain = s.domain();
    let (lo, hi) = (domain.min(), domain.max());
    FaceNet {
        rational: read.is_rational(),
        trimmed: read.trimmed.is_some(),
        same_sense: read.same_sense,
        degree: [s.degree(ParamAxis::U), s.degree(ParamAxis::V)],
        count: [rows, cols],
        knots: [s.knots(ParamAxis::U).to_vec(), s.knots(ParamAxis::V).to_vec()],
        clamped: read.clamped,
        periodic: read.periodic,
        domain: [[lo.x, hi.x], [lo.y, hi.y]],
        points: net.points().to_vec(),
        weights: s.weights().map(|w| w.points().to_vec()),
        ties: read.ties.iter().map(|g| g.iter().map(|&(i, j)| [i, j]).collect()).collect(),
        editable: read.edit_refusal().map_or(Ok(()), |u| Err(unsupported(u))),
    }
}

/// The control net of the B-spline surface face `face` of `body` lies on (its index in the body's
/// face order), at most `max_points` points ([`MAX_NET_POINTS`] for a client to draw):
/// `scx_local::surface_net`.
///
/// # Errors
/// [`NetRefused`]: no such face, a face not on a B-spline surface, a net of more than
/// `max_points` points, a mesh body, a surface the kernel does not read.
pub fn face_net(body: &crate::Body, face: usize, max_points: usize) -> Result<FaceNet, NetRefused> {
    read_face(body, face, |brep, id| scx_local::surface_net(brep, id, max_points)).map(|read| net_of(&read))
}

/// The control net an Edit Face moves on face `face` of `body`: a B-spline face's own, as
/// [`face_net`] reads it, or an analytic face's exact NURBS form over the face, which the edit
/// keeps (`same_sense` `None`): `scx_local::face_net`, the net scx's own net edits move (main's
/// `ControlNets::edit_net`).
///
/// # Errors
/// As [`face_net`]; an analytic face with no exact NURBS form over it, by its kind.
pub fn edit_net(body: &crate::Body, face: usize, max_points: usize) -> Result<FaceNet, NetRefused> {
    match face_net(body, face, max_points) {
        Err(NetRefused::NotSpline { .. }) => {}
        other => return other,
    }
    let read = read_face(body, face, |brep, id| crate::scx::with_cx(|cx| scx_local::face_net(brep, id, cx)))?;
    let s = &read.surface;
    let net = s.points();
    let (rows, cols) = (net.nrows(), net.ncols());
    let count = rows.saturating_mul(cols);
    if count > max_points {
        return Err(NetRefused::TooLarge { count, max: max_points });
    }
    let domain = s.domain();
    let (lo, hi) = (domain.min(), domain.max());
    let axes = [ParamAxis::U, ParamAxis::V];
    Ok(FaceNet {
        rational: s.weights().is_some(),
        trimmed: false,
        same_sense: None,
        degree: [s.degree(ParamAxis::U), s.degree(ParamAxis::V)],
        count: [rows, cols],
        knots: [s.knots(ParamAxis::U).to_vec(), s.knots(ParamAxis::V).to_vec()],
        clamped: axes.map(|a| s.knot_vector(a).is_clamped()),
        periodic: axes.map(|a| s.knot_vector(a).is_periodic()),
        domain: [[lo.x, hi.x], [lo.y, hi.y]],
        points: net.points().to_vec(),
        weights: s.weights().map(|w| w.points().to_vec()),
        ties: read.ties.iter().map(|g| g.iter().map(|&(i, j)| [i, j]).collect()).collect(),
        editable: Ok(()),
    })
}

/// The findings on the control net of the B-spline surface face `face` of `body` lies on: nearly
/// coincident control points, uneven crease runs, and the knots that can be removed within
/// `tolerance` (`scx_local::face_net_check`, the pin's `surface_cvs::face_net_check`). The net
/// reads as [`face_net`] reads it. scx certifies a removal as it makes it, so a kept removal is
/// always within the tolerance ([`KnotSkip::PastTolerance`] does not arise).
///
/// # Errors
/// As [`face_net`].
pub fn check_net(body: &crate::Body, face: usize, max_points: usize, tolerance: f64) -> Result<NetCheck, NetRefused> {
    let check = read_face(body, face, |brep, id| scx_local::face_net_check(brep, id, max_points, tolerance))?;
    let f = check.findings;
    Ok(NetCheck {
        net: net_of(&check.net),
        spacing: f.spacing,
        near_limit: f.near_limit,
        crease_limit: f.crease_limit,
        near: f
            .near
            .into_iter()
            .map(|p| NearPair { a: [p.a.0, p.a.1], b: [p.b.0, p.b.1], distance: p.distance, midpoint: p.midpoint, join_bound: p.join_bound })
            .collect(),
        near_truncated: f.near_truncated,
        creases: f.creases.into_iter().map(crease_run).collect(),
        knots: knot_check(check.knots),
    })
}

/// A crease run scx found, field for field.
fn crease_run(c: scx_nurbs_surface::net_check::CreaseRun) -> CreaseRun {
    use scx_nurbs_surface::net_check::GapTrend as T;
    CreaseRun {
        direction: if c.direction == ParamAxis::U { NetDirection::U } else { NetDirection::V },
        lines: c.lines,
        run: c.run,
        gaps: c.gaps.into_iter().map(|g| RunGap { index: g.index, position: g.position, gap: g.gap }).collect(),
        law: GapLaw {
            trend: match c.law.trend {
                T::Steady => GapTrend::Steady,
                T::Rising => GapTrend::Rising,
                T::Falling => GapTrend::Falling,
                T::Turning => GapTrend::Turning,
            },
            start: c.law.start,
            end: c.law.end,
            hard: c.law.hard,
        },
        outliers: c
            .outliers
            .into_iter()
            .map(|o| GapOutlier {
                index: o.index,
                point: [o.point.0, o.point.1],
                gap: o.gap,
                law_gap: o.law_gap,
                off: o.off,
                along: o.along,
                across: o.across,
                along_run: o.along_run,
            })
            .collect(),
        turns: c.turns,
        parameter: c.parameter,
        multiplicity: c.multiplicity,
        midpoint: c.midpoint,
    }
}

/// scx's knot findings in the interface's words.
fn knot_check(k: scx_local::KnotCheck) -> KnotCheck {
    let removed = |r: Vec<scx_local::RemovedKnot>| r.into_iter().map(|r| RemovedKnot { value: r.value, times: r.times }).collect();
    match k {
        scx_local::KnotCheck::Removable { removed: [u, v], count, bound } => KnotCheck::Removable { removed: [removed(u), removed(v)], count, bound },
        scx_local::KnotCheck::NoneRemovable => KnotCheck::NoneRemovable,
        scx_local::KnotCheck::Skipped(why) => KnotCheck::Skipped(match why {
            scx_local::KnotSkip::Rational => KnotSkip::Rational,
            scx_local::KnotSkip::Unclamped => KnotSkip::Unclamped,
            scx_local::KnotSkip::Tolerance => KnotSkip::Tolerance,
            _ => KnotSkip::Failed,
        }),
    }
}

/// How one face's control net is edited ([`edit_nets`]). Every edit keeps the body's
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

/// The limits of an edit ([`edit_nets`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditLimits {
    /// The farthest (in the body's units) an edited face may move from its surface at any
    /// parameter, by the kernel's certified bound: positive and finite.
    pub tolerance: f64,
    pub continuity: Continuity,
    /// Main's word for whether each edited face keeps its u, v and sense, as it keeps its edges. It
    /// says nothing here: solidcore turned a face that a sheet's shell uses backward over (its u and
    /// v swapped) in the edits saved without it; scx keeps every face's directions in every edit.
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

/// Why a kernel does not make a control-net edit ([`edit_nets`]). Nothing is changed
/// when an edit is refused.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum NetEditRefused {
    /// The face's net is not one an edit takes: no such face, a face not on a B-spline surface of
    /// its own, a trimmed face, periodic or unclamped knots, a body with no exact faces.
    #[error("face {}: {why}", solidcraft_values::numbering::shown(*.face))]
    Net { face: usize, why: NetRefused },
    /// The face is on a rational B-spline surface: the kernel's certified bound takes polynomial
    /// surfaces only, so how far a refit moved could not be said.
    #[error("face {} is on a rational surface, whose refit has no certified bound yet", solidcraft_values::numbering::shown(*.face))]
    Rational { face: usize },
    /// The kernel could not certify the face's refit within the tolerance: `bound` is its
    /// certified bound of how far the face moved, an upper bound (the largest distance between
    /// matching Bézier control points, with rounding allowed), which can exceed the tolerance
    /// though every point of the refit lies within it. It is neither the distance the face moved
    /// nor the best a fit at these degrees and spans could do.
    #[error("face {}'s refit could not be certified within the tolerance: its certified bound is {bound:.3e}", solidcraft_values::numbering::shown(*.face))]
    PastTolerance { face: usize, bound: f64 },
    /// An edge between two edited faces has another degree or span count along it on each, or
    /// each face holds another of its edges exactly on knots spaced differently along it, so
    /// their boundary rows cannot be one curve.
    #[error("edge {} between faces {} and {} has another degree, span count or knot spacing along it on each face", solidcraft_values::numbering::shown(*.edge), solidcraft_values::numbering::shown(.faces[0]), solidcraft_values::numbering::shown(.faces[1]))]
    SpansDiffer { edge: usize, faces: [usize; 2] },
    /// An edge between an edited face and face `neighbour`, which is not edited: the refitted
    /// boundary leaves the neighbour's surface, and the new net cannot hold the old edge exactly.
    /// Edit the neighbour too (if it is a B-spline face), or pick spans that hold the edge.
    #[error("edge {} leaves face {}, which is not edited, and the new net cannot hold it where it is", solidcraft_values::numbering::shown(*.edge), solidcraft_values::numbering::shown(*.neighbour))]
    HeldEdge { edge: usize, neighbour: usize },
    /// An edge between two edited faces (or a closed face's seam, the face twice) one of whose ends
    /// two held edges put at different points (one face's two held edges: the face twice): the
    /// edge's row cannot be one curve of both faces with each held edge exactly where it was.
    /// Pick spans that move those held edges, or edit one face.
    #[error("edge {} between faces {} and {} ends where two held edges put its end at different points", solidcraft_values::numbering::shown(*.edge), solidcraft_values::numbering::shown(.faces[0]), solidcraft_values::numbering::shown(.faces[1]))]
    CornerHeld { edge: usize, faces: [usize; 2] },
    /// A side of the face holds more than one edge, and the new net cannot hold that side where it
    /// was, so a vertex in the middle of the side would move off the faces beside it.
    #[error("a side of face {} holds several edges (edge {} among them), and the new net cannot hold that side where it is", solidcraft_values::numbering::shown(*.face), solidcraft_values::numbering::shown(*.edge))]
    SideSplit { face: usize, edge: usize },
    /// An edge that was tangent or curvature continuous would come out less smooth
    /// ([`Continuity::Keep`]); orders are 0 (position), 1 (tangent) and 2 (curvature), angles the
    /// largest between the faces' normals at the stations measured, in degrees. `after` is `None`
    /// where not even G0 was met at a station: the faces would come apart there.
    #[error("edge {} would go from G{before} to {} (normals {angle_before_deg:.3}° apart before, {angle_after_deg:.3}° after)", solidcraft_values::numbering::shown(*.edge), reached(*.after))]
    ContinuityLost { edge: usize, before: u8, after: Option<u8>, angle_before_deg: f64, angle_after_deg: f64 },
    /// An offset field ([`field_face`]) moves a side of face `face`, whose control net is no
    /// longer the one the field was made on (its point counts differ), so the points of that side
    /// that move cannot be named. Make the edit again on the face as it is now.
    #[error("face {}'s control net changed since its edit was made, and the edit moves one of its sides", solidcraft_values::numbering::shown(*.face))]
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
    /// A move that follows an expression ([`field_plus`]), which scx can't add to a field yet.
    #[error("not supported yet: moving a face's control points by an expression")]
    WeightedMoves,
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
            NetEditRefused::WeightedMoves => "weighted_moves",
            NetEditRefused::Failed(_) => "failed",
            NetEditRefused::Stopped(_) => "stopped",
        }
    }
}

/// `body` with the control nets of the faces `edits` names edited (each by its index in the
/// body's face order), within `limits`: the same topology in the same order, every edited face
/// within `limits.tolerance` of its old surface by a certified bound, the faces not edited on their
/// own surfaces.
///
/// The surface-to-surface work is scx's (`scx_local::edit_faces`, scx PF4576): every edge of a named
/// face comes out free, a seam, inner, followed or held ([`EdgeEdit`]), and the body keeps its
/// faces, edges and vertices with their numbers. Under [`Continuity::Keep`] an edge's order is judged
/// at the interface's default tolerances ([`crate::ContinuityTolerances`]), as the seam check judges
/// it. A face takes a rebuild only where it is on a B-spline surface of its own, whole and clamped,
/// as [`face_net`] reads it: scx would also refit the spline form of a plane or a cylinder, which this
/// interface refuses by its kind.
///
/// # Errors
/// [`NetEditRefused`], nothing changed.
pub fn edit_nets(body: &crate::Body, edits: &[FaceEdit], limits: &EditLimits) -> Result<(crate::Body, NetEdited), NetEditRefused> {
    if let Some(why) = argument_problem(edits, limits) {
        return Err(NetEditRefused::Argument(why));
    }
    let mut asked = Vec::with_capacity(edits.len());
    let mut target = None;
    for e in edits {
        let (held, id) = field_target(body, e.face)?;
        let net = read_face(body, e.face, |brep, id| scx_local::surface_net(brep, id, scx_local::REBUILD_MAX_SAMPLES))
            .map_err(|why| NetEditRefused::Net { face: e.face, why })?;
        if let Some(why) = net.edit_refusal() {
            return Err(NetEditRefused::Net { face: e.face, why: unsupported(why) });
        }
        let NetEdit::Rebuild { degree, spans } = e.edit;
        asked.push(scx_local::FaceRebuild { face: id, degree, spans });
        target = Some(held);
    }
    let Some(held) = target else { return Err(NetEditRefused::Argument(NO_FACES)) };
    let keep = (limits.continuity == Continuity::Keep).then(|| crate::ContinuityTolerances::default().to_scx());
    let scx_limits = scx_local::EditLimits { tolerance: limits.tolerance, keep };
    let ids = held.ids();
    let made = crate::scx::with_cx(|cx| scx_local::edit_faces(held.brep(), &asked, &scx_limits, cx)).map_err(|e| edit_refused(e, ids))?;
    let report = edited(&made.report, ids)?;
    let done = crate::scx::made(made.done.body, &made.done.changes, &[held]).map_err(|e| NetEditRefused::Failed(e.to_string()))?;
    Ok((crate::Body::held(done).with_kernel_history(&[body]).with_color(body.color()), report))
}

/// What a conversion to NURBS did to one face ([`convert_to_nurbs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceConverted {
    /// The face, by its index in the body's face order.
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

/// Why a kernel made no conversion to NURBS ([`convert_to_nurbs`]).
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
            ConvertRefused::Failed(_) => "failed",
            ConvertRefused::Stopped(_) => "stopped",
        }
    }
}

/// `body` with the faces `faces` names (each by its index in the body's face order; a repeat is
/// one) on their exact NURBS forms (main's #34892): a plane, cylinder, cone, sphere, torus, turned
/// or extruded face put on the B-spline surface it is, the same faces, edges, vertices and loops in
/// the same order, every point where it was. The images are scx's (`scx_bodyq::nurbs_twin_of`), each
/// over the face's own parameter box, so a face trimmed inside that box stays trimmed. A face on a
/// B-spline surface already is left as it is. With the result, what was done to each face, in the
/// order asked. The result counts in the Offset family, as the net edits do: it changes the surfaces
/// of a body's faces in place.
///
/// # Errors
/// [`ConvertRefused`]: no faces, no such face, a blend or sweep face, a face with no exact NURBS
/// form, a result that fails the kernel's check where the body passed it, a mesh body, the kernel's
/// failure.
pub fn convert_to_nurbs(body: &crate::Body, faces: &[usize]) -> Result<(crate::Body, Vec<FaceConverted>), ConvertRefused> {
    use crate::history::{BodyHistory as _, Change, History};
    use crate::validation::{Checked, failing_check};
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    if body.is_mesh() {
        return Err(ConvertRefused::NoRecord);
    }
    let failed = |e: crate::KernelError| match e {
        crate::KernelError::Stopped(words) => ConvertRefused::Stopped(words),
        e => ConvertRefused::Failed(e.to_string()),
    };
    let brep = body.scx().map_err(failed)?;
    let count = body.face_count();
    let mut asked: Vec<(usize, scx_brep::FaceId)> = Vec::new();
    for &face in faces {
        let id = body.face_id(face).ok().filter(|_| face < count).ok_or(ConvertRefused::NoFace { face, faces: count })?;
        if !asked.iter().any(|&(f, _)| f == face) {
            asked.push((face, id));
        }
    }
    if asked.is_empty() {
        return Err(ConvertRefused::NoFaces);
    }
    for &(face, id) in &asked {
        // The net of a blend's or a sweep's face only stands in for its definition.
        let Some(Surface::Procedural(p)) = brep.face(id).map(|f| f.surface()) else { continue };
        match p.definition() {
            scx_surface::Definition::Blend(_) => return Err(ConvertRefused::Definition { face, kind: "blend" }),
            scx_surface::Definition::Sweep(_) => return Err(ConvertRefused::Definition { face, kind: "sweep" }),
            _ => {}
        }
    }
    let ids: Vec<scx_brep::FaceId> = asked.iter().map(|&(_, id)| id).collect();
    let was: Vec<&'static str> = asked.iter().map(|&(_, id)| held_kind(brep, id)).collect();
    if crate::watch::stopped() {
        return Err(ConvertRefused::Stopped("cancelled".into()));
    }
    let twin = scx_bodyq::nurbs_twin_of(brep, &ids).map_err(|e| match e {
        scx_bodyq::TwinError::Image { face, .. } => match body.face_index(face) {
            Some(index) => ConvertRefused::NoForm { face: index, kind: held_kind(brep, face) },
            None => ConvertRefused::Failed(e.to_string()),
        },
        e => ConvertRefused::Failed(e.to_string()),
    })?;
    for (id, why) in &twin.kept {
        if let Some((at, &(face, _))) = asked.iter().enumerate().find(|(_, (_, asked))| asked == id)
            && !matches!(why, scx_bodyq::Kept::Nurbs)
        {
            return Err(ConvertRefused::NoForm { face, kind: was.get(at).copied().unwrap_or("procedural") });
        }
    }
    let report: Vec<FaceConverted> =
        asked.iter().zip(&was).map(|(&(face, id), &was)| FaceConverted { face, was, now: held_kind(&twin.body, id) }).collect();
    if report.iter().all(FaceConverted::already) {
        let history = History::identity(body);
        return Ok((body.clone().with_history(history, &[body]).map_err(failed)?, report));
    }
    let result = crate::Body::of_brep(twin.body);
    let same = |a: &crate::scx::Ids, b: &crate::scx::Ids| a.faces == b.faces && a.edges == b.edges;
    if !result.ids().zip(body.ids()).is_some_and(|(a, b)| same(a, b)) {
        return Err(ConvertRefused::Failed("the converted body's faces or edges are not the input's".into()));
    }
    if let Checked::Failed(after) = failing_check(&result).map_err(failed)?
        && !matches!(failing_check(body).map_err(failed)?, Checked::Failed(_))
    {
        return Err(ConvertRefused::Check(after.to_string()));
    }
    let mut history = History::identity(body);
    for r in report.iter().filter(|r| !r.already()) {
        if let Some(f) = history.faces.get_mut(r.face) {
            f.change = Change::Modified;
        }
    }
    let result = result
        .with_history(history, &[body])
        .map_err(failed)?
        .with_color(body.color())
        .with_paint(body.paint().cloned())
        .with_material(body.material().cloned())
        .with_face_sources(body.face_sources().map(|s| std::sync::Arc::new(s.to_vec())))
        .inherit_split_lines(&[body])
        .inherit_regularization_protection(body);
    Ok((result, report))
}

/// The name of the kind of surface face `face` lies on for [`FaceConverted`]: as [`kind`]'s, with a
/// B-spline surface told by whether it is rational and a surface held by its definition by that.
fn held_kind(body: &scx_brep::Brep, face: scx_brep::FaceId) -> &'static str {
    use scx_surface::Definition;
    match body.face(face).map(|f| f.surface()) {
        Some(Surface::Nurbs(n)) if n.weights().is_some() => "rational_spline",
        Some(Surface::Procedural(p)) => match p.definition() {
            Definition::Revolution(_) => "revolution",
            Definition::Extrusion(_) => "extrusion",
            Definition::Sweep(_) => "sweep",
            Definition::Blend(_) => "blend",
            Definition::Offset(_) => "offset",
            Definition::DraftWall(_) => "draft wall",
            Definition::InVolume(_) => "reshaped",
            _ => "procedural",
        },
        _ => kind(body, face),
    }
}

/// The refusal of an edit of no face.
const NO_FACES: &str = "no faces to edit";

/// Why `edits` and `limits` are no edit whatever the body, or `None`: no face, a face named twice, a
/// tolerance not finite and positive (scx itself takes 0).
fn argument_problem(edits: &[FaceEdit], limits: &EditLimits) -> Option<&'static str> {
    if edits.is_empty() {
        return Some(NO_FACES);
    }
    if !(limits.tolerance.is_finite() && limits.tolerance > 0.0) {
        return Some("a tolerance not finite and positive");
    }
    let mut seen = std::collections::BTreeSet::new();
    edits.iter().any(|e| !seen.insert(e.face)).then_some("a face picked twice")
}

/// scx's refusal of a control-net edit as the interface's, its faces and edges by their places in
/// the body edited (`ids`).
fn edit_refused(e: LocalError, ids: &crate::scx::Ids) -> NetEditRefused {
    use scx_local::LocalCause;
    use scx_num::error::ErrorKind;
    // Cancelled, or out of the work it may take: stopped, not an answer about the faces.
    if matches!(e.kind(), ErrorKind::Cancelled | ErrorKind::Exhausted) {
        return NetEditRefused::Stopped(e.to_string());
    }
    let words = e.to_string();
    let mapped = match e {
        LocalError::Refused(LocalRefusal::Net(r)) => match r {
            NetRefusal::Rebuild => Some(NetEditRefused::Argument("a degree or span count out of range")),
            NetRefusal::TooManySamples { samples, max } => Some(NetEditRefused::TooManySamples { samples, max }),
            NetRefusal::PastTolerance { face, bound, .. } => ids.face_index(face).map(|face| NetEditRefused::PastTolerance { face, bound }),
            NetRefusal::SpansDiffer { edge, faces } => {
                edge_and_faces(ids, edge, faces).map(|(edge, faces)| NetEditRefused::SpansDiffer { edge, faces })
            }
            NetRefusal::HeldEdge { edge, neighbour } => held_edge(ids, edge, neighbour),
            NetRefusal::ContinuityLost { edge, before, after, angle_before_deg, angle_after_deg } => ids.edge_index(edge).map(|edge| {
                NetEditRefused::ContinuityLost { edge, before: order(before), after: after.map(order), angle_before_deg, angle_after_deg }
            }),
            // No code of its own in the interface, as on main: the edit fails, saying why.
            NetRefusal::InsideOut { .. } => Some(NetEditRefused::Failed("the rebuilt faces would turn the solid inside out".into())),
            _ => None,
        },
        LocalError::Unsupported(LocalCause::Net(u)) => match u {
            NetUnsupported::CornerHeld { edge, faces } => {
                edge_and_faces(ids, edge, faces).map(|(edge, faces)| NetEditRefused::CornerHeld { edge, faces })
            }
            NetUnsupported::SideSplit { face, edge } => {
                ids.face_index(face).zip(ids.edge_index(edge)).map(|(face, edge)| NetEditRefused::SideSplit { face, edge })
            }
            // The refit's boundary leaves a plane that is not edited: the same refusal as leaving
            // a curved neighbour.
            NetUnsupported::LeavesPlane { face, edge } => held_edge(ids, edge, face),
            NetUnsupported::NotNurbs(f)
            | NetUnsupported::Holes(f)
            | NetUnsupported::Trimmed { face: f, .. }
            | NetUnsupported::Periodic { face: f, .. }
            | NetUnsupported::Unclamped { face: f, .. } => ids.face_index(f).map(|face| NetEditRefused::Net { face, why: unsupported(u) }),
            NetUnsupported::Continuity { cause, .. } if cause.kind() == ErrorKind::Exhausted => Some(NetEditRefused::Stopped(words.clone())),
            _ => None,
        },
        _ => None,
    };
    mapped.unwrap_or(NetEditRefused::Failed(words))
}

/// An edge and its two faces by their places in the body.
fn edge_and_faces(ids: &crate::scx::Ids, edge: scx_brep::EdgeId, [a, b]: [scx_brep::FaceId; 2]) -> Option<(usize, [usize; 2])> {
    Some((ids.edge_index(edge)?, [ids.face_index(a)?, ids.face_index(b)?]))
}

/// An edge an edited face moves off its unedited neighbour ([`NetEditRefused::HeldEdge`]).
fn held_edge(ids: &crate::scx::Ids, edge: scx_brep::EdgeId, neighbour: scx_brep::FaceId) -> Option<NetEditRefused> {
    Some(NetEditRefused::HeldEdge { edge: ids.edge_index(edge)?, neighbour: ids.face_index(neighbour)? })
}

/// scx's order of continuity as the interface's number.
const fn order(o: scx_bodyq::Order) -> u8 {
    match o {
        scx_bodyq::Order::G0 => 0,
        scx_bodyq::Order::G1 => 1,
        scx_bodyq::Order::G2 => 2,
        scx_bodyq::Order::G3 => 3,
        scx_bodyq::Order::G4 => 4,
    }
}

/// scx's report of an edit as the interface's, each face and edge by its place in the body edited
/// (`ids`), which is its place in the result too.
fn edited(r: &scx_local::EditReport, ids: &crate::scx::Ids) -> Result<NetEdited, NetEditRefused> {
    let lost = || NetEditRefused::Failed("the edit's report names a face or an edge the body does not have".into());
    let shape = |s: scx_local::NetShape| NetShape { degree: s.degree, count: s.count };
    let faces =
        r.faces.iter().map(|f| Some(FaceEdited { face: ids.face_index(f.face)?, before: shape(f.before), after: shape(f.after), bound: f.bound }));
    let edges = r.edges.iter().map(|e| {
        Some(EdgeEdited {
            edge: ids.edge_index(e.edge)?,
            kind: match e.kind {
                scx_local::EdgeKind::Free => EdgeEdit::Free,
                scx_local::EdgeKind::Seam => EdgeEdit::Seam,
                scx_local::EdgeKind::Inner => EdgeEdit::Inner,
                scx_local::EdgeKind::Followed => EdgeEdit::Followed,
                scx_local::EdgeKind::Held => EdgeEdit::Held,
            },
            moved_at_most: e.moved_at_most,
            // Not finite where a station has no normal to measure.
            angle_after_deg: e.angle_after_deg.filter(|a| a.is_finite()),
        })
    });
    Ok(NetEdited { faces: faces.collect::<Option<_>>().ok_or_else(lost)?, edges: edges.collect::<Option<_>>().ok_or_else(lost)? })
}

#[cfg(test)]
mod rebuild_tests {
    use super::*;
    use solidcraft_values::Vec3;

    /// A sheet cubic along x (u) and straight along y (v) from `y` to `y + 1`: the cubics with
    /// control points at x = 0, 1, 2, 3 and heights `low` at `y`, `high` at `y + 1`. Polynomial, as a
    /// loft's: scx reads a surface given with weights as rational, whatever they are, and holds no
    /// boundary of a rational one.
    fn panel(y: f64, low: [f64; 4], high: [f64; 4]) -> crate::Body {
        use scx_nurbs::KnotVector;
        let points: Vec<[f64; 3]> =
            [0.0, 1.0, 2.0, 3.0].into_iter().zip(low.into_iter().zip(high)).flat_map(|(x, (a, b))| [[x, y, a], [x, y + 1.0, b]]).collect();
        let u = KnotVector::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
        let v = KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let surface = scx_nurbs_surface::NurbsSurface::new(u, v, scx_nurbs_surface::Net::new(4, 2, points).unwrap(), None).unwrap();
        let made = crate::scx::with_cx(|cx| scx_make::nurbs_sheet(surface, None, cx)).unwrap();
        crate::Body::of_scx(crate::scx::ScxBody::hold(made.body))
    }

    /// Two panels stitched along the cubic at y = 1, whose heights are 0, 1, -1, 0.
    fn two_panels() -> crate::Body {
        let (flat, seam) = ([0.0; 4], [0.0, 1.0, -1.0, 0.0]);
        let sewn = crate::stitch(&[&panel(0.0, flat, seam), &panel(1.0, seam, flat)], 0.0).unwrap();
        assert_eq!((sewn.face_count(), sewn.edge_count()), (2, 7));
        sewn
    }

    fn rebuild(face: usize, degree: [usize; 2], spans: [usize; 2]) -> FaceEdit {
        FaceEdit { face, edit: NetEdit::Rebuild { degree, spans } }
    }

    fn limits(tolerance: f64) -> EditLimits {
        EditLimits { tolerance, continuity: Continuity::Keep, keep_directions: true }
    }

    fn kinds(r: &NetEdited, kind: EdgeEdit) -> Vec<EdgeEdited> {
        r.edges.iter().filter(|e| e.kind == kind).copied().collect()
    }

    /// A panel in its own space is itself: the net asked for, the bound at rounding, its four edges
    /// free with no angle, and every face and edge traced to the one it was.
    #[test]
    fn a_sheet_rebuilt_in_its_own_space_is_itself() {
        let sheet = panel(0.0, [0.0; 4], [0.0, 1.0, -1.0, 0.0]);
        let (made, r) = edit_nets(&sheet, &[rebuild(0, [3, 1], [1, 1])], &limits(1e-6)).unwrap();
        let own = NetShape { degree: [3, 1], count: [4, 2] };
        assert_eq!(r.faces.len(), 1);
        assert_eq!((r.faces[0].face, r.faces[0].before, r.faces[0].after), (0, own, own));
        assert!(r.faces[0].bound <= 1e-12, "{r:?}");
        let free = kinds(&r, EdgeEdit::Free);
        assert_eq!((r.edges.len(), free.len()), (4, 4));
        assert!(free.iter().all(|e| e.angle_after_deg.is_none()), "{r:?}");
        assert_eq!((made.face_count(), made.edge_count()), (1, 4));
        assert!(made.history().is_some());
    }

    /// One panel refined to two spans along the seam holds its cubic exactly (held, moved by 0); a
    /// quadratic cannot, and leaves the other panel (held_edge). Both together share the seam
    /// (inner), and need one span count along it (spans_differ).
    #[test]
    fn a_seam_is_held_shared_or_refused() {
        let sewn = two_panels();
        let (_, one) = edit_nets(&sewn, &[rebuild(0, [3, 1], [2, 1])], &limits(1e-6)).unwrap();
        let held = kinds(&one, EdgeEdit::Held);
        assert_eq!(held.len(), 1, "{one:?}");
        let seam = held[0].edge;
        assert_eq!(held[0].moved_at_most, 0.0);

        let (_, both) = edit_nets(&sewn, &[rebuild(1, [3, 1], [1, 1]), rebuild(0, [3, 1], [1, 1])], &limits(1e-6)).unwrap();
        assert_eq!(both.faces.iter().map(|f| f.face).collect::<Vec<_>>(), [1, 0], "in the order asked");
        assert_eq!(kinds(&both, EdgeEdit::Inner).iter().map(|e| e.edge).collect::<Vec<_>>(), [seam]);

        assert_eq!(
            edit_nets(&sewn, &[rebuild(0, [2, 1], [1, 1])], &limits(10.0)).unwrap_err(),
            NetEditRefused::HeldEdge { edge: seam, neighbour: 1 }
        );
        let differ = edit_nets(&sewn, &[rebuild(0, [3, 1], [1, 1]), rebuild(1, [3, 1], [2, 1])], &limits(1e-6)).unwrap_err();
        assert!(matches!(differ, NetEditRefused::SpansDiffer { edge, .. } if edge == seam), "{differ:?}");
    }

    /// Two panels straight along y over one cubic are one smooth sheet. Rebuilt together to four cubic
    /// spans each way they stand on one curve again, so the shared edge's normals agree to rounding,
    /// and say so under either continuity.
    #[test]
    fn a_smooth_seam_stays_smooth_and_its_angle_is_reported() {
        let wave = [0.0, 1.0, -1.0, 0.0];
        let sewn = crate::stitch(&[&panel(0.0, wave, wave), &panel(1.0, wave, wave)], 0.0).unwrap();
        let edits = [rebuild(0, [3, 3], [4, 4]), rebuild(1, [3, 3], [4, 4])];
        for continuity in [Continuity::Keep, Continuity::G0] {
            let (_, r) = edit_nets(&sewn, &edits, &EditLimits { tolerance: 1e-6, continuity, keep_directions: true }).unwrap();
            let inner = kinds(&r, EdgeEdit::Inner);
            assert_eq!(inner.len(), 1, "{r:?}");
            let angle = inner[0].angle_after_deg.unwrap();
            assert!((0.0..=1e-6).contains(&angle), "{continuity:?}: {angle:e}");
        }
    }

    /// What cannot be asked is an argument; a face that takes no edit is refused by its net.
    #[test]
    fn arguments_and_faces_are_refused_by_their_kind() {
        let sheet = panel(0.0, [0.0; 4], [0.0, 1.0, -1.0, 0.0]);
        let one = [rebuild(0, [3, 1], [1, 1])];
        let code = |edits: &[FaceEdit], tolerance: f64| edit_nets(&sheet, edits, &limits(tolerance)).unwrap_err().code();
        assert_eq!(code(&[], 0.1), "argument");
        assert_eq!(code(&[one[0].clone(), one[0].clone()], 0.1), "argument");
        for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(code(&one, t), "argument", "{t}");
        }
        assert_eq!(code(&[rebuild(0, [0, 1], [1, 1])], 0.1), "argument");
        assert_eq!(code(&[rebuild(0, [3, 3], [4000, 4000])], 0.1), "too_many_samples");
        assert_eq!(
            edit_nets(&sheet, &[rebuild(1, [3, 1], [1, 1])], &limits(0.1)).unwrap_err(),
            NetEditRefused::Net { face: 1, why: NetRefused::NoFace { face: 1, faces: 1 } }
        );
        // The curved side is z = 3t(1 - t)(1 - 2t), at most sqrt(3)/6 = 0.2887 high, and one straight
        // span between its ends, both at height 0, is flat.
        match edit_nets(&sheet, &[rebuild(0, [1, 1], [1, 1])], &limits(0.1)).unwrap_err() {
            NetEditRefused::PastTolerance { face: 0, bound } => assert!(bound >= 0.2886, "{bound}"),
            other => panic!("{other:?}"),
        }
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
        assert_eq!(edit_nets(&block, &one, &limits(0.1)).unwrap_err(), NetEditRefused::Net { face: 0, why: NetRefused::NotSpline { kind: "plane" } });
    }

    /// Refusals the shapes above do not reach, on a box's own ids: a plane left behind reads as the
    /// held edge it is, an order lost keeps both orders, a stopped or spent call is no answer.
    #[test]
    fn scx_refusals_keep_their_faces_and_edges() {
        use scx_bodyq::Order;
        use scx_local::LocalCause;
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let ids = block.scx_held().unwrap().ids();
        let (edge, a, b) = (ids.edges[7], ids.faces[2], ids.faces[5]);
        let refused = |r: NetRefusal| edit_refused(LocalError::Refused(LocalRefusal::Net(r)), ids);
        let unsupported = |u: NetUnsupported| edit_refused(LocalError::Unsupported(LocalCause::Net(u)), ids);
        assert_eq!(unsupported(NetUnsupported::LeavesPlane { face: a, edge }), NetEditRefused::HeldEdge { edge: 7, neighbour: 2 });
        assert_eq!(unsupported(NetUnsupported::CornerHeld { edge, faces: [a, b] }), NetEditRefused::CornerHeld { edge: 7, faces: [2, 5] });
        assert_eq!(unsupported(NetUnsupported::SideSplit { face: b, edge }), NetEditRefused::SideSplit { face: 5, edge: 7 });
        assert_eq!(
            refused(NetRefusal::ContinuityLost { edge, before: Order::G2, after: None, angle_before_deg: 0.0, angle_after_deg: 3.0 }),
            NetEditRefused::ContinuityLost { edge: 7, before: 2, after: None, angle_before_deg: 0.0, angle_after_deg: 3.0 }
        );
        assert_eq!(refused(NetRefusal::InsideOut { volume: -1.0 }).code(), "failed");
        assert_eq!(edit_refused(LocalError::Stopped, ids).code(), "stopped");
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;

    /// Test change (port, behaviour decision 98, APP-1): a refusal names the face by its number
    /// counted from 1, so face index 4 reads "face 5" (main checked "face 4").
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
            NetEditRefused::WeightedMoves,
            NetEditRefused::Failed("why".into()),
            NetEditRefused::Stopped("cancelled".into()),
        ];
        let mut codes: Vec<&str> = all.iter().map(NetEditRefused::code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        // a face's net refusal keeps its own code, so a client reads one word for one cause
        assert_eq!(NetEditRefused::Net { face: 2, why: NetRefused::Trimmed }.code(), "trimmed");
        assert!(NetEditRefused::PastTolerance { face: 4, bound: 0.25 }.to_string().starts_with("face 5's refit"));
        let kinds = [EdgeEdit::Free, EdgeEdit::Seam, EdgeEdit::Inner, EdgeEdit::Followed, EdgeEdit::Held];
        let mut kind_codes: Vec<&str> = kinds.iter().map(|k| k.code()).collect();
        kind_codes.sort_unstable();
        kind_codes.dedup();
        assert_eq!(kind_codes.len(), kinds.len());
        assert_eq!(Continuity::default(), Continuity::Keep, "an edit keeps what smoothness it found unless told otherwise");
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

/// An offset field over a face's normalised `[0, 1] x [0, 1]` parameter box (Edit Face,
/// [`field_face`]): a B-spline displacement kept apart from the surface it was made on, so it can
/// be added to that face again after the face changed upstream. `vectors` holds
/// `count[0] * count[1]` displacements, row by row (the u index first); `knots` are the u and v
/// knots on `[0, 1]`. A side whose rows are zero (one row for G0, two for G1, three for G2) keeps
/// its edge, and the continuity across it to that order. Main's kernel-api `FaceField`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FaceField {
    pub degree: [usize; 2],
    pub count: [usize; 2],
    pub knots: [Vec<f64>; 2],
    pub vectors: Vec<[f64; 3]>,
}

impl FaceField {
    /// Whether the field moves nothing.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.vectors.iter().all(|v| v.iter().all(|c| *c == 0.0))
    }

    /// The displacement of net point `(i, j)`, `None` past the net.
    #[must_use]
    pub fn vector(&self, i: usize, j: usize) -> Option<[f64; 3]> {
        if i >= self.count[0] || j >= self.count[1] {
            return None;
        }
        self.vectors.get(i.checked_mul(self.count[1])?.checked_add(j)?).copied()
    }
}

/// What an Edit Face keeps still along one side of a face's box ([`face_field`]).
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
/// adds to its field for a move that follows an expression ([`field_plus`]).
#[derive(Clone, Debug, PartialEq)]
pub struct WeightedMove {
    /// Each point's `(u, v)` index in the field's net and its weight: 1 moves it all the way.
    pub points: Vec<([usize; 2], f64)>,
    /// The displacement, in the body's units.
    pub by: [f64; 3],
}

/// `field` with each of `moves` added: its points displaced by its displacement, each by its
/// weight of it. No moves give the field back as it is.
///
/// scx has no such sum yet (PF9511), so any move is refused by name rather than left out (#37565).
///
/// # Errors
/// [`NetEditRefused::WeightedMoves`] for any move.
pub fn field_plus(field: &FaceField, moves: &[WeightedMove]) -> Result<FaceField, NetEditRefused> {
    if moves.is_empty() { Ok(field.clone()) } else { Err(NetEditRefused::WeightedMoves) }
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
/// on the net ([`soft_points`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Falloff {
    /// The most steps from a pick a point moves at: 0 moves the picks alone.
    pub radius: u32,
    pub shape: FalloffShape,
}

/// The points a move of `picks` with `falloff` takes on a net of `count` points, each with its
/// weight: 1 at a pick, less at each step from the nearest one (scx's `falloff_weight`), a step
/// going to any of a point's eight neighbours. The points of each of `ties` are one point
/// ([`FaceNet::ties`]), so a closed face has no end at its seam. A point `locks` holds stays, and
/// so do the points tied to it, unless it is a pick (which the field then refuses).
///
/// # Errors
/// [`NetEditRefused::Argument`]: no picks, or one outside the net.
pub fn soft_points(
    count: [usize; 2],
    ties: &[Vec<[usize; 2]>],
    picks: &[[usize; 2]],
    falloff: Falloff,
    locks: FieldLocks,
) -> Result<Vec<([usize; 2], f64)>, NetEditRefused> {
    use scx_nurbs_surface::net_edit;
    const OUTSIDE: NetEditRefused = NetEditRefused::Argument("the picked points are not on the face's net");
    let [rows, cols] = count;
    let total = rows.checked_mul(cols).filter(|&n| n > 0 && n <= net_edit::MAX_NET_POINTS).ok_or(OUTSIDE)?;
    let shape = match falloff.shape {
        FalloffShape::Smooth => net_edit::FalloffShape::Smooth,
        FalloffShape::Linear => net_edit::FalloffShape::Linear,
    };
    let falloff = net_edit::Falloff { radius: falloff.radius, shape };
    let locks = scx_locks(locks);
    let place = |[i, j]: [usize; 2]| (i < rows && j < cols).then(|| i * cols + j);
    let mut group_of = vec![None; total];
    for (g, group) in ties.iter().enumerate() {
        for n in group.iter().filter_map(|&at| place(at)) {
            if let Some(slot) = group_of.get_mut(n) {
                *slot = Some(g);
            }
        }
    }
    // The points that are one with point `n`, itself among them.
    let one_with = |n: usize| {
        let tied = group_of.get(n).copied().flatten().and_then(|g| ties.get(g));
        std::iter::once(n).chain(tied.into_iter().flatten().filter_map(move |&at| place(at)))
    };
    let held = |n: usize| one_with(n).any(|m| locks.holds((m / cols, m % cols), (rows, cols)));
    let mut reached = vec![false; total];
    let mark = |n: usize, reached: &mut Vec<bool>, out: &mut Vec<usize>| {
        for m in one_with(n) {
            if let Some(slot) = reached.get_mut(m).filter(|slot| !**slot) {
                *slot = true;
                out.push(m);
            }
        }
    };
    let mut front = Vec::new();
    for &at in picks {
        mark(place(at).ok_or(OUTSIDE)?, &mut reached, &mut front);
    }
    if front.is_empty() {
        return Err(OUTSIDE);
    }
    let mut points: Vec<([usize; 2], f64)> = front.iter().map(|&n| ([n / cols, n % cols], 1.0)).collect();
    let mut steps = 0;
    while !front.is_empty() {
        steps += 1;
        let weight = net_edit::falloff_weight(Some(falloff), steps);
        if weight <= 0.0 {
            break;
        }
        let mut next = Vec::new();
        for n in front {
            let (i, j) = (n / cols, n % cols);
            for a in i.saturating_sub(1)..=(i + 1).min(rows - 1) {
                for b in j.saturating_sub(1)..=(j + 1).min(cols - 1) {
                    mark(a * cols + b, &mut reached, &mut next);
                }
            }
        }
        points.extend(next.iter().filter(|&&n| !held(n)).map(|&n| ([n / cols, n % cols], weight)));
        front = next;
    }
    points.sort_by_key(|(at, _)| *at);
    Ok(points)
}

/// scx's offset field from the interface's ([`FaceField`]).
fn scx_field(field: &FaceField) -> Result<OffsetField, NetEditRefused> {
    OffsetField::new(field.degree, field.knots.clone(), field.count, &field.vectors).map_err(|e| field_refused(LocalError::from(e), 0))
}

/// scx's refusal of a field edit of face `face` as the interface's: a field made on another net
/// as [`NetEditRefused::NetChanged`], the face's own net refusals by their kind, a move held by a
/// lock, past the net, not finite or not a net, and a moved edge leaving a plane, in scx's words.
fn field_refused(e: LocalError, face: usize) -> NetEditRefused {
    use scx_local::LocalCause;
    match e {
        LocalError::Refused(LocalRefusal::Net(NetRefusal::Field(FieldError::OtherNet)))
        | LocalError::Unsupported(LocalCause::Net(NetUnsupported::NetChanged(_))) => NetEditRefused::NetChanged { face },
        LocalError::Refused(LocalRefusal::Net(NetRefusal::TooLarge { count, max })) => {
            NetEditRefused::Net { face, why: NetRefused::TooLarge { count, max } }
        }
        LocalError::Unsupported(LocalCause::Net(u @ (NetUnsupported::Holes(_) | NetUnsupported::Trimmed { .. }))) => {
            NetEditRefused::Net { face, why: unsupported(u) }
        }
        LocalError::Stopped => NetEditRefused::Stopped("the edit was cancelled".into()),
        e => NetEditRefused::Failed(e.to_string()),
    }
}

/// The interface's lock as scx's.
fn scx_lock(l: FieldLock) -> Lock {
    match l {
        FieldLock::Free => Lock::Free,
        FieldLock::G0 => Lock::G0,
        FieldLock::G1 => Lock::G1,
        FieldLock::G2 => Lock::G2,
    }
}

/// The interface's locks as scx's.
fn scx_locks(l: FieldLocks) -> Locks {
    Locks { u_min: scx_lock(l.u_min), u_max: scx_lock(l.u_max), v_min: scx_lock(l.v_min), v_max: scx_lock(l.v_max) }
}

/// Face `face` of `body` as scx holds it, or the interface's refusal.
fn field_target(body: &crate::Body, face: usize) -> Result<(&crate::scx::ScxBody, scx_brep::FaceId), NetEditRefused> {
    if body.is_mesh() {
        return Err(NetEditRefused::Net { face, why: NetRefused::NoRecord });
    }
    let held = body.scx_held().map_err(|_| NetEditRefused::Net { face, why: NetRefused::NoRecord })?;
    let faces = held.ids().faces.len();
    let id = *held.ids().faces.get(face).ok_or(NetEditRefused::Net { face, why: NetRefused::NoFace { face, faces } })?;
    Ok((held, id))
}

/// The most control points a given net has along u or v ([`sheet_from_net`]): a
/// face of more cannot be picked (the spline ray-pick bound).
pub const MAX_NET_LINE_POINTS: usize = 16_384;

/// A tensor-product B-spline surface given as data ([`sheet_from_net`]).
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

/// What a sheet made on a given net is ([`sheet_from_net`]), read back from what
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

/// Why a kernel does not make a sheet on a given net ([`sheet_from_net`]). Nothing is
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

/// The largest coordinate (mm) a given net's control point has.
const MAX_NET_COORD: f64 = 1e9;

/// The highest degree a given net has along u or v.
const MAX_NET_DEGREE: usize = 16;

/// "u" or "v".
fn way(direction: usize) -> &'static str {
    if direction == 0 { "u" } else { "v" }
}

/// A net's own fault ([`NetSheetRefused::Net`]).
fn net_fault(code: &'static str, why: impl Into<String>) -> NetSheetRefused {
    NetSheetRefused::Net { code, why: why.into() }
}

/// The interior knots of the non-decreasing `knots`, strictly inside `domain`, each with how many
/// times it is repeated.
fn interior_knots(knots: &[f64], domain: [f64; 2]) -> impl Iterator<Item = (f64, usize)> + '_ {
    knots.chunk_by(|a, b| a == b).filter_map(move |run| {
        let &value = run.first()?;
        (domain[0] < value && value < domain[1]).then_some((value, run.len()))
    })
}

/// The knots of a given net along `direction`, `count` points of `degree`, as scx's: checked as
/// main checks them, each fault with its code.
fn net_knots(direction: usize, count: usize, degree: usize, knots: Vec<f64>) -> Result<scx_nurbs::KnotVector, NetSheetRefused> {
    if knots.len() != count + degree + 1 {
        return Err(net_fault("knot_count", format!("B-spline with {} knots for {count} points of degree {degree}", knots.len())));
    }
    if knots.iter().any(|k| !k.is_finite()) || !knots.is_sorted() {
        return Err(net_fault("knots", "a B-spline whose knots are not finite and increasing"));
    }
    let domain = match (knots.get(degree), knots.get(count)) {
        (Some(&a), Some(&b)) if a < b => [a, b],
        _ => return Err(net_fault("empty_domain", "a B-spline whose parameter domain is empty")),
    };
    net_spacing(direction, &knots, degree, domain)?;
    scx_nurbs::KnotVector::new(degree, knots).map_err(|e| net_fault("knots", format!("along {}: {e}", way(direction))))
}

/// The refusal of knots that cannot bound one face as given: two that differ by less than the
/// parameter tolerance, or an interior knot that splits the surface.
fn net_spacing(direction: usize, knots: &[f64], degree: usize, domain: [f64; 2]) -> Result<(), NetSheetRefused> {
    let close = knots.windows(2).find_map(|w| match *w {
        [a, b] if a < b && b - a < scx_num::math::EFF_ZERO_PARAM => Some((a, b)),
        _ => None,
    });
    if let Some((a, b)) = close {
        return Err(net_fault(
            "knots_too_close",
            format!("along {}: knots {a} and {b} are different but closer than the kernel keeps knots apart", way(direction)),
        ));
    }
    if let Some((value, multiplicity)) = interior_knots(knots, domain).find(|&(_, m)| m > degree) {
        return Err(net_fault(
            "split_knot",
            format!("along {}: the interior knot {value} is repeated {multiplicity} times, which splits the surface in two", way(direction)),
        ));
    }
    Ok(())
}

/// `net` as scx's surface, on clamped knots, once it is one a face is made on ([`sheet_from_net`]).
fn net_surface(net: &NetInput) -> Result<scx_nurbs_surface::NurbsSurface<3>, NetSheetRefused> {
    let nu = net.points.len();
    let total = net.points.iter().fold(0usize, |n, r| n.saturating_add(r.len()));
    let longest = net.points.iter().map(Vec::len).max().unwrap_or(0);
    if total > MAX_NET_POINTS || nu > MAX_NET_LINE_POINTS || longest > MAX_NET_LINE_POINTS {
        return Err(net_fault(
            "too_many_points",
            format!(
                "a net of {nu} × {longest} control points ({total} in all): at most {MAX_NET_POINTS} in all and {MAX_NET_LINE_POINTS} along u or v"
            ),
        ));
    }
    if net.points.iter().any(|r| r.len() != longest) {
        return Err(net_fault("ragged", "ragged B-spline surface"));
    }
    let count = [nu, longest];
    for (direction, (n, d)) in count.into_iter().zip(net.degree).enumerate() {
        if !(1..=MAX_NET_DEGREE).contains(&d) {
            return Err(net_fault("degree", format!("not supported yet: a B-spline of degree {d}")));
        }
        if n < 2 || n <= d {
            return Err(net_fault(
                "count",
                format!("{n} control points along {} for degree {d}: at least 2 and degree + 1 are needed", way(direction)),
            ));
        }
    }
    if !net.points.iter().flatten().flatten().all(|x| x.is_finite() && x.abs() <= MAX_NET_COORD) {
        return Err(net_fault("point", format!("a control point coordinate that is not a finite number within {MAX_NET_COORD} mm")));
    }
    let [du, dv] = net.degree;
    let [ku, kv] = match &net.knots {
        Some(given) => given.clone(),
        None => {
            let uniform = |n: usize, d: usize| {
                scx_nurbs_surface::rebuild::uniform_on(n, d, [0.0, 1.0])
                    .ok_or_else(|| NetSheetRefused::Failed("the net has no clamped uniform knots".into()))
            };
            [uniform(nu, du)?, uniform(longest, dv)?]
        }
    };
    let (u, v) = (net_knots(0, nu, du, ku)?, net_knots(1, longest, dv, kv)?);
    if let Some(w) = &net.weights {
        if w.iter().flatten().any(|x| !(x.is_finite() && *x > 0.0)) {
            return Err(net_fault("weight", "a B-spline weight that is not a positive number"));
        }
        if w.len() != nu || w.iter().any(|r| r.len() != longest) {
            return Err(net_fault("ragged", "B-spline surface weights and points differ in number"));
        }
        let products = net.points.iter().flatten().zip(w.iter().flatten());
        if products.into_iter().any(|(p, w)| p.iter().any(|x| !(x * w).is_finite())) {
            return Err(net_fault("weight", "a B-spline whose weighted control points are not finite numbers"));
        }
    }
    let taken = |e: scx_nurbs_surface::NurbsSurfaceError| NetSheetRefused::Failed(format!("the net as a surface: {e}"));
    let points = scx_nurbs_surface::Net::new(nu, longest, net.points.concat()).map_err(taken)?;
    let weights = net.weights.as_ref().map(|w| scx_nurbs_surface::Net::new(nu, longest, w.concat())).transpose().map_err(taken)?;
    let surface = scx_nurbs_surface::NurbsSurface::new(u, v, points, weights).and_then(|s| s.clamped()).map_err(taken)?;
    // Clamping keeps every interior knot, and puts the ends on the domain's: a knot beside one
    // may now be too close to it.
    for (direction, axis) in [ParamAxis::U, ParamAxis::V].into_iter().enumerate() {
        let (a, b) = surface.knot_vector(axis).ends();
        net_spacing(direction, surface.knots(axis), surface.degree(axis), [a, b])?;
    }
    Ok(surface)
}

/// The full check's findings on a sheet made on a net: how many are kinks (creases, which a net
/// may have), or the refusal the others name.
fn sheet_findings(found: &[scx_check::Finding]) -> Result<usize, NetSheetRefused> {
    use scx_check::Finding;
    use scx_surface::Flaw;
    let flaw = |f: &Finding| match f {
        Finding::SurfaceFlaw { flaw, .. } => Some(*flaw),
        _ => None,
    };
    if found.iter().any(|f| matches!(flaw(f), Some(Flaw::Point | Flaw::Curve))) {
        return Err(no_area());
    }
    if found.iter().any(|f| matches!(flaw(f), Some(Flaw::InternalPole { .. } | Flaw::DegenerateRow { .. }))) {
        return Err(NetSheetRefused::InternalPole("the control net collapses to a point inside the surface (an internal pole)".into()));
    }
    // A crease of the surface, or the kink it makes in a side it runs out to.
    let kink =
        |f: &Finding| matches!(flaw(f), Some(Flaw::Crease { .. })) || matches!(f, Finding::CurveShape { test: scx_curve::ShapeTest::Kink, .. });
    let (kinks, faults): (Vec<&Finding>, Vec<&Finding>) = found.iter().partition(|f| kink(f));
    if faults.is_empty() {
        return Ok(kinks.len());
    }
    let names: Vec<String> = faults.iter().map(|f| flaw(f).map_or_else(|| format!("{f:?}"), |w| format!("{w:?}"))).collect();
    Err(NetSheetRefused::Invalid(format!("the sheet fails the body check: {}", names.join(", "))))
}

/// The refusal of a net that is one point or one curve.
fn no_area() -> NetSheetRefused {
    NetSheetRefused::Degenerate("the surface spans no area: its control points lie on one point or one curve".into())
}

/// A sheet body of one face on the B-spline surface `net` gives, over its whole natural box
/// (`scx_make::nurbs_sheet`), with what the sheet is, read back from what was built. A polynomial
/// net's points and knots are the face's as given; unclamped knots are clamped first by knot
/// insertion, the same surface. The front is the side of ∂S/∂u × ∂S/∂v. The sheet has to pass
/// scx's full check, where a crease (a kink at a repeated knot) is allowed and counted. The result
/// counts in the Make family, as the other surfaces made from their definitions do.
///
/// # Errors
/// [`NetSheetRefused`]: a net the kernel does not take, a surface of no area, an internal pole, a
/// sheet that fails the body check otherwise, or the work stopped.
pub fn sheet_from_net(net: &NetInput) -> Result<(crate::Body, NetSheet), NetSheetRefused> {
    use scx_num::error::ErrorKind;
    crate::result_versions::mark_family(crate::result_versions::Family::Make);
    let surface = net_surface(net)?;
    // A surface of no area is refused before it is made a face, by the test the check runs on it.
    spans_area(&surface)?;
    let stopped = |kind: ErrorKind, why: String| match kind {
        ErrorKind::Cancelled | ErrorKind::Exhausted => NetSheetRefused::Stopped(why),
        _ => NetSheetRefused::Failed(why),
    };
    let made = crate::scx::with_cx(|cx| scx_make::nurbs_sheet(surface, None, cx)).map_err(|e| stopped(e.kind(), e.to_string()))?;
    let found =
        crate::scx::with_cx(|cx| scx_check::check(&made.body, cx, scx_check::Scope::Full)).map_err(|e| stopped(e.kind(), e.name().to_string()))?;
    let kink_findings = sheet_findings(&found.list)?;
    let brep = &made.body;
    let zone = brep.resolution().zone().mm();
    let edges = brep.edges().filter(|e| matches!(e.shape(), scx_brep::EdgeShape::Curve { .. })).count();
    let vertices = brep.vertices().count();
    let unread = |e: LocalError| NetSheetRefused::Failed(format!("the sheet's net does not read back: {e}"));
    let read = scx_local::surface_net(brep, made.faces, usize::MAX).map_err(unread)?;
    let s = &read.surface;
    let axes = [ParamAxis::U, ParamAxis::V];
    let knots = axes.map(|a| s.knots(a).to_vec());
    let bits = |k: &[f64]| k.iter().map(|x| x.to_bits()).collect::<Vec<u64>>();
    let clamped_input = match &net.knots {
        Some([u, v]) => [bits(u) != bits(&knots[0]), bits(v) != bits(&knots[1])],
        None => [false; 2],
    };
    let mut poles = Vec::new();
    for (side, at) in [
        (BoxSide::UMin, scx_nurbs_surface::Boundary::UMin),
        (BoxSide::UMax, scx_nurbs_surface::Boundary::UMax),
        (BoxSide::VMin, scx_nurbs_surface::Boundary::VMin),
        (BoxSide::VMax, scx_nurbs_surface::Boundary::VMax),
    ] {
        if s.boundary_collapsed(at, zone).map_err(|e| NetSheetRefused::Failed(format!("the sheet's sides do not read: {e}")))? {
            poles.push(side);
        }
    }
    let mut creases = Vec::new();
    for (direction, axis) in axes.into_iter().enumerate() {
        let (a, b) = s.knot_vector(axis).ends();
        let degree = s.degree(axis);
        let repeated = interior_knots(s.knots(axis), [a, b]).filter(|&(_, m)| m >= degree);
        creases.extend(repeated.map(|(value, multiplicity)| NetCrease { direction, value, multiplicity }));
    }
    let sheet = NetSheet {
        rational: net.weights.is_some(),
        degree: axes.map(|a| s.degree(a)),
        count: [s.points().nrows(), s.points().ncols()],
        knots,
        clamped_input,
        closed: axes.map(|a| scx_nurbs_surface::closure::ends_within(s, a, zone)),
        poles,
        creases,
        kink_findings,
        edges,
        vertices,
    };
    Ok((crate::Body::of_scx(crate::scx::ScxBody::hold(made.body)), sheet))
}

/// [`NetSheetRefused::Degenerate`] for a surface that is one point or one curve
/// (`scx_surface::nurbs_health`).
fn spans_area(surface: &scx_nurbs_surface::NurbsSurface<3>) -> Result<(), NetSheetRefused> {
    let flaws = scx_surface::nurbs_health(surface).flaws;
    if flaws.iter().any(|f| matches!(f, scx_surface::Flaw::Point | scx_surface::Flaw::Curve)) { Err(no_area()) } else { Ok(()) }
}

/// `body` with face `face` displaced in place by the offset field `field` (Edit Face): the same
/// faces, edges and vertices, a face across a side the field moves following it
/// (`scx_local::field_face`, scx PF6090). The face keeps its u, v and sense whatever
/// `_keep_directions` says ([`EditLimits::keep_directions`]).
///
/// # Errors
/// [`NetEditRefused`]: a face the edit does not take (as [`edit_net`]), a field made on another
/// net ([`NetEditRefused::NetChanged`]), a moved side the faces across it cannot follow.
pub fn field_face(body: &crate::Body, face: usize, field: &FaceField, _keep_directions: bool) -> Result<crate::Body, NetEditRefused> {
    let kept = scx_field(field)?;
    let (held, id) = field_target(body, face)?;
    let done = crate::scx::with_cx(|cx| scx_local::field_face(held.brep(), id, &kept, cx)).map_err(|e| field_refused(e, face))?;
    crate::scx::warned::say_all("reshaped face", None, &done.report.warnings);
    let made = crate::scx::made(done.body, &done.changes, &[held]).map_err(|e| NetEditRefused::Failed(e.to_string()))?;
    Ok(crate::Body::held(made).with_kernel_history(&[body]).with_color(body.color()))
}

/// The offset field of face `face` of `body` with the control points `moves` names moved (Edit
/// Face), over the face's normalised parameter box at its net's degrees and knots, a point a
/// lock holds refused (`scx_local::field_of_moves`, scx PF6090).
///
/// # Errors
/// [`NetEditRefused`]: a face the edit does not take, a move outside the net, not finite, or held
/// by a lock.
pub fn face_field(body: &crate::Body, face: usize, moves: &[PointMove], locks: FieldLocks) -> Result<FaceField, NetEditRefused> {
    let (held, id) = field_target(body, face)?;
    let locks = scx_locks(locks);
    let asked: Vec<((usize, usize), [f64; 3])> = moves.iter().map(|m| ((m.at[0], m.at[1]), m.by)).collect();
    let field = crate::scx::with_cx(|cx| scx_local::field_of_moves(held.brep(), id, &asked, locks, cx)).map_err(|e| field_refused(e, face))?;
    let net = field.vectors();
    Ok(FaceField {
        degree: field.degrees(),
        count: [net.nrows(), net.ncols()],
        knots: [field.knots(ParamAxis::U).to_vec(), field.knots(ParamAxis::V).to_vec()],
        vectors: net.points().to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn net(points: Vec<Vec<[f64; 3]>>, degree: [usize; 2]) -> NetInput {
        NetInput { degree, knots: None, points, weights: None }
    }

    /// The 10 × 10 square in z = 0 as a bilinear net: 100 mm², four edges and four corners, its
    /// points and clamped knots as given.
    #[test]
    fn a_bilinear_net_is_its_square() {
        let square = net(vec![vec![[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]], vec![[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]]], [1, 1]);
        let (body, sheet) = sheet_from_net(&square).unwrap();
        assert_eq!((sheet.edges, sheet.vertices, sheet.kink_findings), (4, 4, 0), "{sheet:?}");
        assert_eq!(sheet.knots, [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]]);
        assert!(sheet.poles.is_empty() && sheet.creases.is_empty() && sheet.closed == [false; 2], "{sheet:?}");
        let area = crate::measure(&body).unwrap().area;
        assert!((area - 100.0).abs() <= 1e-9, "{area}");
    }

    /// A bilinear net with one side drawn to a point is a triangle with a pole there: base 10,
    /// height 10, 50 mm², three edges.
    #[test]
    fn a_collapsed_side_is_a_pole() {
        let fan = net(vec![vec![[0.0, 0.0, 0.0]; 2], vec![[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]]], [1, 1]);
        let (body, sheet) = sheet_from_net(&fan).unwrap();
        assert_eq!((sheet.poles.as_slice(), sheet.edges, sheet.vertices), ([BoxSide::UMin].as_slice(), 3, 3), "{sheet:?}");
        let area = crate::measure(&body).unwrap().area;
        assert!((area - 50.0).abs() <= 1e-9, "{area}");
    }

    /// A net folded along its middle column is one sheet with a crease there: two 10 × 10 squares at
    /// a right angle, 200 mm².
    #[test]
    fn a_folded_net_reports_its_crease() {
        let row = |x: f64, z: f64| vec![[x, 0.0, z], [x, 10.0, z]];
        let (body, sheet) = sheet_from_net(&net(vec![row(0.0, 0.0), row(10.0, 0.0), row(10.0, 10.0)], [1, 1])).unwrap();
        assert_eq!(sheet.creases, vec![NetCrease { direction: 0, value: 0.5, multiplicity: 1 }]);
        assert!(sheet.kink_findings > 0, "{sheet:?}");
        let area = crate::measure(&body).unwrap().area;
        assert!((area - 200.0).abs() <= 1e-9, "{area}");
    }

    /// What a net cannot be is refused with its code, before anything is built.
    #[test]
    fn a_net_that_is_no_surface_is_refused_with_its_code() {
        let square = || vec![vec![[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]], vec![[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]]];
        let code = |n: &NetInput| sheet_from_net(n).map(|(_, s)| s).unwrap_err().code();
        assert_eq!(code(&net(square(), [2, 1])), "count");
        assert_eq!(code(&net(square(), [0, 1])), "degree");
        assert_eq!(code(&net(vec![vec![[0.0; 3]; 2], vec![[0.0; 3]]], [1, 1])), "ragged");
        assert_eq!(code(&net(vec![vec![[1.0; 3]; 2]; 2], [1, 1])), "degenerate");
        let mut far = square();
        far[0][0][0] = 2e9;
        assert_eq!(code(&net(far, [1, 1])), "point");
        let knots = |u: &[f64]| NetInput { knots: Some([u.to_vec(), vec![0.0, 0.0, 1.0, 1.0]]), ..net(square(), [1, 1]) };
        assert_eq!(code(&knots(&[0.0, 0.0, 1.0])), "knot_count");
        assert_eq!(code(&knots(&[0.0, 0.0, 1.0, 0.5])), "knots");
        assert_eq!(code(&knots(&[0.0, 1.0, 1.0, 2.0])), "empty_domain");
        assert_eq!(code(&NetInput { weights: Some(vec![vec![1.0, 0.0], vec![1.0, 1.0]]), ..net(square(), [1, 1]) }), "weight");
    }
}

#[cfg(test)]
mod soft_point_tests {
    use super::*;

    fn weights(count: [usize; 2], ties: &[Vec<[usize; 2]>], picks: &[[usize; 2]], radius: u32, locks: FieldLocks) -> Vec<f64> {
        let mut table = vec![0.0; count[0] * count[1]];
        for ([i, j], w) in soft_points(count, ties, picks, Falloff { radius, shape: FalloffShape::Linear }, locks).unwrap() {
            table[i * count[1] + j] = w;
        }
        table
    }

    /// A net closed along v (columns 0 and 8 one line): from column 7, column 0 is one step on and
    /// column 1 two, and both ends of the seam weigh the same. The weight falls by a third a step.
    #[test]
    fn steps_go_on_over_a_seam() {
        let got = weights([1, 9], &[vec![[0, 0], [0, 8]]], &[[0, 7]], 2, FieldLocks::default());
        let want = [2.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 2.0].map(|n| n / 3.0);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-15), "{got:?}");
    }

    /// A locked side's points stay, but a pick on it is kept for the field to refuse.
    #[test]
    fn a_locked_side_is_left_where_it_is() {
        let locks = FieldLocks { u_min: FieldLock::G1, ..FieldLocks::default() };
        let got = weights([5, 1], &[], &[[2, 0]], 9, locks);
        assert_eq!((got[0], got[1], got[2]), (0.0, 0.0, 1.0));
        assert!(got[3] > got[4] && got[4] > 0.0, "{got:?}");
        assert_eq!(weights([5, 1], &[], &[[0, 0]], 0, locks), [1.0, 0.0, 0.0, 0.0, 0.0]);
    }

    /// A lock on one side of a seam holds both its ends, and the steps still go on past it.
    #[test]
    fn a_lock_on_one_side_of_a_seam_holds_both_its_ends() {
        let min = FieldLocks { v_min: FieldLock::G0, ..FieldLocks::default() };
        let max = FieldLocks { v_max: FieldLock::G0, ..FieldLocks::default() };
        for locks in [min, max] {
            let got = weights([1, 9], &[vec![[0, 0], [0, 8]]], &[[0, 7]], 2, locks);
            assert_eq!((got[0], got[8], got[7]), (0.0, 0.0, 1.0), "{got:?}");
            assert!(got[1] > 0.0 && got[6] > got[5] && got[5] > 0.0, "{got:?}");
        }
    }

    #[test]
    fn no_picks_or_a_pick_outside_the_net_is_refused() {
        let falloff = Falloff { radius: 1, shape: FalloffShape::Smooth };
        for picks in [&[][..], &[[2, 0]], &[[0, 2]]] {
            assert!(soft_points([2, 2], &[], picks, falloff, FieldLocks::default()).is_err());
        }
        assert!(soft_points([0, 2], &[], &[[0, 0]], falloff, FieldLocks::default()).is_err());
    }
}

/// Convert to NURBS (main's #34892), on scx.
#[cfg(test)]
mod convert_tests {
    use super::*;
    use solidcraft_values::Vec3;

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

    /// A 1 x 2 x 3 box's faces are planes: one put on its spline is polynomial, bilinear and the
    /// only one changed, the body keeps its colour, split lines (and with them its regularization
    /// protection) and its volume of 6 mm³. Converted again, it is left as it is.
    #[test]
    fn a_conversion_keeps_the_body_s_colour_split_lines_and_volume() {
        let line = vec![Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)];
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0))
            .unwrap()
            .with_color(Some([0.25, 0.5, 0.75]))
            .with_split_lines(Some(std::sync::Arc::new(vec![line.clone()])));
        let (c, report) = convert_to_nurbs(&b, &[0, 0]).unwrap();
        assert_eq!(report, [FaceConverted { face: 0, was: "plane", now: "spline" }]);
        assert!(!report[0].already());
        assert_eq!(c.color(), Some([0.25, 0.5, 0.75]));
        assert_eq!(c.split_lines().map(|l| l.as_slice()), Some(&[line][..]));
        assert_eq!(c.regularization_protected, b.regularization_protected);
        assert_eq!((c.face_count(), c.edge_count()), (6, 12));
        assert!((crate::measure_mass(&c).unwrap().volume - 6.0).abs() < 1e-9);
        assert_eq!(face_net(&c, 1, MAX_NET_POINTS), Err(NetRefused::NotSpline { kind: "plane" }));
        let net = face_net(&c, 0, MAX_NET_POINTS).unwrap();
        assert_eq!((net.rational, net.degree, net.spans()), (false, [1, 1], [1, 1]));
        let history = c.history().unwrap();
        assert!(history.faces.iter().enumerate().all(|(i, f)| (f.change == crate::history::Change::Modified) == (i == 0)));
        let (_, again) = convert_to_nurbs(&c, &[0]).unwrap();
        assert!(again.iter().all(FaceConverted::already), "{again:?}");
    }

    /// Every face of a cylinder of radius 10, 20 high: its side is rational, its volume 2000 π mm³.
    #[test]
    fn a_cylinder_s_side_is_a_rational_spline_of_the_same_solid() {
        let b = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
        let all: Vec<usize> = (0..b.face_count()).collect();
        let (c, report) = convert_to_nurbs(&b, &all).unwrap();
        for r in &report {
            let want = if r.was == "cylinder" { "rational_spline" } else { "spline" };
            assert_eq!(r.now, want, "{r:?}");
        }
        assert!(report.iter().any(|r| r.was == "cylinder"));
        let (got, want) = (crate::measure_mass(&c).unwrap().volume, 2000.0 * std::f64::consts::PI);
        assert!((got - want).abs() < 1e-6 * want, "{got} against {want}");
    }

    /// What cannot be converted is refused by its own code: no faces, a face past the last, a mesh.
    #[test]
    fn what_has_no_conversion_is_refused_by_its_code() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
        assert_eq!(convert_to_nurbs(&b, &[]).unwrap_err().code(), "no_faces");
        let past = convert_to_nurbs(&b, &[6]).unwrap_err();
        assert_eq!((past.clone(), past.code()), (ConvertRefused::NoFace { face: 6, faces: 6 }, "no_face"));
        let points = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let mesh = crate::mesh_body(&points, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        assert_eq!(convert_to_nurbs(&mesh, &[0]).unwrap_err().code(), "no_record");
    }
}
