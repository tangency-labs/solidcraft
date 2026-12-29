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
//! result's outside is parameterised as the input was, unless that turn fails; the offset faces
//! keep the turned seam.
//!
//! The angles a loop covers are enclosed exactly, without sampling: a rational B-spline lies
//! in the convex hull of its control points (positive weights), and a hull that lies in a
//! half-plane through the axis (its points' angles within less than half a turn) covers no
//! more angles than its points. A loop whose points' angles span half a turn or more is not
//! enclosed this way: [`Clearance::Holes`] leaves its face as it is, [`Clearance::Features`]
//! encloses it edge by edge, each edge piece by piece.
//!
//! The faces turned ([`Placement::Turn`]): a face on a cone or cylinder that closes round its
//! axis, whose seam edges' loops are made of seams, closed edges and rims a feature breaks
//! (a band between two rims, as an extruded circle makes, with a notch cut into a rim: no
//! hole already crosses the seam), with one inner loop or more, or a feature on a rim, whose
//! angles are enclosed, that leave a gap. One hole whose rim the boolean put through a vertex
//! of the seam (a radial hole whose wall passes within the tolerance of the seam line) is not
//! an inner loop but part of the seam's loop, touching it at that vertex: where its rim is two
//! edges or more that close up among themselves and meet the seam at that vertex only, it is a
//! hole like an inner loop ([`touching_holes`]). Left by the turn of the holes, the shell built
//! a body that fails the check (pointers), and the turn of rims' features, made only where the
//! first shell is refused, was never tried (tangency-labs/solidcore#3475).
//!
//! A turn is kept only where the turned face passes the trimming check of its loops
//! (`check_face`); otherwise it failed, and the face keeps the seam it had. Turned back after
//! that shell, the seam runs within the tolerance of the hole's rim along a short stretch
//! instead of through one vertex: the seam's completion splits the rim at both ends of the
//! stretch (1.5e-3 apart on a Ø4 hole 1e-5 off the seam line), the piece between, lying on the
//! seam, is given its trim on the hole's side, and its loop jumps a full turn in UV
//! (`LoopJumpsInUv`), which `turn_seam` does not see. The face keeps the turned seam, its cause
//! in the shell's [`SeamReport`].
//!
//! The rim's pieces are the loop's edges on one
//! parallel of the surface (a circle about its axis); a feature on a rim is every other edge
//! of the loop and its vertices, a seam's end on the feature included, and a point where two
//! of the rim's pieces meet off the seam, where another face touches the rim (a boss whose
//! side meets a frustum's top rim, #26777). Where the notch's rim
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
//! Read back from a file, the two pieces no longer share that surface: each has the quarters
//! of it that it covers, from a start of its own, and the sliver kept its offset's refusal (a
//! D plate of radius 25 with its flat 1.74 degrees past the seam, shelled 1.45 or more, #27815).
//! They are the same split, read by the edge's ruling and the two surfaces' definitions
//! ([`ruling_split`]).
//!
//! A sphere's poles are its parameterisation too, as its seam is. A ball standing on a block's
//! side, its centre on the side and its axis along it, has both poles on the rim where the two
//! meet: the rim's loop runs through a vertex at each pole, the offset's rim passes beside the
//! pole, and the loop kept from the face does not close on it (`LoopGapUncertified`, #31454).
//! With its centre inside the block the poles lie beside the rim, and the offset's rim can pass
//! over them. [`Clearance::SpherePoles`] places such a face's sphere again about the axis
//! through its centre along the face's area vector ([`poles_clear_of_rims`]): a plane rim
//! becomes a parallel, as on the block's top, and stays one in the offset. It moves the poles,
//! which no turn about the axis does. The face keeps that sphere after the shell: put back, it
//! would have its poles on the rim again.
//!
//! The shell tries [`Clearance::Features`] after [`Clearance::Holes`] and, if still
//! refused, [`Clearance::TorusRims`] on the same working copy, then [`Clearance::SpherePoles`]
//! on a fresh one (`shell_brep_simple_reporting`, `offset_executive/p2.rs`). Features runs the
//! half ball's seam across its face, pole to pole, which leaves two faces without the rim's
//! axis to place the sphere about. The poles stay on the rim, and the shell of a half-ball
//! dimple made so can fail the check once its trims are made again from its record, so that
//! shell stands only where the one with the sphere placed is refused. A seam turned
//! clear of a feature can meet another of the offset's limits where the input's seam did
//! not (a frustum notched on its top rim), so the shell that already built keeps building
//! as it did.
//!
//! Last, on another fresh copy, comes [`Clearance::SlantedRims`] (#36539). A hole that widens
//! into a taper leaves a leaning side wall by an ellipse, so the cone's band is short on the
//! side towards the wall and long on the other ([`slanted_band`]). In the offset the hole's
//! ring and the ellipse come nearer to each other there, and past each other where the wall is
//! thick. A seam on the short side shrinks to nothing or turns round, and so the shell is
//! refused; on the long side it only gets shorter. The boolean also starts the ellipse at a
//! vertex of its own, which bounds nothing and whose offset the merge cannot relate to the
//! rims' crossings: its two edges are joined first ([`join_slanted_rims`]). Such a shell is
//! kept only where the body passes the full check.
//!
//! After it, on a fresh copy again and by the same check, comes [`Clearance::CutRims`]
//! (tangency-labs/solidcraft#37653). A cone that trims a prism's corners is a band between its
//! small circle and one edge on each of the prism's flats. Offset inward, a cone moves by more
//! than the wall at the level of its small circle, and that circle can come to run past a flat's
//! offset. The flat then cuts the circle, and the one edge between the cone and that flat is left
//! as two. A seam that ends on that edge ends where nothing is left of it, or splits it so that one
//! piece crosses the circle twice, and most such shells are refused. Whether the circle passes a
//! flat's offset is read off the surfaces ([`seam_off_cut_faces`]), and the seam goes to the
//! middle of the widest edge on a flat it does not pass.
//!
//! A face the module meant to turn whose turn fails, or whose placement could not be found
//! (a query on it failed), is a failure, kept as a [`SeamNotTurned`] with its typed cause in
//! the shell's [`SeamReport`] (the turn is tried on a copy, so the face keeps its seam). It
//! does not refuse the shell: a seam turn moves no point of the body, so before the shell the
//! face only keeps the seam it had (the shell builds, or is refused, as without the turn),
//! and after it the result is the same valid body with that face's seam at the turned azimuth.
//! A cancellation or an unported step is passed on, as everywhere.

use std::collections::BTreeMap;

use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::is_zero;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, PI};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::offset::offset_faces::outward_normal;
use crate::query::edge::closest_point;
use crate::surface::sphere::Sphere;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::torus::Torus;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::seam_turn::{
    angle_about, control_points, covering_arc, edges_arc, edges_arc_off_axis, join_across_seam,
    join_split_ends, ruling_split, seam_split, turn_seam, turned_by, widest_gap, SeamSplit,
};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face2;
use crate::topology::trimming_tools::{check_face, iso_curve_seam};
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};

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
    /// An inner loop ([`Clearance::Holes`]), or a piece of an edge, whose angles span half a
    /// turn or more.
    LoopSpansHalfTurn,
    /// No hole or rim feature eligible for this clearance.
    NoHole,
    /// No clear gap, or no chart distinguishable from the other torus faces in that gap.
    NoGap,
    /// The seam is already within a thousandth of a turn of the widest gap's middle, or the
    /// sphere's axis already along its face's area vector.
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
    /// Whether a sphere's seam was turned whose face has a rim to or through a pole: the turn
    /// leaves the pole on the rim, which [`Clearance::SpherePoles`] does not.
    pub(crate) pole_on_rim: bool,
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
    /// A sphere's poles, from its face's rims: the sphere is placed about the axis the rims
    /// run round ([`poles_clear_of_rims`]), and is not put back. Where one is, the other
    /// faces' seams are turned as with [`Clearance::Features`], and [`SeamsCleared::features`]
    /// counts the spheres only.
    SpherePoles,
    /// The short side of a cone's or cylinder's band between a rim square to its axis and one
    /// a plane cuts at a slant: the seam goes where the band is longest ([`slanted_band`]).
    /// Where one is, the other faces' seams are turned as with [`Clearance::Features`], and
    /// [`SeamsCleared::features`] counts the bands only.
    SlantedRims,
    /// The faces that cut the offset, by this distance, of a cone's or cylinder's whole rim: the
    /// seam goes to a face at the band's other side that does not ([`seam_off_cut_faces`]).
    /// Where one is turned so, the other faces' seams are turned as with
    /// [`Clearance::Features`], and [`SeamsCleared::features`] counts the bands only.
    CutRims(f64),
}

/// Turn cone and cylinder seams clear of holes and rim features, and ring-torus meridians
/// clear of rim features, or a sphere's poles off its rims. Join cone and cylinder seam splits on faces outside `open` first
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
    if clearance == Clearance::SlantedRims {
        let mut placed = join_slanted_rims(k, b, &mut out)?;
        placed.extend(turn_faces(k, b, open, clearance, &[], &mut out)?);
        placed.sort_unstable();
        placed.dedup();
        if !placed.is_empty() {
            join_seam_splits(k, b, open, &mut out)?;
            turn_faces(k, b, open, Clearance::Features, &placed, &mut out)?;
        }
        out.features = placed.len();
        return Ok(out);
    }
    let placed = turn_faces(k, b, open, clearance, &[], &mut out)?;
    if matches!(clearance, Clearance::SpherePoles | Clearance::CutRims(_)) && !placed.is_empty() {
        join_seam_splits(k, b, open, &mut out)?;
        turn_faces(k, b, open, Clearance::Features, &placed, &mut out)?;
        out.features = placed.len();
    }
    Ok(out)
}

/// Each face of `b` but `skip` given the surface [`placement_with`] finds it, the turns and
/// the failures added to `out`: the faces turned.
///
/// # Errors
///
/// Those of [`seams_clear_of_loops`].
fn turn_faces(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    clearance: Clearance,
    skip: &[FaceId],
    out: &mut SeamsCleared,
) -> Result<Vec<FaceId>> {
    let mut faces = Vec::new();
    for f in bp1::faces(b, None)? {
        if skip.contains(&f) {
            continue;
        }
        let (was, placed, rim) = match placement_with(k, b, f, open, clearance) {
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
                faces.push(f);
                out.features += usize::from(rim != Rim::Whole);
                out.pole_on_rim |= rim == Rim::ThroughPole;
                if clearance != Clearance::SpherePoles {
                    out.turned.push(TurnedSeam {
                        was,
                        turned: placed,
                    });
                }
            }
            Some(cause) => out.not_cleared.push(SeamNotTurned { face: f, cause }),
        }
    }
    Ok(faces)
}

/// Every seam split of `b` ([`seam_split`], [`ruling_split`]) whose faces are not `open` joined
/// into one face across its edge, on its surface turned clear of the face ([`join_on_copy`]):
/// the turns made go to `out.turned`, so that [`seams_back`] splits again a face the shell
/// keeps, and the splits that do not join go to `out.not_cleared`, each kept as it was.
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
        let read = match seam_split(k, b, e, open) {
            Ok(None) => ruling_split(k, b, e, open),
            read => read,
        };
        let split = match read {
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

/// The seam split `split` joined on a copy of `b`, which replaces `b` where the join
/// builds: both faces given the turned surface, whose seam then crosses neither, and joined
/// across the edge between them ([`join_across_seam`]). `None` then; otherwise the cause, and
/// `b` as it was.
///
/// # Errors
///
/// Those of copying `b`; a cancellation, or an unported step, of a turn or the join.
pub(crate) fn join_on_copy(
    k: &mut Kernel,
    b: &mut Brep,
    split: &SeamSplit,
) -> Result<Option<SolidError>> {
    let mut trial = b.clone_standing_for_self_keeping_definitions()?;
    let join = join_across_seam(
        k,
        &mut trial,
        split.edge,
        split.faces,
        split.ends,
        &split.turned,
    );
    match join {
        Ok(_) => {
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
/// `b` where the turn builds and the turned face passes the trimming check of its loops
/// (`check_face` at the face's tolerance): `None` then; otherwise the turn's or the check's
/// error, and `b` as it was. The check catches a turn that leaves a loop jumping a period in
/// UV (module docs: a seam put back through a hole that touches it), which `turn_seam`
/// returns as built.
///
/// # Errors
///
/// Those of copying `b`; a cancellation, or an unported step, of the turn or the check.
pub(crate) fn turn_on_copy(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    to: Surface,
) -> Result<Option<SolidError>> {
    let mut trial = b.clone_standing_for_self_keeping_definitions()?;
    let turned = turn_seam(k, &mut trial, f, to).and_then(|()| {
        let tol = trial.face(f)?.tolerance;
        check_face(k, &mut trial, f, tol, None, false)
    });
    match turned {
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
    placement_with(k, b, f, &[], clearance).map(|(placed, _)| placed)
}

/// What of a face's rims gave a turn its windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rim {
    /// Nothing: its inner loops only.
    Whole,
    /// A feature that breaks a rim.
    Broken,
    /// A rim to or through a pole of the face's sphere.
    ThroughPole,
}

/// [`placement`] with the clearance `clearance`, and whether a rim's feature (not an inner
/// loop) gave the turn a window: with [`Clearance::Holes`] a seam's loop with an edge that
/// is neither a seam nor closed leaves the face ([`Leave::NotABand`]), unless those edges are
/// a hole touching the seam ([`touching_holes`]). The faces `open` are not offset, which only
/// [`Clearance::CutRims`] asks.
///
/// # Errors
///
/// Those of [`placement`].
fn placement_with(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    open: &[FaceId],
    clearance: Clearance,
) -> Result<(Placement, Rim)> {
    if clearance == Clearance::SpherePoles {
        return poles_clear_of_rims(k, b, f).map(|placed| (placed, Rim::Broken));
    }
    if clearance == Clearance::SlantedRims {
        return seam_on_the_long_side(k, b, f).map(|placed| (placed, Rim::Broken));
    }
    if let Clearance::CutRims(distance) = clearance {
        return seam_off_cut_faces(k, b, f, open, distance, false)
            .map(|placed| (placed, Rim::Broken));
    }
    let leave = |why| Ok((Placement::Leave(why), Rim::Whole));
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return leave(Leave::NotAClosedCone);
    };
    let (rev, allow_open_rev) = match surface.kind() {
        SurfaceKind::Cone(c) if !matches!(clearance, Clearance::TorusRims(_)) => (c.rev(), false),
        SurfaceKind::Sphere(s) if clearance == Clearance::Features => (&s.base, false),
        SurfaceKind::SurfOfRevolution(r) if clearance == Clearance::Features => {
            (r.as_ref(), r.anal_uv_domain.u_interval().length() > 180.0)
        }
        SurfaceKind::SurfOfRevolution(r)
            if matches!(clearance, Clearance::TorusRims(_))
                && r.anal_uv_domain.u_interval().length() <= 180.0 =>
        {
            (r.as_ref(), true)
        }
        SurfaceKind::Torus(t)
            if matches!(clearance, Clearance::TorusRims(_))
                && t.major_radius() > t.minor_radius() =>
        {
            (t.base(), false)
        }
        _ => return leave(Leave::NotAClosedCone),
    };
    let u_ivl = rev.anal_uv_domain.u_interval();
    let was_open_rev = u_ivl.length() < 360.0;
    if was_open_rev && !allow_open_rev {
        return leave(Leave::NotAClosedCone);
    }
    let seam_min = if was_open_rev { 0.0 } else { u_ivl.min() };
    let position = *rev.position();
    let sweep = if rev.swap_uv() {
        SurfParamType::V
    } else {
        SurfParamType::U
    };
    let mut surface = surface.clone();
    let Some(fu) = face2::upward_faceuse(b, f)? else {
        return leave(Leave::NotABand);
    };
    let mut seam: Option<EdgeId> = None;
    let mut windows: Vec<(f64, f64)> = Vec::new();
    let mut rim = Rim::Whole;
    let mut loop_edges: Vec<(Vec<EdgeId>, Vec<EdgeId>)> = Vec::new();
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
        seam = seam.or_else(|| seams.first().copied());
        loop_edges.push((edges, seams));
    }
    let now = if let Some(seam) = seam {
        for (edges, seams) in loop_edges {
            if seams.is_empty() {
                // an inner loop: the angles it covers, edge by edge where they span half a
                // turn or more (a ball through more than half a pin's side)
                match cover_rim(k, b, &position, &edges, clearance == Clearance::Features)? {
                    Ok(w) => windows.extend(w),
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
            let mut hole: Vec<(EdgeId, VertexId, VertexId)> = Vec::new();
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
                    hole.push((e, s, z));
                    continue;
                }
                match on_a_parallel(k, b, &position, e)? {
                    Some(true) => {
                        // A rim's piece only runs along the rim, but where it ends off the
                        // seam another face touches the rim there (a boss whose side meets a
                        // frustum's top rim, #26777): that point is a window too, as a
                        // feature's vertex is.
                        for v in [s, z] {
                            if ends.contains(&v) {
                                continue;
                            }
                            let Some(a) = angle_about(&position, b.vertex(v)?.point) else {
                                return leave(Leave::LoopNotEnclosed);
                            };
                            windows.push((a, 0.0));
                            rim = Rim::Broken;
                        }
                        continue;
                    }
                    Some(false) => {}
                    None => return leave(Leave::LoopNotEnclosed),
                }
                rim = Rim::Broken;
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
            if !hole.is_empty() {
                match touching_holes(k, b, f, &position, &hole, &ends)? {
                    Ok(w) => windows.extend(w),
                    Err(why) => return leave(why),
                }
            }
        }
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
        now
    } else if clearance != Clearance::Holes {
        // An open-arc (non-band) face on a closed periodic cone/cylinder/ring-torus: it has no
        // seam edge, but one of its boundary edges can lie on or near the surface's 0°/360° seam
        // and cross it when offset inward (e.g. a 270° corner lobe whose concave box-wall edge
        // sits on u = 0°). Turning the surface's seam into the middle of the unused angular gap
        // keeps the offset clear of the seam without creating a seam edge on the face.
        // On a sphere, an edge to or through a pole (a half ball on a block's side, bounded
        // by two meridians, one of them on the seam: tangency-labs/solidcraft#31454) has
        // control points on the axis. A pole is where every meridian meets, the turned seam's
        // too, as the seam it had: those points hold no angle ([`edges_arc_off_axis`]).
        // Edges between the poles may cover no more than their meridians, which leave the
        // face's own half and the other half as gaps of the same width. The seam goes into the
        // face's own half, as a seam edge runs across any face it has: the shell refuses a face
        // between two meridians whose seam lies off it (a dimple on the block's +X side, its seam
        // at 0° outside it) as it does one whose seam is a meridian of its boundary. The point
        // opposite a point inside the face marks the other half.
        let sphere = matches!(surface.kind(), SurfaceKind::Sphere(_));
        let mut off_axis = false;
        for (edges, _) in loop_edges {
            for e in edges {
                match covered_in_pieces(k, b, &position, e)? {
                    Ok(w) => windows.extend(w),
                    Err(Leave::LoopNotEnclosed) if sphere => {
                        match edges_arc_off_axis(k, b, &position, &[e])? {
                            Some(w) if w.1 < PI => windows.push(w),
                            Some(_) => return leave(Leave::LoopSpansHalfTurn),
                            None => return leave(Leave::LoopNotEnclosed),
                        }
                        off_axis = true;
                    }
                    Err(why) => return leave(why),
                }
            }
        }
        if off_axis {
            // An error is the caller's to record ([`seams_clear_of_loops`]).
            let inside = angle_about(&position, face2::calculate_an_internal_point(k, b, f)?);
            match inside {
                Some(a) => windows.push(((a + PI).rem_euclid(TURN), 0.0)),
                None => return leave(Leave::LoopNotEnclosed),
            }
        }
        rim = if off_axis {
            Rim::ThroughPole
        } else {
            Rim::Broken
        };
        seam_min.to_radians().rem_euclid(TURN)
    } else {
        return leave(Leave::NotABand);
    };
    if windows.is_empty() || (matches!(clearance, Clearance::TorusRims(_)) && rim == Rim::Whole) {
        return leave(Leave::NoHole);
    }
    let Some(gap) = widest_gap(&mut windows) else {
        return leave(Leave::NoGap);
    };
    if was_open_rev {
        if let SurfaceKind::SurfOfRevolution(r) = surface.kind_mut() {
            let v_ivl = r.anal_uv_domain.v_interval();
            let full = Extent2d::from_bounds(0.0, v_ivl.min(), 360.0, v_ivl.max());
            r.adjust_step_uv_domain(k, &full)?;
        }
    }
    // Prefer the middle of the clear gap. Only if another torus would have that chart,
    // try the middle of either half of the same gap, still outside every feature window.
    for (i, fraction) in [0.5, 0.25, 0.75].into_iter().enumerate() {
        let by = (gap.0 + fraction * gap.1 - now).rem_euclid(TURN);
        let placed = if by.min(TURN - by) <= 1.0e-3 * TURN {
            if was_open_rev && i == 0 {
                surface.clone()
            } else if i == 0 {
                return leave(Leave::AlreadyClear);
            } else {
                continue;
            }
        } else {
            turned_by(k, &surface, &position, by)?
        };
        if matches!((clearance, placed.kind()), (Clearance::TorusRims(wall), SurfaceKind::Torus(t))
            if torus_chart_in_use(k, b, f, t, wall)?)
        {
            continue;
        }
        return Ok((Placement::Turn(Box::new(placed)), rim));
    }
    leave(Leave::NoGap)
}

/// Face `f`'s sphere placed about the axis through its centre along the face's area vector,
/// half the integral of p x dp round its rims (every edge but a seam), where the sphere's axis
/// is another and the new one has both its poles clear of every rim; or why the face is left.
///
/// The area vector is the normal of a plane rim whatever its shape, and the face's middle for
/// any other; it is taken on the rims' control polygons, whose closed sums have the same
/// direction for a plane rim. A band's two rims cancel as far as they are alike: what is left
/// is along their axis, or nothing. The new poles' distances to the rims decide, so a direction
/// that does not help leaves the face. The sphere's poles are not a feature of the body: placed again it is
/// the same point set ([`turn_seam`]). A sphere with a procedural definition keeps it.
///
/// # Errors
///
/// Those of the queries of `f`'s loops and edges, of the edges' trimmed B-splines and closest
/// points, and of the sphere's construction.
fn poles_clear_of_rims(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Placement> {
    let leave = |why| Ok(Placement::Leave(why));
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return leave(Leave::NotAClosedCone);
    };
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return leave(Leave::NotAClosedCone);
    };
    if surface.procedural_definition().is_some() {
        return leave(Leave::NotAClosedCone);
    }
    let sphere = sphere.clone();
    let position = *sphere.base.position();
    let (centre, radius) = (position.origin(), sphere.radius());
    let Some(fu) = face2::upward_faceuse(b, f)? else {
        return leave(Leave::NotABand);
    };
    let mut rims: Vec<EdgeId> = Vec::new();
    let mut area = Vec3::ZERO;
    for lu in b.faceuse(fu)?.loopuses.clone() {
        for u in eu::loopuse_edgeuses(b, lu)? {
            let Some(e) = eu::edge(b, u)? else {
                return leave(Leave::LoopNotEnclosed);
            };
            if edge::faces(b, e, None)?.as_slice() == [f] && edge::is_seam(k, b, e)? {
                continue;
            }
            let Some(mut points) = control_points(k, b, e)? else {
                return leave(Leave::LoopNotEnclosed);
            };
            if eu::orientation(b, u)? == OrientType::Opposite {
                points.reverse();
            }
            for pair in points.windows(2) {
                if let [p, q] = pair {
                    area += (*p - centre).cross(*q - centre);
                }
            }
            rims.push(e);
        }
    }
    if rims.is_empty() {
        return leave(Leave::NoHole);
    }
    let Ok([axis, x, y]) = area.make_unit_ortho_vectors(None) else {
        return leave(Leave::NoGap);
    };
    // a feature on a rim tilts the area vector a little: that axis is as good
    let sine = det::sin(k.tolerances.ang_tol_deg.to_radians());
    if axis.cross(position.z_axis()).length() <= sine {
        return leave(Leave::AlreadyClear);
    }
    for pole in [centre + axis * radius, centre - axis * radius] {
        for &e in &rims {
            let within = b.edge(e)?.tolerance.max(b.tolerance());
            if !closest_point(k, b, e, pole)?.is_some_and(|c| c.distance > within) {
                return leave(Leave::NoGap);
            }
        }
    }
    Ok(Placement::Turn(Box::new(sphere_placed(k, &sphere, x, y)?)))
}

/// A band of a cone or cylinder closed round its axis, between a rim on one of its parallels
/// and a rim a plane cuts at a slant ([`slanted_band`]).
struct SlantedBand {
    /// The placement of the band's surface.
    position: Axis2Placement,
    /// The seam's angle about the axis.
    seam: f64,
    /// The angle of the ruling on which the band is longest.
    longest: f64,
    /// The vertices of the slanted rim off the seam.
    splits: Vec<VertexId>,
}

/// Face `f` as a [`SlantedBand`], or why it is not one.
///
/// The plane of the slanted rim meets the ruling at angle `a` at a height that depends on
/// `cos(a - a0)` alone, `a0` the angle of the plane's normal about the axis, and monotonically
/// (the rim closes round the axis, so the plane crosses every ruling once). The other rim has
/// one height, so the band is longest at `a0` or opposite it.
///
/// # Errors
///
/// Those of the queries of `f`'s surface, loops, edges and vertices, and of its edges' trimmed
/// B-splines.
fn slanted_band(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
) -> Result<std::result::Result<SlantedBand, Leave>> {
    let Some(SurfaceKind::Cone(cone)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(Err(Leave::NotAClosedCone));
    };
    if cone.rev().anal_uv_domain.u_interval().length() < 360.0 {
        return Ok(Err(Leave::NotAClosedCone));
    }
    let position = *cone.rev().position();
    // its radius at a height along the axis: `foot + widening * height`
    let (foot, widening) = (cone.radius(0.0), cone.tan_semi_angle());
    let Some(fu) = face2::upward_faceuse(b, f)? else {
        return Ok(Err(Leave::NotABand));
    };
    let [lu] = b.faceuse(fu)?.loopuses[..] else {
        return Ok(Err(Leave::NotABand));
    };
    let mut seams: Vec<EdgeId> = Vec::new();
    // the other edges, by the face across: one face across each rim
    let mut rims: BTreeMap<FaceId, Vec<EdgeId>> = BTreeMap::new();
    for u in eu::loopuse_edgeuses(b, lu)? {
        let Some(e) = eu::edge(b, u)? else {
            return Ok(Err(Leave::LoopNotEnclosed));
        };
        match edge::faces(b, e, None)?[..] {
            [_] if edge::is_seam(k, b, e)? => {
                if !seams.contains(&e) {
                    seams.push(e);
                }
            }
            [g, h] if g == f || h == f => {
                rims.entry(if g == f { h } else { g }).or_default().push(e);
            }
            _ => return Ok(Err(Leave::NotABand)),
        }
    }
    let ([seam], 2) = (&seams[..], rims.len()) else {
        return Ok(Err(Leave::NotABand));
    };
    let (Some(from), Some(to)) = edge::start_end_vertices(b, *seam)? else {
        return Ok(Err(Leave::NotABand));
    };
    let Some(seam) = angle_about(&position, b.vertex(from)?.point) else {
        return Ok(Err(Leave::NotABand));
    };
    let axis = position.z_axis();
    let mut level = None;
    let mut slanted = None;
    for (across, edges) in rims {
        // each rim closes up: every vertex on it ends an even number of its edges
        let mut ends: Vec<VertexId> = Vec::new();
        let mut flat = true;
        for &e in &edges {
            let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
                return Ok(Err(Leave::NotABand));
            };
            ends.extend([s, z]);
            match on_a_parallel(k, b, &position, e)? {
                Some(on) => flat &= on,
                None => return Ok(Err(Leave::LoopNotEnclosed)),
            }
        }
        ends.sort_unstable();
        if ends.chunk_by(|a, z| a == z).any(|run| run.len() % 2 != 0) {
            return Ok(Err(Leave::NotABand));
        }
        ends.dedup();
        if flat {
            let Some(&v) = ends.first() else {
                return Ok(Err(Leave::NotABand));
            };
            level = Some((b.vertex(v)?.point - position.origin()).dot(axis));
        } else {
            let Some(SurfaceKind::Plane(plane)) =
                b.face(across)?.surface.as_ref().map(Surface::kind)
            else {
                return Ok(Err(Leave::NotABand));
            };
            let (on, normal, _) = plane.is_planar();
            ends.retain(|v| ![from, to].contains(v));
            slanted = Some((on, normal, ends));
        }
    }
    let (Some(level), Some((on, normal, splits))) = (level, slanted) else {
        return Ok(Err(Leave::NotABand));
    };
    // the height at which the plane meets the ruling along the unit radial `out`
    let height = |out: Vec3| {
        let slope = normal.dot(axis) + widening * normal.dot(out);
        let gap = (on - position.origin()).dot(normal) - foot * normal.dot(out);
        gap / slope
    };
    let Ok(out) = (normal - axis * normal.dot(axis)).unitize() else {
        return Ok(Err(Leave::NotABand));
    };
    let (there, opposite) = ((height(out) - level).abs(), (height(-out) - level).abs());
    if !(there.is_finite() && opposite.is_finite()) {
        return Ok(Err(Leave::NotABand));
    }
    let long = if there > opposite { out } else { -out };
    let Some(longest) = angle_about(&position, position.origin() + long) else {
        return Ok(Err(Leave::NotABand));
    };
    Ok(Ok(SlantedBand {
        position,
        seam,
        longest,
        splits,
    }))
}

/// Face `f`'s surface turned about its axis so that its seam runs where the band is longest
/// ([`slanted_band`]), or why the face is left.
///
/// # Errors
///
/// Those of [`slanted_band`] and of placing the turned surface.
fn seam_on_the_long_side(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Placement> {
    let band = match slanted_band(k, b, f)? {
        Ok(band) => band,
        Err(why) => return Ok(Placement::Leave(why)),
    };
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(Placement::Leave(Leave::NotAClosedCone));
    };
    let by = (band.longest - band.seam).rem_euclid(TURN);
    if by.min(TURN - by) <= 1.0e-3 * TURN {
        return Ok(Placement::Leave(Leave::AlreadyClear));
    }
    let placed = turned_by(k, surface, &band.position, by)?;
    Ok(Placement::Turn(Box::new(placed)))
}

/// Records a cone whose offset rim cuts a neighbouring flat, without turning any seam.
/// Queries run on a trial copy so the first Shell keeps its input and its caches.
///
/// # Errors
///
/// Those of copying the body and of the rim and surface queries, including cancellation.
pub(crate) fn note_cut_rims(k: &Kernel, b: &Brep, open: &[FaceId], distance: f64) -> Result<()> {
    let mut cones = Vec::new();
    for &f in b.face_list() {
        if !open.contains(&f)
            && matches!(
                b.face(f)?.surface.as_ref().map(Surface::kind),
                Some(SurfaceKind::Cone(_))
            )
        {
            cones.push(f);
        }
    }
    if cones.is_empty() {
        return Ok(());
    }
    let mut trial = b.clone_for_trial_keeping_definitions()?;
    for f in cones {
        k.check_cancelled("shell_seams::note_cut_rims")?;
        seam_off_cut_faces(k, &mut trial, f, open, distance, true)?;
    }
    Ok(())
}

/// Face `f`'s surface turned about its axis so that its seam ends in the middle of the widest
/// edge it shares with a plane face that does not cut the offset of the face's whole rim, or why
/// the face is left.
///
/// The face is a band of a cone or cylinder closed round its axis with one loop: its seam, a rim
/// on one of its parallels against a plane square to the axis, and edges against other plane
/// faces. Each face moves by `distance` along its outward normal, the faces `open` by nothing.
/// With the band's outward normal `(nr, nz)` at the rim (outward from the axis, along the axis),
/// and the rim moved by `rise` along the axis with the plane it lies on, the rim's radius grows by
/// `(distance - rise nz) / nr`: the band's ruling moved by `distance`, met at the new height. The
/// circle about the axis with that radius and height runs past a plane where the plane's distance
/// from the circle's centre is less than the radius times the plane normal's part square to the
/// axis.
///
/// The band is left where no face cuts the circle: its seam is then no reason for a refusal.
/// With `note_only`, an eligible turn records the near touch without constructing a surface.
///
/// # Errors
///
/// Those of the queries of the faces' surfaces, loops, edges and vertices, of the edges' trimmed
/// B-splines, and of placing the turned surface.
fn seam_off_cut_faces(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    open: &[FaceId],
    distance: f64,
    note_only: bool,
) -> Result<Placement> {
    let leave = |why| Ok(Placement::Leave(why));
    let Some(surface) = b.face(f)?.surface.clone() else {
        return leave(Leave::NotAClosedCone);
    };
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return leave(Leave::NotAClosedCone);
    };
    if cone.rev().anal_uv_domain.u_interval().length() < 360.0 || open.contains(&f) {
        return leave(Leave::NotAClosedCone);
    }
    let position = *cone.rev().position();
    let (origin, axis) = (position.origin(), position.z_axis());
    let Some(fu) = face2::upward_faceuse(b, f)? else {
        return leave(Leave::NotABand);
    };
    let [lu] = b.faceuse(fu)?.loopuses[..] else {
        return leave(Leave::NotABand);
    };
    let mut now = None;
    // the other edges, by the face across
    let mut sides: BTreeMap<FaceId, Vec<EdgeId>> = BTreeMap::new();
    for u in eu::loopuse_edgeuses(b, lu)? {
        let Some(e) = eu::edge(b, u)? else {
            return leave(Leave::LoopNotEnclosed);
        };
        match edge::faces(b, e, None)?[..] {
            [_] if edge::is_seam(k, b, e)? => {
                let Some(v) = edge::start_vertex(b, e)? else {
                    return leave(Leave::NotABand);
                };
                now = now.or(angle_about(&position, b.vertex(v)?.point));
            }
            [g, h] if g == f || h == f => {
                sides.entry(if g == f { h } else { g }).or_default().push(e);
            }
            _ => return leave(Leave::NotABand),
        }
    }
    let Some(now) = now else {
        return leave(Leave::NotABand);
    };
    let moved = |g: FaceId| if open.contains(&g) { 0.0 } else { distance };
    // a normal's parts outward from the axis at `at`, and along it
    let parts = |(at, normal): (Vec3, Vec3)| {
        let from = at - origin;
        let radial = (from - axis * from.dot(axis)).unitize().ok()?;
        Some((normal.dot(radial), normal.dot(axis)))
    };
    let Some((nr, nz)) = outward_normal(k, b, f)?.and_then(parts) else {
        return leave(Leave::NotABand);
    };
    // the whole rim's offset, as its centre and radius
    let mut circle = None;
    // the plane faces at the other side: each one's plane and its edges' arc
    let mut others: Vec<(FaceId, Vec3, Vec3, (f64, f64))> = Vec::new();
    for (g, edges) in sides {
        let plane = matches!(
            b.face(g)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        );
        let Some((on, normal)) = outward_normal(k, b, g)?.filter(|_| plane) else {
            return leave(Leave::NotABand);
        };
        let mut level = true;
        for &e in &edges {
            match on_a_parallel(k, b, &position, e)? {
                Some(on) => level &= on,
                None => return leave(Leave::LoopNotEnclosed),
            }
        }
        if level {
            let Some(v) = edges
                .first()
                .map(|&e| edge::start_vertex(b, e))
                .transpose()?
                .flatten()
            else {
                return leave(Leave::NotABand);
            };
            let from = b.vertex(v)?.point - origin;
            let height = from.dot(axis);
            let radius = (from - axis * height).length();
            let rise = moved(g) * normal.dot(axis);
            let radius = radius + (distance - rise * nz) / nr;
            if circle.is_some() || !(radius.is_finite() && radius > 0.0) {
                return leave(Leave::NotABand);
            }
            circle = Some((origin + axis * (height + rise), radius));
        } else {
            match covered(k, b, &position, &edges)? {
                Ok(arc) => others.push((g, on, normal, arc)),
                Err(why) => return leave(why),
            }
        }
    }
    let Some((centre, radius)) = circle else {
        return leave(Leave::NotABand);
    };
    let cuts = |&(g, on, normal, _): &(FaceId, Vec3, Vec3, (f64, f64))| {
        let across = (normal - axis * normal.dot(axis)).length();
        (centre - on).dot(normal) + radius * across >= moved(g)
    };
    let (cut, clear): (Vec<_>, Vec<_>) = others.into_iter().partition(cuts);
    if cut.is_empty() {
        return leave(Leave::NoHole);
    }
    let Some((_, _, _, arc)) = clear.into_iter().max_by(|a, z| a.3 .1.total_cmp(&z.3 .1)) else {
        return leave(Leave::NoGap);
    };
    let by = (arc.0 + 0.5 * arc.1 - now).rem_euclid(TURN);
    if by.min(TURN - by) <= 1.0e-3 * TURN {
        return leave(Leave::AlreadyClear);
    }
    if note_only {
        let _ = k.near_touches.resolve();
        // The classification caller ignores this placement; no surface is constructed.
        return leave(Leave::AlreadyClear);
    }
    let placed = turned_by(k, &surface, &position, by)?;
    Ok(Placement::Turn(Box::new(placed)))
}

/// The pieces of every [`slanted_band`]'s slanted rim joined where a vertex off the seam only
/// splits one curve ([`join_split_ends`]: the boolean starts the plane's ellipse at a vertex of
/// its own), each on a copy of `b` that replaces it: the faces a vertex was taken out of. The
/// joins that fail go to `out.not_cleared`, each rim kept as it was.
///
/// # Errors
///
/// Those of listing `b`'s faces and copying it; a cancellation, or an unported step, of a
/// query or a join.
fn join_slanted_rims(k: &mut Kernel, b: &mut Brep, out: &mut SeamsCleared) -> Result<Vec<FaceId>> {
    let mut joined = Vec::new();
    for f in bp1::faces(b, None)? {
        let splits = match slanted_band(k, b, f) {
            Ok(Ok(band)) => band.splits,
            Ok(Err(_)) => continue,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(cause) => {
                out.not_cleared.push(SeamNotTurned { face: f, cause });
                continue;
            }
        };
        if splits.is_empty() {
            continue;
        }
        let mut trial = b.clone_standing_for_self_keeping_definitions()?;
        match join_split_ends(k, &mut trial, f, &splits) {
            Ok(()) => {
                let left = trial.vertex_list().len();
                if left < b.vertex_list().len() {
                    joined.push(f);
                    *b = trial;
                }
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(cause) => out.not_cleared.push(SeamNotTurned { face: f, cause }),
        }
    }
    Ok(joined)
}

/// `sphere` with its x and y axes along `x` and `y` (unit, square to each other), about the
/// same centre and facing the same way: the same point set.
fn sphere_placed(k: &Kernel, sphere: &Sphere, x: Vec3, y: Vec3) -> Result<Surface> {
    // its normal points out exactly when the flags agree (`Sphere::evaluate_normal`), and the
    // canonical sphere does not swap
    let inside_out = sphere.base.swap_uv() != sphere.inside_out();
    let radius = sphere.radius();
    let signed = if inside_out { -radius } else { radius };
    let at = Axis2Placement::new(sphere.base.position().origin(), x, y);
    Ok(Surface::from(Sphere::create_canonical(k, &at, signed)?))
}

/// The surface of `face`, a sphere, placed about the axis through its centre along `axis`;
/// `None` where it is no sphere, where it has a procedural definition, which it keeps, or where
/// its axis is along `axis` already (within the kernel's angular tolerance).
///
/// # Errors
///
/// Those of the face and of the sphere's construction.
pub(super) fn sphere_about(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    axis: Vec3,
) -> Result<Option<Surface>> {
    let Some(surface) = b.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return Ok(None);
    };
    let Ok([axis, x, y]) = axis.make_unit_ortho_vectors(None) else {
        return Ok(None);
    };
    let sine = det::sin(k.tolerances.ang_tol_deg.to_radians());
    if surface.procedural_definition().is_some()
        || axis.cross(sphere.base.position().z_axis()).length() <= sine
    {
        return Ok(None);
    }
    sphere_placed(k, sphere, x, y).map(Some)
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
    let Some(w) = edges_arc(k, b, position, edges)? else {
        return Ok(Err(Leave::LoopNotEnclosed));
    };
    if w.1 >= PI {
        return Ok(Err(Leave::LoopSpansHalfTurn));
    }
    Ok(Ok(w))
}

/// A single hull only encloses angles within a half turn. For a wider
/// feature, enclose each edge separately, subdividing wide edges as needed.
fn cover_rim(
    k: &Kernel,
    b: &Brep,
    position: &Axis2Placement,
    edges: &[EdgeId],
    allow_pieces: bool,
) -> Result<std::result::Result<Vec<(f64, f64)>, Leave>> {
    match covered(k, b, position, edges)? {
        Ok(w) => return Ok(Ok(vec![w])),
        Err(Leave::LoopSpansHalfTurn) if allow_pieces => {}
        Err(why) => return Ok(Err(why)),
    }
    let mut windows = Vec::new();
    for &e in edges {
        match covered_in_pieces(k, b, position, e)? {
            Ok(w) => windows.extend(w),
            Err(why) => return Ok(Err(why)),
        }
    }
    Ok(Ok(windows))
}

/// A closed rim shared with two planar faces. At a seam crossing the
/// two pieces terminate at the same vertex, just like any other split.
/// Exclude closed cap edges and rims running out to an end of the wall.
pub(super) fn rim_planes(
    b: &Brep,
    wall: FaceId,
    rim: impl IntoIterator<Item = EdgeId>,
) -> Result<Option<[FaceId; 2]>> {
    let mut planes = std::collections::BTreeSet::new();
    let mut degree = BTreeMap::new();
    for e in rim {
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        if s == t {
            return Ok(None);
        }
        for v in [s, t] {
            *degree.entry(v).or_insert(0_usize) += 1;
        }
        let faces = edge::faces(b, e, None)?;
        let [a, z] = faces.as_slice() else {
            return Ok(None);
        };
        let other = if *a == wall {
            *z
        } else if *z == wall {
            *a
        } else {
            return Ok(None);
        };
        if !matches!(
            face2::surface(b, other)?.map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        ) {
            return Ok(None);
        }
        planes.insert(other);
    }
    if planes.len() != 2 || degree.values().any(|&d| d != 2) {
        return Ok(None);
    }
    Ok(planes.first().zip(planes.last()).map(|(&a, &b)| [a, b]))
}

/// The angles [`Clearance::Holes`] keeps the seam clear of for the edges of a seam's loop
/// that are neither seams nor closed (`edges`, each with its two ends; `seam_ends`: the ends
/// of the loop's seam edges, one entry per seam edge's end): a hole the loop touches at one
/// vertex, where a boolean put the hole's rim through a vertex of the seam (a radial hole
/// whose wall passes within the tolerance of the seam line). Such edges close up among
/// themselves (each of their ends ends an even number of them), none runs along a parallel,
/// and they meet the seam at one vertex only, which ends two seam edges (the seam runs on
/// through it): they are the hole's rim, an inner loop joined to the loop at that vertex,
/// enclosed as one ([`covered`]). Also enclose an attachment between two planes
/// that interrupts the seam: the seam ends at one vertex and resumes at another.
/// A notch's edges do not close among themselves and a pair of touching holes
/// has two seam ends at each contact.
///
/// # Errors
///
/// Those of the edges' queries and trimmed B-splines.
fn touching_holes(
    k: &Kernel,
    b: &Brep,
    wall: FaceId,
    position: &Axis2Placement,
    edges: &[(EdgeId, VertexId, VertexId)],
    seam_ends: &[VertexId],
) -> Result<std::result::Result<Vec<(f64, f64)>, Leave>> {
    let mut ends: Vec<VertexId> = edges.iter().flat_map(|&(_, s, z)| [s, z]).collect();
    ends.sort_unstable();
    if ends.chunk_by(|a, z| a == z).any(|run| run.len() % 2 != 0) {
        return Ok(Err(Leave::NotABand));
    }
    ends.dedup();
    let on_seam: Vec<VertexId> = ends
        .iter()
        .copied()
        .filter(|v| seam_ends.contains(v))
        .collect();
    let rim: Vec<EdgeId> = edges.iter().map(|&(e, ..)| e).collect();
    let incident = |v: &VertexId| seam_ends.iter().filter(|&end| end == v).count();
    match on_seam.as_slice() {
        [touch] if incident(touch) >= 2 => {}
        [a, z] if incident(a) == 1 && incident(z) == 1 => {
            // The closed two-plane rim identifies the attachment even
            // when the seam cuts a tiny piece off near a height extremum.
            // That piece alone can lie within tolerance of a parallel.
            if rim_planes(b, wall, rim.iter().copied())?.is_none() {
                return Ok(Err(Leave::NotABand));
            }
            return cover_rim(k, b, position, &rim, true);
        }
        _ => return Ok(Err(Leave::NotABand)),
    }
    for &(e, ..) in edges {
        match on_a_parallel(k, b, position, e)? {
            Some(false) => {}
            Some(true) => return Ok(Err(Leave::NotABand)),
            None => return Ok(Err(Leave::LoopNotEnclosed)),
        }
    }
    cover_rim(k, b, position, &rim, false)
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

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::float_cmp
    )]

    use super::{
        placement, seams_back, seams_clear_of_loops, turn_on_copy, Clearance, Leave, Placement,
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

    /// SolidCraft #14376: a 270° corner cylinder lobe at `(-15, +15)` has no seam edge, yet its
    /// concave box-wall boundary sits right on `u = 0°/360°`. `Clearance::Holes` leaves it alone,
    /// while `Clearance::Features` turns its seam into the middle of the unused 90° quadrant
    /// (315°), after which it reports `AlreadyClear` and `seams_back` restores the original chart.
    #[test]
    fn an_open_arc_corner_cylinder_turns_its_seam_into_the_unused_gap() {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let box_body =
            create_box(&mut k, Point3::new(-15.0, -15.0, 0.0), 30.0, 30.0, 12.0).unwrap();
        let lobe = create_cylinder(&mut k, Point3::new(-15.0, 15.0, 0.0), 5.0, 6.0).unwrap();
        let mut part = boolean_union(&mut k, box_body, lobe).unwrap();
        part.refresh_cached_topology();

        let cyl_face = bp1::faces(&part, None)
            .unwrap()
            .into_iter()
            .find(|&f| on_cylinder(&part, f, 5.0))
            .unwrap();
        let input = part.face(cyl_face).unwrap().surface.clone().unwrap();

        // Holes-only clearance leaves a seam-less open-arc face untouched.
        let holes = seams_clear_of_loops(&mut k, &mut part, &[], Clearance::Holes).unwrap();
        assert!(holes.turned.is_empty());
        assert!(on_cone(&part, cyl_face, &input));

        // Feature clearance turns its seam into the unused 90° quadrant (around 315°).
        let cleared = seams_clear_of_loops(&mut k, &mut part, &[], Clearance::Features).unwrap();
        assert_eq!(cleared.turned.len(), 1);
        assert!(cleared.not_cleared.is_empty(), "{:?}", cleared.not_cleared);
        assert!(!on_cone(&part, cyl_face, &input));
        let Some(SurfaceKind::Cone(turned)) = part
            .face(cyl_face)
            .unwrap()
            .surface
            .as_ref()
            .map(Surface::kind)
        else {
            panic!("expected cone after turn");
        };
        let x = turned.rev().position().x_axis();
        let angle = crate::math::det::atan2(x.y, x.x).rem_euclid(2.0 * crate::math::PI);
        let want = 1.75 * crate::math::PI; // 315°
        assert!(
            (angle - want).abs() < 1e-3,
            "turned seam angle {angle} vs expected {want}"
        );
        assert!(matches!(
            placement(&k, &mut part, cyl_face).unwrap(),
            Placement::Leave(Leave::AlreadyClear)
        ));

        let not_restored = seams_back(&mut k, &mut part, &cleared.turned).unwrap();
        assert!(not_restored.is_empty(), "{not_restored:?}");
        assert!(on_cone(&part, cyl_face, &input));
    }

    /// #36539: a drum r 5 about Z, its seam at +X, cut off by the plane z = 20 - x / 2, which
    /// leans along X: its side is shortest at +X and longest at -X. The side has no hole and no
    /// feature, so the seam stayed at +X. It is moved to -X, where the band is longest, and is
    /// put back after. A drum with parallel rims is left.
    #[test]
    fn a_slanted_rims_band_has_its_seam_put_on_its_longest_ruling() {
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let drum = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 30.0).unwrap();
        let mut plain = drum.clone_standing_for_self().unwrap();
        let mut cutter =
            create_box(&mut k, Point3::new(-50.0, -50.0, 20.0), 100.0, 100.0, 50.0).unwrap();
        let lean = crate::math::det::atan2(0.5, 1.0).to_degrees();
        let turned = Some(TransformObject::Brep(&mut cutter));
        let y = Vec3::new(0.0, 1.0, 0.0);
        api_rotate(&mut k, turned, Point3::new(0.0, 0.0, 20.0), y, lean).unwrap();
        let mut part = boolean_difference(&mut k, drum, cutter).unwrap();
        part.refresh_cached_topology();
        let side = bp1::faces(&part, None)
            .unwrap()
            .into_iter()
            .find(|&f| on_cylinder(&part, f, 5.0))
            .unwrap();
        let input = part.face(side).unwrap().surface.clone().unwrap();

        let features = seams_clear_of_loops(&mut k, &mut part, &[], Clearance::Features).unwrap();
        assert!(features.turned.is_empty());
        let slanted = Clearance::SlantedRims;
        let cleared = seams_clear_of_loops(&mut k, &mut part, &[], slanted).unwrap();
        assert!(cleared.not_cleared.is_empty(), "{:?}", cleared.not_cleared);
        assert_eq!((cleared.features, cleared.turned.len()), (1, 1));
        let Some(SurfaceKind::Cone(turned)) =
            part.face(side).unwrap().surface.as_ref().map(Surface::kind)
        else {
            panic!("a cylinder still");
        };
        let x = turned.rev().position().x_axis();
        assert!(x.x < -1.0 + 1e-9, "the seam is at -X: {x:?}");

        let not_restored = seams_back(&mut k, &mut part, &cleared.turned).unwrap();
        assert!(not_restored.is_empty(), "{not_restored:?}");
        assert!(on_cone(&part, side, &input));

        let left = seams_clear_of_loops(&mut k, &mut plain, &[], slanted).unwrap();
        assert_eq!((left.features, left.turned.len()), (0, 0));
    }

    /// A cone of 60 degrees whose small circle, of radius 3.25 on z = 0, trims the corners of a
    /// box: its side at +X stands 3.3 from the axis, the others 4.5. In 0.4 the circle's radius
    /// becomes 3.25 + 0.4 tan 60 - 0.4 / cos 60 = 3.143, past the side at 2.9 and short of the
    /// others at 4.1. From the axis the sides at +-Y are seen under 53.7 to 135 degrees, and the one
    /// at -X under a quarter turn, so the seam goes from +X to -X. In 0.02 the circle, 3.2446, is
    /// short of the side at 3.28 too, and the cone keeps its seam. Opened, the side at +X stays
    /// where it is, clear of the circle.
    #[test]
    fn a_cones_seam_leaves_the_side_its_moved_rim_runs_past() {
        use crate::boolean::api_brep::boolean_intersection;
        use crate::primitive::api_primitives::{create_box, create_cone};

        let mut k = Kernel::default();
        let flare = crate::math::det::tan(crate::math::PI / 3.0);
        let cone = create_cone(&mut k, Point3::ZERO, 3.25, 3.25 + 2.0 * flare, 2.0).unwrap();
        let block = create_box(&mut k, Point3::new(-4.5, -4.5, 0.0), 7.8, 9.0, 3.0).unwrap();
        let mut part = boolean_intersection(&mut k, cone, block).unwrap();
        part.refresh_cached_topology();
        let faces = bp1::faces(&part, None).unwrap();
        let is_cone = |b: &Brep, f: FaceId| {
            matches!(
                b.face(f).unwrap().surface.as_ref().map(Surface::kind),
                Some(SurfaceKind::Cone(_))
            )
        };
        let side = faces.iter().copied().find(|&f| is_cone(&part, f)).unwrap();
        let input = part.face(side).unwrap().surface.clone().unwrap();
        let near = faces
            .iter()
            .copied()
            .find(|&f| {
                super::outward_normal(&k, &part, f)
                    .unwrap()
                    .is_some_and(|(_, n)| n.x > 1.0 - 1e-9)
            })
            .unwrap();

        for (open, wall) in [(&[][..], 0.02), (&[near][..], 0.4)] {
            let rims = Clearance::CutRims(-wall);
            let left = seams_clear_of_loops(&mut k, &mut part, open, rims).unwrap();
            assert_eq!(
                (left.features, left.turned.len()),
                (0, 0),
                "{open:?} {wall}"
            );
        }
        let rims = Clearance::CutRims(-0.4);
        let cleared = seams_clear_of_loops(&mut k, &mut part, &[], rims).unwrap();
        assert!(cleared.not_cleared.is_empty(), "{:?}", cleared.not_cleared);
        assert_eq!((cleared.features, cleared.turned.len()), (1, 1));
        let Some(SurfaceKind::Cone(turned)) =
            part.face(side).unwrap().surface.as_ref().map(Surface::kind)
        else {
            panic!("a cone still");
        };
        let x = turned.rev().position().x_axis();
        assert!(x.x < -1.0 + 1e-9, "the seam is at -X: {x:?}");

        let not_restored = seams_back(&mut k, &mut part, &cleared.turned).unwrap();
        assert!(not_restored.is_empty(), "{not_restored:?}");
        assert!(on_cone(&part, side, &input));
    }

    /// A block with a ball's half standing on its side (solidcraft#31454): the ball's poles are
    /// vertices of the rim, and its sphere is placed about the side's normal, the poles then
    /// clear of the rim, where a second pass leaves it. So is the sphere of the same ball a
    /// millimetre into the side; on the top its axis is that face's normal already. On the side x = 30 the
    /// ball's seam runs down the middle of the half and splits it in two faces, each with both
    /// poles on its rim: each is placed about its own middle, 45 degrees off the side's normal.
    #[test]
    fn a_sphere_with_its_poles_on_its_faces_rim_is_placed_about_the_rims_normal() {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_primitives::{create_box, create_sphere};

        let (y, z) = (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let middle = Vec3::new(
            crate::math::det::sqrt(0.5),
            crate::math::det::sqrt(0.5),
            0.0,
        );
        for (centre, placed, along) in [
            (Point3::new(5.0, -20.0, 15.0), 1, y),
            (Point3::new(5.0, 20.0, 15.0), 1, y),
            (Point3::new(30.0, 0.0, 15.0), 2, middle),
            (Point3::new(-30.0, 0.0, 15.0), 1, Vec3::new(1.0, 0.0, 0.0)),
            (Point3::new(5.0, -19.0, 15.0), 1, y),
            (Point3::new(5.0, 0.0, 30.0), 0, z),
        ] {
            let mut k = Kernel::default();
            let corner = Point3::new(-30.0, -20.0, 0.0);
            let block = create_box(&mut k, corner, 60.0, 40.0, 30.0).unwrap();
            let ball = create_sphere(&mut k, centre, 5.0).unwrap();
            let mut part = boolean_union(&mut k, block, ball).unwrap();
            part.refresh_cached_topology();
            let axis = |b: &Brep| {
                let faces = bp1::faces(b, None).unwrap().into_iter();
                let mut axes = faces.filter_map(|f| match b.face(f).unwrap().surface.as_ref() {
                    Some(s) => match s.kind() {
                        SurfaceKind::Sphere(s) => Some(s.base().position().z_axis()),
                        _ => None,
                    },
                    None => None,
                });
                axes.next().unwrap()
            };
            let poles = Clearance::SpherePoles;
            let cleared = seams_clear_of_loops(&mut k, &mut part, &[], poles).unwrap();
            assert!(cleared.not_cleared.is_empty(), "{:?}", cleared.not_cleared);
            assert_eq!(cleared.features, placed, "{centre:?}");
            // the two halves' middles are either side of the side's normal
            let axis = axis(&part);
            let axis = Vec3::new(axis.x.abs(), axis.y.abs(), axis.z.abs());
            let off = axis.cross(along).length();
            assert!(off < 1e-12, "{centre:?}: {off}");
            let again = seams_clear_of_loops(&mut k, &mut part, &[], poles).unwrap();
            assert_eq!(again.features, 0, "{centre:?}");
        }
    }

    /// tangency-labs/solidcraft#31454: a ball of radius 5 with its centre on the side face y =
    /// -20 of a block, cut from it, leaves a half-ball dimple whose face is bounded by two
    /// meridians from pole to pole, one of them on the sphere's seam (u = 0°, along +X). The
    /// meridians' control points at the poles lie on the axis and were not enclosed, so the
    /// face was left (`LoopNotEnclosed`), and the shell refused the dimple's offset where it met
    /// the seam (`LoopGapUncertified`). A pole holds no angle: the face covers u in [0°, 180°]
    /// and its seam is turned into the middle of it, 90°, then back.
    #[test]
    fn a_half_ball_dimple_on_a_side_turns_its_seam_onto_the_face() {
        use crate::primitive::api_primitives::{create_box, create_sphere};

        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 30.0).unwrap();
        let ball = create_sphere(&mut k, Point3::new(5.0, -20.0, 15.0), 5.0).unwrap();
        let mut part = boolean_difference(&mut k, block, ball).unwrap();
        part.refresh_cached_topology();
        let sphere_face = bp1::faces(&part, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    part.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Sphere(_))
                )
            })
            .unwrap();
        let angle = |part: &Brep| {
            let Some(SurfaceKind::Sphere(s)) = part
                .face(sphere_face)
                .unwrap()
                .surface
                .as_ref()
                .map(Surface::kind)
            else {
                panic!("a sphere");
            };
            let x = s.base.position().x_axis();
            crate::math::det::atan2(x.y, x.x).rem_euclid(2.0 * crate::math::PI)
        };
        assert!(angle(&part).abs() < 1e-9, "the seam starts along +X");

        let cleared = seams_clear_of_loops(&mut k, &mut part, &[], Clearance::Features).unwrap();
        assert_eq!(cleared.turned.len(), 1);
        assert!(cleared.not_cleared.is_empty(), "{:?}", cleared.not_cleared);
        let want = 0.5 * crate::math::PI; // 90°
        assert!(
            (angle(&part) - want).abs() < 1e-3,
            "turned seam angle {} vs {want}",
            angle(&part)
        );

        let not_restored = seams_back(&mut k, &mut part, &cleared.turned).unwrap();
        assert!(not_restored.is_empty(), "{not_restored:?}");
        assert!(
            angle(&part).abs() < 1e-9,
            "the seam is back along +X: {}",
            angle(&part)
        );
    }
}
