//! [`edit_faces`]: B-spline faces of a body refitted in place to new degrees and spans, each kept
//! only within a certified bound of how far it moved, and the body's edges kept shut.
//! [`edit_faces_with`] runs the same pipeline with each face's new surface made as its [`Make`]
//! says: refitted, or its knots inserted or removed by the kernel's knot tools. The knots a knot
//! edit leaves are worked out from the request when the face is read, before any edge is decided;
//! its surface is made where a refit is fitted, after the budgets. Only a removal of every
//! removable knot is made when the face is read: which knots go is known no other way, and it
//! never makes the net larger. Everything below holds for all.
//!
//! Each picked face is refitted on its own parameter box by the kernel
//! ([`solidcore::nurbs::srf_rebuild::refit`]), so the kernel's certified bound
//! ([`certified_refit_bound`]) compares the two surfaces as they are, at every parameter. A face
//! on a rational surface is refitted to a non-rational net and certified by the kernel's rational
//! bound, which is refined until within the tolerance as far as its caps allow. The
//! knots each fit will have are planned before any fit (the space's, each held row's own, each
//! inner edge's shared; [`refit_knots`]), so both the fit and the bound are sized before either
//! runs (samples, and the bound's Bézier patches on exactly those knots: [`certificate_points`])
//! and refused past their budgets, and both poll the session's cancel token. Each edge
//! of a picked face is then one of five kinds ([`EdgeKind`]), decided from its uses and the
//! geometry, never from a face's type:
//! - **free** (one use): it moves with its face;
//! - **seam** (both uses on one picked face, a closed face): one boundary row is made the other's
//!   exactly;
//! - **inner** (two picked faces): the second face's row is made the first's exactly, on one knot
//!   vector (up to the affine map between the faces' domains), which needs one degree and one
//!   span count along it on both, or it is refused ([`EditRefusal::SpansDiffer`]);
//! - **held** (a neighbour not picked, and the face's own boundary row a curve of the refit's
//!   space along that side: the kernel's [`held_row`]): the row is the old one, raised and refined
//!   exactly on the knots it comes with, and the edge does not move at all;
//! - **followed** (a neighbour not picked, the edge not held): the moved edge is kept where the
//!   kernel proves it on the neighbour's surface within the body's tolerance (the neighbour's
//!   pcurve made again there at that tolerance, and its image's distance from the edge bounded
//!   at every parameter: [`trim_deviation_bound`]), refused naming the edge and the neighbour
//!   otherwise ([`EditRefusal::HeldEdge`]): an edit never changes a face it was not given. The
//!   edge's stored tolerance is its own (the larger of the old edge's and the refit's), not the
//!   one it is proved to.
//!
//! The rows are set held first. Then the faces an inner edge links take one knot vector along it:
//! the first held row's own where one has one, untouched. A face being refitted takes it; another
//! held row must already be on it bit for bit, or the edit is refused
//! ([`EditRefusal::SpansDiffer`]): a held boundary is never moved, not even its knots by an ulp.
//! Each vertex that seams and inner edges share takes one agreed corner point (a held row's
//! corner where one has one: two held corners there at different points are refused,
//! [`EditRefusal::CornerHeld`]). Only then is each seam's and inner edge's second row made its
//! first, so rows copied in any order meet at their corners: the shared rows stay one curve, and
//! every held boundary keeps its points and knots bit for bit, so a held edge's reported movement
//! of 0 is exact.
//!
//! Every face is certified after its rows are set, and the result is spliced into the record by
//! the move edits' [`splice`]: the faces, edges and vertices stay where they are in the record, so
//! a client's indices and names stay valid. With [`EditLimits::keep`], an edge measured G1 or G2
//! before ([`crate::continuity`], up to G2) that measures less after is refused
//! ([`EditRefusal::ContinuityLost`]); a closed face's own seam is measured between the halves of
//! its surface ([`closed_seam_report`]). A body that was a closed solid facing out must be one
//! after ([`Body::check_solid_allowing_kinks`], in the splice the moves share): a refit within
//! its tolerance can still pass through another face of a thin solid, and that is refused, not
//! returned.

use std::collections::{BTreeMap, BTreeSet};

use solidcore::math::EFF_ZERO_PARAM;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::crv_basic::Boundary;
use solidcore::nurbs::math::CPoint;
use solidcore::nurbs::nurbs_crv::knots_fixup_would_move;
use solidcore::nurbs::srf_basic::{Direction, Surface as NurbSurface};
use solidcore::nurbs::srf_rebuild::{
    certificate_points, held_row, knots_match, knots_onto, refit, refit_budget, refit_knots,
    HeldRow,
};
use solidcore::nurbs::srf_tool::p1::{insert_knot, nearest_inner_knot};
use solidcore::nurbs::srf_tool::p2::remove_knot_conditional;
use solidcore::nurbs::srf_tool::p3::remove_all_knots;
use solidcore::topology::edgeuse::p3::trim_deviation_bound;
use solidcore::SolidError;
use solidcore_record::brep::{Brep, Loop, MAX_SPLINE_DEGREE};

use super::{
    certified_refit_bound, face_spline, rises, sided_loop, solid_verdict, splice_judged, Edit,
    NetRefusal, REBUILD_MAX_SAMPLES,
};
use crate::body::Body;
use crate::continuity::{closed_seam_report, ContinuityTolerances, SeamReport};
use crate::error::status;
use crate::pcurve::EdgeUse;
use crate::session::{read_body, run};
use crate::surface::{record, sheet_starting};
use crate::Error;

/// The most sample points one [`edit_faces`] call fits, its faces together (each face at most
/// [`REBUILD_MAX_SAMPLES`]); the same budgets bound the Bézier patch points its certified bounds
/// cut each surface into ([`certificate_points`]).
pub const EDIT_MAX_SAMPLES: usize = 1 << 22;

/// Tolerances that judge nothing (every order's test refused at 0): under no `keep`, an edge's
/// continuity is measured only for the angles reported, which the stations give whatever the
/// tolerances are.
const ANGLE_ONLY: ContinuityTolerances = ContinuityTolerances {
    gap_mm: 0.0,
    angle_rad: 0.0,
    curvature_per_mm: 0.0,
    curvature_change_per_mm2: 0.0,
    curvature_change_rate_per_mm3: 0.0,
};

/// The stations along each edge the continuity guard measures.
const GUARD_STATIONS: usize = 33;

/// The highest order the continuity guard keeps: G2.
const GUARD_ORDER: usize = 2;

const CALL: &str = "surface_cvs::edit_faces";

/// The four sides of a face's box.
const SIDES: [Boundary; 4] = [
    Boundary::Left,
    Boundary::Right,
    Boundary::Bottom,
    Boundary::Top,
];

/// One face of an [`edit_faces`] call: refitted to `degree` (u, v) with `spans` (u, v) spans of
/// one length each way over its own box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceRebuild {
    /// The face's record index.
    pub face: usize,
    /// The degrees along u and v.
    pub degree: [usize; 2],
    /// The spans along u and v.
    pub spans: [usize; 2],
}

/// A knot value of a face's u or v knot vector ([`Direction::U`] or [`Direction::V`]), and how
/// many times it is inserted or removed ([`Make::InsertKnots`], [`Make::RemoveKnots`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnotTimes {
    /// The knot vector: [`Direction::U`] or [`Direction::V`].
    pub direction: Direction,
    /// The knot's value, on the face's own parameters.
    pub value: f64,
    /// How many times, at least 1.
    pub times: usize,
}

/// How [`edit_faces_with`] makes one face's new surface. Everything after (the edges held,
/// followed or shared, the certified bound, the splice, the continuity kept) is one pipeline for
/// every kind (module docs).
#[derive(Clone, Debug, PartialEq)]
pub enum Make {
    /// Refitted to `degree` (u, v) with `spans` (u, v) spans of one length each way over its box.
    Refit {
        /// The degrees along u and v.
        degree: [usize; 2],
        /// The spans along u and v.
        spans: [usize; 2],
    },
    /// The knots inserted, in order (the kernel's [`insert_knot`], Boehm's): the same surface
    /// written on more control points, so it moves only by rounding. Each knot strictly inside
    /// its knot vector, and in it at most the degree that way often after.
    InsertKnots(Vec<KnotTimes>),
    /// Knots removed. `None`: every knot the kernel removes within the tolerance, the smallest
    /// error first ([`remove_all_knots`], the very call `face_net_check` reports with); `Some`:
    /// those knots, in order, each as often as asked whatever the change
    /// ([`remove_knot_conditional`] with no tolerance of its own), the result then kept only
    /// within the tolerance by the certified bound, as every make is.
    RemoveKnots(Option<Vec<KnotTimes>>),
}

/// One face of an [`edit_faces_with`] call: its record index and how its new surface is made.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceMake {
    /// The face's record index.
    pub face: usize,
    /// How its new surface is made.
    pub make: Make,
}

impl From<&FaceRebuild> for FaceMake {
    fn from(r: &FaceRebuild) -> Self {
        Self {
            face: r.face,
            make: Make::Refit {
                degree: r.degree,
                spans: r.spans,
            },
        }
    }
}

/// The most control points along u or v a knot insertion makes, as a refit's most
/// ([`refit_budget`]).
pub const KNOT_MAX_POINTS: usize = 4096;

/// What an [`edit_faces`] result must keep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditLimits {
    /// How far each face may move: its certified bound at most this, model units.
    pub tolerance: f64,
    /// The continuity to keep, judged by these tolerances: every edge of a picked face (and each
    /// closed face's own seam) keeps the order it measured before, up to G2. `None`: only G0,
    /// which every edit keeps.
    pub keep: Option<ContinuityTolerances>,
}

/// A face's net: its degrees and control points along u and v.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetShape {
    /// The degrees along u and v.
    pub degree: [usize; 2],
    /// The control points along u and v.
    pub count: [usize; 2],
}

/// A face [`edit_faces`] refitted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceEdited {
    /// The face's record index.
    pub face: usize,
    /// Its net before.
    pub before: NetShape,
    /// Its net after.
    pub after: NetShape,
    /// The kernel's certified bound of how far its surface moved, at any parameter.
    pub bound: f64,
}

/// How an edge of a picked face took the edit (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EdgeKind {
    /// One use: it moved with its face.
    Free,
    /// A closed face's own seam: its two rows made one.
    Seam,
    /// Between two picked faces: one row for both.
    Inner,
    /// Moved, and still on its unpicked neighbour's surface.
    Followed,
    /// Kept exactly where it was.
    Held,
}

/// An edge of a picked face and how it took the edit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeEdited {
    /// The edge's record index.
    pub edge: usize,
    /// How it took the edit.
    pub kind: EdgeKind,
    /// The most the faces' boundary along it moved: the largest bound of its picked faces; 0 for
    /// a held edge. Its stored curve moved at most that plus its tolerance before the edit.
    pub moved_at_most: f64,
    /// The largest angle between its two faces' normals after the edit, degrees, at the stations
    /// the continuity guard measures: for an edge between two faces and a closed face's own seam,
    /// with or without [`EditLimits::keep`]; `None` for an edge of one face, or one no station
    /// measured.
    pub angle_after_deg: Option<f64>,
}

/// What [`edit_faces`] did: each face's nets and bound, in the order asked, and each edge of the
/// picked faces by record index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditReport {
    /// The faces.
    pub faces: Vec<FaceEdited>,
    /// The edges.
    pub edges: Vec<EdgeEdited>,
}

/// Why [`edit_faces`] made nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum EditRefusal {
    /// A face's net does not read, or is not one a net edit takes ([`NetRefusal`]).
    Net {
        /// The face.
        face: usize,
        /// Why.
        why: NetRefusal,
    },
    /// A face's refit could not be certified within the tolerance: its certified bound (an
    /// upper bound, which can exceed how far the refit really is) is past it.
    PastTolerance {
        /// The face.
        face: usize,
        /// The refit's certified bound.
        bound: f64,
    },
    /// An edge of two picked faces with another degree or span count along it on each; or one
    /// whose faces' held rows keep knots that do not match along it (as they would have to for
    /// its two rows to be one curve).
    SpansDiffer {
        /// The edge.
        edge: usize,
        /// Its faces.
        faces: [usize; 2],
    },
    /// An edge to a face not picked that the refit can neither hold exactly nor keep on that
    /// face's surface.
    HeldEdge {
        /// The edge.
        edge: usize,
        /// The face not picked.
        neighbour: usize,
    },
    /// A vertex of picked faces that two held rows put at different points: the rows shared
    /// there cannot meet with each held row exact. Named by an edge between picked faces (or a
    /// closed face's seam) that reaches the vertex.
    CornerHeld {
        /// The edge.
        edge: usize,
        /// The face whose held row sets the vertex's point, then the face whose held row puts it
        /// elsewhere (the same face twice for two held rows of one face).
        faces: [usize; 2],
    },
    /// A side of a face's box holding more than one edge, which the refit does not hold
    /// exactly (one row cannot be shared by several edges).
    SideSplit {
        /// The face.
        face: usize,
        /// An edge on that side.
        edge: usize,
    },
    /// An edge (or a closed face's seam) measured less continuous after than before.
    ContinuityLost {
        /// The edge.
        edge: usize,
        /// The order before (capped at G2).
        before: usize,
        /// The order after; `None`: not even G0 at the stations.
        after: Option<usize>,
        /// The largest normal angle before, degrees.
        angle_before_deg: f64,
        /// The largest normal angle after, degrees.
        angle_after_deg: f64,
    },
    /// More sample points, or certificate patch points ([`certificate_points`]), than a face, or
    /// the call, takes.
    TooManySamples {
        /// The samples asked.
        samples: usize,
        /// The most taken.
        max: usize,
    },
    /// A face on a rational surface asked for a knot edit: the kernel's certified bound compares
    /// a rational surface with a polynomial one only, and a knot edit keeps the weights.
    RationalKnots {
        /// The face.
        face: usize,
    },
    /// [`Make::RemoveKnots`] with no list, and no knot of the face removable within the
    /// tolerance.
    NoneRemovable {
        /// The face.
        face: usize,
        /// Its net, which the removal leaves as it is.
        net: NetShape,
    },
    /// A knot to insert or remove that is not strictly inside its knot vector.
    KnotOutside {
        /// The face.
        face: usize,
        /// The knot asked for.
        knot: KnotTimes,
        /// The vector's first and last knots: a knot edit takes a value between them.
        ends: [f64; 2],
    },
    /// A knot to remove that is not one of the face's knots.
    NotAKnot {
        /// The face.
        face: usize,
        /// The knot asked for.
        knot: KnotTimes,
        /// The nearest knot inside that knot vector; `None` where it has none inside.
        nearest: Option<f64>,
    },
    /// A bad argument, named.
    Argument(&'static str),
    /// Anything else: the operation's error.
    Failed(Error),
}

impl From<Error> for EditRefusal {
    fn from(e: Error) -> Self {
        Self::Failed(e)
    }
}

/// A picked face as the edit reads it.
struct Picked {
    before: NetShape,
    original: NurbSurface,
    fit: NurbSurface,
    /// Each use of the face's one loop: its edge, the side of the box it runs along, and whether
    /// its pcurve runs up that side (towards the larger parameter).
    uses: Vec<(usize, Boundary, Option<bool>)>,
    /// The degrees asked for, u and v.
    degree: [usize; 2],
    /// The knots the refit is made to have, u and v: planned before any fit (the space's, then
    /// each held row's own, then each inner edge's shared), and installed on the fit after it.
    knots: [Vec<f64>; 2],
    /// Whether `knots` are the made surface's own (a knot edit's): its control points are already
    /// on them, so an inner edge may never replace them ([`share_knots`]), only agree with them.
    own_knots: bool,
    bound: f64,
}

/// How an edge meets the face it is read from.
enum Meets {
    Free,
    Seam,
    Other(usize),
}

/// The body record `body` with each of `edits`' faces refitted to its degrees and spans over its
/// own box (module docs), each within `limits.tolerance` of where it was by the kernel's
/// certified bound, and every edge of those faces kept shut: freed, shared, held or followed.
/// The record's faces, edges and vertices keep their indices.
///
/// # Errors
/// [`EditRefusal`]: arguments (no faces, a face twice, a degree of 0 or past the record's most,
/// no spans, past 4096 control points, a tolerance not finite or negative) and sample budgets
/// before anything is read; then each face's net (all of them before any fit) and the
/// certificates' budgets, before any fit; each edge's kind (a held or followed edge screened
/// before any bound, since no tolerance makes it so) and the rows shared at held corners
/// ([`EditRefusal::CornerHeld`]), each bound, a solid that is no longer one
/// ([`Error::NotSolidBecause`]), each followed edge's proof on its neighbour
/// ([`EditRefusal::HeldEdge`]) and the continuity kept, in that order; a cancellation.
pub fn edit_faces(
    body: &Brep,
    edits: &[FaceRebuild],
    limits: &EditLimits,
) -> Result<(Brep, EditReport), EditRefusal> {
    let made: Vec<FaceMake> = edits.iter().map(FaceMake::from).collect();
    edit_faces_with(body, &made, limits)
}

/// [`edit_faces`] with each face's new surface made as its [`Make`] says: refitted, or its knots
/// inserted or removed. One pipeline for all: the knots each new surface will have are known
/// before any edge is decided (a knot edit's are its own, worked out when the face is read), so an
/// insertion holds every edge exactly (the refined space holds each old boundary row), and a
/// removal follows the edges along the knots it took out.
///
/// # Errors
/// As [`edit_faces`]; [`EditRefusal::RationalKnots`] for a knot edit of a rational face,
/// [`EditRefusal::NoneRemovable`] for a removal of every removable knot that finds none,
/// [`EditRefusal::KnotOutside`] and [`EditRefusal::NotAKnot`] for a knot the face cannot take, and
/// [`EditRefusal::Argument`] for a knot inserted past the degree or removed more often than it is
/// there, or a net past [`KNOT_MAX_POINTS`].
pub fn edit_faces_with(
    body: &Brep,
    edits: &[FaceMake],
    limits: &EditLimits,
) -> Result<(Brep, EditReport), EditRefusal> {
    check(edits, limits)?;
    let mut picked: BTreeMap<usize, Picked> = BTreeMap::new();
    // every net read before any is fitted, so a face the edit cannot take costs no fit
    for asked in edits {
        picked.insert(asked.face, read(body, asked, limits.tolerance)?);
    }
    // each edge's kind, and the rows it sets, from the nets and the knots the refits will have:
    // no fit is needed to decide them
    let mut kinds: BTreeMap<usize, EdgeKind> = BTreeMap::new();
    let mut changed: BTreeMap<usize, Vec<Boundary>> = BTreeMap::new();
    let mut held: Vec<(usize, Boundary, HeldRow)> = Vec::new();
    let mut seams: Vec<(usize, usize, Boundary, Boundary)> = Vec::new();
    let mut inner: BTreeMap<usize, Vec<(usize, Boundary, Option<bool>)>> = BTreeMap::new();
    let mut outer: Vec<(usize, usize, Boundary, usize)> = Vec::new();
    // the sides no edge runs along that are one point: a three-sided face's corner
    let mut points: Vec<(usize, Boundary)> = Vec::new();
    for (&f, p) in &picked {
        for side in SIDES {
            let on: Vec<(usize, Option<bool>)> = p
                .uses
                .iter()
                .filter(|u| u.1 == side)
                .map(|u| (u.0, u.2))
                .collect();
            match on.as_slice() {
                [] => {
                    if one_point(&row_of(&p.original, side).map_err(status)?) {
                        points.push((f, side));
                    }
                }
                &[(e, rising)] => match meets(body, e, f)? {
                    Meets::Free => {
                        kinds.insert(e, EdgeKind::Free);
                        changed.entry(f).or_default().push(side);
                    }
                    Meets::Seam => {
                        changed.entry(f).or_default().push(side);
                        if kinds.insert(e, EdgeKind::Seam).is_none() {
                            let other = p
                                .uses
                                .iter()
                                .find(|u| u.0 == e && u.1 != side)
                                .map(|u| u.1)
                                .ok_or(EditRefusal::Argument("a seam on one side of its face"))?;
                            seams.push((e, f, side, other));
                        }
                    }
                    Meets::Other(g) if picked.contains_key(&g) => {
                        kinds.insert(e, EdgeKind::Inner);
                        changed.entry(f).or_default().push(side);
                        inner.entry(e).or_default().push((f, side, rising));
                    }
                    Meets::Other(n) => {
                        if let Some(row) = hold(p, side)? {
                            held.push((f, side, row));
                            kinds.insert(e, EdgeKind::Held);
                        } else {
                            outer.push((e, f, side, n));
                            changed.entry(f).or_default().push(side);
                        }
                    }
                },
                several => {
                    // one row cannot follow several edges: the side is held, or refused
                    for &(e, _) in several {
                        let shared = match meets(body, e, f)? {
                            Meets::Seam => true,
                            Meets::Other(g) => picked.contains_key(&g),
                            Meets::Free => false,
                        };
                        if shared {
                            return Err(EditRefusal::SideSplit { face: f, edge: e });
                        }
                    }
                    let first = several.first().map_or(0, |&(e, _)| e);
                    let row = hold(p, side)?.ok_or(EditRefusal::SideSplit {
                        face: f,
                        edge: first,
                    })?;
                    held.push((f, side, row));
                    for &(e, _) in several {
                        kinds.insert(e, EdgeKind::Held);
                    }
                }
            }
        }
    }
    // the knots each refit will have, planned before any fit: each held row's own (exact, as it
    // comes), then every inner edge's two faces on one knot vector
    for (f, side, row) in &held {
        let p = picked.get_mut(f).ok_or(Error::Argument)?;
        planned_mut(p, direction(*side)).clone_from(&row.knots);
    }
    let mut shared: Vec<Shared> = Vec::new();
    for (&e, sharing) in &inner {
        let &[(f, sf, rf), (g, sg, rg)] = sharing.as_slice() else {
            return Err(EditRefusal::Argument(
                "an inner edge not on one side of each face",
            ));
        };
        let (Some(rf), Some(rg)) = (rf, rg) else {
            return Err(EditRefusal::Argument(
                "an edge use that runs nowhere along its side",
            ));
        };
        let (pf, pg) = (
            picked.get(&f).ok_or(Error::Argument)?,
            picked.get(&g).ok_or(Error::Argument)?,
        );
        let ((df, kf), (dg, kg)) = (planned(pf, direction(sf)), planned(pg, direction(sg)));
        if df != dg || kf.len() != kg.len() {
            return Err(EditRefusal::SpansDiffer {
                edge: e,
                faces: [f, g],
            });
        }
        shared.push((e, (f, sf), (g, sg), rf != rg));
    }
    share_knots(&mut picked, &held, &shared)?;
    // knots the sheet's constructor would fix up (closer than the kernel's zero for parameters)
    // would not be the knots certified: refused before any fit
    for p in picked.values() {
        for knots in &p.knots {
            if knots_fixup_would_move(knots, EFF_ZERO_PARAM).is_some() {
                return Err(EditRefusal::Argument(
                    "knots closer than the kernel's zero for parameters (ask for fewer spans, or a knot farther from its neighbours)",
                ));
            }
        }
    }
    // the certificates' budgets, on exactly the knots they will be run on
    certificates(&picked, |p| {
        let [u, v] = &p.knots;
        [u.as_slice(), v.as_slice()]
    })?;
    // the fits, each on its planned knots, its held rows its own
    for asked in edits {
        let p = picked.get_mut(&asked.face).ok_or(Error::Argument)?;
        let original = &p.original;
        let mut fit = match &asked.make {
            Make::Refit { degree, spans } => run(CALL, |k| {
                refit(k, original, *degree, *spans, REBUILD_MAX_SAMPLES).map(Ok::<_, Error>)
            })??,
            Make::InsertKnots(knots) => inserted(original, knots)?,
            Make::RemoveKnots(Some(knots)) => removed(original, knots)?,
            // made when the face was read
            Make::RemoveKnots(None) => p.fit.clone(),
        };
        let [u, v] = &p.knots;
        set_knots(&mut fit, side_along(0), u).map_err(status)?;
        set_knots(&mut fit, side_along(1), v).map_err(status)?;
        p.fit = fit;
    }
    for (f, side, row) in &held {
        let p = picked.get_mut(f).ok_or(Error::Argument)?;
        set_row(&mut p.fit, *side, &row.points).map_err(status)?;
    }
    // the budgets again on the knots installed: only a fit on other knots than planned fails it
    certificates(&picked, |p| [p.fit.u_knots(), p.fit.v_knots()])?;
    // then every corner shared across a seam or an inner edge at one agreed point, and a seam's
    // second row made its first and an inner edge's second face's row the first's
    agree_corners(&mut picked, &held, &seams, &shared)?;
    for &(e, f, s1, s2) in &seams {
        let across = matches!(
            (s1, s2),
            (Boundary::Left, Boundary::Right)
                | (Boundary::Right, Boundary::Left)
                | (Boundary::Bottom, Boundary::Top)
                | (Boundary::Top, Boundary::Bottom)
        );
        if !across {
            return Err(EditRefusal::Argument("a seam not across its face"));
        }
        let p = picked.get_mut(&f).ok_or(Error::Argument)?;
        let row = row_of(&p.fit, s1).map_err(status)?;
        set_row(&mut p.fit, s2, &row).map_err(status)?;
        if !held_kept(&held, f, &p.fit)? {
            return Err(EditRefusal::CornerHeld {
                edge: e,
                faces: [f, f],
            });
        }
    }
    for &(e, (from, side_from), (to, side_to), reversed) in &shared {
        let source = picked.get(&from).ok_or(Error::Argument)?;
        let mut row = row_of(&source.fit, side_from).map_err(status)?;
        if reversed {
            row.reverse();
        }
        let target = picked.get_mut(&to).ok_or(Error::Argument)?;
        set_row(&mut target.fit, side_to, &row).map_err(status)?;
        if !held_kept(&held, to, &target.fit)? {
            return Err(EditRefusal::CornerHeld {
                edge: e,
                faces: [from, to],
            });
        }
    }
    // a side that was one point is one point still: the control points between its corners come out
    // of the fit or the knot tools a rounding off it
    for &(f, side) in &points {
        let p = picked.get_mut(&f).ok_or(Error::Argument)?;
        let row = row_of(&p.fit, side).map_err(status)?;
        if let (Some(&a), Some(b)) = (row.first(), row.last()) {
            if a == *b {
                let point: Vec<CPoint> = row.iter().map(|_| a).collect();
                set_row(&mut p.fit, side, &point).map_err(status)?;
            }
        }
    }
    // each face's one-face sheet, its edges the refit's boundary curves
    let mut sheets: BTreeMap<usize, Brep> = BTreeMap::new();
    for (&f, p) in &picked {
        let s = BSplineSurface::from_gw_nurb(&p.fit);
        sheets.insert(f, record(run(CALL, |k| sheet_starting(k, s, None)))?);
    }
    // an outer edge not held: followed while it stays on its neighbour
    for &(e, f, side, n) in &outer {
        let sheet = sheets.get(&f).ok_or(Error::Argument)?;
        if !follows(body, sheet, f, side, e, n)? {
            return Err(EditRefusal::HeldEdge {
                edge: e,
                neighbour: n,
            });
        }
        kinds.insert(e, EdgeKind::Followed);
    }
    // each face certified as it now is
    for (&f, p) in &mut picked {
        let (original, fit) = (&p.original, &p.fit);
        let bound = run(CALL, |k| {
            certified_refit_bound(k, original, fit, limits.tolerance).map(Ok::<f64, Error>)
        })??;
        if bound.is_nan() || bound > limits.tolerance {
            return Err(EditRefusal::PastTolerance { face: f, bound });
        }
        p.bound = bound;
    }
    // the input as the kernel takes it, built once: its solid verdict and its continuity before
    let (before_body, before_order) = Body::from_record(body, true)?;
    let was_solid = solid_verdict(&before_body)?;
    let two_faced: Vec<usize> = kinds
        .keys()
        .copied()
        .filter(|&e| matches!(meets(body, e, usize::MAX), Ok(Meets::Other(_))))
        .collect();
    let before = match limits.keep {
        Some(t) => Some((
            edge_orders(&before_body, &before_order, &two_faced, t)?,
            seam_orders(&picked, &seams, t, |p| &p.original)?,
        )),
        None => None,
    };
    // the record
    let mut list = Vec::new();
    for (&f, p) in &picked {
        let moved = sheets.remove(&f).ok_or(Error::Argument)?;
        list.push(Edit {
            face: f,
            moved,
            changed: changed.remove(&f).unwrap_or_default(),
            corners: Vec::new(),
            dims: (p.fit.n().saturating_add(1), p.fit.m().saturating_add(1)),
            in_order: false,
        });
    }
    // the result, built once as the kernel takes it, for every check of it that follows
    let (out, after_body, after_order) = splice_judged(body, &list, true, was_solid)?;
    // each followed edge proved on its neighbour's surface, as the splice made its pcurve there
    let followed: Vec<(usize, usize)> = outer.iter().map(|&(e, _, _, n)| (e, n)).collect();
    if let Some(&(edge, neighbour)) =
        unproved(&after_body, &after_order, out.tolerance, &followed)?.first()
    {
        return Err(EditRefusal::HeldEdge { edge, neighbour });
    }
    // the continuity after, measured with or without `keep` for the angles reported
    let t = limits.keep.unwrap_or(ANGLE_ONLY);
    let edges_after = edge_orders(&after_body, &after_order, &two_faced, t)?;
    let seams_after = seam_orders(&picked, &seams, t, |p| &p.fit)?;
    let angles: BTreeMap<usize, f64> = edges_after
        .iter()
        .chain(&seams_after)
        .map(|(&e, &(_, angle))| (e, angle))
        .collect();
    if let Some((edges_before, seams_before)) = before {
        for (was, now) in [(edges_before, &edges_after), (seams_before, &seams_after)] {
            for (&e, &(order, angle)) in &was {
                let Some(order) = order else {
                    continue;
                };
                let Some(&(after, angle_after)) = now.get(&e) else {
                    return Err(EditRefusal::Failed(Error::Unsupported(
                        "an edge's continuity no longer measures",
                    )));
                };
                if after < Some(order) {
                    return Err(EditRefusal::ContinuityLost {
                        edge: e,
                        before: order,
                        after,
                        angle_before_deg: angle,
                        angle_after_deg: angle_after,
                    });
                }
            }
        }
    }
    // the report
    let mut report = EditReport::default();
    for asked in edits {
        let p = picked.get(&asked.face).ok_or(Error::Argument)?;
        report.faces.push(FaceEdited {
            face: asked.face,
            before: p.before,
            after: NetShape {
                degree: [p.fit.p(), p.fit.q()],
                count: [p.fit.n().saturating_add(1), p.fit.m().saturating_add(1)],
            },
            bound: p.bound,
        });
    }
    for (&edge, &kind) in &kinds {
        let moved_at_most = if kind == EdgeKind::Held {
            0.0
        } else {
            body.edges.get(edge).map_or(0.0, |x| {
                x.uses
                    .iter()
                    .filter_map(|u| usize::try_from(u.face).ok())
                    .filter_map(|f| picked.get(&f))
                    .fold(0.0, |m: f64, p| m.max(p.bound))
            })
        };
        report.edges.push(EdgeEdited {
            edge,
            kind,
            moved_at_most,
            angle_after_deg: angles.get(&edge).copied(),
        });
    }
    Ok((out, report))
}

/// [`edit_faces`]' arguments and sample budgets, before anything is read.
fn check(edits: &[FaceMake], limits: &EditLimits) -> Result<(), EditRefusal> {
    if edits.is_empty() {
        return Err(EditRefusal::Argument("no faces to edit"));
    }
    if !(limits.tolerance.is_finite() && limits.tolerance > 0.0) {
        return Err(EditRefusal::Argument("a tolerance not finite and positive"));
    }
    let mut seen = BTreeSet::new();
    let mut total: usize = 0;
    for asked in edits {
        if !seen.insert(asked.face) {
            return Err(EditRefusal::Argument("a face picked twice"));
        }
        let (degree, spans) = match &asked.make {
            Make::Refit { degree, spans } => (*degree, *spans),
            // a knot edit samples nothing: its certificate's budget is counted on its knots
            Make::InsertKnots(knots) | Make::RemoveKnots(Some(knots)) => {
                knots_asked(knots)?;
                continue;
            }
            Make::RemoveKnots(None) => continue,
        };
        if !degree.iter().all(|d| (1..=MAX_SPLINE_DEGREE).contains(d)) {
            return Err(EditRefusal::Argument(
                "a degree of 0 or past the record's most",
            ));
        }
        let samples = refit_budget(degree, spans).ok_or(EditRefusal::Argument(
            "no spans, or more than 4096 control points",
        ))?;
        if samples > REBUILD_MAX_SAMPLES {
            return Err(EditRefusal::TooManySamples {
                samples,
                max: REBUILD_MAX_SAMPLES,
            });
        }
        total = total.saturating_add(samples);
    }
    if total > EDIT_MAX_SAMPLES {
        return Err(EditRefusal::TooManySamples {
            samples: total,
            max: EDIT_MAX_SAMPLES,
        });
    }
    Ok(())
}

/// The certificates' budgets: the Bézier patch points each face's bound cuts each surface into
/// ([`certificate_points`]) on the knots `knots` gives for its refit, at most
/// [`REBUILD_MAX_SAMPLES`] a face and [`EDIT_MAX_SAMPLES`] in all (the patches are made all at
/// once, so their count is the memory the bound takes). Counted on the planned knots before any
/// fit, and again on the knots installed.
fn certificates<'a>(
    picked: &'a BTreeMap<usize, Picked>,
    knots: impl Fn(&'a Picked) -> [&'a [f64]; 2],
) -> Result<(), EditRefusal> {
    let mut total: usize = 0;
    for p in picked.values() {
        let points = certificate_points(&p.original, p.degree, knots(p)).unwrap_or(usize::MAX);
        if points > REBUILD_MAX_SAMPLES {
            return Err(EditRefusal::TooManySamples {
                samples: points,
                max: REBUILD_MAX_SAMPLES,
            });
        }
        total = total.saturating_add(points);
    }
    if total > EDIT_MAX_SAMPLES {
        return Err(EditRefusal::TooManySamples {
            samples: total,
            max: EDIT_MAX_SAMPLES,
        });
    }
    Ok(())
}

/// A knot edit's list as asked: not empty, each knot in u or v, finite, at least once.
fn knots_asked(knots: &[KnotTimes]) -> Result<(), EditRefusal> {
    if knots.is_empty() {
        return Err(EditRefusal::Argument("no knots to insert or remove"));
    }
    for k in knots {
        if k.direction == Direction::UV {
            return Err(EditRefusal::Argument("a knot in u and v at once"));
        }
        if !k.value.is_finite() || k.times == 0 {
            return Err(EditRefusal::Argument(
                "a knot value not finite, or a knot asked for 0 times",
            ));
        }
    }
    Ok(())
}

/// The degree of `s` along `direction` (u or v), and which of `knots` (its u and v knot vectors)
/// runs that way.
fn along<'k>(
    s: &NurbSurface,
    knots: &'k mut [Vec<f64>; 2],
    direction: Direction,
) -> (usize, &'k mut Vec<f64>) {
    let [u, v] = knots;
    if direction == Direction::U {
        (s.p(), u)
    } else {
        (s.q(), v)
    }
}

/// How often face `face`'s knot vector `knots` holds the knot `asked`, refused unless strictly
/// inside them (an end knot is the face's boundary, not a knot of its inside).
fn inner_multiplicity(face: usize, knots: &[f64], asked: KnotTimes) -> Result<usize, EditRefusal> {
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return Err(EditRefusal::Argument("a face with no knots"));
    };
    if !(first < asked.value && asked.value < last) {
        return Err(EditRefusal::KnotOutside {
            face,
            knot: asked,
            ends: [first, last],
        });
    }
    Ok(knots.iter().filter(|&&k| k == asked.value).count())
}

/// The u and v knots of `original`, face `face`'s surface, once `knots` are inserted in order,
/// without its net: each strictly inside its knot vector and in it at most its degree often after,
/// the net at most [`KNOT_MAX_POINTS`] each way. [`inserted`] makes the surface on them.
fn knots_inserted(
    face: usize,
    original: &NurbSurface,
    knots: &[KnotTimes],
) -> Result<[Vec<f64>; 2], EditRefusal> {
    let mut after = [original.u_knots().to_vec(), original.v_knots().to_vec()];
    for k in knots {
        let (degree, vector) = along(original, &mut after, k.direction);
        let have = inner_multiplicity(face, vector, *k)?;
        if have.saturating_add(k.times) > degree {
            return Err(EditRefusal::Argument(
                "a knot inserted more often than the degree that way",
            ));
        }
        let points = vector
            .len()
            .saturating_sub(degree.saturating_add(1))
            .saturating_add(k.times);
        if points > KNOT_MAX_POINTS {
            return Err(EditRefusal::Argument(
                "a knot insertion past 4096 control points",
            ));
        }
        vector.extend(std::iter::repeat_n(k.value, k.times));
        vector.sort_by(f64::total_cmp);
    }
    Ok(after)
}

/// `original` with `knots` inserted in order (the kernel's [`insert_knot`]), as
/// [`knots_inserted`] allowed them.
fn inserted(original: &NurbSurface, knots: &[KnotTimes]) -> Result<NurbSurface, EditRefusal> {
    let mut s = original.clone();
    for k in knots {
        #[cfg(test)]
        tests::NETS_MADE.with(|made| made.set(made.get().saturating_add(1)));
        s = insert_knot(&s, k.value, k.times, k.direction).map_err(status)?;
    }
    Ok(s)
}

/// The u and v knots of `original`, face `face`'s surface, once `knots` are removed in order,
/// without its net: each a knot strictly inside its knot vector, in it as often as asked at least.
/// [`removed`] makes the surface on them.
fn knots_removed(
    face: usize,
    original: &NurbSurface,
    knots: &[KnotTimes],
) -> Result<[Vec<f64>; 2], EditRefusal> {
    let mut after = [original.u_knots().to_vec(), original.v_knots().to_vec()];
    for k in knots {
        let (_, vector) = along(original, &mut after, k.direction);
        let have = inner_multiplicity(face, vector, *k)?;
        if have == 0 {
            return Err(EditRefusal::NotAKnot {
                face,
                knot: *k,
                nearest: nearest_inner_knot(vector, k.value),
            });
        }
        if k.times > have {
            return Err(EditRefusal::Argument(
                "a knot removed more often than it is in its knot vector",
            ));
        }
        let mut left = k.times;
        vector.retain(|&x| {
            let goes = left > 0 && x == k.value;
            if goes {
                left = left.saturating_sub(1);
            }
            !goes
        });
    }
    Ok(after)
}

/// `original` with `knots` removed in order, as [`knots_removed`] allowed them: each as often as
/// asked, whatever it moves ([`remove_knot_conditional`] with an infinite tolerance: the certified
/// bound judges the result after).
fn removed(original: &NurbSurface, knots: &[KnotTimes]) -> Result<NurbSurface, EditRefusal> {
    let mut s = original.clone();
    for k in knots {
        #[cfg(test)]
        tests::NETS_MADE.with(|made| made.set(made.get().saturating_add(1)));
        let r = run(CALL, |_| {
            remove_knot_conditional(&s, k.value, k.times, f64::INFINITY, k.direction)
                .map(Ok::<_, Error>)
        })??;
        if r.removed != k.times {
            return Err(EditRefusal::Argument(
                "a knot the kernel could not remove as often as asked",
            ));
        }
        s = r.surface;
    }
    Ok(s)
}

/// `original`, face `face`'s surface of net `net`, with every knot removed that the kernel removes
/// within `tol` ([`remove_all_knots`]), refused when none is ([`EditRefusal::NoneRemovable`]).
fn all_removed(
    face: usize,
    net: NetShape,
    original: &NurbSurface,
    tol: f64,
) -> Result<NurbSurface, EditRefusal> {
    let s = run(CALL, |_| {
        remove_all_knots(original, tol, Direction::UV).map(Ok::<_, Error>)
    })??;
    if s.n() == original.n() && s.m() == original.m() {
        return Err(EditRefusal::NoneRemovable { face, net });
    }
    Ok(s)
}

/// Face `face` of `body` read ([`face_spline`]: a B-spline face of its own, untrimmed, clamped,
/// polynomial or rational, a knot edit polynomial only) with the knots its new surface will have,
/// its fit for now the surface itself (a removal of every removable knot's: the surface it makes,
/// whose knots are known only from it).
fn read(body: &Brep, asked: &FaceMake, tol: f64) -> Result<Picked, EditRefusal> {
    let face = asked.face;
    let (read, original) = face_spline(body, face, REBUILD_MAX_SAMPLES)
        .map_err(|why| EditRefusal::Net { face, why })?;
    if let Some(why) = read.edit_refusal() {
        return Err(EditRefusal::Net { face, why });
    }
    let f = body.faces.get(face).ok_or(Error::Argument)?;
    let uses = sided_loop(f)?
        .into_iter()
        .map(|(u, side)| {
            let e = usize::try_from(u.edge).map_err(|_| Error::Argument)?;
            Ok((e, side, rises(&u.pcurve, side)))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let before = NetShape {
        degree: read.net.degree,
        count: [read.net.rows, read.net.cols],
    };
    let (degree, knots, fit) = match &asked.make {
        Make::Refit { degree, spans } => {
            let knots = refit_knots(&original, *degree, *spans)
                .map_err(status)?
                .ok_or(EditRefusal::Argument("a degree or span count out of range"))?;
            (*degree, knots, original.clone())
        }
        Make::InsertKnots(_) | Make::RemoveKnots(_) if original.is_rational() => {
            return Err(EditRefusal::RationalKnots { face });
        }
        Make::InsertKnots(knots) => (
            [original.p(), original.q()],
            knots_inserted(face, &original, knots)?,
            original.clone(),
        ),
        Make::RemoveKnots(Some(knots)) => (
            [original.p(), original.q()],
            knots_removed(face, &original, knots)?,
            original.clone(),
        ),
        Make::RemoveKnots(None) => {
            let s = all_removed(face, before, &original, tol)?;
            let knots = [s.u_knots().to_vec(), s.v_knots().to_vec()];
            ([s.p(), s.q()], knots, s)
        }
    };
    Ok(Picked {
        before,
        fit,
        original,
        uses,
        degree,
        knots,
        own_knots: !matches!(asked.make, Make::Refit { .. }),
        bound: 0.0,
    })
}

/// How edge `edge` of `body` meets face `face`: one use, both uses on one face, or another face.
fn meets(body: &Brep, edge: usize, face: usize) -> Result<Meets, EditRefusal> {
    let e = body.edges.get(edge).ok_or(Error::Argument)?;
    let faces = e
        .uses
        .iter()
        .map(|u| usize::try_from(u.face).map_err(|_| Error::Argument))
        .collect::<Result<Vec<_>, Error>>()?;
    match faces.as_slice() {
        [_] => Ok(Meets::Free),
        [a, b] if a == b => Ok(Meets::Seam),
        &[a, b] => Ok(Meets::Other(if a == face { b } else { a })),
        _ => Err(EditRefusal::Argument("an edge of more than two faces")),
    }
}

/// The boundary row of `s`'s net along `side`, in the order of the other parameter.
fn row_of(s: &NurbSurface, side: Boundary) -> solidcore::Result<Vec<CPoint>> {
    match side {
        Boundary::Left => Ok(s.row(0)?.to_vec()),
        Boundary::Right => Ok(s.row(s.n())?.to_vec()),
        Boundary::Bottom => (0..=s.n()).map(|i| s.cpt(i, 0)).collect(),
        Boundary::Top => (0..=s.n()).map(|i| s.cpt(i, s.m())).collect(),
    }
}

/// Whether the control points of `row` are all one point, bit for bit.
fn one_point(row: &[CPoint]) -> bool {
    row.first().is_some_and(|a| row.iter().all(|p| p == a))
}

/// `s`'s boundary row along `side` made `row` (in the order [`row_of`] reads it).
fn set_row(s: &mut NurbSurface, side: Boundary, row: &[CPoint]) -> solidcore::Result<()> {
    let (n, m) = (s.n(), s.m());
    let length = match side {
        Boundary::Left | Boundary::Right => m.saturating_add(1),
        Boundary::Bottom | Boundary::Top => n.saturating_add(1),
    };
    if row.len() != length {
        return Err(SolidError::invalid_input(CALL, "a row of another length"));
    }
    for (k, point) in row.iter().enumerate() {
        let (i, j) = match side {
            Boundary::Left => (0, k),
            Boundary::Right => (n, k),
            Boundary::Bottom => (k, 0),
            Boundary::Top => (k, m),
        };
        *s.cpt_mut(i, j)? = *point;
    }
    Ok(())
}

/// `s`'s knots along `side` made `knots` (a held row's: [`HeldRow::knots`]).
fn set_knots(s: &mut NurbSurface, side: Boundary, knots: &[f64]) -> solidcore::Result<()> {
    let own = match side {
        Boundary::Left | Boundary::Right => s.v_knots_mut(),
        Boundary::Bottom | Boundary::Top => s.u_knots_mut(),
    };
    if own.len() != knots.len() {
        return Err(SolidError::invalid_input(CALL, "knots of another length"));
    }
    own.copy_from_slice(knots);
    Ok(())
}

/// The parameter direction a row along side `side` runs in: 0 for `u` (the bottom and top
/// rows), 1 for `v`.
fn direction(side: Boundary) -> usize {
    match side {
        Boundary::Left | Boundary::Right => 1,
        Boundary::Bottom | Boundary::Top => 0,
    }
}

/// A side of a face's box whose row runs in direction `d` ([`direction`]).
fn side_along(d: usize) -> Boundary {
    if d == 0 {
        Boundary::Bottom
    } else {
        Boundary::Left
    }
}

/// The degree and planned knots of `p`'s refit in direction `d` ([`direction`]).
fn planned(p: &Picked, d: usize) -> (usize, &[f64]) {
    let [du, dv] = p.degree;
    let [uk, vk] = &p.knots;
    if d == 0 {
        (du, uk)
    } else {
        (dv, vk)
    }
}

/// The planned knots of `p`'s refit in direction `d`, to change.
fn planned_mut(p: &mut Picked, d: usize) -> &mut Vec<f64> {
    let [uk, vk] = &mut p.knots;
    if d == 0 {
        uk
    } else {
        vk
    }
}

/// The net index of the corner where the row of `s` along `side` starts (in the order
/// [`row_of`] reads it), or where it ends for `last`.
fn corner_at(s: &NurbSurface, side: Boundary, last: bool) -> (usize, usize) {
    let (n, m) = (s.n(), s.m());
    let end = |far: usize| if last { far } else { 0 };
    match side {
        Boundary::Left => (0, end(m)),
        Boundary::Right => (n, end(m)),
        Boundary::Bottom => (end(n), 0),
        Boundary::Top => (end(n), m),
    }
}

/// An inner edge as the rows are set: the edge, each of its two faces with the side it runs
/// along there, and whether the two rows run opposite ways.
type Shared = (usize, (usize, Boundary), (usize, Boundary), bool);

/// Each member's links ([`groups`]): another member, whether the two run opposite ways, and the
/// edge between them.
type Links<K> = BTreeMap<K, Vec<(K, bool, usize)>>;

/// One group of linked members ([`groups`]): each member with whether it runs the other way to
/// the first (the links' flips along the way), and the edge it was reached across (`None` for
/// the first); with an edge that closes a loop of links whose flips disagree, if one does.
struct Group<K> {
    members: Vec<(K, bool, Option<usize>)>,
    odd: Option<usize>,
}

/// The members of `links` (each member's links: another member, whether the two run opposite
/// ways, and the edge between them) in groups of linked members, each group's first member its
/// least, the rest in the order they are reached.
fn groups<K: Ord + Copy>(links: &Links<K>) -> Vec<Group<K>> {
    let mut seen: BTreeMap<K, bool> = BTreeMap::new();
    let mut out = Vec::new();
    for &root in links.keys() {
        if seen.contains_key(&root) {
            continue;
        }
        seen.insert(root, false);
        let mut group = Group {
            members: vec![(root, false, None)],
            odd: None,
        };
        let mut next = 0_usize;
        while let Some(&(at, way, _)) = group.members.get(next) {
            next = next.saturating_add(1);
            for &(to, flip, e) in links.get(&at).map_or(&[][..], Vec::as_slice) {
                let way_to = way != flip;
                if let Some(&known) = seen.get(&to) {
                    if known != way_to && group.odd.is_none() {
                        group.odd = Some(e);
                    }
                } else {
                    seen.insert(to, way_to);
                    group.members.push((to, way_to, Some(e)));
                }
            }
        }
        out.push(group);
    }
    out
}

/// Every inner edge's two rows (`shared`: the edge, its two faces' sides, and whether the rows
/// run opposite ways) planned on one knot vector, up to the affine map between the two faces'
/// domains ([`knots_onto`]): the planned knots change, before any fit. The faces' directions an inner edge links are one group
/// ([`groups`]), whose knots are its first held member's own ([`HeldRow::knots`], untouched)
/// where one has a held row along it, or else its least member's. Every member not held takes
/// them (it is being refitted, so its knots may move). A held boundary is kept bit for bit, so
/// another held member keeps its knots only where they are the group's carried onto its domain
/// exactly; otherwise the edit is refused ([`EditRefusal::SpansDiffer`], naming the face whose
/// knots the group has and that member's face): two held boundaries even an ulp apart there
/// disagree, as their neighbours do. A member whose domain cannot hold the group's spans is
/// refused the same way. A group whose links run a direction both ways round takes
/// knots that read the same reversed, or is refused the same way. Degrees and counts are already
/// one along each link.
fn share_knots(
    picked: &mut BTreeMap<usize, Picked>,
    held: &[(usize, Boundary, HeldRow)],
    shared: &[Shared],
) -> Result<(), EditRefusal> {
    let mut links: Links<(usize, usize)> = BTreeMap::new();
    for &(e, (f, sf), (g, sg), reversed) in shared {
        let (a, b) = ((f, direction(sf)), (g, direction(sg)));
        links.entry(a).or_default().push((b, reversed, e));
        links.entry(b).or_default().push((a, reversed, e));
    }
    let held_along = |(f, d): (usize, usize)| {
        held.iter()
            .any(|(hf, hs, _)| *hf == f && direction(*hs) == d)
    };
    // a knot edit's knots are its made surface's own: like a held row's, they lead or must agree
    let own_knots: Vec<usize> = picked
        .iter()
        .filter(|(_, p)| p.own_knots)
        .map(|(&f, _)| f)
        .collect();
    let fixed = |m: (usize, usize)| held_along(m) || own_knots.contains(&m.0);
    let knots_of = |picked: &BTreeMap<usize, Picked>, (f, d): (usize, usize)| {
        picked
            .get(&f)
            .map(|p| planned(p, d).1.to_vec())
            .ok_or(EditRefusal::Failed(Error::Argument))
    };
    for group in groups(&links) {
        let Some(&(lead, lead_way, _)) = group
            .members
            .iter()
            .find(|m| fixed(m.0))
            .or_else(|| group.members.first())
        else {
            continue;
        };
        let knots = knots_of(picked, lead)?;
        if let Some(edge) = group.odd {
            if !knots_match(&knots, &knots, true).map_err(status)? {
                return Err(EditRefusal::SpansDiffer {
                    edge,
                    faces: [lead.0, lead.0],
                });
            }
        }
        for &(member, way, via) in &group.members {
            if member == lead {
                continue;
            }
            let onto = knots_of(picked, member)?;
            // `None`: the member's domain cannot hold the group's spans
            let carried = knots_onto(&knots, &onto, way != lead_way).map_err(status)?;
            let refused = || EditRefusal::SpansDiffer {
                edge: via.unwrap_or_default(),
                faces: [lead.0, member.0],
            };
            let carried = carried.ok_or_else(refused)?;
            if fixed(member) {
                // a held boundary, or a knot edit's own surface, keeps its knots: they must be
                // the group's already
                if carried != onto {
                    return Err(refused());
                }
                continue;
            }
            let p = picked.get_mut(&member.0).ok_or(Error::Argument)?;
            *planned_mut(p, member.1) = carried;
        }
    }
    Ok(())
}

/// Every corner of a picked face's net that a seam or an inner edge shares with another
/// (`seams`; `shared`, as [`share_knots`] takes it) set to one agreed point, so the rows copied
/// across those edges after meet there whichever order they are copied in. The corners one
/// vertex shares are one group ([`groups`]); its point is the first held row's corner there
/// ([`HeldRow::points`]) where one has one, or else its least corner's. A held corner elsewhere
/// in the group is refused ([`EditRefusal::CornerHeld`], naming the edge that reached it and the
/// two faces), as are two held rows of one face that end at one corner at different points.
fn agree_corners(
    picked: &mut BTreeMap<usize, Picked>,
    held: &[(usize, Boundary, HeldRow)],
    seams: &[(usize, usize, Boundary, Boundary)],
    shared: &[Shared],
) -> Result<(), EditRefusal> {
    type Corner = (usize, (usize, usize));
    let fit = |f: usize| {
        picked
            .get(&f)
            .map(|p| &p.fit)
            .ok_or(EditRefusal::Failed(Error::Argument))
    };
    // each held corner's point (a held row's first or last point), its own face's held rows agreeing
    let mut fixed: BTreeMap<Corner, CPoint> = BTreeMap::new();
    for (f, side, row) in held {
        let s = fit(*f)?;
        for (last, point) in [(false, row.points.first()), (true, row.points.last())] {
            let Some(&point) = point else {
                continue;
            };
            let corner = (*f, corner_at(s, *side, last));
            if fixed.insert(corner, point).is_some_and(|was| was != point) {
                let edge = picked
                    .get(f)
                    .and_then(|p| p.uses.iter().find(|u| u.1 == *side))
                    .map_or(0, |u| u.0);
                return Err(EditRefusal::CornerHeld {
                    edge,
                    faces: [*f, *f],
                });
            }
        }
    }
    let mut links: Links<Corner> = BTreeMap::new();
    let mut link = |a: Corner, b: Corner, e: usize| {
        links.entry(a).or_default().push((b, false, e));
        links.entry(b).or_default().push((a, false, e));
    };
    for &(e, f, s1, s2) in seams {
        let s = fit(f)?;
        for last in [false, true] {
            link((f, corner_at(s, s1, last)), (f, corner_at(s, s2, last)), e);
        }
    }
    for &(e, (f, sf), (g, sg), reversed) in shared {
        let (a, b) = (fit(f)?, fit(g)?);
        for last in [false, true] {
            link(
                (f, corner_at(a, sf, last)),
                (g, corner_at(b, sg, last != reversed)),
                e,
            );
        }
    }
    for group in groups(&links) {
        let lead = group
            .members
            .iter()
            .find(|m| fixed.contains_key(&m.0))
            .or_else(|| group.members.first())
            .map(|m| m.0);
        let Some(lead) = lead else {
            continue;
        };
        let point = if let Some(&p) = fixed.get(&lead) {
            p
        } else {
            let (f, (i, j)) = lead;
            let p = picked.get(&f).ok_or(Error::Argument)?;
            p.fit.cpt(i, j).map_err(status)?
        };
        for &(corner, _, via) in &group.members {
            if fixed.get(&corner).is_some_and(|&p| p != point) {
                return Err(EditRefusal::CornerHeld {
                    edge: via.unwrap_or_default(),
                    faces: [lead.0, corner.0],
                });
            }
        }
        for &((f, (i, j)), _, _) in &group.members {
            let p = picked.get_mut(&f).ok_or(Error::Argument)?;
            *p.fit.cpt_mut(i, j).map_err(status)? = point;
        }
    }
    Ok(())
}

/// Whether each held row of face `face` is still its row in `fit`, exactly.
fn held_kept(
    held: &[(usize, Boundary, HeldRow)],
    face: usize,
    fit: &NurbSurface,
) -> Result<bool, EditRefusal> {
    for (f, side, row) in held {
        if *f == face && row_of(fit, *side).map_err(status)? != row.points {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The pairs of `followed` (an edge, and a face it bounds that no edit gave) the kernel does not
/// prove in `out`: the edge's use on that face has no pcurve whose image on the face's surface is
/// within the body's tolerance of the edge at every parameter ([`trim_deviation_bound`], at that
/// tolerance), in the order given.
fn unproved(
    kb: &Body,
    order: &crate::Order,
    tol: f64,
    followed: &[(usize, usize)],
) -> Result<Vec<(usize, usize)>, EditRefusal> {
    if followed.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids = Vec::new();
    for &(e, n) in followed {
        ids.push((crate::order::edge(order, e)?, crate::order::face(order, n)?));
    }
    let failed = read_body(CALL, kb, |k, b| {
        use solidcore::topology::edgeuse::p1 as eu1;
        let mut failed: Vec<usize> = Vec::new();
        for (x, &(e, f)) in ids.iter().enumerate() {
            let mut proved = false;
            for u in solidcore::topology::edge::edgeuses(b, e, None, None)? {
                if eu1::face(b, u)? != Some(f) {
                    continue;
                }
                // its own trim, or its mate's (the face's other side holds it)
                let Some(trim) = eu1::uv_trim_curve(b, u)?.0.cloned() else {
                    proved = false;
                    break;
                };
                let bound = trim_deviation_bound(k, b, u, &trim, tol, [tol, tol], None)?;
                proved = bound.is_some_and(|g| g <= tol);
                if !proved {
                    break;
                }
            }
            if !proved {
                failed.push(x);
            }
        }
        Ok(failed)
    })?;
    Ok(failed
        .into_iter()
        .filter_map(|x| followed.get(x).copied())
        .collect())
}

/// The picked face's own boundary row along `side` in its refit's space there, when that space
/// holds it (the kernel's [`held_row`]).
fn hold(p: &Picked, side: Boundary) -> Result<Option<HeldRow>, EditRefusal> {
    let (degree, knots) = planned(p, direction(side));
    let original = &p.original;
    let row = run(CALL, |_| {
        held_row(original, side, degree, knots).map(Ok::<_, Error>)
    })??;
    Ok(row)
}

/// Whether edge `edge` of face `face` of `body`, moved to the edge on side `side` of the face's
/// refitted sheet `sheet`, can stay on the surface of its other face `neighbour` within the body's
/// tolerance: the neighbour's pcurves found again with only that edge's made anew at that
/// tolerance ([`crate::pcurve::pcurves_within`], which samples), the rest as they are. Only a
/// screen, so an edge that cannot follow is named before any bound is worked out: an edge that
/// passes is proved after the splice ([`unproved`]).
fn follows(
    body: &Brep,
    sheet: &Brep,
    face: usize,
    side: Boundary,
    edge: usize,
    neighbour: usize,
) -> Result<bool, EditRefusal> {
    let old_face = body.faces.get(face).ok_or(Error::Argument)?;
    let [new_face] = sheet.faces.as_slice() else {
        return Err(Error::Argument.into());
    };
    let old_forward = sided_loop(old_face)?
        .into_iter()
        .find(|(u, s)| *s == side && usize::try_from(u.edge).is_ok_and(|i| i == edge))
        .map(|(u, _)| u.forward)
        .ok_or(Error::Argument)?;
    let (new_edge, new_forward) = sided_loop(new_face)?
        .into_iter()
        .find(|(_, s)| *s == side)
        .map(|(u, _)| (u.edge, u.forward))
        .ok_or(Error::Unsupported(
            "the moved face's sides differ from the face's",
        ))?;
    // as the splice takes it: the edge turns over where the two uses on its side run opposite
    let turned = new_forward != old_forward;
    let src = usize::try_from(new_edge)
        .ok()
        .and_then(|i| sheet.edges.get(i))
        .ok_or(Error::Argument)?;
    let nf = body.faces.get(neighbour).ok_or(Error::Argument)?;
    let mut loops = Vec::new();
    for l in &nf.loops {
        let Loop::Edges { edges } = l else {
            loops.push(Vec::new());
            continue;
        };
        let mut uses = Vec::new();
        for u in edges {
            let i = usize::try_from(u.edge).map_err(|_| Error::Argument)?;
            let e = body.edges.get(i).ok_or(Error::Argument)?;
            uses.push(if i == edge {
                EdgeUse {
                    edge: u.edge,
                    curve: src.nurbs.as_deref().unwrap_or(&src.curve),
                    interval: src.interval,
                    forward: u.forward != turned,
                    // made at the body's tolerance, as the splice makes it for the proof
                    tolerance: body.tolerance,
                    given: None,
                }
            } else {
                EdgeUse {
                    edge: u.edge,
                    curve: e.nurbs.as_deref().unwrap_or(&e.curve),
                    interval: e.interval,
                    forward: u.forward,
                    tolerance: e.tolerance,
                    given: Some(&u.pcurve),
                }
            });
        }
        loops.push(uses);
    }
    let surface = nf.nurbs.as_deref().unwrap_or(&nf.surface);
    match crate::pcurve::pcurves_within(surface, &loops, body.tolerance, None) {
        Ok(_) => Ok(true),
        Err(crate::pcurve::Error::Failed(_)) => Ok(false),
        Err(_) => Err(Error::Unsupported("a neighbour's edges have no pcurves on it").into()),
    }
}

/// The order (up to G2) and largest normal angle (degrees) a seam report measured.
fn measured(s: &SeamReport) -> (Option<usize>, f64) {
    let angle = s
        .worst
        .get(1)
        .and_then(|&i| s.stations.get(i))
        .map_or(0.0, |st| st.normal_angle_deg);
    (s.order_at_stations.map(|o| o.min(GUARD_ORDER)), angle)
}

/// The continuity of each edge of `edges` (each between two faces) of `kb`, a record's body in
/// `order`, by record index.
fn edge_orders(
    kb: &Body,
    order: &crate::Order,
    edges: &[usize],
    tolerances: ContinuityTolerances,
) -> Result<BTreeMap<usize, (Option<usize>, f64)>, EditRefusal> {
    let mut out = BTreeMap::new();
    if edges.is_empty() {
        return Ok(out);
    }
    let report = kb.continuity_report(order, edges, GUARD_STATIONS, tolerances)?;
    for s in &report.seams {
        out.insert(s.edge, measured(s));
    }
    Ok(out)
}

/// The continuity of each closed face's own seam of `seams`, on the surface `surface` gives of
/// its face, by record edge index.
fn seam_orders(
    picked: &BTreeMap<usize, Picked>,
    seams: &[(usize, usize, Boundary, Boundary)],
    tolerances: ContinuityTolerances,
    surface: impl Fn(&Picked) -> &NurbSurface,
) -> Result<BTreeMap<usize, (Option<usize>, f64)>, EditRefusal> {
    let mut out = BTreeMap::new();
    for &(e, f, s1, _) in seams {
        let p = picked.get(&f).ok_or(Error::Argument)?;
        let closes = match s1 {
            Boundary::Left | Boundary::Right => Direction::U,
            Boundary::Bottom | Boundary::Top => Direction::V,
        };
        if let Some(r) = closed_seam_report(surface(p), closes, e, GUARD_STATIONS, tolerances)? {
            out.insert(e, measured(&r));
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
