//! Not upstream (solidcore#3353, acid-8 stage 5): turn the seams of a shell's cones,
//! cylinders, spheres and ring-torus bands clear of features before the offset, and turn them
//! back on the faces the shell keeps.
//!
//! The offset keeps each face's topology: an offset face has the loops of its face, a seam
//! edge (both sides on one closed face) offsets to the seam of the offset surface, and each
//! inner loop to the offset of its edges. An inner loop that grows in the offset (a hole's
//! rim on a cylinder shelled inward: the hole's radius grows by the wall while the cylinder's
//! shrinks) can reach the seam the face's loop did not reach. Its offset then crosses the
//! seam, which no edge of the offset face splits, and the mitre at the hole is refused (a
//! Ø100 drum with one Ø6 radial hole whose rim ends 1.7° short of the seam, shelled 2: the
//! hole's offset reaches 0.15° past the seam, and its rim's offset no longer closes,
//! `SplitAtEdgeEnd`). The same hole 15° round, or a 1 mm wall, builds.
//!
//! A seam is the surface's parameterisation, not a feature of the body (#2864): the face is
//! the same point set with its seam at any azimuth. So before the shell each such face is
//! given its own surface turned about its axis ([`turn_seam`]) so that the seam runs down the
//! middle of the widest angle its inner loops leave free, as far from every hole as the
//! seam can be. After the shell, every face still on a turned surface (an input face the shell
//! kept: a closed shell's outside, an open shell's walls' outsides) is turned back, so the
//! result's outside is parameterised as the input was; the offset faces keep the turned seam.
//!
//! The angles a loop covers are enclosed exactly, without sampling: a rational B-spline lies
//! in the convex hull of its control points (positive weights), and a hull that lies in a
//! half-plane through the axis (its points' angles within less than half a turn) covers no
//! more angles than its points. A loop whose points' angles span half a turn or more is not
//! enclosed this way and leaves its face as it is.
//!
//! The faces turned ([`Placement::Turn`]): a face on a cone or cylinder that closes round its
//! axis, whose seam edges' loops are made of seams, closed edges and rims a feature breaks
//! (a band between two rims, as an extruded circle makes, with a notch cut into a rim: no
//! hole already crosses the seam), with one inner loop or more, or a feature on a rim, whose
//! angles are enclosed, that leave a gap. The rim's pieces are the loop's edges on one
//! parallel of the surface (a circle about its axis); a feature on a rim is every other edge
//! of the loop and its vertices, a seam's end on the feature included. Where the notch's rim
//! grows in the offset (a Ø20 cylinder with a Ø2.4 notch on its top rim, shelled 1 in: the
//! notch's corner moves from 6.9° to 11.9° round from its middle), a seam between the two
//! angles has its end move off the rim onto the notch's floor, and the rim's piece between
//! the seam and the notch closes to nothing (#18285). A seam whose end lies on the feature
//! fails too. On a frustum r 25 to r 10 × 50 with the same notch, whose floor lies inside the
//! frustum, the notch wall's seam within 40° of its outward line ends on the dip the frustum's
//! side cuts into the wall, and that end is a vertex of the dip; offset 1 in, it lies 0.19 to
//! 1.6 above the offset floor. The merge of the offset faces then leaves the inner side's
//! face running on past the top it is cut at, and the floor, whose one edge it already holds,
//! goes unclassified and is left out (the offset is no solid), or where it is kept, the
//! side's trims do not close (`FaceTrimsUnavailable`). The frustum's own seam on its dip
//! fails as well (`LoopGapUncertified`). A feature edge whose angles span half a turn or
//! more (the frustum's side cuts the notch's wall round 187° of the wall, so the wall's seam
//! was not turned at all) is enclosed piece by piece.
//! Where a notch crosses a ring torus's meridian, the gap at one side of the notch can
//! land at the opposite end of the offset rim and trim its entire arc away. The same angular
//! clearance applies to a toroidal band whose seam edges all run along meridians. Turning the surface
//! about its axis moves that seam and leaves every parallel and the tube's parameter alone.
//! A cut sphere uses the same angular enclosure about its polar axis: its rim is a
//! parallel and its meridian is a chart seam, so a notch must not consume the small
//! arc between the rim and that seam (#25577). A meridian endpoint at a pole has no
//! azimuth; its other endpoint on the rim supplies the seam angle.
//! Every other face is not one the module turns, and [`Leave`] says why: that is not a
//! failure, and the face is passed by.
//!
//! A face that crosses its surface's seam is split there, into two faces on the one surface.
//! One piece can be a sliver beside the seam whose offset is empty, the other piece's offset
//! running on past it (a notch's wall whose seam lies 6.4° from the wall's end, the wall's
//! offset ending 29.4° short of where it did: #18285), which the offset does not take out. So
//! before the turns, two such faces ([`seam_split`]) are given their surface turned so that
//! its seam lies in the middle of the gap the two leave round the axis, and joined into one
//! face across the split. Turning back a face the shell keeps splits it at its seam again.
//!
//! The shell tries [`Clearance::Features`] after [`Clearance::Holes`] and, if still
//! refused, [`Clearance::TorusRims`] on the same working copy
//! (`shell_brep_simple_reporting`, `offset_executive/p2.rs`). A seam turned
//! clear of a feature can meet another of the offset's limits where the input's seam did
//! not (a frustum notched on its top rim), so the shell that already built keeps building
//! as it did.
//!
//! A face the module meant to turn whose turn fails, or whose placement could not be found
//! (a query on it failed), is a failure, kept as a [`SeamNotTurned`] with its typed cause in
//! the shell's [`SeamReport`] (the turn is tried on a copy, so the face keeps its seam). It
//! does not refuse the shell: a seam turn moves no point of the body, so before the shell the
//! face only keeps the seam it had (the shell builds, or is refused, as without the turn),
//! and after it the result is the same valid body with that face's seam at the turned azimuth.
//! A cancellation or an unported step is passed on, as everywhere.

use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::tol::is_zero;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, PI};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::torus::Torus;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p5;
use crate::topology::brep::seam_turn::{join_split_ends, turn_seam};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face2;
use crate::topology::face::p4 as face4;
use crate::topology::trimming_tools::iso_curve_seam;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "offset::shell_seams";

/// A full turn, in radians.
const TURN: f64 = 2.0 * PI;

/// A face of the shell's input whose seam was turned: the surface it had
/// and the surface it was given.
#[derive(Debug, Clone)]
pub(crate) struct TurnedSeam {
    was: Surface,
    turned: Surface,
}

/// Why a face is not one whose seam the module turns: the face does not apply, which is
/// not a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// The face has no support that this clearance can turn about its axis: a closed
    /// cone or cylinder, a sphere, or (for rim features) a ring torus closed in that direction.
    NotAClosedCone,
    /// No upward face use or seam, a missing rim vertex, a seam end on the axis, or a
    /// toroidal seam that is not a meridian.
    NotABand,
    /// An inner loop or a rim's feature whose angles are not enclosed: an edge use without an
    /// edge, an edge with no trimmed B-spline or a weight that is not positive, or a vertex
    /// or control point on the axis.
    LoopNotEnclosed,
    /// An inner loop, or an edge of a rim's feature, whose angles span half a turn or more.
    LoopSpansHalfTurn,
    /// No hole or rim feature eligible for this clearance.
    NoHole,
    /// No clear gap, or no chart distinguishable from the other torus faces in that gap.
    NoGap,
    /// The seam is already within a thousandth of a turn of the widest gap's middle.
    AlreadyClear,
}

/// What [`placement`] makes of a face: the surface to give it, or why it is left.
#[derive(Debug, Clone)]
pub enum Placement {
    /// The face's surface turned about its axis, its seam in the middle of the widest gap
    /// its inner loops leave (boxed: a surface is large).
    Turn(Box<Surface>),
    /// The face is not one the module turns.
    Leave(Leave),
}

/// A face whose seam the module meant to turn and did not: it keeps the seam it had.
#[derive(Debug, Clone, PartialEq)]
pub struct SeamNotTurned {
    /// The face: of the shell's input for a turn before the shell, of the result for a
    /// turn back.
    pub face: FaceId,
    /// Why: the failed query of its placement, or the failed turn.
    pub cause: SolidError,
}

/// The seam turns of one shell that failed (module docs). Each such face is the same point
/// set as it would have been, so the shell stands; the causes are kept here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeamReport {
    /// Faces of the input whose seam was not turned clear of their holes: each kept its
    /// seam, and the shell was built as without the turn.
    pub not_cleared: Vec<SeamNotTurned>,
    /// Faces of the result whose seam was not turned back: each is the input's face with
    /// its seam at the azimuth it was turned to.
    pub not_restored: Vec<SeamNotTurned>,
}

/// The seams [`seams_clear_of_loops`] turned, and the faces whose turn failed.
#[derive(Debug, Clone, Default)]
pub(crate) struct SeamsCleared {
    /// The turns made, for [`seams_back`].
    pub(crate) turned: Vec<TurnedSeam>,
    /// The faces that kept their seams for a failure, for [`SeamReport::not_cleared`].
    pub(crate) not_cleared: Vec<SeamNotTurned>,
    /// The turns and joins [`Clearance::Holes`] would not have made: of a face whose rim a
    /// feature breaks, and of a seam split.
    pub(crate) features: usize,
}

/// What [`seams_clear_of_loops`] turns the seams clear of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Clearance {
    /// The inner loops of a band (its holes) only.
    Holes,
    /// The holes, the features that break a band's rims, and the seam splits, which are
    /// joined first ([`join_seam_splits`]).
    Features,
    /// Ring-torus rim features at this shell distance. The turn must stay distinguishable
    /// from the other toroidal supports in the result, including their offsets.
    TorusRims(f64),
}

/// Turn cone and cylinder seams clear of holes and rim features, and ring-torus meridians
/// clear of rim features. Join cone and cylinder seam splits on faces outside `open` first
/// (module docs). Return the turns made on `b` for [`seams_back`], together with the cause
/// of each failed placement, turn or join.
///
/// # Errors
///
/// Those of listing `b`'s faces and copying it; a cancellation, or an unported step, of a
/// placement or a turn.
pub(crate) fn seams_clear_of_loops(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    clearance: Clearance,
) -> Result<SeamsCleared> {
    let mut out = SeamsCleared::default();
    if clearance == Clearance::Features {
        join_seam_splits(k, b, open, &mut out)?;
    }
    for f in bp1::faces(b, None)? {
        let (was, placed, rim) = match placement_with(k, b, f, clearance) {
            Ok((Placement::Turn(placed), rim)) => match b.face(f)?.surface.clone() {
                Some(was) => (was, *placed, rim),
                // `placement` turns only a face with a surface
                None => continue,
            },
            Ok((Placement::Leave(_), _)) => continue,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(cause) => {
                out.not_cleared.push(SeamNotTurned { face: f, cause });
                continue;
            }
        };
        match turn_on_copy(k, b, f, placed.clone())? {
            None => {
                out.features += usize::from(rim);
                out.turned.push(TurnedSeam {
                    was,
                    turned: placed,
                });
            }
            Some(cause) => out.not_cleared.push(SeamNotTurned { face: f, cause }),
        }
    }
    Ok(out)
}

/// Two faces of a body on one closed cone or cylinder that its seam splits apart, neither
/// wrapping it ([`seam_split`]): the edge between them, its two vertices, and the surface
/// the two faces are given, turned so that its seam lies in the middle of the widest gap
/// they leave round the axis.
#[derive(Debug, Clone)]
struct SeamSplit {
    edge: EdgeId,
    faces: [FaceId; 2],
    ends: [VertexId; 2],
    was: Surface,
    turned: Surface,
}

/// Every seam split of `b` ([`seam_split`]) whose faces are not `open` joined into one face
/// across its edge, on its surface turned clear of the face ([`join_on_copy`]): the turns
/// made go to `out.turned`, so that [`seams_back`] splits again a face the shell keeps, and
/// the splits that do not join go to `out.not_cleared`, each kept as it was.
///
/// # Errors
///
/// Those of listing `b`'s edges and copying it; a cancellation, or an unported step, of a
/// split's query, turn or join.
fn join_seam_splits(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    out: &mut SeamsCleared,
) -> Result<()> {
    for e in bp1::edges(b, None)? {
        // an edge a join before took out is gone
        if b.edge(e).is_err() {
            continue;
        }
        let split = match seam_split(k, b, e, open) {
            Ok(Some(split)) => split,
            Ok(None) => continue,
            Err(cause) if cause.is_unported_or_cancelled() => return Err(cause),
            Err(cause) => {
                if let Some(&face) = edge::faces(b, e, None)?.first() {
                    out.not_cleared.push(SeamNotTurned { face, cause });
                }
                continue;
            }
        };
        match join_on_copy(k, b, &split)? {
            None => {
                out.features += 1;
                out.turned.push(TurnedSeam {
                    was: split.was,
                    turned: split.turned,
                });
            }
            Some(cause) => out.not_cleared.push(SeamNotTurned {
                face: split.faces[0],
                cause,
            }),
        }
    }
    Ok(())
}

/// Edge `e` of `b` as a seam split: an edge between two faces, neither of them `open`, on
/// one closed cone or cylinder (the second face's surface the first's within the cones'
/// tolerance), each bounded without a seam edge of its own (neither wraps the axis), the
/// edge's two vertices on the first surface's seam ruling (within their tolerances), and
/// the two faces' edges, each enclosed by its control points as an inner loop's are,
/// leaving a gap round the axis. `None` for any other edge: that is not a failure.
///
/// Such a split is the surface's parameterisation, not a feature (module docs): a face that
/// crosses its surface's seam is split there. One piece can be a sliver beside the seam
/// whose offset is empty, the other piece's offset running on past it, which the offset
/// does not take out.
///
/// # Errors
///
/// Those of the queries of the edge, its faces, their surfaces, edges and vertices, of the
/// edges' trimmed B-splines, and of placing the turned surface.
fn seam_split(k: &Kernel, b: &mut Brep, e: EdgeId, open: &[FaceId]) -> Result<Option<SeamSplit>> {
    let faces = edge::faces(b, e, None)?;
    let &[f, g] = faces.as_slice() else {
        return Ok(None);
    };
    if f == g || open.contains(&f) || open.contains(&g) {
        return Ok(None);
    }
    let Some(surface) = b.face(f)?.surface.clone() else {
        return Ok(None);
    };
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return Ok(None);
    };
    let rev = cone.rev();
    let domain = rev.anal_uv_domain.u_interval();
    if domain.length() < 360.0 {
        return Ok(None);
    }
    match b.face(g)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Cone(other)) if other.approx_eq(cone) => {}
        _ => return Ok(None),
    }
    let position = *rev.position();
    let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    if s == z {
        return Ok(None);
    }
    // the seam's ruling: u at the start of the domain, in degrees from the X axis
    let seam = domain.min().to_radians();
    let (sin, cos) = det::sin_cos(seam);
    let ruling = position.x_axis() * cos + position.y_axis() * sin;
    let across = position.z_axis().cross(ruling);
    for v in [s, z] {
        let d = b.vertex(v)?.point - position.origin();
        let within = vertex::tolerance(b, v)?.max(k.tolerances.zone_tol_3d);
        if d.dot(ruling) <= within || d.dot(across).abs() > within {
            return Ok(None);
        }
    }
    let mut windows = Vec::new();
    for face in [f, g] {
        for fe in face4::edges(b, face, None, false, None)? {
            if edge::faces(b, fe, None)?.as_slice() == [face] && edge::is_seam(k, b, fe)? {
                return Ok(None);
            }
            match covered(k, b, &position, &[fe])? {
                Ok(w) => windows.push(w),
                Err(_) => return Ok(None),
            }
        }
    }
    let Some(gap) = widest_gap(&mut windows) else {
        return Ok(None);
    };
    let by = (gap.0 + 0.5 * gap.1 - seam).rem_euclid(TURN);
    Ok(Some(SeamSplit {
        edge: e,
        faces: [f, g],
        ends: [s, z],
        turned: turned_by(k, &surface, &position, by)?,
        was: surface,
    }))
}

/// The seam split `split` joined on a copy of `b`, which replaces `b` where the join
/// builds: both faces given the turned surface ([`turn_seam`]), whose seam then crosses
/// neither, the edge between them taken out, the faces merged ([`p5::remove_topological_joins`],
/// which takes out only a join that needs no tolerance to grow), and the edge's two vertices
/// taken out where they split one curve of the joined face's boundary ([`join_split_ends`]).
/// `None` then; otherwise the cause, and `b` as it was.
///
/// # Errors
///
/// Those of copying `b`; a cancellation, or an unported step, of a turn or the join.
fn join_on_copy(k: &mut Kernel, b: &mut Brep, split: &SeamSplit) -> Result<Option<SolidError>> {
    let mut trial = b.clone_standing_for_self_keeping_definitions()?;
    let mut join = || -> Result<()> {
        for f in split.faces {
            turn_seam(k, &mut trial, f, split.turned.clone())?;
        }
        p5::remove_topological_joins(k, &mut trial, &[split.edge], &split.ends)?;
        let survivor = split.faces.into_iter().find(|&f| trial.face(f).is_ok());
        let (true, Some(joined)) = (trial.edge(split.edge).is_err(), survivor) else {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "the two faces of a seam split do not join across it",
            });
        };
        join_split_ends(k, &mut trial, joined, &split.ends)
    };
    match join() {
        Ok(()) => {
            *b = trial;
            Ok(None)
        }
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(cause) => Ok(Some(cause)),
    }
}

/// The seams [`seams_clear_of_loops`] turned, put back on `b` (a shell's result): each face
/// whose surface is still one of the turned surfaces is given the surface it had. The faces
/// whose turn back failed, each with its cause: such a face keeps the turned seam (the same
/// face, parameterised from another azimuth).
///
/// # Errors
///
/// Those of listing `b`'s faces, reading one and copying `b`; a cancellation, or an unported
/// step, of a turn.
pub(crate) fn seams_back(
    k: &mut Kernel,
    b: &mut Brep,
    turned: &[TurnedSeam],
) -> Result<Vec<SeamNotTurned>> {
    let mut not_restored = Vec::new();
    if turned.is_empty() {
        return Ok(not_restored);
    }
    for f in bp1::faces(b, None)? {
        let Some(now) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        for t in turned {
            if t.turned.approx_eq(k, now)? {
                if let Some(cause) = turn_on_copy(k, b, f, t.was.clone())? {
                    not_restored.push(SeamNotTurned { face: f, cause });
                }
                break;
            }
        }
    }
    b.refresh_cached_topology();
    Ok(not_restored)
}

/// Face `f` of `b` given the surface `to` ([`turn_seam`]) on a copy of `b`, which replaces
/// `b` where the turn builds: `None` then; otherwise the turn's error, and `b` as it was.
///
/// # Errors
///
/// Those of copying `b`; a cancellation, or an unported step, of the turn.
fn turn_on_copy(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    to: Surface,
) -> Result<Option<SolidError>> {
    let mut trial = b.clone_standing_for_self_keeping_definitions()?;
    match turn_seam(k, &mut trial, f, to) {
        Ok(()) => {
            *b = trial;
            Ok(None)
        }
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(cause) => Ok(Some(cause)),
    }
}

/// Face `f`'s surface turned about its axis so that its seam lies in the middle of the
/// widest gap its inner loops and its rims' features leave, or why the face is not one the
/// module turns.
///
/// # Errors
///
/// Those of the queries of `f`'s surface, loops, edges and vertices, of its edges' trimmed
/// B-splines, and of placing the turned surface.
pub fn placement(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Placement> {
    let clearance = match b.face(f)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Torus(_)) => Clearance::TorusRims(0.0),
        _ => Clearance::Features,
    };
    placement_with(k, b, f, clearance).map(|(placed, _)| placed)
}

/// [`placement`] with the clearance `clearance`, and whether a rim's feature (not an inner
/// loop) gave the turn a window: with [`Clearance::Holes`] a seam's loop with an edge that
/// is neither a seam nor closed leaves the face ([`Leave::NotABand`]).
///
/// # Errors
///
/// Those of [`placement`].
fn placement_with(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    clearance: Clearance,
) -> Result<(Placement, bool)> {
    let leave = |why| Ok((Placement::Leave(why), false));
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return leave(Leave::NotAClosedCone);
    };
    let rev = match surface.kind() {
        SurfaceKind::Cone(c) if !matches!(clearance, Clearance::TorusRims(_)) => c.rev(),
        SurfaceKind::Sphere(s) if clearance == Clearance::Features => &s.base,
        SurfaceKind::Torus(t)
            if matches!(clearance, Clearance::TorusRims(_))
                && t.major_radius() > t.minor_radius() =>
        {
            t.base()
        }
        _ => return leave(Leave::NotAClosedCone),
    };
    if rev.anal_uv_domain.u_interval().length() < 360.0 {
        return leave(Leave::NotAClosedCone);
    }
    let position = *rev.position();
    let sweep = if rev.swap_uv() {
        SurfParamType::V
    } else {
        SurfParamType::U
    };
    let surface = surface.clone();
    let Some(fu) = face2::upward_faceuse(b, f)? else {
        return leave(Leave::NotABand);
    };
    let mut seam: Option<EdgeId> = None;
    let mut windows: Vec<(f64, f64)> = Vec::new();
    let mut rim = false;
    for lu in b.faceuse(fu)?.loopuses.clone() {
        let mut edges: Vec<EdgeId> = Vec::new();
        let mut seams = Vec::new();
        for u in eu::loopuse_edgeuses(b, lu)? {
            let Some(e) = eu::edge(b, u)? else {
                return leave(Leave::LoopNotEnclosed);
            };
            if edges.contains(&e) {
                continue;
            }
            edges.push(e);
            if edge::faces(b, e, None)?.as_slice() == [f] && edge::is_seam(k, b, e)? {
                // A torus also closes round its tube. Only a band with meridian seams
                // can use this turn about the torus axis.
                if matches!(clearance, Clearance::TorusRims(_)) {
                    let Some(trim) = eu::uv_trim_curve(b, u)?.0 else {
                        return leave(Leave::NotABand);
                    };
                    if !matches!(
                        iso_curve_seam(k, &surface, trim)?,
                        Some((side, _)) if side == sweep
                    ) {
                        return leave(Leave::NotABand);
                    }
                }
                seams.push(e);
            }
        }
        if seams.is_empty() {
            // an inner loop: the angles it covers
            match covered(k, b, &position, &edges)? {
                Ok(w) => windows.push(w),
                Err(why) => return leave(why),
            }
            continue;
        }
        // the seam's loop: seams, closed rims, and rims a feature breaks (a notch cut into
        // the rim). The rim's pieces lie on one parallel (a circle about the axis) and only
        // run along the rim; every other edge is the feature's, and it and its vertices are
        // windows the seam keeps clear of, as an inner loop is, a seam's end on the feature
        // included (module docs: a seam's end on a notch's dip, its offset just above the
        // notch's offset floor, breaks the merge of the offset faces).
        let mut ends: Vec<VertexId> = Vec::new();
        for &e in &seams {
            let (s, z) = edge::start_end_vertices(b, e)?;
            let (Some(s), Some(z)) = (s, z) else {
                return leave(Leave::NotABand);
            };
            ends.extend([s, z]);
        }
        for &e in &edges {
            if seams.contains(&e) {
                continue;
            }
            let (s, z) = edge::start_end_vertices(b, e)?;
            let (Some(s), Some(z)) = (s, z) else {
                return leave(Leave::NotABand);
            };
            if s == z {
                continue;
            }
            if clearance == Clearance::Holes {
                return leave(Leave::NotABand);
            }
            match on_a_parallel(k, b, &position, e)? {
                Some(true) => continue,
                Some(false) => {}
                None => return leave(Leave::LoopNotEnclosed),
            }
            rim = true;
            for v in [s, z] {
                if ends.contains(&v) {
                    continue;
                }
                let Some(a) = angle_about(&position, b.vertex(v)?.point) else {
                    return leave(Leave::LoopNotEnclosed);
                };
                windows.push((a, 0.0));
            }
            match covered_in_pieces(k, b, &position, e)? {
                Ok(w) => windows.extend(w),
                Err(why) => return leave(why),
            }
        }
        seam = seam.or_else(|| seams.first().copied());
    }
    let Some(seam) = seam else {
        return leave(Leave::NotABand);
    };
    if windows.is_empty() || (matches!(clearance, Clearance::TorusRims(_)) && !rim) {
        return leave(Leave::NoHole);
    }
    let Some(gap) = widest_gap(&mut windows) else {
        return leave(Leave::NoGap);
    };
    // A spherical meridian may start at a pole, whose azimuth is undefined.
    // Use either off-axis end; both lie on the same meridian.
    let (from, to) = edge::start_end_vertices(b, seam)?;
    let mut now = None;
    for v in [from, to].into_iter().flatten() {
        if let Some(angle) = angle_about(&position, b.vertex(v)?.point) {
            now = Some(angle);
            break;
        }
    }
    let Some(now) = now else {
        return leave(Leave::NotABand);
    };
    // Prefer the middle of the clear gap. Only if another torus would have that chart,
    // try the middle of either half of the same gap, still outside every feature window.
    for (i, fraction) in [0.5, 0.25, 0.75].into_iter().enumerate() {
        let by = (gap.0 + fraction * gap.1 - now).rem_euclid(TURN);
        if by.min(TURN - by) <= 1.0e-3 * TURN {
            if i == 0 {
                return leave(Leave::AlreadyClear);
            }
            continue;
        }
        let placed = turned_by(k, &surface, &position, by)?;
        if matches!((clearance, placed.kind()), (Clearance::TorusRims(wall), SurfaceKind::Torus(t))
            if torus_chart_in_use(k, b, f, t, wall)?)
        {
            continue;
        }
        return Ok((Placement::Turn(Box::new(placed)), rim));
    }
    leave(Leave::NoGap)
}

/// Whether restoring this chart by surface equality could also turn another toroidal
/// band. Offsetting a torus keeps its major radius and changes its minor radius by the
/// wall distance. Only when those radii can coincide do the offset supports need comparing.
fn torus_chart_in_use(k: &Kernel, b: &Brep, f: FaceId, placed: &Torus, wall: f64) -> Result<bool> {
    for other in b.faces().ids().filter(|&other| other != f) {
        let Some(SurfaceKind::Torus(t)) = b.face(other)?.surface.as_ref().map(Surface::kind) else {
            continue;
        };
        let t = t.as_ref();
        if placed.approx_eq(t) {
            return Ok(true);
        }
        if wall == 0.0 || !is_zero(placed.major_radius() - t.major_radius()) {
            continue;
        }
        for (source, target) in [(t, placed), (placed, t)] {
            let from = source.minor_radius();
            let to = target.minor_radius();
            if !is_zero((from + wall) - to) && !is_zero((from - wall) - to) {
                continue;
            }
            for distance in [wall, -wall] {
                if source
                    .create_offset_surface(k, distance, b.tolerance())?
                    .is_some_and(|off| off.approx_eq(target))
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// `surface`, placed by `position`, turned about its axis by `by` radians.
///
/// # Errors
///
/// Those of placing the surface.
fn turned_by(k: &Kernel, surface: &Surface, position: &Axis2Placement, by: f64) -> Result<Surface> {
    let (sin, cos) = det::sin_cos(by);
    let x = position.x_axis() * cos + position.y_axis() * sin;
    let turned = Axis2Placement::new(position.origin(), x, position.z_axis().cross(x));
    let mut placed = surface.clone();
    placed.transform(k, &Axis2Placement::from_to(position, &turned), None)?;
    Ok(placed)
}

/// The arc (start, width) round `position`'s axis that holds the angles of the edges `edges`
/// (their control points' convex hulls), or why it is not enclosed: an edge without a
/// trimmed B-spline, a control point on the axis, or angles spanning half a turn or more.
///
/// # Errors
///
/// Those of the edges' queries and trimmed B-splines.
fn covered(
    k: &Kernel,
    b: &Brep,
    position: &Axis2Placement,
    edges: &[EdgeId],
) -> Result<std::result::Result<(f64, f64), Leave>> {
    let mut angles = Vec::new();
    for &e in edges {
        let Some(points) = control_points(k, b, e)? else {
            return Ok(Err(Leave::LoopNotEnclosed));
        };
        for p in points {
            let Some(a) = angle_about(position, p) else {
                return Ok(Err(Leave::LoopNotEnclosed));
            };
            angles.push(a);
        }
    }
    let Some(w) = covering_arc(&mut angles) else {
        return Ok(Err(Leave::LoopNotEnclosed));
    };
    if w.1 >= PI {
        return Ok(Err(Leave::LoopSpansHalfTurn));
    }
    Ok(Ok(w))
}

/// Whether edge `e` of a surface of revolution placed by `position` lies on one of
/// its parallels (a circle about the axis): its trimmed B-spline's control points all at one
/// height along the axis, within the edge's tolerance (the curve lies in their convex hull,
/// so in that plane, and the plane meets the surface in the parallel). `None` where the
/// edge has no trimmed B-spline.
///
/// # Errors
///
/// Those of the edge's tolerance and trimmed B-spline.
fn on_a_parallel(
    k: &Kernel,
    b: &Brep,
    position: &Axis2Placement,
    e: EdgeId,
) -> Result<Option<bool>> {
    let Some(points) = control_points(k, b, e)? else {
        return Ok(None);
    };
    let within = edge::tolerance(b, e)?.max(k.tolerances.zone_tol_3d);
    let height = |p: Point3| (p - position.origin()).dot(position.z_axis());
    let Some(&first) = points.first() else {
        return Ok(None);
    };
    let h0 = height(first);
    Ok(Some(
        points.iter().all(|&p| (height(p) - h0).abs() <= within),
    ))
}

/// The deepest halving [`covered_in_pieces`] makes of an edge: 2^6 pieces.
const PIECES_DEPTH: u32 = 6;

/// Arcs (start, width) round `position`'s axis that together hold edge `e`'s angles, or
/// why they are not enclosed: [`covered`] for an edge whose control points span less than
/// half a turn; otherwise the edge's trimmed B-spline halved, each piece enclosed by the
/// control points of the piece alone (`Curve::piece_hull_points`, each widened by its
/// points' error bound) and halved again while it spans half a turn or more, at most
/// [`PIECES_DEPTH`] times (a notch's wall on a frustum's rim, cut by the frustum's side
/// round 187° of the wall: #18285).
///
/// # Errors
///
/// Those of the edge's queries and trimmed B-spline.
fn covered_in_pieces(
    k: &Kernel,
    b: &Brep,
    position: &Axis2Placement,
    e: EdgeId,
) -> Result<std::result::Result<Vec<(f64, f64)>, Leave>> {
    match covered(k, b, position, &[e])? {
        Ok(w) => return Ok(Ok(vec![w])),
        Err(Leave::LoopSpansHalfTurn) => {}
        Err(why) => return Ok(Err(why)),
    }
    let Some(curve) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
        return Ok(Err(Leave::LoopNotEnclosed));
    };
    let mut out = Vec::new();
    let mut pieces = vec![(curve.natural_interval(), 0)];
    while let Some((interval, depth)) = pieces.pop() {
        let Some(points) = curve.piece_hull_points(&interval) else {
            return Ok(Err(Leave::LoopNotEnclosed));
        };
        let mut angles = Vec::new();
        for (p, error) in points {
            let d = p - position.origin();
            let r = det::hypot(d.dot(position.x_axis()), d.dot(position.y_axis()));
            // a point within `error` of each coordinate is within `slack` = 2·error of `p`
            // (√3 < 2), and, `r` at least four times `slack`, its angle within 2·slack / r
            // of `p`'s (asin x < 2x for x <= 1/4)
            let slack = 2.0 * error;
            let Some(a) = angle_about(position, p).filter(|_| r > 4.0 * slack) else {
                return Ok(Err(Leave::LoopNotEnclosed));
            };
            let da = 2.0 * slack / r;
            angles.extend([(a - da).rem_euclid(TURN), (a + da).rem_euclid(TURN)]);
        }
        let Some(w) = covering_arc(&mut angles) else {
            return Ok(Err(Leave::LoopNotEnclosed));
        };
        if w.1 < PI {
            out.push(w);
        } else if depth < PIECES_DEPTH {
            let (lo, hi) = (interval.min(), interval.max());
            let mid = 0.5 * (lo + hi);
            pieces.push((Extent1d::from_min_max(lo, mid), depth + 1));
            pieces.push((Extent1d::from_min_max(mid, hi), depth + 1));
        } else {
            return Ok(Err(Leave::LoopSpansHalfTurn));
        }
    }
    Ok(Ok(out))
}

/// The Euclidean control points of edge `e`'s curve trimmed to the edge, `None` where it has
/// none or a weight that is not positive (no convex hull to enclose it).
fn control_points(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Vec<Point3>>> {
    let Some(curve) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
        return Ok(None);
    };
    let crate::curve::curve::CurveKind::BSpline(c) = curve.kind() else {
        return Ok(None);
    };
    let (points, weights) = c.control_polygon()?;
    if c.is_rational()? && weights.iter().any(|w| w.is_nan() || *w <= 0.0) {
        return Ok(None);
    }
    Ok(Some(points))
}

/// The angle of `p` about `position`'s Z axis from its X axis, in `[0, 2π)`; `None` for a
/// point within a millionth of a unit of the axis.
fn angle_about(position: &Axis2Placement, p: Point3) -> Option<f64> {
    let d = p - position.origin();
    let (x, y) = (d.dot(position.x_axis()), d.dot(position.y_axis()));
    if det::hypot(x, y) <= 1.0e-6 || !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some(det::atan2(y, x).rem_euclid(TURN))
}

/// The shortest arc holding every angle of `angles` (sorted in place), as its start and
/// width; `None` for no angles.
fn covering_arc(angles: &mut [f64]) -> Option<(f64, f64)> {
    angles.sort_by(f64::total_cmp);
    let (first, last) = (*angles.first()?, *angles.last()?);
    // the widest gap between neighbours, the one round past the last angle included
    let (mut gap, mut after) = (first + TURN - last, last);
    for w in angles.windows(2) {
        if let [a, z] = w {
            if z - a > gap {
                gap = z - a;
                after = *a;
            }
        }
    }
    // the arc starts where the gap ends
    let start = (after + gap).rem_euclid(TURN);
    Some((start, TURN - gap))
}

/// The widest gap the arcs `windows` (start, width) leave round the turn, as its start and
/// width; `None` where they cover the turn or there are none.
fn widest_gap(windows: &mut [(f64, f64)]) -> Option<(f64, f64)> {
    windows.sort_by(|a, z| a.0.total_cmp(&z.0));
    let first = windows.first()?.0;
    // walk the arcs from the first start, a turn round: each gap is from the farthest
    // end reached so far to the next start, an arc that runs on past the turn reaching
    // into the walk's start
    let mut reach = windows.iter().fold(first, |r, &(s, w)| r.max(s + w - TURN));
    let mut best: Option<(f64, f64)> = None;
    let mut starts: Vec<(f64, f64)> = windows.to_vec();
    starts.push((first + TURN, 0.0));
    for (s, w) in starts {
        if s > reach && best.is_none_or(|b| s - reach > b.1) {
            best = Some((reach, s - reach));
        }
        reach = reach.max(s + w);
    }
    best.map(|(s, w)| (s.rem_euclid(TURN), w))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::float_cmp
    )]

    use super::{
        covering_arc, placement, seams_back, seams_clear_of_loops, turn_on_copy, widest_gap,
        Clearance, Leave, Placement, TURN,
    };
    use crate::boolean::api_brep::boolean_difference;
    use crate::kernel::Kernel;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_primitives::create_cylinder;
    use crate::surface::surface::{Surface, SurfaceKind};
    use crate::topology::brep::p1 as bp1;
    use crate::topology::proto_topology::p1::api_transform::{api_rotate, TransformObject};
    use crate::topology::{Brep, FaceId};

    /// A Ø100 × 120 drum about Z with a Ø6 radial hole from 30 off the axis out through its
    /// side at Z = 20, the hole's axis `at` degrees round from +X.
    fn drum_with_a_hole(k: &mut Kernel, at: f64) -> Brep {
        let drum = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 50.0, 120.0).unwrap();
        let mut drill = create_cylinder(k, Point3::new(30.0, 0.0, 20.0), 3.0, 25.0).unwrap();
        let (y, z) = (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let drilled = Some(TransformObject::Brep(&mut drill));
        api_rotate(k, drilled, Point3::new(30.0, 0.0, 20.0), y, 90.0).unwrap();
        let drilled = Some(TransformObject::Brep(&mut drill));
        api_rotate(k, drilled, Point3::new(0.0, 0.0, 0.0), z, at).unwrap();
        let mut part = boolean_difference(k, drum, drill).unwrap();
        part.refresh_cached_topology();
        part
    }

    /// The faces of `b` with what [`placement`] makes of each: `None` for a turn.
    fn placements(k: &Kernel, b: &mut Brep) -> Vec<(FaceId, Option<Leave>)> {
        let mut out = Vec::new();
        for f in bp1::faces(b, None).unwrap() {
            let why = match placement(k, b, f).unwrap() {
                Placement::Turn(_) => None,
                Placement::Leave(why) => Some(why),
            };
            out.push((f, why));
        }
        out
    }

    /// Whether face `f` of `b` is on a cylinder of radius `r`.
    fn on_cylinder(b: &Brep, f: FaceId, r: f64) -> bool {
        matches!(
            b.face(f).unwrap().surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Cone(c)) if c.is_cylinder() && (c.radius(0.0) - r).abs() < 1e-9
        )
    }

    /// Only the drum's side, a band with a hole, is turned. The caps and the hole's floor are
    /// not cones, the hole's wall and a plain drum's side are bands with no hole: each is
    /// left, for its own reason, and none of that is a failure.
    #[test]
    fn a_band_with_a_hole_is_turned_and_every_other_face_left_for_its_reason() {
        let mut k = Kernel::default();
        let mut b = drum_with_a_hole(&mut k, 40.0);
        let got = placements(&k, &mut b);
        assert_eq!(got.len(), 5, "{got:?}");
        for &(f, why) in &got {
            let want = if on_cylinder(&b, f, 50.0) {
                None
            } else if on_cylinder(&b, f, 3.0) {
                Some(Leave::NoHole)
            } else {
                Some(Leave::NotAClosedCone)
            };
            assert_eq!(why, want, "face {f:?}: {got:?}");
        }
        let mut plain = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 50.0, 120.0).unwrap();
        let got = placements(&k, &mut plain);
        let sides: Vec<_> = got
            .iter()
            .filter(|(_, why)| *why == Some(Leave::NoHole))
            .collect();
        assert_eq!(sides.len(), 1, "{got:?}");
        // the drum's side turned: its seam is then in the middle of the gap, and left
        let cleared = seams_clear_of_loops(&mut k, &mut b, &[], Clearance::Holes).unwrap();
        assert_eq!(cleared.turned.len(), 1);
        assert!(cleared.not_cleared.is_empty(), "{:?}", cleared.not_cleared);
        let side = got_side(&b);
        assert!(matches!(
            placement(&k, &mut b, side).unwrap(),
            Placement::Leave(Leave::AlreadyClear)
        ));
    }

    /// The drum's side face of `b`.
    fn got_side(b: &Brep) -> FaceId {
        bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| on_cylinder(b, f, 50.0))
            .unwrap()
    }

    /// Whether face `f` of `b` is on the cone `c`, placed as it is.
    fn on_cone(b: &Brep, f: FaceId, c: &Surface) -> bool {
        let SurfaceKind::Cone(c) = c.kind() else {
            return false;
        };
        matches!(
            b.face(f).unwrap().surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Cone(now)) if now.approx_eq(c)
        )
    }

    /// A turn that fails is a failure, not a face left: its typed cause comes back and the
    /// body is as it was (a turn of a face the body does not have). A turn that builds
    /// replaces the body, and the turn back reports no face kept on the turned seam.
    #[test]
    fn a_failed_turn_keeps_its_cause_and_leaves_the_body_as_it_was() {
        let mut k = Kernel::default();
        let mut b = drum_with_a_hole(&mut k, 40.0);
        let side = got_side(&b);
        let input = b.face(side).unwrap().surface.clone().unwrap();
        let faces = bp1::faces(&b, None).unwrap().len();
        let cause = turn_on_copy(&mut k, &mut b, FaceId::from_index(999), input.clone())
            .unwrap()
            .expect("the turn of a face the body lacks fails");
        assert!(!cause.is_unported_or_cancelled(), "{cause}");
        assert_eq!(bp1::faces(&b, None).unwrap().len(), faces);
        assert!(on_cone(&b, side, &input));
        // turned clear of the hole and back
        let cleared = seams_clear_of_loops(&mut k, &mut b, &[], Clearance::Holes).unwrap();
        assert!(!on_cone(&b, side, &input));
        let not_restored = seams_back(&mut k, &mut b, &cleared.turned).unwrap();
        assert!(not_restored.is_empty(), "{not_restored:?}");
        assert!(on_cone(&b, side, &input));
    }

    /// The arc round three angles is the turn less the widest gap between them, from the
    /// angle after the gap; across the start of the turn it starts before it.
    #[test]
    fn the_covering_arc_skips_the_widest_gap() {
        let (s, w) = covering_arc(&mut [1.0, 1.5, 2.0]).unwrap();
        assert!(
            (s - 1.0).abs() < 1e-12 && (w - 1.0).abs() < 1e-12,
            "{s} {w}"
        );
        let (s, w) = covering_arc(&mut [0.1, TURN - 0.2]).unwrap();
        assert!(
            (s - (TURN - 0.2)).abs() < 1e-12 && (w - 0.3).abs() < 1e-12,
            "{s} {w}"
        );
    }

    /// Two arcs leave two gaps: the wider one is found, also when an arc runs past a turn;
    /// arcs that cover the turn leave none.
    #[test]
    fn the_widest_gap_between_arcs() {
        // [1, 1.5] and [3, 3.5] leave [1.5, 3] and [3.5, 1 + 2 pi]
        let (s, w) = widest_gap(&mut [(1.0, 0.5), (3.0, 0.5)]).unwrap();
        assert!(
            (s - 3.5).abs() < 1e-12 && (w - (TURN - 2.5)).abs() < 1e-12,
            "{s} {w}"
        );
        let (s, w) = widest_gap(&mut [(TURN - 0.5, 1.0), (2.0, 0.5)]).unwrap();
        assert!(
            (s - 2.5).abs() < 1e-12 && (w - (TURN - 3.0)).abs() < 1e-12,
            "{s} {w}"
        );
        assert!(widest_gap(&mut [(0.0, 4.0), (3.5, 3.0)]).is_none());
        // an arc from just under the turn on past its start covers what follows the start
        let (s, w) = widest_gap(&mut [(0.5, 0.1), (TURN - 0.1, 2.0)]).unwrap();
        assert!(
            (s - 1.9).abs() < 1e-12 && (w - (TURN - 2.0)).abs() < 1e-12,
            "{s} {w}"
        );
    }
}
