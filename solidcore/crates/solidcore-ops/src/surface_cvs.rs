//! A sheet's control net: read, its control points moved, and the surface rebuilt to new degrees
//! and spans with the kernel's certified bound of how far it moved. The sheet is a record of one
//! untrimmed face on a B-spline surface (its face the whole of the surface's natural box, as
//! `surface::boundary` and `surface::ruled` make it), or one the kernel makes such a sheet
//! ([`editable`]: a plane, a cylinder, a cone, a sphere, a torus); the geometry is the kernel's,
//! and so is which control points are one point and move together (a closed surface's seam, a
//! pole). Ops checks the record and converts.

use cad_geom::loop_flatten::within;
use solidcore::eval::pcurve::near_side;
use solidcore::kernel::Kernel;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::crv_basic::Boundary;
use solidcore::nurbs::geom::Rectangle;
use solidcore::nurbs::knots::is_periodic;
use solidcore::nurbs::math::{CPoint, NOW};
use solidcore::nurbs::net_check::check_net;
pub use solidcore::nurbs::net_check::{
    CreaseRun, GapLaw, GapOutlier, GapTrend, NearPair, NetFindings, RunGap,
};
pub use solidcore::nurbs::srf_basic::Direction;
use solidcore::nurbs::srf_basic::{
    falloff_weight as kernel_falloff, FalloffShape, Surface as NurbSurface,
};
use solidcore::nurbs::srf_deviation::{
    certified_distance, certified_distance_in, certified_rational_distance_in,
};
use solidcore::nurbs::srf_match::{match_boundary, match_plane as kernel_match_plane};
pub use solidcore::nurbs::srf_match::{MatchOrder, MatchRows, SeamBounds};
use solidcore::nurbs::srf_rebuild::{refit, refit_budget, refit_certificate};
pub use solidcore::nurbs::srf_seam::SeamMismatch;
use solidcore::nurbs::srf_seam::{seam_twins, Seam};
use solidcore::nurbs::srf_tool::p3::remove_all_knots;
use solidcore::SolidError;
use solidcore::Vec3;
use solidcore_record::brep::{
    knot_domain, Brep, Curve, Curve2, Edge, Face, Loop, Natural, OrientedEdge, Shared, Shell,
    Surface, MAX_SPLINE_DEGREE,
};

use std::borrow::Cow;
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use solidcore::topology::brep::sheet::editable_sheet;
use solidcore::topology::face::p1::calculate_uv_domain_from_uv_trim_curves;

use crate::body::Body;
use crate::curve_gap::GapFace;
use crate::error::status;
use crate::session::with_body;
use crate::session::{read_body, run};
use crate::surface::{record, sheet_starting};
use crate::sweep::coord_ok;
use crate::{Error, Result};
use solidcore::surface::side::BoxSide;

mod convert;
mod edit;
mod field;
pub mod relief;
pub use convert::{convert_faces, convert_faces_unchecked, ConvertRefusal, FaceConverted};
pub use edit::{
    edit_faces, edit_faces_with, EdgeEdited, EdgeKind, EditLimits, EditRefusal, EditReport,
    FaceEdited, FaceMake, FaceRebuild, KnotTimes, Make, NetShape, EDIT_MAX_SAMPLES,
    KNOT_MAX_POINTS,
};
pub use field::{field_face, field_of_moves, field_plus, offset_field, soft_points};
pub use solidcore::nurbs::offset_field::{Lock as FieldLock, Locks as FieldLocks, OffsetField};

/// The most sample points a rebuild fits (rows times columns).
pub const REBUILD_MAX_SAMPLES: usize = 1 << 20;

/// A sheet's control net: `rows` points along u by `cols` along v, `points[i * cols + j]` the
/// point of the i-th u index and the j-th v index; with the knots and degrees that place the
/// surface on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    /// Control points along u.
    pub rows: usize,
    /// Control points along v.
    pub cols: usize,
    /// The points, row by row (u index major), Euclidean.
    pub points: Vec<[f64; 3]>,
    /// Each point's weight, in the order of `points`; empty for a non-rational surface. Edits
    /// keep them.
    pub weights: Vec<f64>,
    /// The points that are one point and move together, `(u index, v index)` (the kernel's
    /// `net_ties`): a closed surface's seam twins, a pole's row. An edit of any member moves
    /// all of its group.
    pub ties: Vec<Vec<(usize, usize)>>,
    /// The degrees along u and v.
    pub degree: [usize; 2],
    /// The knot vectors along u and v, each `count + degree + 1` long.
    pub knots: [Vec<f64>; 2],
    /// Whether each knot vector is clamped: its first and last `degree + 1` knots each one
    /// value, so the net's first and last lines that way are the surface's boundary curves.
    pub clamped: [bool; 2],
    /// Whether each knot vector is a periodic one (the kernel's `is_periodic`: unclamped, its
    /// knots one period apart at both ends).
    pub periodic: [bool; 2],
    /// The surface's natural parameter box, `[[u0, u1], [v0, v1]]`: `[knots[degree],
    /// knots[count]]` each way.
    pub domain: [[f64; 2]; 2],
}

/// `sheet` ready for a control-net edit: a one-face sheet on a spline surface as it is,
/// borrowed (so a spline sheet's edits are exactly what they were); any other one-face sheet as
/// the kernel makes it a sheet with a net (`editable_sheet`, which decides by the surface's
/// kind: a plane as the Coons spline of its edges, an analytic face as its exact NURBS form, its
/// whole box the face). A record of other than one face is borrowed, for the edits to refuse.
///
/// # Errors
/// [`Error::Record`] for a record the kernel refuses; the kernel's refusal of the rebuild
/// ([`Error::Unsupported`]: holes, other than three or four edges, a folding outline, a face that
/// is not its surface's whole box, a kind with no exact NURBS form) by its status.
pub(crate) fn editable(sheet: &Brep) -> Result<Cow<'_, Brep>> {
    let [face] = sheet.faces.as_slice() else {
        return Ok(Cow::Borrowed(sheet));
    };
    let spline = matches!(
        face.surface,
        Surface::Spline { .. } | Surface::RationalSpline { .. }
    );
    if spline && face.nurbs.is_none() {
        return Ok(Cow::Borrowed(sheet));
    }
    let (body, _) = Body::from_record(sheet, true)?;
    let rebuilt = read_body("surface_cvs::editable", &body, |k, b| {
        let Some(&f) = b.face_list().first() else {
            return Ok(Err(Error::Argument));
        };
        Ok(editable_sheet(k, b, f).map_err(status))
    })??;
    match rebuilt {
        Some(b) => Ok(Cow::Owned(Body::new(b).to_record()?.0)),
        None => Ok(Cow::Borrowed(sheet)),
    }
}

/// The side of `sheet`'s box its one face's loop starts on (the kernel's `first_side`), so an
/// edit makes its sheet again listing the edges in its order: an edit changes no topology, and a
/// client names an edge by its index in the record. `None` for a record of other than one face.
///
/// # Errors
/// [`Error::Record`] for a record the kernel refuses; the kernel's error.
fn first_side(sheet: &Brep) -> Result<Option<BoxSide>> {
    if sheet.faces.len() != 1 {
        return Ok(None);
    }
    let (body, _) = Body::from_record(sheet, true)?;
    with_body("surface_cvs::first_side", &body, |k, b| {
        let Some(&f) = b.face_list().first() else {
            return Ok(None);
        };
        solidcore::topology::brep::sheet::first_side(k, b, f)
    })
}

/// The control net of `sheet`'s surface (a planar or analytic sheet's after [`editable`]): its
/// Euclidean points, their weights and the points tied together.
///
/// # Errors
/// [`Error::Argument`] for a record that is not one face on a B-spline surface, or whose net
/// is not rectangular; [`Error::Unsupported`] for a trimmed face (see [`untrimmed`]); the
/// kernel's status for a record tolerance it refuses.
pub fn control_net(sheet: &Brep) -> Result<Net> {
    let sheet = editable(sheet)?;
    let ((u, v), net) = untrimmed(&sheet)?;
    net_of(&kernel_surface(u, v, net)?, sheet.tolerance)
}

/// The [`Net`] of the kernel's surface `surface`, its ties within `tol` (the record's).
fn net_of(surface: &NurbSurface, tol: f64) -> Result<Net> {
    let s = BSplineSurface::from_gw_nurb(surface);
    let net = s.control_point_net().map_err(status)?;
    let ties = s.net_ties(tol).map_err(status)?;
    if net.u_count == 0 || net.v_count == 0 {
        return Err(Error::Argument);
    }
    let (p, q) = surface.degrees();
    let (u, v) = (surface.u_knots(), surface.v_knots());
    let range = |knots: &[f64], count: usize| match knot_domain(knots, count) {
        Natural::Range(a, b) => Ok([a, b]),
        Natural::Periodic => Err(Error::Argument),
    };
    Ok(Net {
        rows: net.u_count,
        cols: net.v_count,
        points: net.points.iter().map(|p| [p.x, p.y, p.z]).collect(),
        weights: net.weights,
        ties,
        degree: [p, q],
        knots: [u.to_vec(), v.to_vec()],
        clamped: [clamped(u, p), clamped(v, q)],
        periodic: [is_periodic(u, p), is_periodic(v, q)],
        domain: [range(u, net.u_count)?, range(v, net.v_count)?],
    })
}

/// A face's control net as it is read for display ([`face_surface_net`]): the net of the
/// B-spline surface the face lies on, whole, however the face is trimmed on it.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceNet {
    /// The surface's net, knots and degrees, its ties within the record's tolerance.
    pub net: Net,
    /// Whether the surface is rational (`Surface::RationalSpline`): then [`Net::weights`]
    /// holds a weight for each point.
    pub rational: bool,
    /// Whether the face is less than its surface's whole natural box (another domain, holes,
    /// or a boundary off the box's sides by more than a fit's accuracy, as [`untrimmed`]
    /// decides): a net edit ([`move_face_cvs`]) refuses it, though its net reads.
    pub trimmed: bool,
    /// Whether the face's normal in its shell is its surface's natural normal (`∂S/∂u ×
    /// ∂S/∂v`): the first shell use's `forward`; `None` for a face no shell uses.
    pub same_sense: Option<bool>,
}

/// Why a face's control net is not read ([`face_surface_net`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetRefusal {
    /// The face is past the record's list of `faces`.
    NoFace {
        /// The face asked for.
        face: usize,
        /// How many faces the record has.
        faces: usize,
    },
    /// The face's geometry is not a B-spline surface of its own: a plane, an analytic surface
    /// (with its NURBS form or without), a blend or sweep by its definition. `kind` names the
    /// surface as the record does (`plane`, `cylinder`, `blend`, ...).
    NotSpline {
        /// The record's kind of surface.
        kind: &'static str,
    },
    /// The net has more points than the caller takes.
    TooLarge {
        /// The net's points, rows times columns.
        count: usize,
        /// The most the caller takes.
        max: usize,
    },
    /// The record's knots or points do not make a surface the kernel reads (knots that do not
    /// fit the net, an empty net, a tolerance it refuses).
    Unreadable,
    /// The face is trimmed on its surface ([`FaceNet::trimmed`]): a net edit takes untrimmed
    /// faces only ([`FaceNet::edit_refusal`]).
    Trimmed,
    /// A knot vector is periodic ([`Net::periodic`]): a net edit takes clamped nets only.
    Periodic,
    /// A knot vector is not clamped ([`Net::clamped`]), so the net's outer lines are not the
    /// surface's boundary curves: a net edit takes clamped nets only.
    Unclamped,
}

impl FaceNet {
    /// Why a net edit ([`move_face_cvs`], [`move_face_net`]) does not take this face as it is,
    /// or `None` when it does: a trimmed face, then periodic knots, then unclamped ones.
    #[must_use]
    pub fn edit_refusal(&self) -> Option<NetRefusal> {
        if self.trimmed {
            Some(NetRefusal::Trimmed)
        } else if self.net.periodic.contains(&true) {
            Some(NetRefusal::Periodic)
        } else if self.net.clamped.contains(&false) {
            Some(NetRefusal::Unclamped)
        } else {
            None
        }
    }
}

/// The name a record gives `surface`'s kind, for [`NetRefusal::NotSpline`].
fn surface_kind(surface: &Surface) -> &'static str {
    match surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => "plane",
        Surface::Cylinder { .. } => "cylinder",
        Surface::Cone { .. } => "cone",
        Surface::Sphere { .. } => "sphere",
        Surface::Torus { .. } => "torus",
        Surface::BallPatch { .. } => "ball_patch",
        Surface::Spline { .. } => "spline",
        Surface::RationalSpline { .. } => "rational_spline",
        Surface::PlacedRevolution { .. } => "revolution",
        Surface::Blend { .. } => "blend",
        Surface::Sweep { .. } => "sweep",
    }
}

/// The control net of the B-spline surface face `face` of the body record `body` lies on, for a
/// client to draw: its points, weights, knots, degrees and own ties ([`Net`]), whether the face
/// is trimmed on it and which way the face faces. A trimmed face reads too: the net is its
/// whole surface's (an edit of it is [`move_face_cvs`]'s, which takes untrimmed faces only). A
/// face on another surface is refused by its kind, not converted as [`face_net`] converts it:
/// its exact NURBS form is the kernel's working form, not a net the face was modelled with. At
/// most `max_points` points are read.
///
/// # Errors
/// [`NetRefusal`]: a face past the list, one not on a B-spline surface of its own, a net of more
/// than `max_points` points, or a surface the kernel does not read.
pub fn face_surface_net(
    body: &Brep,
    face: usize,
    max_points: usize,
) -> std::result::Result<FaceNet, NetRefusal> {
    face_spline(body, face, max_points).map(|(read, _)| read)
}

/// The control net Edit Face moves on face `face` of `body` ([`field::field_of_moves`]): a
/// B-spline face's own, as [`face_surface_net`] reads it, or an analytic face's (a plane,
/// cylinder, cone, sphere or torus) exact NURBS form over the face, as [`face_net`] converts it,
/// which the edit then keeps. Edit Face is asked for by the user: the kernel never converts a face
/// on its own. An analytic face's net has no sense of its own to the face (`same_sense` `None`).
/// At most `max_points` points are read.
///
/// # Errors
/// As [`face_surface_net`]; an analytic face with no exact NURBS form over it (a face with
/// holes, a blend or sweep by its definition) as [`NetRefusal::NotSpline`] by its kind.
pub fn face_edit_net(
    body: &Brep,
    face: usize,
    max_points: usize,
) -> std::result::Result<FaceNet, NetRefusal> {
    match face_surface_net(body, face, max_points) {
        Err(NetRefusal::NotSpline { kind }) => {
            let sheet = face_sheet(body, face).map_err(|_| NetRefusal::NotSpline { kind })?;
            let mut read = face_surface_net(&sheet, 0, max_points)?;
            read.same_sense = None;
            Ok(read)
        }
        read => read,
    }
}

/// The face record `face` of `body` and the knots and net of the B-spline surface of its own it
/// lies on, refused as [`face_surface_net`] refuses.
#[allow(clippy::type_complexity)]
fn face_record_net(
    body: &Brep,
    face: usize,
) -> std::result::Result<(&Face, &[f64], &[f64], RecordNet<'_>), NetRefusal> {
    let f = body.faces.get(face).ok_or(NetRefusal::NoFace {
        face,
        faces: body.faces.len(),
    })?;
    match (&f.surface, &f.nurbs) {
        (
            Surface::Spline {
                u_knots,
                v_knots,
                points,
            },
            None,
        ) => Ok((f, u_knots, v_knots, RecordNet::Plain(points))),
        (
            Surface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            },
            None,
        ) => Ok((f, u_knots, v_knots, RecordNet::Rational(homogeneous))),
        (s, _) => Err(NetRefusal::NotSpline {
            kind: surface_kind(s),
        }),
    }
}

/// [`face_surface_net`]'s net, with the kernel's surface it was read from.
fn face_spline(
    body: &Brep,
    face: usize,
    max_points: usize,
) -> std::result::Result<(FaceNet, NurbSurface), NetRefusal> {
    let (f, u, v, net) = face_record_net(body, face)?;
    let count = net
        .rows()
        .checked_mul(net.cols())
        .ok_or(NetRefusal::TooLarge {
            count: usize::MAX,
            max: max_points,
        })?;
    if count > max_points {
        return Err(NetRefusal::TooLarge {
            count,
            max: max_points,
        });
    }
    let rational = net.is_rational();
    let surface = kernel_surface(u, v, net).map_err(|_| NetRefusal::Unreadable)?;
    let read = net_of(&surface, body.tolerance).map_err(|_| NetRefusal::Unreadable)?;
    let trimmed = match untrimmed_face(f) {
        Ok(_) => false,
        Err(Error::Unsupported(_)) => true,
        Err(_) => return Err(NetRefusal::Unreadable),
    };
    let same_sense = body.shells.iter().find_map(|s| match s {
        Shell::Faces { faces, .. } => faces
            .iter()
            .find(|u| usize::try_from(u.face).is_ok_and(|i| i == face))
            .map(|u| u.forward),
        _ => None,
    });
    Ok((
        FaceNet {
            net: read,
            rational,
            trimmed,
            same_sense,
        },
        surface,
    ))
}

/// Why a net's knots were not checked for removal ([`KnotCheck::Skipped`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnotSkip {
    /// The surface is rational: the kernel's certified bound takes polynomial surfaces only.
    Rational,
    /// A knot vector is not clamped (or is periodic): the certified bound takes clamped ones.
    Unclamped,
    /// The tolerance is not a positive number.
    Tolerance,
    /// The kernel's removal went past the tolerance once its rounding was counted (its certified
    /// bound is larger than the tolerance), so no removal is claimed.
    PastTolerance,
    /// The kernel refused the removal or the bound.
    Failed,
}

/// A knot value removed from a knot vector, and how many times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RemovedKnot {
    /// The knot's value.
    pub value: f64,
    /// How many times it is removed (at most its multiplicity).
    pub times: usize,
}

/// Which knots of a net can be removed within a tolerance ([`face_net_check`]).
#[derive(Clone, Debug, PartialEq)]
pub enum KnotCheck {
    /// The kernel removes these knots (u, then v) and the surface stays within `bound` of
    /// itself everywhere.
    Removable {
        /// The knots removed from the u and the v knot vector.
        removed: [Vec<RemovedKnot>; 2],
        /// The control points along u and v after the removal.
        count: [usize; 2],
        /// The kernel's certified bound of how far the reduced surface is from the surface at
        /// any parameter ([`certified_distance`]), within the tolerance.
        bound: f64,
    },
    /// No knot can be removed within the tolerance.
    NoneRemovable,
    /// The knots were not checked, and why.
    Skipped(KnotSkip),
}

/// The findings on a face's control net ([`face_net_check`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NetCheck {
    /// The net, as [`face_surface_net`] reads it.
    pub net: FaceNet,
    /// The kernel's findings on the net: nearly coincident points and uneven crease runs.
    pub findings: NetFindings,
    /// The knots that can be removed within the tolerance.
    pub knots: KnotCheck,
}

/// The knots of `before` that `after` (the same vector with knots removed) no longer holds as
/// often, each value once, ascending.
fn removed_knots(before: &[f64], after: &[f64]) -> Vec<RemovedKnot> {
    let count = |knots: &[f64], k: f64| knots.iter().filter(|&&x| x == k).count();
    let mut out: Vec<RemovedKnot> = Vec::new();
    for &k in before {
        if out.last().is_some_and(|r| r.value == k) {
            continue;
        }
        let times = count(before, k).saturating_sub(count(after, k));
        if times > 0 {
            out.push(RemovedKnot { value: k, times });
        }
    }
    out
}

/// Which knots of `s` can be removed within `tol`: the kernel removes every knot it can, the
/// smallest error first ([`remove_all_knots`], with its own running bound), then certifies how
/// far the reduced surface is from `s` ([`certified_distance`]); the removal is claimed only
/// when that bound is within `tol`.
fn knot_check(s: &NurbSurface, rational: bool, clamped: [bool; 2], tol: f64) -> KnotCheck {
    if !(tol.is_finite() && tol > 0.0) {
        return KnotCheck::Skipped(KnotSkip::Tolerance);
    }
    if rational {
        return KnotCheck::Skipped(KnotSkip::Rational);
    }
    if clamped.contains(&false) {
        return KnotCheck::Skipped(KnotSkip::Unclamped);
    }
    let Ok(reduced) = remove_all_knots(s, tol, Direction::UV) else {
        return KnotCheck::Skipped(KnotSkip::Failed);
    };
    let dims = |x: &NurbSurface| [x.n().saturating_add(1), x.m().saturating_add(1)];
    let count = dims(&reduced);
    if count == dims(s) {
        return KnotCheck::NoneRemovable;
    }
    let Ok(bound) = certified_distance(s, &reduced) else {
        return KnotCheck::Skipped(KnotSkip::Failed);
    };
    if bound.is_nan() || bound > tol {
        return KnotCheck::Skipped(KnotSkip::PastTolerance);
    }
    KnotCheck::Removable {
        removed: [
            removed_knots(s.u_knots(), reduced.u_knots()),
            removed_knots(s.v_knots(), reduced.v_knots()),
        ],
        count,
        bound,
    }
}

/// The findings on the control net of the B-spline surface face `face` of `body` lies on, for a
/// client's hints: the kernel's nearly coincident points and uneven crease runs
/// ([`check_net`], the net's ties and the record's tolerance telling which points are one), and
/// the knots the kernel removes within `tol` with its certified bound ([`knot_check`]). The net
/// is read as [`face_surface_net`] reads it (a trimmed face's whole surface), at most
/// `max_points` points. Read-only.
///
/// # Errors
/// As [`face_surface_net`]; [`NetRefusal::Unreadable`] for a net the kernel's check refuses.
pub fn face_net_check(
    body: &Brep,
    face: usize,
    max_points: usize,
    tol: f64,
) -> std::result::Result<NetCheck, NetRefusal> {
    let (net, surface) = face_spline(body, face, max_points)?;
    let findings =
        check_net(&surface, &net.net.ties, body.tolerance).map_err(|_| NetRefusal::Unreadable)?;
    let knots = knot_check(&surface, net.rational, net.net.clamped, tol);
    Ok(NetCheck {
        net,
        findings,
        knots,
    })
}

/// The points tied to `p` in `ties` (its group), or `p` alone.
fn tied(ties: &[Vec<(usize, usize)>], p: (usize, usize)) -> Vec<(usize, usize)> {
    ties.iter()
        .find(|g| g.contains(&p))
        .cloned()
        .unwrap_or_else(|| vec![p])
}

/// `sheet` with the control points `moves` names moved: `((i, j), to)` puts the point of the
/// i-th u index and j-th v index at `to`, its weight kept, and every point tied to it
/// ([`Net::ties`]) there too, so a closed surface stays closed and a pole a point (a later move
/// of one point wins). The knots, degrees and weights are kept; the result is a new one-face
/// sheet on the moved surface, its whole box.
///
/// # Errors
/// As [`control_net`]; [`Error::Argument`] for an index past the net or a point not finite or
/// past the coordinate bound; the kernel's status otherwise.
pub fn move_cvs(sheet: &Brep, moves: &[((usize, usize), [f64; 3])]) -> Result<Brep> {
    let sheet = editable(sheet)?;
    let first = first_side(&sheet)?;
    let ((u, v), net) = untrimmed(&sheet)?;
    let mut surface = kernel_surface(u, v, net)?;
    let ties = net_of(&surface, sheet.tolerance)?.ties;
    for &((i, j), to) in moves {
        if !coord_ok(&to) {
            return Err(Error::Argument);
        }
        for (a, b) in tied(&ties, (i, j)) {
            let c = surface.cpt_mut(a, b).map_err(|_| Error::Argument)?;
            *c = CPoint::weighted(Vec3::new(to[0], to[1], to[2]), c.w);
        }
    }
    record(run("surface_cvs::move_cvs", |k| {
        sheet_starting(k, BSplineSurface::from_gw_nurb(&surface), first)
    }))
}

/// Face `face` of the body record `body` as a one-face sheet with a control net, as
/// [`editable`] makes a sheet of a one-face record: an analytic or planar face through the
/// kernel's `editable_sheet` (its exact NURBS form over its whole box, a plane's Coons spline),
/// a face on a B-spline surface as the sheet on that surface's whole box (refused, as
/// [`untrimmed`] refuses, where the face is not that box).
///
/// # Errors
/// [`Error::Argument`] for a face past the record's list; [`Error::Record`] for a record the
/// kernel refuses; [`Error::Unsupported`] for a face that is not its surface's whole box or has
/// no exact NURBS form; the kernel's status.
fn face_sheet(body: &Brep, face: usize) -> Result<Brep> {
    if body.faces.get(face).is_none() {
        return Err(Error::Argument);
    }
    let (kb, order) = Body::from_record(body, true)?;
    face_sheet_of(body, &kb, &order, face)
}

/// [`face_sheet`] of the record `body` that the kernel holds already as `kb` (its faces by
/// `order`): the one place a face's editable net is made, for the net edits and for
/// [`convert_faces`], which puts a planar face on it.
///
/// # Errors
/// As [`face_sheet`].
fn face_sheet_of(body: &Brep, kb: &Body, order: &crate::Order, face: usize) -> Result<Brep> {
    let rf = body.faces.get(face).ok_or(Error::Argument)?;
    let f = crate::order::face(order, face)?;
    let sheet = read_body("surface_cvs::face_sheet", kb, |k, b| {
        Ok(editable_sheet(k, b, f).map_err(status))
    })??;
    if let Some(s) = sheet {
        return Ok(Body::new(s).to_record()?.0);
    }
    // a face on a B-spline surface: the sheet on its surface, when the face is its whole box
    let ((u, v), net) = untrimmed_face(rf)?;
    let surface = kernel_surface(u, v, net)?;
    record(run("surface_cvs::face_sheet", |k| {
        sheet_starting(k, BSplineSurface::from_gw_nurb(&surface), None)
    }))
}

/// The control net of face `face` of the body record `body`, as a sheet of it has it
/// ([`face_sheet`]): the net [`move_face_cvs`] moves, its ties included.
///
/// # Errors
/// As [`face_sheet`] and [`control_net`].
pub fn face_net(body: &Brep, face: usize) -> Result<Net> {
    control_net(&face_sheet(body, face)?)
}

/// The side of the parameter box `domain` a pcurve lies on: its control points all on
/// `u = umin` (left), `u = umax` (right), `v = vmin` (bottom) or `v = vmax` (top); `None` for a
/// pcurve off the sides (or a rational one).
fn side_in(domain: [[f64; 2]; 2], pcurve: &Curve2) -> Option<Boundary> {
    let Curve2::Spline { points: uv, .. } = pcurve else {
        return None;
    };
    let [[u0, u1], [v0, v1]] = domain;
    let on = |k: usize, at: f64| uv.iter().all(|p| p.get(k) == Some(&at));
    if on(0, u0) {
        Some(Boundary::Left)
    } else if on(0, u1) {
        Some(Boundary::Right)
    } else if on(1, v0) {
        Some(Boundary::Bottom)
    } else if on(1, v1) {
        Some(Boundary::Top)
    } else {
        None
    }
}

/// The side of `face`'s box `pcurve` lies on: exactly ([`side_in`]), or, on a polynomial spline
/// face, to a fit's accuracy ([`near_side`]). An edge fitted on its own, as an offset sheet's
/// boundary is, lies that far off its surface's side, which is no trim.
fn face_side(face: &Face, pcurve: &Curve2) -> Option<Boundary> {
    side_in(face.domain, pcurve).or_else(|| {
        if face.nurbs.is_some() || !matches!(face.surface, Surface::Spline { .. }) {
            return None;
        }
        let surface = solidcore_convert::surface(&face.surface).ok()?;
        Some(
            match near_side(&surface, &solidcore_convert::curve2(pcurve))? {
                BoxSide::UMin => Boundary::Left,
                BoxSide::UMax => Boundary::Right,
                BoxSide::VMin => Boundary::Bottom,
                BoxSide::VMax => Boundary::Top,
            },
        )
    })
}

/// The one edge loop of `face` with each use's side of the face's box ([`face_side`]).
///
/// # Errors
/// [`Error::Unsupported`] for a face with holes or a use off its box's sides.
fn sided_loop(face: &Face) -> Result<Vec<(&OrientedEdge, Boundary)>> {
    let [Loop::Edges { edges }] = face.loops.as_slice() else {
        return Err(Error::Unsupported("a face with holes"));
    };
    edges
        .iter()
        .map(|e| {
            face_side(face, &e.pcurve)
                .map(|s| (e, s))
                .ok_or(Error::Unsupported("a trimmed face"))
        })
        .collect()
}

/// The one edge loop of `face` with each use's side of the box of `sheet`, the face's one-face
/// sheet ([`face_sheet`], or that sheet moved: it lists its edges in the same order). A planar
/// face's sheet is the Coons spline of its edges, on parameters of its own, and lists its edges in
/// the face's order (the kernel's `editable_sheet`): each use takes the side of the sheet's use at
/// its place in the loop. Any other face's sheet is on the face's own surface's parameters
/// (its exact NURBS form, or the spline itself), so each use keeps its own side ([`sided_loop`]).
/// With `in_order` ([`Edit::in_loop_order`]) the sheet is on parameters of its own, its edges in the
/// face's order, whatever the face lies on.
///
/// # Errors
/// As [`sided_loop`]; [`Error::Unsupported`] for a planar face whose loop and its sheet's differ
/// in length.
fn sheet_sided_loop<'a>(
    face: &'a Face,
    sheet: &Face,
    in_order: bool,
) -> Result<Vec<(&'a OrientedEdge, Boundary)>> {
    if !in_order && !planar(face) {
        return sided_loop(face);
    }
    let [Loop::Edges { edges }] = face.loops.as_slice() else {
        return Err(Error::Unsupported("a face with holes"));
    };
    let on_sheet = sided_loop(sheet)?;
    if on_sheet.len() != edges.len() {
        return Err(Error::Unsupported(
            "the moved face's sides differ from the face's",
        ));
    }
    Ok(edges
        .iter()
        .zip(on_sheet)
        .map(|(e, (_, s))| (e, s))
        .collect())
}

/// Whether `pcurve`, on the side `side` of its face's box, runs up that side (towards the
/// larger parameter); `None` for a pcurve that is no spline or runs nowhere along it.
fn rises(pcurve: &Curve2, side: Boundary) -> Option<bool> {
    let Curve2::Spline { points, .. } = pcurve else {
        return None;
    };
    let k = match side {
        Boundary::Left | Boundary::Right => 1,
        Boundary::Bottom | Boundary::Top => 0,
    };
    let (a, b) = (points.first()?.get(k)?, points.last()?.get(k)?);
    if a < b {
        Some(true)
    } else if a > b {
        Some(false)
    } else {
        None
    }
}

/// Whether each use of `face`'s loop, in the order [`sheet_sided_loop`] lists them, ends at the
/// larger parameter of the side it runs along, as the loop runs; `None` where its pcurve does not
/// say ([`rises`]). Read off the loop the side is read off: the face's own, or its sheet's.
///
/// # Errors
/// As [`sided_loop`].
fn uses_end_high(face: &Face, sheet: &Face, in_order: bool) -> Result<Vec<Option<bool>>> {
    let read = if in_order || planar(face) {
        sheet
    } else {
        face
    };
    Ok(sided_loop(read)?
        .into_iter()
        // a pcurve runs as its edge does, whichever way the loop runs along it
        .map(|(u, side)| rises(&u.pcurve, side).map(|up| up == u.forward))
        .collect())
}

/// Whether control point `(i, j)` of a `rows` by `cols` net lies on the box side `side`'s
/// boundary row (the row its side's edge is the curve of).
fn on_side(side: Boundary, (i, j): (usize, usize), rows: usize, cols: usize) -> bool {
    match side {
        Boundary::Left => i == 0,
        Boundary::Right => i + 1 == rows,
        Boundary::Bottom => j == 0,
        Boundary::Top => j + 1 == cols,
    }
}

/// One control point of a body: its face's record index and its `(row, column)` (u index, v
/// index) in that face's net ([`face_net`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FacePoint {
    /// The face's record index.
    pub face: usize,
    /// The point's u index.
    pub row: usize,
    /// The point's v index.
    pub column: usize,
}

/// An edge two faces on B-spline surfaces share ([`tied_points`]), with the control points along
/// it that are one point.
#[derive(Clone, Debug, PartialEq)]
pub struct TiedEdge {
    /// The edge's record index.
    pub edge: usize,
    /// Its two faces' record indices, in the order of the edge's uses.
    pub faces: [usize; 2],
    /// Each point of the first face's row along the edge with its twin on the second face's, in
    /// the order of the first face's row; or why the two rows are not one curve's control
    /// polygon (the kernel's [`SeamMismatch`]), so an edit of a point on the edge is refused.
    pub ties: std::result::Result<Vec<[FacePoint; 2]>, SeamMismatch>,
}

/// A face of a body as a net edit reads it: its surface (its net's) and the side of its box each
/// edge it uses runs along, by record edge index.
struct NetFace {
    surface: NurbSurface,
    sides: Vec<(usize, Boundary)>,
}

impl NetFace {
    /// The net's rows (u indices) and columns (v indices).
    fn dims(&self) -> (usize, usize) {
        (
            self.surface.n().saturating_add(1),
            self.surface.m().saturating_add(1),
        )
    }

    /// The side of the face's box edge `edge` runs along.
    fn side(&self, edge: usize) -> Option<Boundary> {
        self.sides
            .iter()
            .find(|&&(e, _)| e == edge)
            .map(|&(_, s)| s)
    }
}

/// The record edge index of each use of a loop with the side of its box it runs along
/// ([`sided_loop`], [`sheet_sided_loop`]).
///
/// # Errors
/// [`Error::Argument`] for an edge index past `usize`.
fn edge_sides(sided: Vec<(&OrientedEdge, Boundary)>) -> Result<Vec<(usize, Boundary)>> {
    sided
        .into_iter()
        .map(|(u, s)| Ok((usize::try_from(u.edge).map_err(|_| Error::Argument)?, s)))
        .collect()
}

/// Face `face` of `body` as a [`NetFace`] when it is on a B-spline surface and untrimmed (as
/// [`untrimmed`] decides: its surface's whole box); `None` for a face on another surface or a
/// trimmed one, which has no net to tie.
///
/// # Errors
/// [`Error::Argument`] for a face past the record's list or knots that do not fit its net.
fn spline_face(body: &Brep, face: usize) -> Result<Option<NetFace>> {
    let f = body.faces.get(face).ok_or(Error::Argument)?;
    let spline = matches!(
        f.surface,
        Surface::Spline { .. } | Surface::RationalSpline { .. }
    ) && f.nurbs.is_none();
    if !spline {
        return Ok(None);
    }
    let ((u, v), net) = match untrimmed_face(f) {
        Ok(found) => found,
        Err(Error::Unsupported(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(Some(NetFace {
        surface: kernel_surface(u, v, net)?,
        sides: edge_sides(sided_loop(f)?)?,
    }))
}

/// Every face of `body` that is a [`NetFace`], by record index.
///
/// # Errors
/// As [`spline_face`].
fn net_faces(body: &Brep) -> Result<BTreeMap<usize, NetFace>> {
    let mut faces = BTreeMap::new();
    for face in 0..body.faces.len() {
        if let Some(f) = spline_face(body, face)? {
            faces.insert(face, f);
        }
    }
    Ok(faces)
}

/// An edge two net faces share: its record index, its faces (in the order of its uses) and the
/// kernel's twins of their rows along it.
struct SeamEdge {
    edge: usize,
    faces: [usize; 2],
    seam: Seam,
}

/// The edges of `body` used once each by two different faces of `faces`, with the kernel's
/// twins of the two faces' rows along each ([`seam_twins`]) within the edge's tolerance (the
/// body's, or the larger one the sewing gave the edge).
///
/// # Errors
/// [`Error::Argument`] for a face index past `usize`; the kernel's status.
fn seam_edges(body: &Brep, faces: &BTreeMap<usize, NetFace>) -> Result<Vec<SeamEdge>> {
    let mut seams = Vec::new();
    for (edge, e) in body.edges.iter().enumerate() {
        let [a, b] = e.uses.as_slice() else {
            continue;
        };
        let fa = usize::try_from(a.face).map_err(|_| Error::Argument)?;
        let fb = usize::try_from(b.face).map_err(|_| Error::Argument)?;
        if fa == fb {
            continue;
        }
        let (Some(na), Some(nb)) = (faces.get(&fa), faces.get(&fb)) else {
            continue;
        };
        let (Some(sa), Some(sb)) = (na.side(edge), nb.side(edge)) else {
            continue;
        };
        let tol = body.tolerance.max(e.tolerance);
        let seam = seam_twins(&na.surface, sa, &nb.surface, sb, tol).map_err(status)?;
        seams.push(SeamEdge {
            edge,
            faces: [fa, fb],
            seam,
        });
    }
    Ok(seams)
}

/// The control points of the body record `body` that are one point across its edges: for each
/// edge two untrimmed faces on B-spline surfaces share, each point of the first face's boundary
/// row along it with its twin on the second's ([`TiedEdge`]), as the kernel pairs them
/// ([`seam_twins`]: the rows of one degree, on one knot vector up to the map between their
/// parameters, their points within the edge's tolerance). An edge whose rows are not one curve's
/// is listed with why. A client draws and picks each pair as one point; [`move_face_cvs`] and
/// [`move_face_net`] move them together. A face's own ties (a closed surface's seam, a pole) are
/// its [`Net::ties`].
///
/// # Errors
/// [`Error::Argument`] for knots that do not fit a face's net; the kernel's status.
pub fn tied_points(body: &Brep) -> Result<Vec<TiedEdge>> {
    let faces = net_faces(body)?;
    Ok(seam_edges(body, &faces)?
        .into_iter()
        .map(|s| {
            let [fa, fb] = s.faces;
            let at = |face: usize, (row, column): (usize, usize)| FacePoint { face, row, column };
            TiedEdge {
                edge: s.edge,
                faces: s.faces,
                ties: match s.seam {
                    Seam::Tied(pairs) => Ok(pairs
                        .into_iter()
                        .map(|(a, b)| [at(fa, a), at(fb, b)])
                        .collect()),
                    Seam::Mismatched(why) => Err(why),
                },
            }
        })
        .collect())
}

/// Where control points move, by face (record index), then point (`(row, column)`).
type Moves = BTreeMap<usize, BTreeMap<(usize, usize), [f64; 3]>>;

/// Every control point of `body` tied to one of `seeds` (points of its faces, each with where it
/// moves to), with where it moves: its seed's position. Ties are a face's own ([`Net::ties`])
/// and the twins across each edge two of `faces` share ([`seam_edges`]), followed point to point
/// until none is left. By face, then point.
///
/// # Errors
/// [`Error::SeamMismatch`] naming the edge for a moving point on an edge whose two faces' rows
/// are not one curve's (decided before anything moves); the kernel's status.
fn follow(
    body: &Brep,
    faces: &BTreeMap<usize, NetFace>,
    seeds: Vec<(FacePoint, [f64; 3])>,
) -> Result<Moves> {
    let seams = seam_edges(body, faces)?;
    let mut own: BTreeMap<usize, Vec<Vec<(usize, usize)>>> = BTreeMap::new();
    let mut moved: BTreeMap<FacePoint, [f64; 3]> = BTreeMap::new();
    let mut todo = seeds;
    while let Some((p, to)) = todo.pop() {
        if moved.contains_key(&p) {
            continue;
        }
        moved.insert(p, to);
        let Some(nf) = faces.get(&p.face) else {
            continue;
        };
        let here = (p.row, p.column);
        let group = match own.entry(p.face) {
            Entry::Occupied(t) => tied(t.get(), here),
            Entry::Vacant(slot) => {
                tied(slot.insert(net_of(&nf.surface, body.tolerance)?.ties), here)
            }
        };
        for (row, column) in group {
            todo.push((
                FacePoint {
                    face: p.face,
                    row,
                    column,
                },
                to,
            ));
        }
        let (rows, cols) = nf.dims();
        for s in &seams {
            let [fa, fb] = s.faces;
            let first = fa == p.face;
            if !first && fb != p.face {
                continue;
            }
            if !nf
                .side(s.edge)
                .is_some_and(|side| on_side(side, here, rows, cols))
            {
                continue;
            }
            let pairs = match &s.seam {
                Seam::Tied(pairs) => pairs,
                Seam::Mismatched(why) => {
                    return Err(Error::SeamMismatch {
                        edge: s.edge,
                        why: *why,
                    })
                }
            };
            for &(a, b) in pairs {
                let (mine, (row, column), face) = if first { (a, b, fb) } else { (b, a, fa) };
                if mine == here {
                    todo.push((FacePoint { face, row, column }, to));
                }
            }
        }
    }
    let mut by_face = Moves::new();
    for (p, to) in moved {
        by_face
            .entry(p.face)
            .or_default()
            .insert((p.row, p.column), to);
    }
    Ok(by_face)
}

/// The sides of a `rows` by `cols` net's box whose boundary rows hold one of `points`.
fn sides_holding(points: &[(usize, usize)], rows: usize, cols: usize) -> Vec<Boundary> {
    [
        Boundary::Left,
        Boundary::Right,
        Boundary::Bottom,
        Boundary::Top,
    ]
    .into_iter()
    .filter(|&side| points.iter().any(|&p| on_side(side, p, rows, cols)))
    .collect()
}

/// The body record `body` with face `face`'s control points `moves` moved as [`move_cvs`] moves
/// a sheet's (`((i, j), to)`, the points tied to each moving with it): the face's surface the
/// moved one, every edge on a side whose boundary row moved the moved surface's edge there, and
/// each other face using such an edge given its pcurves again on its own surface. The record's
/// faces, edges and vertices stay where they are and each face's loops keep their uses, so a
/// client's face and edge indices stay valid. The kernel makes the moved surfaces, their edges
/// and every pcurve; ops only puts them into the record.
///
/// A neighbour of a moved edge follows it by its kind:
/// - **On a B-spline surface** (untrimmed, its whole box): the points of its row along the edge
///   that are one with the moved points ([`tied_points`]) move to the same places, and so on
///   across its other edges, so every seam stays shut: the two faces' rows are one curve's
///   before and after, and the edge stays one edge of both. Where the rows are not one curve's
///   (another degree, other knots), the edit is refused naming the edge
///   ([`Error::SeamMismatch`]); nothing is rebuilt to make them so.
/// - **Planar:** it takes the edge while the edge stays in its plane (within the body's
///   tolerance). A line between two planar faces that a moved vertex ends (a box's edge at a
///   corner moved along it) runs on to the vertex.
/// - **On another curved surface:** not rebuilt yet.
///
/// A body that was a closed solid facing out must be one after
/// ([`Body::check_solid_allowing_kinks`]: a kink at a knot of the net, as moving one point of a
/// circle's net makes at its joints, is allowed): a point moved through another face turns the
/// solid inside out there, and that is refused, not returned.
///
/// # Errors
/// As [`face_sheet`] and [`move_cvs`]; [`Error::SeamMismatch`] for a moved point on a seam whose
/// rows are not one curve's; [`Error::Unsupported`] for a moved edge that leaves the plane of a
/// face it bounds, a moved edge on a face that is not planar or a spline face with a net, or a
/// face with holes; [`Error::EdgeLeftBehind`] for an edge a moved vertex ends that cannot follow
/// it; [`Error::NotSolidBecause`] for a closed solid that is no longer one; [`Error::Record`]
/// for a result the kernel refuses; the kernel's status.
pub fn move_face_cvs(
    body: &Brep,
    face: usize,
    moves: &[((usize, usize), [f64; 3])],
) -> Result<Brep> {
    let sheet = face_sheet(body, face)?;
    let net = control_net(&sheet)?;
    let moved = move_cvs(&sheet, moves)?;
    let mut picked: Vec<(usize, usize)> = Vec::new();
    for &(p, _) in moves {
        picked.extend(tied(&net.ties, p));
    }
    follow_and_splice(body, face, &sheet, moved, &picked)
}

/// The body record `body` with face `face`'s picked control points moved by `delta` (and with a
/// `falloff` the points around them by their weight of it), as [`move_net`] moves a sheet's, and
/// the edges and faces about it rebuilt as [`move_face_cvs`] rebuilds them: an edge moves where a
/// point of its boundary row moves by any weight, and a spline neighbour's tied points move with
/// their twins.
///
/// The falloff does not cross a seam yet: a spline neighbour's seam row follows its twins, but
/// its inner rows take no weight of the falloff, so the seam stays shut but its tangency is not
/// kept (a smooth edit up to a seam creases there on the neighbour's side).
///
/// # Errors
/// As [`move_face_cvs`] and [`move_net`].
pub fn move_face_net(
    body: &Brep,
    face: usize,
    picks: &Picks,
    delta: [f64; 3],
    falloff: Option<Falloff>,
) -> Result<Brep> {
    let sheet = face_sheet(body, face)?;
    let net = control_net(&sheet)?;
    let weights = net_weights(net.rows, net.cols, picks, falloff)?;
    let moved = move_net(&sheet, picks, delta, falloff)?;
    let mut picked: Vec<(usize, usize)> = Vec::new();
    for i in 0..net.rows {
        for j in 0..net.cols {
            let w = i
                .checked_mul(net.cols)
                .and_then(|r| r.checked_add(j))
                .and_then(|n| weights.get(n));
            if w.is_some_and(|&w| w > 0.0) {
                picked.extend(tied(&net.ties, (i, j)));
            }
        }
    }
    follow_and_splice(body, face, &sheet, moved, &picked)
}

/// One face's part of an edit: the face, its one-face sheet moved, the sides of its box whose
/// edges the moved sheet gives, the corner points of its net that moved, the net's rows and
/// columns, and whether the sheet is on parameters of its own, its edges in the face's order
/// ([`sheet_sided_loop`]).
struct Edit {
    face: usize,
    moved: Brep,
    changed: Vec<Boundary>,
    corners: Vec<(usize, usize)>,
    dims: (usize, usize),
    in_order: bool,
}

impl Edit {
    /// The edit of a net whose points `points` moved: every side whose boundary row holds one
    /// changed, every corner among them moved.
    fn moving(face: usize, moved: Brep, points: &[(usize, usize)], dims: (usize, usize)) -> Self {
        let (rows, cols) = dims;
        let (last_i, last_j) = (rows.saturating_sub(1), cols.saturating_sub(1));
        Self {
            face,
            moved,
            changed: sides_holding(points, rows, cols),
            corners: points
                .iter()
                .copied()
                .filter(|&(i, j)| (i == 0 || i == last_i) && (j == 0 || j == last_j))
                .collect(),
            dims,
            in_order: false,
        }
    }

    /// The edit that puts face `face` on the surface of `sheet`, whose edges are the face's own, in
    /// the face's order: no edge moves.
    fn in_loop_order(face: usize, sheet: Brep, dims: (usize, usize)) -> Self {
        Self {
            in_order: true,
            ..Self::moving(face, sheet, &[], dims)
        }
    }

    /// This edit without the corners on a side of the face's net (`net`, as it was) that is one
    /// point and that `moves` leaves within `tol` of where it was. A moved side names every point
    /// of its row ([`field_face`]), so the far end of a flat triangle's side is among them when
    /// only its near end moved; the edges on the still corner have nothing to follow.
    fn without_still_points(
        mut self,
        net: &Net,
        moves: &BTreeMap<(usize, usize), [f64; 3]>,
        tol: f64,
    ) -> Self {
        let stayed = |p: &(usize, usize)| {
            let at = p.0.checked_mul(net.cols).and_then(|r| r.checked_add(p.1));
            let was = at.and_then(|n| net.points.get(n));
            match (was, moves.get(p)) {
                (Some(was), Some(to)) => within((*was).into(), (*to).into(), tol),
                (_, to) => to.is_none(),
            }
        };
        for side in [
            Boundary::Left,
            Boundary::Right,
            Boundary::Bottom,
            Boundary::Top,
        ] {
            let row: Vec<(usize, usize)> = (0..net.rows)
                .flat_map(|i| (0..net.cols).map(move |j| (i, j)))
                .filter(|&p| on_side(side, p, net.rows, net.cols))
                .collect();
            let one_point = net.ties.iter().any(|g| row.iter().all(|p| g.contains(p)));
            if one_point && row.iter().all(stayed) {
                self.corners.retain(|c| !row.contains(c));
            }
        }
        self
    }

    /// Whether the vertex between a use on side `a` of the face's box and the loop's next, on
    /// another side `b`, moved: its net's corner point where the two sides meet did. Two opposite
    /// sides meet across a side collapsed to a point, which has no edge (the third side of a flat
    /// triangle's net): the corner is then the one `a`'s use ends at, `a_ends_high` saying
    /// whether that is the larger parameter ([`uses_end_high`]).
    fn corner_moved(&self, a: Boundary, b: Boundary, a_ends_high: Option<bool>) -> bool {
        let (rows, cols) = self.dims;
        let (last_i, last_j) = (rows.saturating_sub(1), cols.saturating_sub(1));
        let i = |s: Boundary| match s {
            Boundary::Left => Some(0),
            Boundary::Right => Some(last_i),
            Boundary::Bottom | Boundary::Top => None,
        };
        let j = |s: Boundary| match s {
            Boundary::Bottom => Some(0),
            Boundary::Top => Some(last_j),
            Boundary::Left | Boundary::Right => None,
        };
        let end = |last: usize| a_ends_high.map(|high| if high { last } else { 0 });
        let row = i(a).or_else(|| i(b)).or_else(|| end(last_i));
        let column = j(a).or_else(|| j(b)).or_else(|| end(last_j));
        let corner = row.zip(column);
        corner.is_some_and(|c| self.corners.contains(&c))
    }
}

/// [`move_face_cvs`]'s and [`move_face_net`]'s record: face `face` of `body` (whose one-face
/// sheet is `sheet`) on the surface of `moved` (that sheet with the points `picked` moved), its
/// spline neighbours' tied points moved with them ([`follow`]), and every moved face spliced in.
fn follow_and_splice(
    body: &Brep,
    face: usize,
    sheet: &Brep,
    moved: Brep,
    picked: &[(usize, usize)],
) -> Result<Brep> {
    let after = control_net(&moved)?;
    let mut seeds = Vec::new();
    for &(row, column) in picked {
        let to = row
            .checked_mul(after.cols)
            .and_then(|r| r.checked_add(column))
            .and_then(|n| after.points.get(n))
            .ok_or(Error::Argument)?;
        seeds.push((FacePoint { face, row, column }, *to));
    }
    let mut faces = net_faces(body)?;
    let ((u, v), net) = untrimmed(sheet)?;
    let old_face = body.faces.get(face).ok_or(Error::Argument)?;
    let [sheet_face] = sheet.faces.as_slice() else {
        return Err(Error::Argument);
    };
    faces.insert(
        face,
        NetFace {
            surface: kernel_surface(u, v, net)?,
            sides: edge_sides(sheet_sided_loop(old_face, sheet_face, false)?)?,
        },
    );
    let mut moves = follow(body, &faces, seeds)?;
    let mut edits = Vec::new();
    // the edited face first; moved again where a seam ties more of its points to the moved ones
    let mine = moves.remove(&face).unwrap_or_default();
    let more: Vec<((usize, usize), [f64; 3])> = mine
        .iter()
        .filter(|(p, _)| !picked.contains(p))
        .map(|(&p, &to)| (p, to))
        .collect();
    let moved = if more.is_empty() {
        moved
    } else {
        move_cvs(&moved, &more)?
    };
    let points: Vec<(usize, usize)> = mine.keys().copied().collect();
    edits.push(
        Edit::moving(face, moved, &points, (after.rows, after.cols)).without_still_points(
            &control_net(sheet)?,
            &mine,
            body.tolerance,
        ),
    );
    for (g, points) in moves {
        let Some(neighbour) = faces.get(&g) else {
            continue;
        };
        let before = net_of(&neighbour.surface, body.tolerance)?;
        let list: Vec<((usize, usize), [f64; 3])> =
            points.iter().map(|(&p, &to)| (p, to)).collect();
        let named: Vec<(usize, usize)> = points.keys().copied().collect();
        let moved = move_cvs(&face_sheet(body, g)?, &list)?;
        edits.push(
            Edit::moving(g, moved, &named, neighbour.dims()).without_still_points(
                &before,
                &points,
                body.tolerance,
            ),
        );
    }
    splice(body, &edits, false)
}

/// Whether `f` lies on a plane as the record holds it (no separate NURBS form).
fn planar(f: &Face) -> bool {
    matches!(
        f.surface,
        Surface::Plane { .. } | Surface::PlaneThrough { .. }
    ) && f.nurbs.is_none()
}

/// [`follow_and_splice`]'s record: each edit's face of `body` on the surface of its moved
/// one-face sheet (its edges on the same sides of the box), the edges on the sides `changed` says
/// moved taken from the first edit's sheet that has them, each line between planar faces that a
/// moved vertex ends run on to it, and every face such an edge bounds given its pcurves again.
///
/// A face no edit gave that a moved edge bounds must be planar, unless the caller proves each
/// moved edge on its surface after the splice (`proved`: [`edit::edit_faces`]'s followed edges);
/// there the moved edges' pcurves are made at the body's tolerance, not the edges' own. A body
/// that was a closed solid facing out must be one after ([`stays_solid`]).
fn splice(body: &Brep, edits: &[Edit], proved: bool) -> Result<Brep> {
    let (before, _) = Body::from_record(body, true)?;
    let was_solid = solid_verdict(&before)?;
    splice_judged(body, edits, proved, was_solid).map(|(out, _, _)| out)
}

/// [`splice`] for a caller that has taken `body`'s solid verdict already ([`solid_verdict`]):
/// with the result as the kernel takes it, built once ([`Body::from_record`], trusted, as the
/// application takes it), for the caller's own checks of it.
fn splice_judged(
    body: &Brep,
    edits: &[Edit],
    proved: bool,
    was_solid: bool,
) -> Result<(Brep, Body, crate::Order)> {
    let tol = body.tolerance;
    let mut out = body.clone();
    // the moved edges, by their record index, with whether their direction turns over and the
    // edit whose sheet gives them
    let mut moved_edges: Vec<(usize, bool, usize)> = Vec::new();
    for (x, edit) in edits.iter().enumerate() {
        let [new_face] = edit.moved.faces.as_slice() else {
            return Err(Error::Argument);
        };
        let old_face = body.faces.get(edit.face).ok_or(Error::Argument)?;
        let old_loop = sheet_sided_loop(old_face, new_face, edit.in_order)?;
        let new_loop = sided_loop(new_face)?;
        let changed = &edit.changed;
        for (old_use, side) in &old_loop {
            if !changed.contains(side) {
                continue;
            }
            let (new_use, _) =
                new_loop
                    .iter()
                    .find(|(_, s)| s == side)
                    .ok_or(Error::Unsupported(
                        "the moved face's sides differ from the face's",
                    ))?;
            let e = usize::try_from(old_use.edge).map_err(|_| Error::Argument)?;
            if moved_edges.iter().any(|&(m, _, _)| m == e) {
                continue;
            }
            let ne = usize::try_from(new_use.edge).map_err(|_| Error::Argument)?;
            let src = edit.moved.edges.get(ne).ok_or(Error::Argument)?;
            // the loop runs round the face the same way on both surfaces, so the edge turns over
            // where the two uses on one side run opposite ways
            let turned = new_use.forward != old_use.forward;
            let dst = out.edges.get_mut(e).ok_or(Error::Argument)?;
            dst.curve = src.curve.clone();
            dst.nurbs.clone_from(&src.nurbs);
            dst.interval = src.interval;
            dst.tolerance = dst.tolerance.max(src.tolerance);
            if turned {
                dst.vertices.swap(0, 1);
            }
            // the vertices where the moved edge has them
            let [a, b] = dst.vertices;
            let [sa, sb] = src.vertices;
            for (v, sv) in [(a, sa), (b, sb)] {
                let point = edit
                    .moved
                    .vertices
                    .get(usize::try_from(sv).map_err(|_| Error::Argument)?)
                    .ok_or(Error::Argument)?
                    .point;
                if let Some(x) = usize::try_from(v)
                    .ok()
                    .and_then(|v| out.vertices.get_mut(v))
                {
                    x.point = point;
                }
            }
            moved_edges.push((e, turned, x));
        }
    }
    // every use of a turned edge runs the other way along it
    for &(e, turned, _) in &moved_edges {
        if !turned {
            continue;
        }
        let refs = out.edges.get(e).map(|x| x.uses.clone()).unwrap_or_default();
        for r in refs {
            if let Some(u) = use_mut(&mut out, r.face, r.r#loop, r.position) {
                u.forward = !u.forward;
            }
        }
        if let Some(x) = out.edges.get_mut(e) {
            for r in &mut x.uses {
                r.upper = !r.upper;
            }
        }
    }
    // each edited face on its moved surface, its edges along the sides of its box they were on, bit
    // for bit where that is known ([`OnSide`]; an edge that did not move stays as far off its side as
    // it was), so a face that is its surface's whole box still reads as it; any other use is made
    // again on the surface
    let mut exact: Vec<Vec<(usize, usize)>> = Vec::new();
    for (x, edit) in edits.iter().enumerate() {
        let [new_face] = edit.moved.faces.as_slice() else {
            return Err(Error::Argument);
        };
        let old_face = body.faces.get(edit.face).ok_or(Error::Argument)?;
        let old_loop = sheet_sided_loop(old_face, new_face, edit.in_order)?;
        let new_loop = sided_loop(new_face)?;
        let mut kept = Vec::new();
        let f = out.faces.get_mut(edit.face).ok_or(Error::Argument)?;
        f.surface = new_face.surface.clone();
        f.nurbs.clone_from(&new_face.nurbs);
        f.domain = new_face.domain;
        // whether the sheet is on the face's own parameters ([`sheet_sided_loop`])
        let own_box = !edit.in_order && !planar(old_face) && old_face.domain == new_face.domain;
        let on = GapFace::new(&new_face.surface, new_face.domain)?;
        if let Some(Loop::Edges { edges }) = f.loops.first_mut() {
            for (p, (u, (_, side))) in edges.iter_mut().zip(&old_loop).enumerate() {
                let e = usize::try_from(u.edge).map_err(|_| Error::Argument)?;
                let given = moved_edges.iter().find(|m| m.0 == e).map(|m| m.2);
                let sheet_use = new_loop.iter().find(|(_, s)| s == side).map(|(n, _)| *n);
                let edge = out.edges.get(e).ok_or(Error::Argument)?;
                let made = OnSide {
                    on: on.as_ref(),
                    sheet_use,
                    row: match given {
                        Some(by) if by == x => Row::Given,
                        None if own_box => Row::Unmoved,
                        _ => Row::Other,
                    },
                };
                if let Some(pcurve) = made.pcurve(u, edge, tol.max(edge.tolerance))? {
                    u.pcurve = pcurve;
                    kept.push((0, p));
                }
            }
        }
        exact.push(kept);
    }
    let edited: Vec<usize> = edits.iter().map(|e| e.face).collect();
    let mut moved_set: Vec<usize> = moved_edges.iter().map(|&(e, _, _)| e).collect();
    // the vertices that moved: each where two sides of an edited face's box meet, at a corner or
    // across a side collapsed to a point, at a corner point of its net that moved (decided from
    // the net, not from the vertices' coordinates, which the moved sheets give again to rounding)
    let mut shifted: Vec<u32> = Vec::new();
    for edit in edits {
        let [new_face] = edit.moved.faces.as_slice() else {
            return Err(Error::Argument);
        };
        let old_face = body.faces.get(edit.face).ok_or(Error::Argument)?;
        let old_loop = sheet_sided_loop(old_face, new_face, edit.in_order)?;
        let ends_high = uses_end_high(old_face, new_face, edit.in_order)?;
        let next = old_loop.iter().cycle().skip(1);
        for (((u, a), (_, b)), high) in old_loop.iter().zip(next).zip(ends_high) {
            if a == b || !edit.corner_moved(*a, *b, high) {
                continue;
            }
            let e = usize::try_from(u.edge)
                .ok()
                .and_then(|e| body.edges.get(e))
                .ok_or(Error::Argument)?;
            let [start, end] = e.vertices;
            shifted.push(if u.forward { end } else { start });
        }
    }
    // each other edge a moved vertex ends: a line between planar faces runs on to it (the planes
    // hold both its ends, so they hold the line between them); any other is left behind
    let mut followed = Vec::new();
    for (i, (was, e)) in body.edges.iter().zip(&out.edges).enumerate() {
        if moved_set.contains(&i) {
            continue;
        }
        if !was.vertices.iter().any(|v| shifted.contains(v)) {
            continue;
        }
        let between_planes = e.uses.iter().all(|u| {
            usize::try_from(u.face)
                .is_ok_and(|n| !edited.contains(&n) && out.faces.get(n).is_some_and(planar))
        });
        if !(between_planes && e.nurbs.is_none() && matches!(e.curve, Curve::Line { .. })) {
            return Err(Error::EdgeLeftBehind { edge: i });
        }
        followed.push(i);
    }
    for &i in &followed {
        let ends = out
            .edges
            .get(i)
            .map(|e| e.vertices)
            .ok_or(Error::Argument)?;
        let [start, end] = ends.map(|v| {
            usize::try_from(v)
                .ok()
                .and_then(|v| out.vertices.get(v))
                .map(|x| x.point)
        });
        let (Some(start), Some(end)) = (start, end) else {
            return Err(Error::Argument);
        };
        let e = out.edges.get_mut(i).ok_or(Error::Argument)?;
        e.curve = Curve::Line { start, end };
        e.interval = [0.0, 1.0];
    }
    moved_set.extend(followed);
    let mut refit = edited.clone();
    for &e in &moved_set {
        for r in out.edges.get(e).map(|x| x.uses.clone()).unwrap_or_default() {
            let n = usize::try_from(r.face).map_err(|_| Error::Argument)?;
            if !refit.contains(&n) {
                if !proved && !out.faces.get(n).is_some_and(planar) {
                    return Err(Error::Unsupported(
                        "a moved edge bounds a face that is not planar, which is not rebuilt yet",
                    ));
                }
                refit.push(n);
            }
        }
    }
    for &n in &refit {
        let at = edited.iter().position(|&f| f == n);
        let kept = match at {
            Some(x) => exact.get(x).cloned().unwrap_or_default(),
            None if proved => along_neighbour(&mut out, n, &moved_edges, tol)?,
            None => Vec::new(),
        };
        let pcurves = face_pcurves(&out, n, &moved_set, tol, at.is_some(), &kept, proved)?;
        let f = out.faces.get_mut(n).ok_or(Error::Argument)?;
        for (l, ps) in f.loops.iter_mut().zip(pcurves) {
            if let Loop::Edges { edges } = l {
                for (u, p) in edges.iter_mut().zip(ps) {
                    u.pcurve = p.into();
                }
            }
        }
    }
    // an edge turned over lists its ends the other way round, so its vertices can now be met
    // out of the order the record holds them in
    number_vertices(&mut out)?;
    // each rebuilt neighbour's box around its new loops, the kernel's
    let neighbours: Vec<usize> = refit
        .iter()
        .copied()
        .filter(|n| !edited.contains(n))
        .collect();
    if !neighbours.is_empty() {
        let (kb, order) = Body::from_record(&out, true)?;
        for n in neighbours {
            let f = crate::order::face(&order, n)?;
            let d = with_body("surface_cvs::move_face_cvs", &kb, |k, b| {
                calculate_uv_domain_from_uv_trim_curves(k, b, f, false, false, false).map(|o| {
                    let (lo, hi) = (o.domain.min(), o.domain.max());
                    Ok::<_, Error>([[lo.x, hi.x], [lo.y, hi.y]])
                })
            })??;
            if let Some(face) = out.faces.get_mut(n) {
                face.domain = d;
            }
        }
    }
    // the result as the kernel takes it, built once, a solid still one
    let (after, order) = Body::from_record(&out, true)?;
    stays_solid(was_solid, &after)?;
    Ok((out, after, order))
}

/// Numbers `b`'s vertices in the record's canonical order, the order they are first met in
/// walking the edges (start, end), then the vertex loops, then the vertex shells, and points
/// each of those at its vertex's new number. A record already in that order is left as it is.
fn number_vertices(b: &mut Brep) -> Result<()> {
    let Brep {
        vertices,
        edges,
        faces,
        shells,
        ..
    } = b;
    let mut numbers: BTreeMap<u32, u32> = BTreeMap::new();
    let mut ordered = Vec::new();
    let mut number = |v: &mut u32| -> Result<()> {
        let next = u32::try_from(ordered.len()).map_err(|_| Error::Argument)?;
        *v = match numbers.entry(*v) {
            Entry::Occupied(known) => *known.get(),
            Entry::Vacant(new) => {
                let old = usize::try_from(*new.key()).map_err(|_| Error::Argument)?;
                ordered.push(vertices.get(old).ok_or(Error::Argument)?.clone());
                *new.insert(next)
            }
        };
        Ok(())
    };
    for e in edges {
        for v in &mut e.vertices {
            number(v)?;
        }
    }
    for l in faces.iter_mut().flat_map(|f| &mut f.loops) {
        if let Loop::Vertex { vertex } = l {
            number(vertex)?;
        }
    }
    for s in shells {
        if let Shell::Vertex { vertex } = s {
            number(vertex)?;
        }
    }
    if ordered.len() != vertices.len() {
        return Err(Error::Argument);
    }
    *vertices = ordered;
    Ok(())
}

/// Refuses `out` where `body` was a closed solid facing out and `out` is not one
/// ([`Body::check_solid_allowing_kinks`], naming the test it fails): an edit's result
/// contract, as an operation's ([`crate::body::finish`]) is, with the kinks a control-point
/// edit makes at its net's knots allowed. A body that was not one (`was_solid` false: a sheet,
/// or a solid that already failed the test) is not judged.
fn stays_solid(was_solid: bool, after: &Body) -> Result<()> {
    if !was_solid {
        return Ok(());
    }
    after.check_solid_allowing_kinks()
}

/// Whether `before` is a closed solid facing out that passes
/// [`Body::check_solid_allowing_kinks`]: the verdict [`stays_solid`] holds a result to, taken
/// once a call.
fn solid_verdict(before: &Body) -> Result<bool> {
    if !before.is_manifold_solid()? {
        return Ok(false);
    }
    match before.check_solid_allowing_kinks() {
        Ok(()) => Ok(true),
        Err(e) if e.not_solid_test().is_some() => Ok(false),
        Err(e) => Err(e),
    }
}

/// The use at `(face, loop, position)` of `b`.
fn use_mut(b: &mut Brep, face: u32, l: u32, position: u32) -> Option<&mut OrientedEdge> {
    let f = b.faces.get_mut(usize::try_from(face).ok()?)?;
    let Loop::Edges { edges } = f.loops.get_mut(usize::try_from(l).ok()?)? else {
        return None;
    };
    edges.get_mut(usize::try_from(position).ok()?)
}

/// What an edit did to the edge along a side of an edited face's box ([`OnSide`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    /// The face's own sheet gave the edge: it is that sheet's boundary.
    Given,
    /// Neither the edge nor the boundary under it moved, and the face is on the parameters it had: a
    /// row held exactly, or one no moved point is on. The use's pcurve runs along the side still,
    /// exactly or, an edge fitted on its own, to a fit's accuracy ([`face_side`]).
    Unmoved,
    /// Another face's sheet gave the edge, or the face is on new parameters.
    Other,
}

/// A side of an edited face's box, for the pcurve of an edge that runs along it.
struct OnSide<'a> {
    /// The face's new surface; `None` where the kernel bounds no pcurve on it.
    on: Option<&'a GapFace>,
    /// The use of the face's own sheet along the side.
    sheet_use: Option<&'a OrientedEdge>,
    row: Row,
}

impl OnSide<'_> {
    /// The pcurve of `used`, a use of `edge` along this side: the one the use has where nothing under
    /// it moved, also a fitted edge's a hair off the side (one made again need not run along it, the
    /// edge running at its own pace); and on the side bit for bit, the sheet's for the edge it gave,
    /// else the straight line from corner to corner where that is proved to be the edge within the
    /// zone of `tolerance` ([`GapFace::corner_line`]). `None` for a moved edge with a pace of its own
    /// along the side: the kernel finds its pcurve, by projection, which can come out a rounding off
    /// the side.
    fn pcurve(
        &self,
        used: &OrientedEdge,
        edge: &Edge,
        tolerance: f64,
    ) -> Result<Option<Shared<Curve2>>> {
        if self.row == Row::Unmoved {
            return Ok(Some(used.pcurve.clone()));
        }
        let Some(sheet_use) = self.sheet_use else {
            return Ok(None);
        };
        if self.row == Row::Given && sheet_use.forward == used.forward {
            return Ok(Some(sheet_use.pcurve.clone()));
        }
        let (Some(on), Some(ends)) = (self.on, convert::side_ends(sheet_use, used.forward)) else {
            return Ok(None);
        };
        let line = on.corner_line(edge.parameters(), edge.interval, ends, tolerance)?;
        Ok(line.map(Shared::from))
    }
}

/// The uses (loop, position) of the edges `moved` (each with whether it turned over) on face `n` of
/// `b`, one no edit gave, that ran straight along a side of its box and still do: each pcurve set to the
/// line between the ends it had, where that is proved to be the moved edge within the zone of `tol`
/// ([`GapFace::corner_line`]), so a neighbour that is its surface's whole box still reads as it. Only on
/// a B-spline surface: any other face has no net to read.
fn along_neighbour(
    b: &mut Brep,
    n: usize,
    moved: &[(usize, bool, usize)],
    tol: f64,
) -> Result<Vec<(usize, usize)>> {
    let f = b.faces.get_mut(n).ok_or(Error::Argument)?;
    let spline = matches!(
        f.surface,
        Surface::Spline { .. } | Surface::RationalSpline { .. }
    ) && f.nurbs.is_none();
    let mut kept = Vec::new();
    if !spline {
        return Ok(kept);
    }
    let Some(on) = GapFace::new(&f.surface, f.domain)? else {
        return Ok(kept);
    };
    for (l, edges) in f.loops.iter_mut().enumerate() {
        let Loop::Edges { edges } = edges else {
            continue;
        };
        for (p, u) in edges.iter_mut().enumerate() {
            let e = usize::try_from(u.edge).map_err(|_| Error::Argument)?;
            let Some(&(_, turned, _)) = moved.iter().find(|m| m.0 == e) else {
                continue;
            };
            let ends = side_in(f.domain, &u.pcurve).and_then(|_| convert::pcurve_ends(&u.pcurve));
            let Some([from, to]) = ends else {
                continue;
            };
            let ends = if turned { [to, from] } else { [from, to] };
            let edge = b.edges.get(e).ok_or(Error::Argument)?;
            if let Some(line) = on.corner_line(edge.parameters(), edge.interval, ends, tol)? {
                u.pcurve = line.into();
                kept.push((l, p));
            }
        }
    }
    Ok(kept)
}

/// The pcurves of face `n`'s loops on its surface, the kernel's ([`crate::pcurve`]): a use at one of the
/// places `kept` (loop, position) keeps the pcurve it has, already the new one; so does a use of an
/// edge not in `moved`, but not on the edited face (`edited`), whose surface changed; the rest are
/// made again. A moved edge that is not on the surface within `tol` is refused as
/// leaving the face's plane. With `proved`, a moved edge's use on a face no edit gave is made
/// within `tol` alone, not its edge's own tolerance, as its proof is held to it.
fn face_pcurves(
    b: &Brep,
    n: usize,
    moved: &[usize],
    tol: f64,
    edited: bool,
    kept: &[(usize, usize)],
    proved: bool,
) -> Result<Vec<Vec<Curve2>>> {
    let f = b.faces.get(n).ok_or(Error::Argument)?;
    let mut loops = Vec::new();
    for (li, l) in f.loops.iter().enumerate() {
        let Loop::Edges { edges } = l else {
            loops.push(Vec::new());
            continue;
        };
        let mut uses = Vec::new();
        for (p, u) in edges.iter().enumerate() {
            let i = usize::try_from(u.edge).map_err(|_| Error::Argument)?;
            let e = b.edges.get(i).ok_or(Error::Argument)?;
            uses.push(crate::pcurve::EdgeUse {
                edge: u.edge,
                curve: e.nurbs.as_deref().unwrap_or(&e.curve),
                interval: e.interval,
                forward: u.forward,
                tolerance: if proved && !edited && moved.contains(&i) {
                    tol
                } else {
                    e.tolerance
                },
                given: (kept.contains(&(li, p)) || (!edited && !moved.contains(&i)))
                    .then_some(&u.pcurve),
            });
        }
        loops.push(uses);
    }
    let surface = f.nurbs.as_deref().unwrap_or(&f.surface);
    let domain = edited.then_some(f.domain);
    crate::pcurve::pcurves_within(surface, &loops, tol, domain).map_err(|e| match e {
        crate::pcurve::Error::Failed(_) if !edited && planar(f) => {
            Error::Unsupported("a moved edge leaves the plane of a face it bounds")
        }
        crate::pcurve::Error::Failed(_) if !edited => {
            Error::Unsupported("a moved edge leaves the surface of a face it bounds")
        }
        _ => Error::Unsupported("the moved face's edges have no pcurves on it"),
    })
}

/// What [`move_net`] moves: whole rows (u indices), whole columns (v indices) or single control
/// points `(i, j)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picks {
    /// Every point of these u indices.
    Rows(Vec<usize>),
    /// Every point of these v indices.
    Columns(Vec<usize>),
    /// These points, `(u index, v index)`.
    Cvs(Vec<(usize, usize)>),
}

/// The shape of a soft selection's falloff over the index distance `d` from the picks, with
/// `s = d / (radius + 1)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// `1 - s`.
    Linear,
    /// `1 - (3 s² - 2 s³)`: flat at the picks and at the radius's edge.
    Smooth,
}

/// A soft selection: the points within `radius` index steps of the picks move too, by the
/// weight [`Shape`] gives their distance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Falloff {
    /// The most index steps from a pick a point moves at: 0 moves the picks alone.
    pub radius: u32,
    /// How the weight falls from 1 at the picks.
    pub shape: Shape,
}

/// The weight of a point `d` index steps from the nearest pick: 1 at a pick, falling by
/// `falloff`'s shape, 0 past its radius (and for every point off the picks without a falloff).
#[must_use]
pub fn falloff_weight(falloff: Option<Falloff>, d: usize) -> f64 {
    let Some(f) = falloff else {
        return if d == 0 { 1.0 } else { 0.0 };
    };
    let Ok(d) = u32::try_from(d) else {
        return 0.0;
    };
    let shape = match f.shape {
        Shape::Linear => FalloffShape::Linear,
        Shape::Smooth => FalloffShape::Smooth,
    };
    kernel_falloff(shape, f.radius, d)
}

/// The weight table of a `rows` by `cols` net (row by row, as [`Net::points`]): each point's
/// [`falloff_weight`] at its index distance from the nearest pick. A row pick's distance is
/// along u (`|i - row|`), a column pick's along v (`|j - column|`), a point pick's the larger of
/// the two (the square ring of the net around it).
///
/// # Errors
/// [`Error::Argument`] for no picks, a pick past the net, or a net of no points or more than
/// [`REBUILD_MAX_SAMPLES`].
pub fn net_weights(
    rows: usize,
    cols: usize,
    picks: &Picks,
    falloff: Option<Falloff>,
) -> Result<Vec<f64>> {
    let total = rows
        .checked_mul(cols)
        .filter(|&n| n > 0 && n <= REBUILD_MAX_SAMPLES)
        .ok_or(Error::Argument)?;
    let (empty, inside) = match picks {
        Picks::Rows(p) => (p.is_empty(), p.iter().all(|&i| i < rows)),
        Picks::Columns(p) => (p.is_empty(), p.iter().all(|&j| j < cols)),
        Picks::Cvs(p) => (p.is_empty(), p.iter().all(|&(i, j)| i < rows && j < cols)),
    };
    if empty || !inside {
        return Err(Error::Argument);
    }
    let nearest = |i: usize, j: usize| -> usize {
        let d = match picks {
            Picks::Rows(p) => p.iter().map(|&r| i.abs_diff(r)).min(),
            Picks::Columns(p) => p.iter().map(|&c| j.abs_diff(c)).min(),
            Picks::Cvs(p) => p
                .iter()
                .map(|&(a, b)| i.abs_diff(a).max(j.abs_diff(b)))
                .min(),
        };
        d.unwrap_or(usize::MAX)
    };
    let mut table = Vec::new();
    table
        .try_reserve_exact(total)
        .map_err(|_| Error::Argument)?;
    for i in 0..rows {
        for j in 0..cols {
            table.push(falloff_weight(falloff, nearest(i, j)));
        }
    }
    Ok(table)
}

/// `sheet` with the picked control points moved by `delta`, and with a `falloff` the points
/// around them by their weight of it ([`net_weights`]): the kernel moves each point of weight
/// `t` by `t delta` (`Surface::displace_cpts`), the points tied together ([`Net::ties`]) each by
/// the largest weight among them, so a closed surface stays closed and a pole a point. The
/// knots, degrees and point weights are kept; the result is a new one-face sheet on the moved
/// surface, its whole box.
///
/// # Errors
/// As [`control_net`] and [`net_weights`]; [`Error::Argument`] for a `delta` not finite or
/// past the coordinate bound, or a moved point past it; the kernel's status otherwise.
pub fn move_net(
    sheet: &Brep,
    picks: &Picks,
    delta: [f64; 3],
    falloff: Option<Falloff>,
) -> Result<Brep> {
    if !coord_ok(&delta) {
        return Err(Error::Argument);
    }
    let sheet = editable(sheet)?;
    let first = first_side(&sheet)?;
    let ((u, v), record_net) = untrimmed(&sheet)?;
    let mut surface = kernel_surface(u, v, record_net)?;
    let net = net_of(&surface, sheet.tolerance)?;
    let mut weights = net_weights(net.rows, net.cols, picks, falloff)?;
    let place = |(i, j): (usize, usize)| i.checked_mul(net.cols).and_then(|r| r.checked_add(j));
    for group in &net.ties {
        let most = group
            .iter()
            .filter_map(|&p| place(p).and_then(|n| weights.get(n)))
            .copied()
            .fold(0.0, f64::max);
        for &p in group {
            if let Some(t) = place(p).and_then(|n| weights.get_mut(n)) {
                *t = most;
            }
        }
    }
    let moves: Vec<((usize, usize), f64)> = (0..net.rows)
        .flat_map(|i| (0..net.cols).map(move |j| (i, j)))
        .zip(weights)
        .filter(|&(_, t)| t > 0.0)
        .collect();
    let moved = record(run("surface_cvs::move_net", |k| {
        surface.displace_cpts(&moves, Vec3::new(delta[0], delta[1], delta[2]))?;
        sheet_starting(k, BSplineSurface::from_gw_nurb(&surface), first)
    }))?;
    if !control_net(&moved)?
        .points
        .iter()
        .all(|p| coord_ok(p.as_slice()))
    {
        return Err(Error::Argument);
    }
    Ok(moved)
}

/// `sheet`'s surface refitted to degrees `(deg_u, deg_v)` with `(spans_u, spans_v)` uniform
/// spans on `[0, 1]²`, and the kernel's certified bound of how far the refit is from the
/// surface at every parameter ([`certified_refit_bound`]), kept when within `tol`. The surface,
/// its box mapped onto `[0, 1]²`, is refitted by the kernel ([`refit`]: sampled at even steps
/// of each parameter, four per control point each way, at most [`REBUILD_MAX_SAMPLES`] in all,
/// and fitted by least squares through its boundary rows). [`edit_faces`] refits a body's
/// faces the same way, each on its own box.
///
/// A rational surface (an analytic face's exact form) is refitted the same way, to a
/// non-rational net, and certified by the kernel's rational bound.
///
/// # Errors
/// As [`control_net`]; [`Error::Argument`] for
/// a surface on knots not clamped (a periodic one), a degree of 0 or past the record's most, no
/// spans, fewer than two or more than 4096 control points either way, more samples (or
/// certificate patch points, [`refit_certificate`]) than [`REBUILD_MAX_SAMPLES`], or a `tol`
/// not finite or negative; [`Error::PastTolerance`]
/// with the bound when it is past `tol`; the kernel's status otherwise.
pub fn rebuild(
    sheet: &Brep,
    deg_u: usize,
    deg_v: usize,
    spans_u: usize,
    spans_v: usize,
    tol: f64,
) -> Result<(Brep, f64)> {
    let sheet = editable(sheet)?;
    let first = first_side(&sheet)?;
    let ((u, v), points) = untrimmed(&sheet)?;
    let degrees_ok = |d: usize| (1..=MAX_SPLINE_DEGREE).contains(&d);
    if !(degrees_ok(deg_u) && degrees_ok(deg_v) && tol.is_finite() && tol >= 0.0) {
        return Err(Error::Argument);
    }
    let (degree, spans) = ([deg_u, deg_v], [spans_u, spans_v]);
    if refit_budget(degree, spans).is_none_or(|n| n > REBUILD_MAX_SAMPLES) {
        return Err(Error::Argument);
    }
    let original = kernel_surface(u, v, points)?;
    // A surface on unclamped knots is not sampled: the kernel's surface evaluation keeps
    // upstream's clamped reading of a domain's ends (N_BasisEval), and the certified bound takes
    // clamped knots only.
    if !(clamped(u, original.p()) && clamped(v, original.q())) {
        return Err(Error::Argument);
    }
    let fitted = run("surface_cvs::rebuild", |k| {
        let mut unit = original.clone();
        let square = Rectangle {
            ul: 0.0,
            ur: 1.0,
            vb: 0.0,
            vt: 1.0,
        };
        unit.reparam_to_interval(square, Direction::U)?;
        unit.reparam_to_interval(square, Direction::V)?;
        // the bound's patches are made all at once: sized from the knots first
        if refit_certificate(&unit, degree, spans)?.is_none_or(|n| n > REBUILD_MAX_SAMPLES) {
            return Ok(Err(Error::Argument));
        }
        let fit = refit(k, &unit, degree, spans, REBUILD_MAX_SAMPLES)?;
        let bound = certified_refit_bound(k, &unit, &fit, tol)?;
        Ok(Ok((fit, bound)))
    })??;
    let (fit, bound) = fitted;
    if bound > tol {
        return Err(Error::PastTolerance { bound });
    }
    let made = record(run("surface_cvs::rebuild", |k| {
        sheet_starting(k, BSplineSurface::from_gw_nurb(&fit), first)
    }))?;
    Ok((made, bound))
}

/// The kernel's certified bound of how far `fit` (non-rational, on `original`'s domain) is from
/// `original` at every parameter, the one rule every refit here is kept by ([`rebuild`],
/// [`edit_faces`]): [`certified_distance_in`] for a polynomial surface, and for a rational one
/// [`certified_rational_distance_in`], its pieces refined until within `want` (the caller's
/// tolerance) as far as the kernel's caps allow.
///
/// # Errors
/// The kernel's bound's.
pub(crate) fn certified_refit_bound(
    k: &Kernel,
    original: &NurbSurface,
    fit: &NurbSurface,
    want: f64,
) -> solidcore::Result<f64> {
    if original.is_rational() {
        certified_rational_distance_in(k, original, fit, want)
    } else {
        certified_distance_in(k, original, fit)
    }
}

/// `sheet` with the control rows next to its record edge `edge` moved so the edge meets record
/// edge `target` of `other` at `order` (the kernel's
/// [`solidcore::nurbs::srf_match::match_boundary`]: at most `rows.rows` rows from the edge move,
/// the rows the order does not fix following by `rows.blend`, G2's correction normal at each
/// station, the sheet refined first where its knots cannot carry the target), and the seam after,
/// measured at the edge's stations. Both sheets are one untrimmed face (as [`control_net`] reads them), each
/// edge a side of its face's box. Refused when the seam would be worse than before in a measure
/// the order holds: past both what it was and `held`, the caller's floor for that measure (the
/// gap, the angle, the curvature jump), so rounding at a seam already held is not "worse".
///
/// # Errors
/// As [`control_net`] for either sheet; [`Error::Argument`] for an edge past its record's list
/// or not a side of its face's box, a floor in `held` negative or not finite, and the kernel's
/// refusals of the input (rows outside 1..=3 or below the order plus one, a blend outside 0..=1,
/// knots not clamped, a target degenerate at a station); [`Error::Unsupported`] for a match that
/// would leave the seam worse; the kernel's status otherwise.
pub fn match_edge(
    sheet: &Brep,
    edge: usize,
    other: &Brep,
    target: usize,
    order: MatchOrder,
    rows: MatchRows,
    held: SeamBounds,
) -> Result<(Brep, SeamBounds)> {
    if ![held.gap, held.angle, held.curvature]
        .iter()
        .all(|t| t.is_finite() && *t >= 0.0)
    {
        return Err(Error::Argument);
    }
    let side = side_of(sheet, edge)?;
    let target_side = side_of(other, target)?;
    let first = first_side(sheet)?;
    let ((u, v), points) = untrimmed(sheet)?;
    let ((tu, tv), tpoints) = untrimmed(other)?;
    // spline sheets on polynomial surfaces only, as before rational nets were read
    if points.is_rational() || tpoints.is_rational() {
        return Err(Error::Argument);
    }
    let surface = kernel_surface(u, v, points)?;
    let target_surface = kernel_surface(tu, tv, tpoints)?;
    let matched = run("surface_cvs::match_edge", |_| {
        Ok(
            match match_boundary(&surface, side, &target_surface, target_side, order, rows) {
                Ok(m) => Ok(m),
                Err(SolidError::InvalidInput { .. }) => Err(Error::Argument),
                Err(e) => return Err(e),
            },
        )
    })??;
    let (before, after) = (matched.before, matched.after);
    let worse = |now: f64, was: f64, floor: f64| now > was.max(floor);
    let k = order.order();
    if worse(after.gap, before.gap, held.gap)
        || (k >= 1 && worse(after.angle, before.angle, held.angle))
        || (k >= 2 && worse(after.curvature, before.curvature, held.curvature))
    {
        return Err(Error::Unsupported(
            "the match would leave the seam worse than it was",
        ));
    }
    let made = record(run("surface_cvs::match_edge", |k| {
        sheet_starting(k, BSplineSurface::from_gw_nurb(&matched.surface), first)
    }))?;
    Ok((made, after))
}

/// A plane a sheet's edge is matched to as its plane of symmetry ([`match_plane`]): a point on
/// it and its normal (any length but none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorPlane {
    /// A point on the plane.
    pub origin: [f64; 3],
    /// Its normal.
    pub normal: [f64; 3],
}

/// `sheet` with the control rows next to its record edge `edge` moved so the sheet meets its own
/// mirror image in `plane` at `order` (the kernel's
/// [`solidcore::nurbs::srf_match::match_plane`]: the edge row put on the plane, at G1 and G2 the
/// next row square to it, which makes the sheet curvature continuous with its mirror too; at
/// most `rows.rows` rows from the edge move, the rows the order does not fix following by
/// `rows.blend`), and the seam with the mirror after, measured at the edge's stations. The sheet
/// is one untrimmed face (as [`control_net`] reads it), the edge a side of its face's box.
/// Refused when the seam would be worse than before in a measure the order holds, past both what
/// it was and `held`, as [`match_edge`] refuses.
///
/// # Errors
/// As [`control_net`]; [`Error::Argument`] for an edge past the record's list or not a side of
/// its face's box, a plane not finite or past the coordinate bound, a floor in `held` negative or
/// not finite, and the kernel's refusals of the input (a normal of no length, an edge that does
/// not leave the plane to one side, rows outside 1..=3 or below what the order fixes, a blend
/// outside 0..=1, knots not clamped); [`Error::Unsupported`] for a match that would leave the seam
/// worse; the kernel's status otherwise.
pub fn match_plane(
    sheet: &Brep,
    edge: usize,
    plane: MirrorPlane,
    order: MatchOrder,
    rows: MatchRows,
    held: SeamBounds,
) -> Result<(Brep, SeamBounds)> {
    if ![held.gap, held.angle, held.curvature]
        .iter()
        .all(|t| t.is_finite() && *t >= 0.0)
        || !coord_ok(&plane.origin)
        || !coord_ok(&plane.normal)
    {
        return Err(Error::Argument);
    }
    let side = side_of(sheet, edge)?;
    let first = first_side(sheet)?;
    let ((u, v), points) = untrimmed(sheet)?;
    if points.is_rational() {
        return Err(Error::Argument);
    }
    let surface = kernel_surface(u, v, points)?;
    let v3 = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    let matched = run("surface_cvs::match_plane", |_| {
        Ok(
            match kernel_match_plane(
                &surface,
                side,
                v3(plane.origin),
                v3(plane.normal),
                order,
                rows,
            ) {
                Ok(m) => Ok(m),
                Err(SolidError::InvalidInput { .. }) => Err(Error::Argument),
                Err(e) => return Err(e),
            },
        )
    })??;
    let (before, after) = (matched.before, matched.after);
    let worse = |now: f64, was: f64, floor: f64| now > was.max(floor);
    let k = order.order();
    if worse(after.gap, before.gap, held.gap)
        || (k >= 1 && worse(after.angle, before.angle, held.angle))
        || (k >= 2 && worse(after.curvature, before.curvature, held.curvature))
    {
        return Err(Error::Unsupported(
            "the match would leave the seam worse than it was",
        ));
    }
    let made = record(run("surface_cvs::match_plane", |k| {
        sheet_starting(k, BSplineSurface::from_gw_nurb(&matched.surface), first)
    }))?;
    Ok((made, after))
}

/// The side of its face's box record edge `edge` of the one-face untrimmed `sheet` runs along
/// ([`face_side`]): `u = umin` (left), `u = umax` (right), `v = vmin` (bottom) or `v = vmax`
/// (top).
///
/// # Errors
/// As [`untrimmed`]; [`Error::Argument`] for an edge the face does not use, or one not on a side.
fn side_of(sheet: &Brep, edge: usize) -> Result<Boundary> {
    untrimmed(sheet)?;
    let [face] = sheet.faces.as_slice() else {
        return Err(Error::Argument);
    };
    let [Loop::Edges { edges }] = face.loops.as_slice() else {
        return Err(Error::Argument);
    };
    edges
        .iter()
        .find(|e| usize::try_from(e.edge).is_ok_and(|i| i == edge))
        .and_then(|used| face_side(face, &used.pcurve))
        .ok_or(Error::Argument)
}

/// Whether the first and last `degree + 1` of `knots` are each one value.
fn clamped(knots: &[f64], degree: usize) -> bool {
    let flat =
        |ends: Option<&[f64]>| ends.is_some_and(|e| e.windows(2).all(|w| w.first() == w.get(1)));
    let last = knots.len().checked_sub(degree + 1);
    flat(knots.get(..=degree)) && flat(last.and_then(|s| knots.get(s..)))
}

/// A record's control net as the record holds it: Euclidean points of a polynomial surface, or
/// the homogeneous `[x w, y w, z w, w]` of a rational one (the kernel's own form).
#[derive(Clone, Copy, Debug)]
pub(crate) enum RecordNet<'a> {
    /// `Surface::Spline`'s points.
    Plain(&'a [Vec<[f64; 3]>]),
    /// `Surface::RationalSpline`'s homogeneous points.
    Rational(&'a [Vec<[f64; 4]>]),
}

impl RecordNet<'_> {
    pub(crate) fn rows(self) -> usize {
        match self {
            Self::Plain(n) => n.len(),
            Self::Rational(n) => n.len(),
        }
    }

    pub(crate) fn cols(self) -> usize {
        match self {
            Self::Plain(n) => n.first().map_or(0, Vec::len),
            Self::Rational(n) => n.first().map_or(0, Vec::len),
        }
    }

    fn is_rational(self) -> bool {
        matches!(self, Self::Rational(_))
    }

    /// The box (least and greatest corner) of the net's points, which holds the surface; `None`
    /// for a net with a weight that is not positive, whose surface can leave it.
    // A homogeneous point read as the point it is.
    #[allow(clippy::float_arithmetic)]
    pub(crate) fn hull_box(self) -> Option<[[f64; 3]; 2]> {
        let mut out = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        let mut add = |p: [f64; 3]| {
            let [min, max] = &mut out;
            for ((lo, hi), x) in min.iter_mut().zip(max).zip(p) {
                *lo = lo.min(x);
                *hi = hi.max(x);
            }
        };
        match self {
            Self::Plain(n) => n.iter().flatten().for_each(|p| add(*p)),
            Self::Rational(n) => {
                for &[x, y, z, w] in n.iter().flatten() {
                    if w.is_nan() || w <= 0.0 {
                        return None;
                    }
                    add([x / w, y / w, z / w]);
                }
            }
        }
        Some(out)
    }
}

/// The kernel's surface of a record net and its knots (degrees from the knot counts).
///
/// # Errors
/// [`Error::Argument`] for knots that do not fit the net.
pub(crate) fn kernel_surface(u: &[f64], v: &[f64], net: RecordNet<'_>) -> Result<NurbSurface> {
    let p = u.len().checked_sub(net.rows() + 1).ok_or(Error::Argument)?;
    let q = v.len().checked_sub(net.cols() + 1).ok_or(Error::Argument)?;
    let pw = match net {
        RecordNet::Plain(n) => n
            .iter()
            .map(|row| {
                row.iter()
                    .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect(),
        RecordNet::Rational(n) => n
            .iter()
            .map(|row| {
                row.iter()
                    .map(|&[x, y, z, w]| CPoint::new(x, y, z, w))
                    .collect()
            })
            .collect(),
    };
    NurbSurface::new(pw, p, q, u.to_vec(), v.to_vec()).map_err(|_| Error::Argument)
}

/// The knots `(u, v)` and net of the one face of `sheet`, when it is untrimmed: one face on a
/// B-spline surface, polynomial or rational (no separate NURBS form), its domain the surface's
/// natural box, one loop, and every use's pcurve on a side of that box (a spline pcurve whose
/// control points all share the side's u or v: by their convex hull, the whole pcurve lies on
/// it), or, on a polynomial surface, within a fit's accuracy of one ([`face_side`]).
///
/// # Errors
/// [`Error::Argument`] for a record of more or fewer faces or another surface;
/// [`Error::Unsupported`] for a face that is trimmed (or not proved untrimmed: a rational
/// pcurve, a pcurve off the box's sides, holes).
///
/// A planar sheet is taken through [`editable`] first by the net edits (`control_net`,
/// `move_cvs`, `move_net`, `rebuild`); `match_edge`, which names its edges by record index,
/// takes spline sheets only (a planar one's rebuilt edges would need the edge map).
#[allow(clippy::type_complexity)]
pub(crate) fn untrimmed(sheet: &Brep) -> Result<((&[f64], &[f64]), RecordNet<'_>)> {
    let [face] = sheet.faces.as_slice() else {
        return Err(Error::Argument);
    };
    untrimmed_face(face)
}

/// The knots `(u, v)` and net of `face`, when it is untrimmed, as [`untrimmed`] decides it for
/// a one-face sheet.
///
/// # Errors
/// As [`untrimmed`].
#[allow(clippy::type_complexity)]
pub(crate) fn untrimmed_face(face: &Face) -> Result<((&[f64], &[f64]), RecordNet<'_>)> {
    let (u_knots, v_knots, net) = match (&face.surface, &face.nurbs) {
        (
            Surface::Spline {
                u_knots,
                v_knots,
                points,
            },
            None,
        ) => (u_knots, v_knots, RecordNet::Plain(points)),
        (
            Surface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            },
            None,
        ) => (u_knots, v_knots, RecordNet::Rational(homogeneous)),
        _ => return Err(Error::Argument),
    };
    let (Natural::Range(u0, u1), Natural::Range(v0, v1)) = (
        knot_domain(u_knots, net.rows()),
        knot_domain(v_knots, net.cols()),
    ) else {
        return Err(Error::Argument);
    };
    let trimmed = Err(Error::Unsupported("a trimmed face"));
    if face.domain != [[u0, u1], [v0, v1]] {
        return trimmed;
    }
    let [Loop::Edges { edges }] = face.loops.as_slice() else {
        return trimmed;
    };
    if edges
        .iter()
        .any(|used| face_side(face, &used.pcurve).is_none())
    {
        return trimmed;
    }
    Ok(((u_knots, v_knots), net))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::ruled;
    use solidcore::nurbs::knots::Side;
    use solidcore_record::brep::Curve;

    /// The ruled sheet between two cubic splines, a one-face untrimmed sheet.
    fn sheet() -> Brep {
        let a = Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: vec![
                [0.0, 0.0, 0.0],
                [3.0, 0.0, 2.0],
                [6.0, 0.0, -1.0],
                [9.0, 0.0, 0.0],
            ],
        };
        let b = Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: vec![
                [0.0, 8.0, 1.0],
                [3.0, 8.0, 0.0],
                [6.0, 8.0, 2.0],
                [9.0, 8.0, 1.0],
            ],
        };
        ruled(&a, &b, false).unwrap()
    }

    /// A record whose edge an edit turned over (its two vertices swapped, each use the other way
    /// along it) lists its vertices out of the canonical order, which the record's check refuses:
    /// a box's first edge meets vertices 0 and 1, so turned it meets 1 first. Put in order, the
    /// record passes, every edge still ends at the points it did, and a record in order already
    /// comes back as it was. A vertex nothing uses is an error.
    #[test]
    fn a_turned_edge_s_vertices_go_back_in_order() {
        let (record, _) = crate::make_box([0.0; 3], [1.0, 2.0, 3.0])
            .unwrap()
            .to_record()
            .unwrap();
        let in_order = |b: &Brep| {
            let mut b = b.clone();
            number_vertices(&mut b).map(|()| b)
        };
        assert_eq!(in_order(&record).unwrap(), record);
        let mut turned = record.clone();
        assert_eq!(turned.edges[0].vertices, [0, 1]);
        turned.edges[0].vertices.swap(0, 1);
        for r in turned.edges[0].uses.clone() {
            let u = use_mut(&mut turned, r.face, r.r#loop, r.position).unwrap();
            u.forward = !u.forward;
        }
        for r in &mut turned.edges[0].uses {
            r.upper = !r.upper;
        }
        let out_of_order = crate::record_check::validate_built(&turned).unwrap_err();
        assert!(
            out_of_order.0.contains("vertices out of canonical order"),
            "{out_of_order:?}"
        );
        let ends = |b: &Brep| -> Vec<[[f64; 3]; 2]> {
            let at = |v: u32| b.vertices[v as usize].point;
            b.edges.iter().map(|e| e.vertices.map(at)).collect()
        };
        let fixed = in_order(&turned).unwrap();
        assert_eq!(fixed.edges[0].vertices, [0, 1]);
        assert_eq!(ends(&fixed), ends(&turned));
        crate::record_check::validate_built(&fixed).unwrap();
        let loose = solidcore_record::brep::Vertex {
            point: [0.0; 3],
            tolerance: 1e-6,
        };
        let mut extra = record.clone();
        extra.vertices.push(loose);
        assert!(matches!(in_order(&extra), Err(Error::Argument)));
    }

    /// A spline sheet is not rebuilt: `editable` hands the record back borrowed (not converted),
    /// so every net edit of a spline sheet reads and makes exactly what it did before planar
    /// sheets were taken.
    #[test]
    fn a_spline_sheet_is_edited_as_it_is() {
        let s = sheet();
        match editable(&s).unwrap() {
            Cow::Borrowed(b) => assert_eq!(b, &s),
            Cow::Owned(_) => panic!("a spline sheet was rebuilt"),
        }
    }

    #[test]
    fn a_ruled_sheets_net_is_its_two_curves() {
        let net = control_net(&sheet()).unwrap();
        assert_eq!(net.rows * net.cols, net.points.len());
        // one direction runs along the curves (4 points), the other across (2)
        assert!(
            (net.rows, net.cols) == (4, 2) || (net.rows, net.cols) == (2, 4),
            "{net:?}"
        );
        for corner in [
            [0.0, 0.0, 0.0],
            [9.0, 0.0, 0.0],
            [0.0, 8.0, 1.0],
            [9.0, 8.0, 1.0],
        ] {
            assert!(net.points.contains(&corner), "{corner:?} in {net:?}");
        }
    }

    /// The point of a sheet record's surface at `(u, v)`, by the kernel's evaluator.
    fn at(sheet: &Brep, u: f64, v: f64) -> [f64; 3] {
        let ((uk, vk), net) = untrimmed(sheet).unwrap();
        let p = kernel_surface(uk, vk, net)
            .unwrap()
            .eval(u, v, Side::Left, Side::Left)
            .unwrap();
        [p.x, p.y, p.z]
    }

    /// A ruled sheet between two cubics of six control points (interior knots 1/3 and 2/3).
    fn long_sheet() -> Brep {
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0, 1.0, 1.0];
        let row = |y: f64| Curve::Spline {
            knots: knots.clone(),
            points: (0..6)
                .map(|i| [f64::from(i) * 2.0, y, f64::from(i % 2)])
                .collect(),
        };
        ruled(&row(0.0), &row(5.0), false).unwrap()
    }

    #[test]
    fn moving_one_cv_changes_only_its_local_span() {
        let s = long_sheet();
        let net = control_net(&s).unwrap();
        // the direction along the curves has six points; the first of them reaches only the
        // first third of it
        let (along_u, first) = (net.rows == 6, (0, 0));
        let moved = move_cvs(&s, &[(first, [0.0, 0.0, 3.0])]).unwrap();
        let after = control_net(&moved).unwrap();
        assert_eq!((after.rows, after.cols), (net.rows, net.cols));
        assert_eq!(after.points[0], [0.0, 0.0, 3.0]);
        assert_eq!(&after.points[1..], &net.points[1..]);
        for i in 0..=20 {
            for j in 0..=20 {
                let (a, b) = (f64::from(i) / 20.0, f64::from(j) / 20.0);
                let along = if along_u { a } else { b };
                let (p, q) = (at(&s, a, b), at(&moved, a, b));
                if along >= 1.0 / 3.0 {
                    assert!(
                        p.iter().zip(q).all(|(x, y)| (x - y).abs() < 1e-12),
                        "moved outside its span at ({a}, {b}): {p:?} and {q:?}"
                    );
                }
            }
        }
        // the moved point's span did move
        let (a, b) = if along_u { (0.05, 0.0) } else { (0.0, 0.05) };
        assert_ne!(at(&s, a, b), at(&moved, a, b));
        // bad moves
        assert_eq!(
            move_cvs(&s, &[((net.rows, 0), [0.0; 3])]),
            Err(Error::Argument)
        );
        assert_eq!(
            move_cvs(&s, &[((0, 0), [f64::NAN, 0.0, 0.0])]),
            Err(Error::Argument)
        );
    }

    #[test]
    fn a_row_move_moves_exactly_that_row() {
        let s = long_sheet();
        let net = control_net(&s).unwrap();
        let delta = [0.0, 0.0, 1.0];
        let last = net.rows - 1;
        for falloff in [
            None,
            Some(Falloff {
                radius: 0,
                shape: Shape::Smooth,
            }),
        ] {
            let moved = move_net(&s, &Picks::Rows(vec![last]), delta, falloff).unwrap();
            let after = control_net(&moved).unwrap();
            assert_eq!((after.rows, after.cols), (net.rows, net.cols));
            for (n, (p, q)) in net.points.iter().zip(&after.points).enumerate() {
                if n / net.cols == last {
                    assert_eq!(*q, [p[0], p[1], p[2] + 1.0], "point {n}");
                } else {
                    assert_eq!(p, q, "point {n}");
                }
            }
        }
        // a column the same way
        let moved = move_net(&s, &Picks::Columns(vec![0]), delta, None).unwrap();
        let after = control_net(&moved).unwrap();
        for (n, (p, q)) in net.points.iter().zip(&after.points).enumerate() {
            if n % net.cols == 0 {
                assert_eq!(*q, [p[0], p[1], p[2] + 1.0], "point {n}");
            } else {
                assert_eq!(p, q, "point {n}");
            }
        }
    }

    #[test]
    fn falloff_weights_are_one_at_the_pick_zero_past_the_radius_and_monotone() {
        assert_eq!(falloff_weight(None, 0), 1.0);
        assert_eq!(falloff_weight(None, 1), 0.0);
        for shape in [Shape::Linear, Shape::Smooth] {
            let f = Some(Falloff { radius: 3, shape });
            let w: Vec<f64> = (0..8).map(|d| falloff_weight(f, d)).collect();
            assert_eq!(w[0], 1.0, "{shape:?}");
            assert!(
                w[1..=3].iter().all(|&x| x > 0.0 && x < 1.0),
                "{shape:?}: {w:?}"
            );
            assert!(w[4..].iter().all(|&x| x == 0.0), "{shape:?}: {w:?}");
            assert!(
                w.windows(2).all(|p| p[1] < p[0] || p[1] == 0.0),
                "{shape:?}: {w:?}"
            );
            // the table: a point pick's distance is its square ring on the net
            let table = net_weights(9, 7, &Picks::Cvs(vec![(4, 3)]), f).unwrap();
            assert_eq!(table.len(), 63);
            for i in 0..9_usize {
                for j in 0..7_usize {
                    let d = i.abs_diff(4).max(j.abs_diff(3));
                    assert_eq!(table[i * 7 + j], w[d], "{shape:?} at ({i}, {j})");
                }
            }
        }
        // the smooth shape is flat at the pick: it falls less over the first step
        let (linear, smooth) = (
            falloff_weight(
                Some(Falloff {
                    radius: 3,
                    shape: Shape::Linear,
                }),
                1,
            ),
            falloff_weight(
                Some(Falloff {
                    radius: 3,
                    shape: Shape::Smooth,
                }),
                1,
            ),
        );
        assert!(smooth > linear, "{smooth} {linear}");
        // rows and columns by their one index
        let rows = net_weights(
            5,
            3,
            &Picks::Rows(vec![0]),
            Some(Falloff {
                radius: 1,
                shape: Shape::Linear,
            }),
        )
        .unwrap();
        assert_eq!(
            rows,
            vec![1.0, 1.0, 1.0, 0.5, 0.5, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        );
        // bad picks
        assert_eq!(
            net_weights(5, 3, &Picks::Rows(vec![]), None),
            Err(Error::Argument)
        );
        assert_eq!(
            net_weights(5, 3, &Picks::Rows(vec![5]), None),
            Err(Error::Argument)
        );
        assert_eq!(
            net_weights(5, 3, &Picks::Columns(vec![3]), None),
            Err(Error::Argument)
        );
        assert_eq!(
            net_weights(5, 3, &Picks::Cvs(vec![(0, 3)]), None),
            Err(Error::Argument)
        );
        assert_eq!(
            net_weights(0, 3, &Picks::Rows(vec![0]), None),
            Err(Error::Argument)
        );
    }

    #[test]
    fn a_soft_move_moves_each_point_by_its_weight() {
        let s = bicubic();
        let net = control_net(&s).unwrap();
        let f = Some(Falloff {
            radius: 1,
            shape: Shape::Linear,
        });
        let picks = Picks::Cvs(vec![(1, 1)]);
        let moved = move_net(&s, &picks, [0.0, 0.0, 2.0], f).unwrap();
        let after = control_net(&moved).unwrap();
        let weights = net_weights(net.rows, net.cols, &picks, f).unwrap();
        for (n, ((p, q), w)) in net
            .points
            .iter()
            .zip(&after.points)
            .zip(&weights)
            .enumerate()
        {
            assert_eq!((q[0], q[1]), (p[0], p[1]), "point {n}");
            assert!(
                (q[2] - (p[2] + 2.0 * w)).abs() <= 1e-15 * (1.0 + p[2].abs()),
                "point {n}: {p:?} to {q:?}, weight {w}"
            );
        }
        // the pick by the whole delta, its ring by half, the rest not at all
        assert_eq!(weights[5], 1.0);
        assert_eq!(weights[0], 0.5);
        assert_eq!(weights[3 * 4 + 3], 0.0);
        assert_eq!(after.points[15], net.points[15]);
        // bad moves
        assert_eq!(
            move_net(&s, &picks, [f64::NAN, 0.0, 0.0], f),
            Err(Error::Argument)
        );
        assert_eq!(
            move_net(&s, &Picks::Cvs(vec![(4, 0)]), [0.0; 3], f),
            Err(Error::Argument)
        );
    }

    /// The Coons sheet of four bent cubic Bézier sides: a bicubic Bézier patch.
    fn bicubic() -> Brep {
        let side = |points: [[f64; 3]; 4]| Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: points.to_vec(),
        };
        crate::surface::boundary(&[
            side([
                [0.0, 0.0, 0.0],
                [3.0, 0.0, 2.0],
                [6.0, 0.0, -1.0],
                [9.0, 0.0, 0.0],
            ]),
            side([
                [9.0, 0.0, 0.0],
                [9.0, 3.0, 1.0],
                [9.0, 6.0, -2.0],
                [9.0, 9.0, 0.0],
            ]),
            side([
                [9.0, 9.0, 0.0],
                [6.0, 9.0, 2.0],
                [3.0, 9.0, 1.0],
                [0.0, 9.0, 0.0],
            ]),
            side([
                [0.0, 9.0, 0.0],
                [0.0, 6.0, -1.0],
                [0.0, 3.0, 2.0],
                [0.0, 0.0, 0.0],
            ]),
        ])
        .unwrap()
    }

    #[test]
    fn a_bicubic_rebuilt_into_its_own_space_is_itself() {
        let s = bicubic();
        let net = control_net(&s).unwrap();
        assert_eq!((net.rows, net.cols), (4, 4), "{net:?}");
        let (r, bound) = rebuild(&s, 3, 3, 1, 1, 1e-9).unwrap();
        assert!(bound < 1e-9, "{bound}");
        for i in 0..=10 {
            for j in 0..=10 {
                let (a, b) = (f64::from(i) / 10.0, f64::from(j) / 10.0);
                let (p, q) = (at(&s, a, b), at(&r, a, b));
                assert!(p.iter().zip(q).all(|(x, y)| (x - y).abs() <= bound));
            }
        }
    }

    #[test]
    fn a_rebuild_past_the_tolerance_is_refused_with_its_bound() {
        let s = bicubic();
        // the bent patch is no bilinear one
        assert!(matches!(
            rebuild(&s, 1, 1, 2, 2, 1e-6),
            Err(Error::PastTolerance { bound }) if bound > 1e-6
        ));
        // and a looser tolerance takes the same fit
        let (_, bound) = rebuild(&s, 2, 2, 2, 2, 100.0).unwrap();
        assert!(bound > 0.0 && bound <= 100.0);
        // bad arguments
        assert_eq!(rebuild(&s, 0, 3, 1, 1, 1.0), Err(Error::Argument));
        assert_eq!(rebuild(&s, 3, 3, 0, 1, 1.0), Err(Error::Argument));
        assert_eq!(rebuild(&s, 3, 3, 1, 1, f64::NAN), Err(Error::Argument));
        assert_eq!(
            rebuild(&s, 3, 3, 4094, 1, 1.0),
            Err(Error::Argument),
            "4097 points"
        );
    }

    /// The bilinear patch of one span each way (two control points each way, the least a
    /// B-spline has) is a rebuild like any other: it runs through the corners and is refused
    /// only by its bound.
    #[test]
    fn a_one_span_bilinear_rebuild_runs_through_the_corners() {
        let s = bicubic();
        assert!(matches!(
            rebuild(&s, 1, 1, 1, 1, 1e-6),
            Err(Error::PastTolerance { bound }) if bound > 1e-6
        ));
        let (r, bound) = rebuild(&s, 1, 1, 1, 1, 100.0).unwrap();
        let net = control_net(&r).unwrap();
        assert_eq!((net.rows, net.cols), (2, 2));
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let (p, q) = (at(&s, u, v), at(&r, u, v));
            assert!(
                p.iter().zip(q).all(|(x, y)| (x - y).abs() <= 1e-12),
                "{p:?} {q:?}"
            );
        }
        assert!(bound > 0.0);
    }

    #[test]
    fn a_surface_on_unclamped_knots_is_not_sampled() {
        // the bicubic's u knots made unclamped on the same domain [0, 1]: its face, box and
        // sides unchanged, so it reads as untrimmed, but its ends are no clamped ends
        let mut s = bicubic();
        let Surface::Spline { u_knots, .. } = &mut s.faces[0].surface else {
            panic!("a spline sheet")
        };
        *u_knots = vec![-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0];
        assert!(control_net(&s).is_ok());
        assert_eq!(rebuild(&s, 3, 3, 1, 1, 1.0), Err(Error::Argument));
    }

    #[test]
    fn a_record_of_other_faces_or_a_trimmed_face_is_refused() {
        let mut two = sheet();
        let face = two.faces[0].clone();
        two.faces.push(face);
        assert_eq!(control_net(&two), Err(Error::Argument));
        let mut smaller = sheet();
        smaller.faces[0].domain[0][1] *= 0.5;
        assert_eq!(
            control_net(&smaller),
            Err(Error::Unsupported("a trimmed face"))
        );
    }

    /// [`sheet`] with the pcurve on one side of its box moved `by` into the box.
    fn inside(by: f64) -> Brep {
        let mut s = sheet();
        let face = &mut s.faces[0];
        let [[u0, _], [v0, _]] = face.domain;
        let Loop::Edges { edges } = &mut face.loops[0] else {
            panic!("a sheet's loop of edges")
        };
        let mut moved = 0;
        for used in edges {
            let Curve2::Spline { points, .. } = &mut *used.pcurve else {
                panic!("a spline pcurve")
            };
            for (k, at) in [(0, u0), (1, v0)] {
                if moved == 0 && points.iter().all(|p| p.get(k) == Some(&at)) {
                    for p in points.iter_mut() {
                        p[k] += by;
                    }
                    moved += 1;
                }
            }
        }
        assert_eq!(moved, 1);
        s
    }

    /// An edge fitted on its own lies a fit's accuracy off its surface's side, here 2 x 10⁻⁸ of
    /// a box of [0, 1] on a patch a few mm across, which is no trim: the face reads as untrimmed
    /// and its net as the exact sheet's. A boundary 10⁻³ inside is a trim.
    #[test]
    fn a_boundary_a_fit_off_a_side_is_no_trim() {
        let fitted = inside(2e-8);
        assert!(!face_surface_net(&fitted, 0, 1000).unwrap().trimmed);
        assert_eq!(control_net(&fitted), control_net(&sheet()));
        let cut = inside(1e-3);
        assert!(face_surface_net(&cut, 0, 1000).unwrap().trimmed);
        assert_eq!(control_net(&cut), Err(Error::Unsupported("a trimmed face")));
    }

    /// A ruled sheet between two cubic Béziers reads as a 4 by 2 net (or 2 by 4: the kernel
    /// picks which way u runs): degree 3 along the curves on the knots 0, 0, 0, 0, 1, 1, 1, 1
    /// and degree 1 across them on 0, 0, 1, 1, both clamped, neither periodic, on the box
    /// [0, 1] x [0, 1]; one face, untrimmed, polynomial, used by its shell.
    #[test]
    fn a_ruled_sheets_face_net_reports_its_knots_and_degrees() {
        let s = sheet();
        let read = face_surface_net(&s, 0, 1000).unwrap();
        let net = &read.net;
        let along_u = net.rows == 4;
        assert_eq!(
            (net.rows, net.cols),
            if along_u { (4, 2) } else { (2, 4) },
            "{net:?}"
        );
        let (cubic, linear) = (
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        );
        if along_u {
            assert_eq!(net.degree, [3, 1]);
            assert_eq!(net.knots, [cubic, linear]);
        } else {
            assert_eq!(net.degree, [1, 3]);
            assert_eq!(net.knots, [linear, cubic]);
        }
        assert_eq!(net.clamped, [true, true]);
        assert_eq!(net.periodic, [false, false]);
        assert_eq!(net.domain, [[0.0, 1.0], [0.0, 1.0]]);
        assert!(net.weights.is_empty() && net.ties.is_empty(), "{net:?}");
        assert!(!read.rational && !read.trimmed, "{read:?}");
        assert!(read.same_sense.is_some(), "its shell uses it");
        // the same net the edits read
        let edit = control_net(&s).unwrap();
        assert_eq!(*net, edit);
    }

    /// A trimmed face's net reads (its whole surface's), flagged trimmed; a face on a plane is
    /// refused by its kind, a net past the cap by its size, a face past the list by its index;
    /// a surface on periodic knots says so.
    #[test]
    fn a_face_net_reads_trimmed_faces_and_refuses_by_kind_and_size() {
        let mut smaller = sheet();
        smaller.faces[0].domain[0][1] *= 0.5;
        let read = face_surface_net(&smaller, 0, 1000).unwrap();
        assert!(read.trimmed);
        assert_eq!(read.edit_refusal(), Some(NetRefusal::Trimmed));
        assert_eq!(
            face_surface_net(&sheet(), 0, 1000).unwrap().edit_refusal(),
            None
        );
        assert_eq!(read.net, face_surface_net(&sheet(), 0, 1000).unwrap().net);
        assert_eq!(
            face_surface_net(&sheet(), 0, 7),
            Err(NetRefusal::TooLarge { count: 8, max: 7 })
        );
        assert_eq!(
            face_surface_net(&sheet(), 1, 1000),
            Err(NetRefusal::NoFace { face: 1, faces: 1 })
        );
        let cube = crate::make_box([0.0; 3], [1.0, 2.0, 3.0])
            .unwrap()
            .to_record()
            .unwrap()
            .0;
        assert_eq!(
            face_surface_net(&cube, 0, 1000),
            Err(NetRefusal::NotSpline { kind: "plane" })
        );
        let mut unclamped = bicubic();
        let Surface::Spline { u_knots, .. } = &mut unclamped.faces[0].surface else {
            panic!("a spline sheet")
        };
        *u_knots = vec![-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0];
        let read = face_surface_net(&unclamped, 0, 1000).unwrap();
        assert_eq!(read.edit_refusal(), Some(NetRefusal::Periodic));
        let net = read.net;
        assert_eq!(
            (net.clamped, net.periodic, net.domain),
            ([false, true], [true, false], [[0.0, 1.0], [0.0, 1.0]])
        );
    }

    /// The bicubic's net with the knot 0.5 inserted once along u (Boehm's insertion into a
    /// cubic Bézier: every new point halfway between two old ones, *The NURBS Book* §5.2):
    /// five rows on the u knots 0, 0, 0, 0, 0.5, 1, 1, 1, 1, the same surface exactly.
    fn bicubic_refined() -> Brep {
        let mut s = bicubic();
        let Surface::Spline {
            u_knots, points, ..
        } = &mut s.faces[0].surface
        else {
            panic!("a spline sheet")
        };
        let half = |a: [f64; 3], b: [f64; 3]| {
            [
                0.5 * (a[0] + b[0]),
                0.5 * (a[1] + b[1]),
                0.5 * (a[2] + b[2]),
            ]
        };
        let p = points.clone();
        let cols = p[0].len();
        let row = |f: &dyn Fn(usize) -> [f64; 3]| (0..cols).map(f).collect::<Vec<[f64; 3]>>();
        *points = vec![
            row(&|j| p[0][j]),
            row(&|j| half(p[0][j], p[1][j])),
            row(&|j| half(p[1][j], p[2][j])),
            row(&|j| half(p[2][j], p[3][j])),
            row(&|j| p[3][j]),
        ];
        *u_knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        s
    }

    /// A smooth net has nothing to say: no near points, no creases, no knot to remove (the
    /// bicubic has none inside).
    #[test]
    fn a_smooth_bicubic_checks_clean() {
        let check = face_net_check(&bicubic(), 0, 1000, 0.2).unwrap();
        assert!(
            check.findings.near.is_empty() && check.findings.creases.is_empty(),
            "{check:?}"
        );
        assert_eq!(check.knots, KnotCheck::NoneRemovable);
        assert!(check.findings.spacing > 0.0);
    }

    /// The bicubic with a knot inserted is over-specified: the kernel removes the inserted knot
    /// again, back to 4 by 4 points, within rounding of the surface (its certified bound), and
    /// at either preset tolerance.
    #[test]
    fn an_inserted_knot_is_removable_within_the_tolerance() {
        let s = bicubic_refined();
        let read = face_surface_net(&s, 0, 1000).unwrap();
        assert_eq!((read.net.rows, read.net.cols), (5, 4));
        assert!(!read.trimmed, "{read:?}");
        for tol in [0.2, 0.05] {
            let check = face_net_check(&s, 0, 1000, tol).unwrap();
            let KnotCheck::Removable {
                removed,
                count,
                bound,
            } = check.knots
            else {
                panic!("removable at {tol}: {check:?}")
            };
            assert_eq!(count, [4, 4]);
            assert_eq!(
                removed,
                [
                    vec![RemovedKnot {
                        value: 0.5,
                        times: 1
                    }],
                    vec![]
                ]
            );
            assert!((0.0..1e-9).contains(&bound), "{bound}");
        }
        // a tolerance that is no positive number checks no knots, and says so
        for tol in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                face_net_check(&s, 0, 1000, tol).unwrap().knots,
                KnotCheck::Skipped(KnotSkip::Tolerance)
            );
        }
        // refusals as the net's read
        assert_eq!(
            face_net_check(&s, 0, 19, 0.2),
            Err(NetRefusal::TooLarge { count: 20, max: 19 })
        );
        assert_eq!(
            face_net_check(&s, 3, 1000, 0.2),
            Err(NetRefusal::NoFace { face: 3, faces: 1 })
        );
    }

    /// A knot whose removal moves the surface past the tolerance stays: the bent bicubic refined
    /// and then one inner point moved by 1 is no longer a cubic Bézier within 0.05.
    #[test]
    fn a_needed_knot_is_not_removable() {
        let mut s = bicubic_refined();
        let Surface::Spline { points, .. } = &mut s.faces[0].surface else {
            panic!("a spline sheet")
        };
        points[2][1][2] += 1.0;
        let check = face_net_check(&s, 0, 1000, 0.05).unwrap();
        assert_eq!(check.knots, KnotCheck::NoneRemovable, "{check:?}");
    }

    /// A knot edit of face 0 of a sheet, its edges free, no continuity kept.
    fn knot_edit(
        s: &Brep,
        make: Make,
        tolerance: f64,
    ) -> std::result::Result<(Brep, EditReport), EditRefusal> {
        let limits = EditLimits {
            tolerance,
            keep: None,
        };
        edit_faces_with(s, &[FaceMake { face: 0, make }], &limits)
    }

    /// `value` in u, `times` times.
    fn in_u(value: f64, times: usize) -> KnotTimes {
        KnotTimes {
            direction: Direction::U,
            value,
            times,
        }
    }

    /// #26034 step 4: inserting the knot 0.5 into the bicubic's u knots is Boehm's insertion into
    /// a cubic Bézier (*The NURBS Book* §5.2, every alpha 1/2): the net `bicubic_refined` writes
    /// down by hand, five rows on 0, 0, 0, 0, 0.5, 1, 1, 1, 1. The surface is the same, so its
    /// certified bound is rounding, and the sheet's four edges stay free.
    #[test]
    fn an_inserted_knot_is_boehm_s_net_and_moves_nothing() {
        let (after, report) =
            knot_edit(&bicubic(), Make::InsertKnots(vec![in_u(0.5, 1)]), 1e-9).unwrap();
        let f = report.faces[0];
        assert_eq!(
            (f.before.count, f.after.count),
            ([4, 4], [5, 4]),
            "{report:?}"
        );
        assert_eq!(f.after.degree, [3, 3]);
        assert!(f.bound < 1e-12, "{f:?}");
        assert!(
            report.edges.iter().all(|e| e.kind == EdgeKind::Free),
            "{report:?}"
        );
        let (made, hand) = (
            face_net(&after, 0).unwrap(),
            face_net(&bicubic_refined(), 0).unwrap(),
        );
        assert_eq!(made.knots, hand.knots);
        for (a, b) in made.points.iter().zip(&hand.points) {
            assert!((0..3).all(|k| (a[k] - b[k]).abs() <= 1e-12), "{a:?} {b:?}");
        }
    }

    /// #26034 step 4: a removal of every removable knot takes out what `face_net_check` reports,
    /// the same call: the refined bicubic back to 4 by 4 within rounding, after which the check
    /// finds nothing to remove and a second removal is refused as having none.
    #[test]
    fn a_removal_takes_out_what_the_check_reports() {
        let s = bicubic_refined();
        let KnotCheck::Removable { count, .. } = face_net_check(&s, 0, 1000, 0.05).unwrap().knots
        else {
            panic!("the inserted knot is removable")
        };
        // the plain bicubic is 4 by 4 (one span each way); its refinement adds 0.5 once along u
        assert_eq!(count, [4, 4]);
        let (after, report) = knot_edit(&s, Make::RemoveKnots(None), 0.05).unwrap();
        let f = report.faces[0];
        assert_eq!(
            (f.before.count, f.after.count),
            ([5, 4], count),
            "{report:?}"
        );
        assert!(f.bound < 1e-9, "{f:?}");
        assert_eq!(
            face_net_check(&after, 0, 1000, 0.05).unwrap().knots,
            KnotCheck::NoneRemovable
        );
        assert_eq!(
            knot_edit(&after, Make::RemoveKnots(None), 0.05).err(),
            Some(EditRefusal::NoneRemovable {
                face: 0,
                net: f.after
            })
        );
    }

    /// #26034 step 4: a named knot is removed whatever it moves, and the certified bound then
    /// keeps or refuses it. The refined bicubic with its inner point (2, 1) raised by d = 1:
    /// removing 0.5 (single, cubic) solves for points 1 and 3 from their outer neighbours and
    /// only checks point 2 (*The NURBS Book* A5.8), so the result is the unraised bicubic
    /// exactly. The difference is d N2(u) B1(v) along z; refined to Bézier pieces, N2's
    /// coefficients on 0, 0, 0, 0, 0.5, 0.5, 0.5, 1, 1, 1, 1 are (0, 0, 1/2, 1/2, 1/2, 0, 0)
    /// (0.5 inserted twice, every alpha 1/2) and B1's are (0, 1, 0, 0), so the largest Bézier
    /// control distance, the certified bound, is d / 2 = 0.5. Past a 0.05 tolerance it is
    /// refused with that bound; within 1 it is made, 4 by 4.
    #[test]
    fn a_named_knot_past_the_tolerance_is_refused_with_its_bound() {
        let mut s = bicubic_refined();
        let Surface::Spline { points, .. } = &mut s.faces[0].surface else {
            panic!("a spline sheet")
        };
        points[2][1][2] += 1.0;
        let refused = knot_edit(&s, Make::RemoveKnots(Some(vec![in_u(0.5, 1)])), 0.05);
        let Err(EditRefusal::PastTolerance { face: 0, bound }) = refused else {
            panic!("refused past the tolerance: {refused:?}")
        };
        assert!((bound - 0.5).abs() <= 1e-9, "{bound}");
        let (_, report) = knot_edit(&s, Make::RemoveKnots(Some(vec![in_u(0.5, 1)])), 1.0).unwrap();
        let f = report.faces[0];
        assert_eq!(f.after.count, [4, 4]);
        assert!((f.bound - 0.5).abs() <= 1e-9, "{f:?}");
    }

    /// #26034 step 4: a knot edit's arguments are refused by name before anything is made.
    #[test]
    fn a_knot_edit_s_arguments_are_refused() {
        let s = bicubic_refined();
        let argument = |make: Make| {
            let got = knot_edit(&s, make, 0.05);
            assert!(matches!(got, Err(EditRefusal::Argument(_))), "{got:?}");
        };
        // past the degree (0.5 is there once: 1 + 3 > 3)
        argument(Make::InsertKnots(vec![in_u(0.5, 3)]));
        // none, none at all, not finite, both ways at once
        argument(Make::InsertKnots(Vec::new()));
        argument(Make::InsertKnots(vec![in_u(0.5, 0)]));
        argument(Make::InsertKnots(vec![in_u(f64::NAN, 1)]));
        argument(Make::RemoveKnots(Some(vec![KnotTimes {
            direction: Direction::UV,
            value: 0.5,
            times: 1,
        }])));
        // more often than it is there
        argument(Make::RemoveKnots(Some(vec![in_u(0.5, 2)])));
        // 0.5 twice more makes it three times, the degree: a knot line of position only
        let (_, report) = knot_edit(&s, Make::InsertKnots(vec![in_u(0.5, 2)]), 1e-9).unwrap();
        assert_eq!(report.faces[0].after.count, [7, 4]);
    }

    /// A knot value the face cannot take is refused with one it can. The refined bicubic's u knots
    /// run from 0 to 1 with 0.5 inside, its v knots 0 to 1 with none inside: an end or a value past
    /// them is refused with the ends 0 and 1, to insert or to remove; a value inside that is no
    /// knot is refused with the nearest one, 0.5 along u and none along v. With 0.25 inserted too,
    /// 0.3 is 0.05 from 0.25 and 0.2 from 0.5, and 0.375 as near to both takes the smaller.
    #[test]
    fn a_knot_the_face_cannot_take_is_refused_with_one_it_can() {
        let s = bicubic_refined();
        for value in [0.0, 1.0, 1.5, -2.0] {
            let knot = in_u(value, 1);
            let refused = Some(EditRefusal::KnotOutside {
                face: 0,
                knot,
                ends: [0.0, 1.0],
            });
            for make in [
                Make::InsertKnots(vec![knot]),
                Make::RemoveKnots(Some(vec![knot])),
            ] {
                assert_eq!(knot_edit(&s, make, 0.05).err(), refused, "{value}");
            }
        }
        let not_a_knot = |s: &Brep, knot: KnotTimes, nearest: Option<f64>| {
            assert_eq!(
                knot_edit(s, Make::RemoveKnots(Some(vec![knot])), 0.05).err(),
                Some(EditRefusal::NotAKnot {
                    face: 0,
                    knot,
                    nearest
                })
            );
        };
        not_a_knot(&s, in_u(0.25, 1), Some(0.5));
        let along_v = KnotTimes {
            direction: Direction::V,
            ..in_u(0.25, 1)
        };
        not_a_knot(&s, along_v, None);
        let (two, _) = knot_edit(&s, Make::InsertKnots(vec![in_u(0.25, 1)]), 1e-9).unwrap();
        not_a_knot(&two, in_u(0.3, 1), Some(0.25));
        not_a_knot(&two, in_u(0.375, 1), Some(0.25));
    }
}
