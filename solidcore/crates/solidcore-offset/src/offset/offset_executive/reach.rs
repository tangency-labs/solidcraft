//! How far past its face an offset face's surface must reach for the offsets of its
//! neighbours to meet its own: the margin the offset executive extends each surface by before
//! it intersects the offsets (not upstream: upstream extends every surface by five offset
//! distances).
//!
//! At a point `p` of an edge between a face `F` (unit normal `nF`, binormal `bF` into `F`,
//! offset `dF`) and its neighbour `G` (unit normal `nG`, offset `dG`), `c = nF·nG`, the
//! offsets' tangent planes `(x − p)·nF = dF` and `(x − p)·nG = dG` meet on the line through
//! `p + a nF + β nG`, `a + β c = dF`, `a c + β = dG`. Its foot on `F`'s tangent plane lies
//! past the edge (along the outward binormal `m = −bF`) by the edge's signed reach
//!
//! ```text
//! r = β (nG·m),   β = (dG − c dF) / (1 − c²)   ( = d / (1 + c) where dF = dG = d ),
//! ```
//!
//! `d·cot(α / 2)` for equal offsets, `α` the sector angle of the solid between the faces:
//! `d` across a box's edge, `0` across a tangent edge, negative where the offsets meet inside
//! `F`. At a vertex where `F`'s edge uses meet with reaches `r1`, `r2` and outward binormals
//! `m1`, `m2`, the offset corner's foot `x` on the tangent plane solves `x·m1 = r1`,
//! `x·m2 = r2`, at `|x|` from the vertex.
//!
//! Each foot is within `|r|` (`|x|` at a corner) of a point of the face, so within that of the
//! face's surface's box, however far the meeting runs along the face: an inward meeting that
//! leaves the face across another of its edges (a hole's offset growing past a side) is held
//! as well as an outward one. The reach of a face is the largest of these, sampled along each
//! edge (its sector angle varies) and at each corner. Faces whose offsets never meet, a knife
//! edge's (`c = −1` for equal offsets) or tangent faces offset apart (`c = 1`, `dF ≠ dG`),
//! add nothing: no extension makes them meet.
//!
//! An extension meets its distance at the middle of each side, and a reach is needed at every
//! station. [`shortest_across`] bounds the length across a B-spline's sides from below, for
//! the executive to ask again where the rows narrow along a side (#2908; the measurements and
//! the choice of asking again are `MarkusReichart`'s on #2926). Analytic faces are left as
//! they were.

use crate::blend::fillet_section::certificate::{
    curve_derivs_over, curve_derivs_over_about, NurbsCurve,
};
use crate::blend::fillet_section::interval::{box3, round_up, Ivl};
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::as_b_spline;
use crate::curve::curve::CurveKind;
use crate::error::offset::OffsetFailure;
use crate::error::Failure;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::certified;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::{sqrt, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point2, EFF_ZERO};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::p2::IsoCurveOptions;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::nurbs_crv::create_bez_segments;
use crate::surface::extend::{
    round_the_axis, AxisRun, ConeForm, Continuity, ExtendRefusal, ExtendedSides, SideExtension,
    TorusForm,
};
use crate::surface::implicit::{self, AnalyticSupport, Implicit};
use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use crate::surface::recognise::{analytic_of, revolved_arc_of};
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::{p1 as eu, p2 as eu2, p3 as eu3};
use crate::topology::{edge, loopuse, Brep, EdgeuseId, FaceId, FaceuseId};
use std::collections::{BTreeMap, BTreeSet};

mod crossing;
mod deep_corner;
mod net;
mod opening;
mod opening_sides;
mod quadric;
mod turns;

pub(in crate::offset) use deep_corner::walls_past_deep_corners;
pub(in crate::offset) use opening::{opening_crossing, smooth_openings, Held};

const OP: &str = "offset::offset_executive::reach::extension_reach";
const LOCAL_OP: &str = "offset::offset_executive::reach::local_extension_reach";

/// The number of intervals each edge is sampled at for its sector angle.
const EDGE_SAMPLES: u32 = 8;

/// One end of an edge use, as the corner beside it reads it.
#[derive(Debug, Clone, Copy)]
struct End {
    /// The signed reach past the edge.
    reach: f64,
    /// The outward binormal (away from the face, perpendicular to the edge).
    outward: Vec3,
}

/// The signed reach past the edge of a face offset by `own` whose neighbour is offset by
/// `other`, from their unit normals and the face's outward binormal (module docs); zero where
/// the offsets do not meet: faces folded back on each other (equal offsets) or tangent to
/// each other (different offsets: their offsets run apart), each within `tangent_sine`, the
/// sine of the tangency tolerance.
fn signed_reach(
    n_own: Vec3,
    n_other: Vec3,
    outward: Vec3,
    own: f64,
    other: f64,
    tangent_sine: f64,
) -> f64 {
    let c = n_own.dot(n_other);
    let sine_squared = (tangent_sine * tangent_sine).max(EFF_ZERO);
    #[allow(clippy::float_cmp)] // the same offset, not a computed value
    let beta = if own == other {
        // 1 + c = 1 - cos(θ) ≈ θ² / 2 for normals θ off opposite
        let denominator = 1.0 + c;
        if denominator <= 0.5 * sine_squared {
            return 0.0;
        }
        own / denominator
    } else {
        // 1 - c² = sin²(θ) for normals θ apart
        let denominator = 1.0 - c * c;
        if denominator <= sine_squared {
            return 0.0;
        }
        (other - c * own) / denominator
    };
    beta * n_other.dot(outward)
}

/// The signed reach past `eu`'s edge at `parameter` (module docs), with `eu`'s outward
/// binormal there, and whether the edge has a neighbour (zero reach without).
fn edge_reach(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    parameter: f64,
    offset: f64,
    unmoved: &[FaceId],
    tangent_sine: f64,
) -> Result<(End, bool)> {
    let options = eu3::BinormalOptions::default();
    let own = eu3::evaluate_binormal(k, b, eu, parameter, false, &options)?;
    let outward = -own.binormal;
    // A seam's radial is on the face itself (its offset continues across), a lamina
    // edge's is its mate on the face's other side (its offset is closed by a side wall).
    let own_face = eu::face(b, eu)?;
    let neighbour = match eu::radial(b, eu)? {
        Some(r) if r != eu && eu::face(b, r)? != own_face => Some(r),
        _ => None,
    };
    let Some(radial) = neighbour else {
        let end = End {
            reach: 0.0,
            outward,
        };
        return Ok((end, false));
    };
    let other_offset = match eu::face(b, radial)? {
        Some(f) if unmoved.contains(&f) => 0.0,
        _ => offset,
    };
    let other = eu3::evaluate_binormal(k, b, radial, parameter, false, &options)?;
    let n_own = own.face_normal.unitize()?;
    let n_other = other.face_normal.unitize()?;
    let end = End {
        reach: signed_reach(n_own, n_other, outward, offset, other_offset, tangent_sine),
        outward,
    };
    Ok((end, true))
}

/// The distance from a vertex of the foot of its offset corner on the face's tangent plane
/// (module docs), from the reaches and outward binormals of the edge uses meeting there.
/// Where the edges run on tangent to each other (within `tangent_sine`, the sine of the
/// tangency tolerance) the corner is no corner: the offset edges run on into each other, and
/// the larger reach stands (the tangent lines' crossing, far off for nearly parallel lines,
/// is not where curved edges' offsets meet).
fn corner_reach(into: End, out: End, tangent_sine: f64) -> f64 {
    let g = into.outward.dot(out.outward);
    let det = 1.0 - g * g;
    if det <= (tangent_sine * tangent_sine).max(EFF_ZERO) {
        return into.reach.abs().max(out.reach.abs());
    }
    let a = (into.reach - g * out.reach) / det;
    let c = (out.reach - g * into.reach) / det;
    sqrt((a * a + c * c + 2.0 * a * c * g).max(0.0))
}

/// How far past its face the surface of `faceuse` must be extended for the offsets of its
/// neighbours to meet its own, the face offset by `offset` (signed, along the face use's
/// normal) and each neighbour by the same, except the `unmoved` faces, which stay where they
/// are (module docs): the largest distance from the face of the feet of the meetings, sampled
/// along each edge at its sector angle and at each corner (edges meeting within
/// `tangency_tol_radians` of tangent make no corner); `None` for a face with no
/// neighbour (every edge a lamina edge or a seam), whose offset meets no other.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an offset that is not finite or a vanishing face normal;
/// those of [`eu3::evaluate_binormal`]; [`SolidError::NotFound`] for a dangling id.
pub fn extension_reach(
    k: &Kernel,
    b: &mut Brep,
    faceuse: FaceuseId,
    offset: f64,
    unmoved: &[FaceId],
    tangency_tol_radians: f64,
) -> Result<Option<f64>> {
    if !offset.is_finite() {
        return Err(SolidError::invalid_input(OP, "the offset is not finite"));
    }
    let tangent_sine = det::sin(tangency_tol_radians.abs().min(crate::math::PI / 2.0));
    let mut reach = 0.0_f64;
    let mut met = false;
    for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
        let mut ends: Vec<(End, End)> = Vec::new();
        for edgeuse in loopuse::edgeuses(b, lu, None, None)? {
            let Some(e) = eu::edge(b, edgeuse)? else {
                continue;
            };
            let interval = edge::interval(b, e)?;
            let (lo, hi) = (interval.min(), interval.max());
            let mut first = None;
            let mut last = None;
            for i in 0..=EDGE_SAMPLES {
                let parameter = lo + (hi - lo) * f64::from(i) / f64::from(EDGE_SAMPLES);
                let (end, neighbour) =
                    edge_reach(k, b, edgeuse, parameter, offset, unmoved, tangent_sine)?;
                met |= neighbour;
                reach = reach.max(end.reach.abs());
                if i == 0 {
                    first = Some(end);
                }
                last = Some(end);
            }
            let (Some(first), Some(last)) = (first, last) else {
                continue;
            };
            // The edge use runs from its start to its end vertex along the loop.
            ends.push(match eu::orientation(b, edgeuse)? {
                OrientType::Opposite => (last, first),
                _ => (first, last),
            });
        }
        // Each edge use's end meets the next one's start (the loop closes).
        let next = ends.iter().cycle().skip(1);
        for (&(_, into), &(out, _)) in ends.iter().zip(next) {
            reach = reach.max(corner_reach(into, out, tangent_sine));
        }
    }
    Ok(met.then_some(reach))
}

/// Whether `base` is an [`OffsetSurface`] whose innermost base is a
/// [`SurfaceKind::ProceduralBlend`].
fn is_offset_of_blend(base: &Surface) -> bool {
    let SurfaceKind::OffsetSurface(o) = base.kind() else {
        return false;
    };
    let mut cur = o.base_surface();
    loop {
        match cur.kind() {
            SurfaceKind::ProceduralBlend(_) => return true,
            SurfaceKind::OffsetSurface(inner) => cur = inner.base_surface(),
            _ => return false,
        }
    }
}

/// Replaces a [`SurfaceKind::ProceduralBlend`] beneath one or more [`OffsetSurface`]s with
/// its B-spline net, keeping every enclosing offset distance intact. Returns `None` when
/// `base` is neither a procedural blend nor an offset of one.
///
/// When an offset procedural blend's reach margin runs past where its definition holds (a
/// round's supports end with the face, or across its section the certified bound grows fast),
/// the net continued ruled gives the margin at any distance, as for every other spline face
/// (#17373, #40033).
fn blend_as_net(k: &Kernel, base: &Surface) -> Result<Option<Surface>> {
    let mut distances = Vec::new();
    let mut cur = base;
    let net = loop {
        match cur.kind() {
            SurfaceKind::ProceduralBlend(pb) => break Surface::from(pb.net.clone()),
            SurfaceKind::OffsetSurface(o) => {
                distances.push(o.offset_distance());
                cur = o.base_surface();
            }
            _ => return Ok(None),
        }
    };
    let mut wrapped = net;
    for d in distances.into_iter().rev() {
        wrapped = Surface::from(OffsetSurface::new(k, d, wrapped, true, SS_UNKNOWN)?);
    }
    Ok(Some(wrapped))
}

/// `base` extended on every side by `margin` as the executive extends a face's surface
/// (`get_create_extended_surface`, the one construction both use): ruled, keeping its
/// parameters; an extension meets its distance at the middle of each side, and a margin is
/// needed at every station of it (#2908), so where the rows narrow along a side it is
/// asked again, scaled by the shortest length across (Ruled: the lengths at a station grow
/// together). An offset of a procedural blend keeps its own definition where it reaches
/// `margin`, falling back to its B-spline net continued ruled when the definition cannot
/// reach the margin (#40033). Round the axis of a surface that turns about one it holds `runs`
/// too ([`extended_to_hold`]; a blend and its net have none, [`turns::Turning::of`]). A margin
/// of 0 is `base` itself.
///
/// # Errors
///
/// Those of the extension, but its refusal of the larger distance asked again (a surface
/// that cannot go that far keeps what it has).
pub(crate) fn extended_by_margin(
    k: &Kernel,
    base: &Surface,
    margin: f64,
    runs: &[AxisRun],
) -> Result<Surface> {
    extended_as(k, base, None, margin, runs)
}

/// [`extended_by_margin`], a `base` that is the cylinder or cone `wall` without its label carried
/// on as that one is, on the wall and round its axis to hold `runs`. Extended as any B-spline it
/// ran on straight, and a face moved past the wall it had met it there, off the wall
/// (solidcraft#41831, #41816).
///
/// # Errors
///
/// As [`extended_by_margin`].
fn extended_as(
    k: &Kernel,
    base: &Surface,
    wall: Option<&ConeForm>,
    margin: f64,
    runs: &[AxisRun],
) -> Result<Surface> {
    if margin == 0.0 {
        return Ok(base.clone());
    }
    let extend_with = |surf: &Surface, asked: f64, no_naming: bool| {
        if no_naming {
            surf.extended_sides_keeping_parameters_no_naming(
                k,
                &BoxSide::ALL,
                Continuity::Ruled,
                asked,
            )
        } else {
            match wall.map(|wall| wall_to_hold(k, surf, wall, asked, runs)) {
                None => extended_to_hold(k, surf, &BoxSide::ALL, Continuity::Ruled, asked, runs),
                Some(made) => made,
            }
        }
    };
    if is_offset_of_blend(base) {
        // Keep the round's own definition when it reaches `margin` directly (in one pass,
        // without the 60-try reach-naming search); only where the definition cannot reach
        // the margin does it fall back to the blend's B-spline net continued ruled (#40033).
        match extend_with(base, margin, true) {
            Ok(mut made) => {
                if let Some(shortest) = shortest_across(k, base, &made)? {
                    if shortest < margin * (1.0 - 1.0e-9) {
                        match extend_with(base, margin * margin / shortest, true) {
                            Ok(grown) => made = grown,
                            Err(SolidError::ExtendRefused { .. }) => {}
                            Err(e) => return Err(e),
                        }
                    }
                }
                return Ok(made.surface);
            }
            Err(
                SolidError::ExtendRefused { .. }
                | SolidError::Unsupported { .. }
                | SolidError::NotConverged { .. },
            ) => {}
            Err(e) => return Err(e),
        }
    }
    let unwrapped = if is_offset_of_blend(base) {
        blend_as_net(k, base)?
    } else {
        None
    };
    let base = unwrapped.as_ref().unwrap_or(base);
    let mut made = extend_with(base, margin, false)?;
    if let Some(shortest) = shortest_across(k, base, &made)? {
        if shortest < margin * (1.0 - 1.0e-9) {
            // a surface that cannot go that far keeps what it has: the extension
            // above is what its faces have always had
            match extend_with(base, margin * margin / shortest, false) {
                Ok(grown) => made = grown,
                Err(SolidError::ExtendRefused { .. }) => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(made.surface)
}

/// Whether `runs` take the whole turn `base` leaves open round its axis: its two ends meet, and no
/// extension by `margin` holds them ([`extended_to_hold`]).
pub(super) fn takes_the_open_turn(
    k: &Kernel,
    base: &Surface,
    margin: f64,
    runs: &[AxisRun],
) -> bool {
    let extended = match ConeForm::read(k, base) {
        Ok(Some(wall)) => wall.extended(k, base, &BoxSide::ALL, margin, runs),
        _ => base.extended_sides_to_hold(k, &BoxSide::ALL, Continuity::Ruled, margin, runs),
    };
    matches!(
        extended,
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::OverATurn,
            ..
        })
    )
}

/// `base` extended past `sides` by `margin`, keeping its parameters, and round its axis far enough
/// to hold `runs` (a local operation's, [`LocalReach::runs`]; solidcraft#39040). Runs that take
/// the whole turn it leaves open ask nothing: no extension holds them.
///
/// # Errors
///
/// Those of the extension.
fn extended_to_hold(
    k: &Kernel,
    base: &Surface,
    sides: &[BoxSide],
    how: Continuity,
    margin: f64,
    runs: &[AxisRun],
) -> Result<ExtendedSides> {
    if !runs.is_empty() {
        match base.extended_sides_to_hold(k, sides, how, margin, runs) {
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::OverATurn,
                ..
            }) => {}
            made => return made,
        }
    }
    base.extended_sides_keeping_parameters(k, sides, how, margin)
}

/// `base`, the cylinder or cone `wall` without its label, extended past every side by `margin` as
/// [`extended_to_hold`] extends one with it.
///
/// # Errors
///
/// Those of the extension.
fn wall_to_hold(
    k: &Kernel,
    base: &Surface,
    wall: &ConeForm,
    margin: f64,
    runs: &[AxisRun],
) -> Result<ExtendedSides> {
    match wall.extended(k, base, &BoxSide::ALL, margin, runs) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::OverATurn,
            ..
        }) => wall.extended(k, base, &BoxSide::ALL, margin, &[]),
        made => made,
    }
}

/// How many reaches round a torus's tube are tried, each shorter than the last.
const ROUND_TRIES: usize = 8;

/// The part of the turn a torus's tube leaves open that each of its two ends may carry on
/// into: just under half, so the ends never meet, and never lap each other.
const TUBE_SHARE: f64 = 0.49;

/// The part of a full turn that the two ends of a torus carried on once already leave between them
/// when they carry on again ([`tube_share`]): the 0.02 [`TUBE_SHARE`] leaves of a whole turn.
const TUBE_GAP: f64 = 1.0 - 2.0 * TUBE_SHARE;

/// `base` extended as [`extended_by_margin`] does, for a local operation (Offset Face,
/// Transform Face), where a face that stays carries on to meet the one that moves: a torus
/// carries on round its own tube, as a cylinder or a sphere carries on as itself, not straight
/// along its end tangent (#36429). So does a torus held as a revolution or a B-spline
/// ([`as_torus`]), which is what an earlier move leaves it as. Its two ends share the turn its
/// tube leaves open ([`TUBE_SHARE`]): an end that ran past the other would lap it, and the face
/// moved to it would be cut twice; the ends of a part turn round the axis share what that leaves
/// open the same way ([`turn_share`]). Not for a shell's walls, whose rounds end straight (#32441),
/// and not a wall that `round` leaves out, as one a moved face runs on into smoothly
/// ([`carries_round`]): then as [`extended_by_margin`]. An arc turned about an axis that is not
/// proved a torus to its last bits, or whose centre is past the axis (a barrel's wall), carries on
/// round its arc too ([`arc_carried_on`], #37284).
///
/// `runs` round the axis are held (#39040), on a torus only where that keeps both ends within
/// their share ([`runs_within`]). None is held on a torus with no label ([`carried_on_form`]) or
/// on such an arc ([`arc_carried_on`]): [`turns::Turning::of`] reads the axis off a surface's
/// label, or off a cylinder or cone without one, so those walls have no runs, and they carry on as
/// far as they did without them. A cylinder or cone without its label, as an earlier move leaves
/// it, carries on as one all the same ([`extended_as`]).
///
/// # Errors
///
/// Those of [`extended_by_margin`]; for a torus only a cancellation.
pub(super) fn carried_on_by_margin(
    k: &Kernel,
    base: &Surface,
    margin: f64,
    round: &Rounds,
    runs: &[AxisRun],
) -> Result<Surface> {
    if margin == 0.0 {
        return Ok(base.clone());
    }
    if round.local {
        if let Some(wall) = ConeForm::read(k, base)? {
            return extended_as(k, base, Some(&wall), margin, runs);
        }
    }
    if !round.takes(k, base)? {
        return extended_by_margin(k, base, margin, runs);
    }
    let Some(torus) = as_torus(k, base)? else {
        return match arc_of(k, base, 0.0)? {
            // (it has no runs to hold)
            Some(arc) if !round.arcs_straight => arc_carried_on(k, base, &arc, margin),
            _ => extended_by_margin(k, base, margin, runs),
        };
    };
    let turn = match arc_of(k, &torus, 0.0)? {
        Some(arc) => turn_share(k, &torus, &arc)?,
        None => f64::INFINITY,
    };
    let share = match torus_of(&torus) {
        Some((carrier, minor)) => {
            let tube = carrier.step_uv_domain().v_interval().length().to_radians();
            TUBE_SHARE * minor * (core::f64::consts::TAU - tube).max(0.0)
        }
        None => match TorusForm::read(k, &torus) {
            Ok(Some(form)) => return carried_on_form(k, &torus, &form, margin, turn),
            Err(e) if e.is_cancelled() => return Err(e),
            _ => margin,
        },
    };
    let runs = runs_within(k, &torus, margin.min(turn), turn, runs)?;
    if margin <= share.min(turn) {
        return carried_round(k, &torus, &BoxSide::ALL, margin, runs);
    }
    // the tube's ends as far as they may go, then the sides round the axis, if it is not a
    // full turn, as far as those may
    let (axis, tube): (Vec<BoxSide>, Vec<BoxSide>) = BoxSide::ALL.iter().partition(|&&side| {
        torus_of(&torus).is_some_and(|(carrier, _)| round_the_axis(carrier, side) == Some(true))
    });
    let grown = carried_round(k, &torus, &tube, margin.min(share), &[])?;
    match as_torus(k, &grown)? {
        Some(grown) => carried_round(k, &grown, &axis, margin.min(turn), runs),
        None => Ok(grown),
    }
}

/// Those of `runs` that `torus`, carried on round its axis by `margin`, holds: all of them where
/// each end stays within `turn`, its share of the turn left open ([`turn_share`]), else none. Of the
/// two limits the smaller one wins, so an end never goes past its share for a run.
///
/// # Errors
///
/// Only a cancellation.
fn runs_within<'a>(
    k: &Kernel,
    torus: &Surface,
    margin: f64,
    turn: f64,
    runs: &'a [AxisRun],
) -> Result<&'a [AxisRun]> {
    if runs.is_empty() || turn == f64::INFINITY {
        return Ok(runs);
    }
    let mut carrier = torus;
    while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
        carrier = o.base_surface();
    }
    let about: Vec<BoxSide> = BoxSide::ALL
        .into_iter()
        .filter(|&side| round_the_axis(carrier, side) == Some(true))
        .collect();
    match torus.extended_sides_to_hold(k, &about, Continuity::Natural, margin, runs) {
        Err(e) if e.is_cancelled() => Err(e),
        Ok(made)
            if made.sides.iter().all(|side| match side {
                SideExtension::Extended(by) | SideExtension::UpToLimit(by) => {
                    by.enclosure.upper <= turn * (1.0 + 1.0e-9)
                }
                _ => true,
            }) =>
        {
            Ok(runs)
        }
        // (runs that take the whole turn left open are held by no extension)
        Ok(_) | Err(_) => Ok(&[]),
    }
}

/// How far each end of the tube of `form`, a torus carried on once already, may go: half of what
/// is left open but for [`TUBE_GAP`] of a turn, or a quarter of it where that is more, which is
/// what any B-spline round a circle is given. The gap after one move is what the next one finds,
/// so a share of it alone would close it to nothing in a few moves.
fn tube_share(form: &TorusForm) -> f64 {
    let left = form.tube_open_length();
    let gap = TUBE_GAP * core::f64::consts::TAU * form.minor();
    (0.5 * (left - gap)).max(0.25 * left)
}

/// `torus`, a torus with no label (`form` read off it), carried on round its tube and its axis by
/// `margin` as a labelled one is ([`carried_on_by_margin`]). Extended as any B-spline it went a
/// quarter of the open turn at each end of its tube, however far it was asked, and a face moved a
/// second time could lie past that: the wall no longer met it on the inside of the lip (#38230).
/// Where the ring refuses to go on at all, it is extended as any B-spline is. Round the axis it goes
/// no farther than `turn` ([`turn_share`]).
///
/// # Errors
///
/// Only a cancellation.
fn carried_on_form(
    k: &Kernel,
    torus: &Surface,
    form: &TorusForm,
    margin: f64,
    turn: f64,
) -> Result<Surface> {
    let (axis, tube): (Vec<BoxSide>, Vec<BoxSide>) = BoxSide::ALL
        .iter()
        .partition(|&&side| form.round_the_axis(side));
    let by = |base: &Surface, sides: &[BoxSide], margin: f64| {
        as_far_as_it_goes(margin, &|asked| form.extended(k, base, sides, asked))
    };
    // (a wall left as it is meets nothing: the lip goes, with no refusal)
    let grown = match by(torus, &tube, margin.min(tube_share(form)))? {
        Some(grown) => by(&grown, &axis, margin.min(turn))?,
        None => None,
    };
    match grown {
        Some(grown) => Ok(grown),
        // (it has no runs to hold)
        None => carried_round(k, torus, &BoxSide::ALL, margin.min(turn), &[]),
    }
}

/// How near two readings of one revolved arc are, and an arc carried on stays to its circle (mm).
const ARC_TOL: f64 = 1e-6;

/// How far toward the axis a revolved arc carries on, of the way there: short of the point where
/// it would run through itself.
const TO_AXIS: f64 = 0.98;

/// The arc turned about an axis that `base`, or the surface it is the offset of, is
/// ([`revolved_arc_of`], within `tol` of it). `None` for any other surface, and where the reading fails.
///
/// # Errors
///
/// Only a cancellation.
fn arc_of(k: &Kernel, base: &Surface, tol: f64) -> Result<Option<Implicit>> {
    let mut carrier = base;
    while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
        carrier = o.base_surface();
    }
    if !matches!(
        carrier.kind(),
        SurfaceKind::Torus(_) | SurfaceKind::BSpline(_) | SurfaceKind::SurfOfRevolution(_)
    ) {
        return Ok(None);
    }
    match revolved_arc_of(k, carrier, tol) {
        Err(e) if e.is_cancelled() => Err(e),
        found => Ok(found.ok().flatten()),
    }
}

/// Whether `a` and `b` are readings of one torus, whichever way their axes point.
fn same_arc(a: &Implicit, b: &Implicit) -> bool {
    let (
        Implicit::Torus {
            centre: c1,
            axis: a1,
            major: m1,
            minor: r1,
        },
        Implicit::Torus {
            centre: c2,
            axis: a2,
            major: m2,
            minor: r2,
        },
    ) = (a, b)
    else {
        return false;
    };
    let tol = ARC_TOL.max(1e-6 * (m1.abs() + r1));
    (*c1 - *c2).length() <= tol
        && (m1 - m2).abs() <= tol
        && (r1 - r2).abs() <= tol
        && a1.cross(*a2).length() <= 1e-6
}

/// The turn from the angle `from` to `to`, the short way round.
fn short_turn(from: f64, to: f64) -> f64 {
    use core::f64::consts::{PI, TAU};
    (to - from + PI).rem_euclid(TAU) - PI
}

/// Where on its circle the revolved `arc` that `base` is lies, `inward` of the way from its side
/// `side` to the one across: the angle from straight away from the axis.
///
/// # Errors
///
/// Those of the evaluation.
fn place_on_arc(
    k: &Kernel,
    base: &Surface,
    arc: &Implicit,
    side: BoxSide,
    inward: f64,
) -> Result<f64> {
    let &Implicit::Torus {
        centre,
        axis,
        major,
        ..
    } = arc
    else {
        return Ok(0.0);
    };
    let mut carrier = base;
    while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
        carrier = o.base_surface();
    }
    let domain = carrier.natural_uv_domain_with_nurb(k)?;
    let t = match side {
        BoxSide::UMin | BoxSide::VMin => inward,
        BoxSide::UMax | BoxSide::VMax => 1.0 - inward,
    };
    let uv = if side.is_u() {
        domain.evaluate(t, 0.5)
    } else {
        domain.evaluate(0.5, t)
    };
    let d = carrier.evaluate_point(k, uv)? - centre;
    let h = d.dot(axis);
    Ok(det::atan2(h, (d - axis * h).length() - major))
}

/// The turn the side `side` of `base`, which is the revolved `arc`, may carry on by, signed: its
/// share of what the arc leaves open ([`TUBE_SHARE`]), and never to the axis ([`TO_AXIS`]). `None`
/// for a side round the axis.
///
/// # Errors
///
/// Those of the evaluations.
fn arc_share(k: &Kernel, base: &Surface, arc: &Implicit, side: BoxSide) -> Result<Option<f64>> {
    use core::f64::consts::TAU;
    let &Implicit::Torus { major, minor, .. } = arc else {
        return Ok(None);
    };
    let at = place_on_arc(k, base, arc, side, 0.0)?;
    let middle = place_on_arc(k, base, arc, side, 0.5)?;
    let far = place_on_arc(k, base, arc, side, 1.0)?;
    let out = short_turn(middle, at);
    if out.abs() < 1e-9 {
        return Ok(None);
    }
    let held = out.abs() + short_turn(far, middle).abs();
    let mut share = TUBE_SHARE * (TAU - held).max(0.0);
    if major.abs() < minor {
        let axis_at = det::acos(-major / minor);
        for meets in [axis_at, -axis_at] {
            let way = (out.signum() * (meets - at)).rem_euclid(TAU);
            // (an end on the axis already goes nowhere)
            share = share.min(if TAU - way < 1e-6 { 0.0 } else { TO_AXIS * way });
        }
    }
    Ok(Some(share * out.signum()))
}

/// How far each end of `base`, the revolved `arc`, round its axis may carry on (a length at the
/// middle of that end, the shorter of the two): its share of the turn left open ([`TUBE_SHARE`]).
/// Two ends that ran past each other would lap, and a face moved to the wall would be cut twice
/// (#38709). No limit for a full turn, which has no such ends.
///
/// # Errors
///
/// Those of the evaluations.
fn turn_share(k: &Kernel, base: &Surface, arc: &Implicit) -> Result<f64> {
    use core::f64::consts::TAU;
    let &Implicit::Torus { centre, axis, .. } = arc else {
        return Ok(f64::INFINITY);
    };
    let mut carrier = base;
    while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
        carrier = o.base_surface();
    }
    let domain = carrier.natural_uv_domain_with_nurb(k)?;
    // the direction from the axis, and how far from it
    let away = |u: f64, v: f64| -> Result<(Vec3, f64)> {
        let d = carrier.evaluate_point(k, domain.evaluate(u, v))? - centre;
        let d = d - axis * d.dot(axis);
        Ok((d, d.length()))
    };
    let (middle, _) = away(0.5, 0.5)?;
    let turned = |d: Vec3| det::atan2(axis.dot(middle.cross(d)).abs(), middle.dot(d));
    let mut share = f64::INFINITY;
    for [one, other] in [[(0.0, 0.5), (1.0, 0.5)], [(0.5, 0.0), (0.5, 1.0)]] {
        let ((d1, r1), (d2, r2)) = (away(one.0, one.1)?, away(other.0, other.1)?);
        // (either half of the wall is at most half a turn)
        let open = TAU - turned(d1) - turned(d2);
        if open < TAU - 1e-9 && open > 1e-9 {
            share = share.min(TUBE_SHARE * open * r1.min(r2));
        }
    }
    Ok(share)
}

/// How many margins an arc is carried on by at most, each half the last ([`arc_carried_on`]).
const ARC_TRIES: usize = 12;

/// `base`, the revolved `arc`, carried on past its sides by `margin`, along the arc no farther than
/// [`arc_share`]. The margin is far more than most moves need, and a wall moved before, whose last
/// span is a sliver, leaves its arc by a little that far out: it is then carried on half as far, and
/// so on. `base` itself where it doesn't stay on the arc at all: straight on is never the arc.
///
/// # Errors
///
/// Those of [`arc_share`]; for the extension only a cancellation.
fn arc_carried_on(k: &Kernel, base: &Surface, arc: &Implicit, margin: f64) -> Result<Surface> {
    let mut margin = margin;
    for _ in 0..ARC_TRIES {
        let grown = arc_carried_by(k, base, arc, margin)?;
        if stays_on(k, &grown, arc, margin)? {
            return Ok(grown);
        }
        margin *= 0.5;
    }
    Ok(base.clone())
}

/// `base` carried on along `arc` by `margin`, or as far as it goes ([`arc_carried_on`]); not held
/// against the arc.
///
/// # Errors
///
/// Those of [`arc_carried_on`].
fn arc_carried_by(k: &Kernel, base: &Surface, arc: &Implicit, margin: f64) -> Result<Surface> {
    let &Implicit::Torus { minor, .. } = arc else {
        return Ok(base.clone());
    };
    let turn = turn_share(k, base, arc)?;
    let mut grown = base.clone();
    for side in BoxSide::ALL {
        let Some(share) = arc_share(k, base, arc, side)? else {
            grown = carried_round(k, &grown, &[side], margin.min(turn), &[])?;
            continue;
        };
        // one step goes less than half a turn round (its weights), so on in steps
        let mut left = (share.abs() * minor).min(margin);
        let mut at = place_on_arc(k, base, arc, side, 0.0)?;
        for _ in 0..ROUND_TRIES {
            if left <= ARC_TOL {
                break;
            }
            grown = carried_round(k, &grown, &[side], left, &[])?;
            let now = place_on_arc(k, &grown, arc, side, 0.0)?;
            let gone = short_turn(at, now) * share.signum() * minor;
            if gone <= ARC_TOL {
                break;
            }
            left -= gone;
            at = now;
        }
    }
    Ok(grown)
}

/// How many steps each way of a surface are held against its arc ([`stays_on`]).
const ARC_STEPS: u32 = 12;

/// How far a nearly straight arc may be left ([`stays_on`]): a quarter of a body's usual tolerance.
const FLAT_ENOUGH: f64 = 2.5e-6;

/// Whether every point of a grid of `surface` lies on the revolved `arc` to a tenth of [`ARC_TOL`],
/// and more by the rounding of an arc so flat that its radius is far larger. The points are held,
/// not the centre and radius read off them, which so flat an arc does not give to that size. Where
/// the arc is so flat that even running straight on by `margin` leaves it by no more than
/// [`FLAT_ENOUGH`], the points may be that far off too.
///
/// # Errors
///
/// Those of the evaluations.
fn stays_on(k: &Kernel, surface: &Surface, arc: &Implicit, margin: f64) -> Result<bool> {
    let &Implicit::Torus { major, minor, .. } = arc else {
        return Ok(false);
    };
    let mut tolerance = 0.1 * ARC_TOL + 16.0 * f64::EPSILON * (major.abs() + minor);
    if margin * margin <= 2.0 * minor * FLAT_ENOUGH {
        tolerance = tolerance.max(FLAT_ENOUGH);
    }
    let mut carrier = surface;
    while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
        carrier = o.base_surface();
    }
    let domain = carrier.natural_uv_domain_with_nurb(k)?;
    let part = |i: u32| f64::from(i) / f64::from(ARC_STEPS);
    for i in 0..=ARC_STEPS {
        for j in 0..=ARC_STEPS {
            let at = carrier.evaluate_point(k, domain.evaluate(part(i), part(j)))?;
            let off = arc.distance(at);
            if off.is_nan() || off > tolerance {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Which of the walls that stay a local operation carries on round their arcs
/// ([`carried_on_by_margin`]).
#[derive(Debug, Clone, Default)]
pub struct Rounds {
    /// Every one of them.
    all: bool,
    /// Else those that are one of these.
    only: Vec<Implicit>,
    /// Whether the arcs that are not proved tori run on straight all the same
    /// ([`Self::run_arcs_straight`]).
    arcs_straight: bool,
    /// Whether this is a local operation's, not a shell's, whose walls are extended as they are held.
    local: bool,
}

impl Rounds {
    /// Every wall that stays carries on round its arc.
    const ALL: Self = Self {
        all: true,
        only: Vec::new(),
        arcs_straight: false,
        local: true,
    };

    /// Runs the revolved arcs that are not proved tori on straight, as [`extended_by_margin`]
    /// does; the tori still carry on round their tubes.
    pub(super) fn run_arcs_straight(&mut self) {
        self.arcs_straight = true;
    }

    /// Whether the wall `base` carries on round its arc.
    ///
    /// # Errors
    ///
    /// Only a cancellation.
    fn takes(&self, k: &Kernel, base: &Surface) -> Result<bool> {
        if self.all || self.only.is_empty() {
            return Ok(self.all);
        }
        Ok(arc_of(k, base, 0.0)?.is_some_and(|arc| self.only.iter().any(|a| same_arc(a, &arc))))
    }
}

/// The largest angle, in degrees, between a moved face and one beside it that counts as running
/// on smoothly ([`carries_round`]): the angle Offset Face takes a blend beside it by.
const SMOOTH_DEG: f64 = crate::offset::offset_faces::TANGENCY_TOL_DEG;

/// Where along an edge the two faces' normals are compared ([`carries_round`]).
const SMOOTH_AT: [f64; 3] = [0.25, 0.5, 0.75];

/// Which tori and other revolved arcs that stay a local operation that moves the faces `moved` of
/// `b` carries on round their tubes ([`carried_on_by_margin`]): all, where each moved face meets
/// every face beside it that stays at an angle, else only those beside a moved face that meet
/// every one at an angle (a ring's wall round a flat with a filleted boss on it, #37284). A round that is tangent to the moved face turns back into the part
/// past their edge, so carried on it cuts the moved face's new surface a second time inside, and
/// a wall is built there (a block's top moved in below the rounds round it, their corners quarter
/// tori). A torus that stands past the moved face ([`stands_past`]) is no such round, however
/// small the angle: it turns back before their edge, and the face moved in meets it again on the
/// inside of the lip that is left (#38230). An edge whose angle cannot be read counts as smooth.
///
/// # Errors
///
/// Those of the topology's queries; a cancellation.
pub(super) fn carries_round(k: &Kernel, b: &mut Brep, moved: &[FaceId]) -> Result<Rounds> {
    let (mut at_an_angle, mut smooth) = (Vec::new(), Vec::new());
    for &face in moved {
        for e in crate::topology::face::p4::edges(b, face, None, false, None)? {
            for beside in edge::faces(b, e, None)? {
                if moved.contains(&beside) {
                    continue;
                }
                match meet_at_an_angle(k, b, e, [face, beside]) {
                    Ok(true) => {
                        at_an_angle.push(beside);
                        continue;
                    }
                    Err(e) if e.is_cancelled() => return Err(e),
                    Ok(false) => {}
                    Err(_) => {
                        smooth.push(beside);
                        continue;
                    }
                }
                match stands_past(k, b, e, [face, beside]) {
                    Ok(true) => at_an_angle.push(beside),
                    Err(e) if e.is_cancelled() => return Err(e),
                    Ok(false) | Err(_) => smooth.push(beside),
                }
            }
        }
    }
    if smooth.is_empty() {
        return Ok(Rounds::ALL);
    }
    let arcs = |faces: Vec<FaceId>| -> Result<Vec<Implicit>> {
        let mut found: Vec<Implicit> = Vec::new();
        for face in faces {
            let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
                continue;
            };
            found.extend(arc_of(k, surface, 0.0)?);
        }
        Ok(found)
    };
    let (mut only, smooth) = (arcs(at_an_angle)?, arcs(smooth)?);
    only.retain(|a| !smooth.iter().any(|s| same_arc(s, a)));
    Ok(Rounds {
        all: false,
        only,
        arcs_straight: false,
        local: true,
    })
}

/// The edges where a local operation that gives the faces `moved` of `b` their new `surfaces`
/// (every face's, kept or new) may not build the wall there to the meeting found on its net:
///
/// - beside a moved plane, unless the wall that stays is cut back along its own face
///   ([`cut_back`]). Else it carries on past the edge, straight as its net does or not, or leans
///   over the plane, which then meets it twice, once on each side of the lip. A net that is a torus
///   is carried on round its tube ([`carried_on_by_margin`]) and not straight, so its edge is always
///   one of these;
/// - where a wall held as a net moves beside a flat face, moved or not, unless that face holds the
///   line the wall is turned about ([`turned_in_plane`]). Any other may meet the wall again near the
///   edge: one that leans over it, or that falls from the edge and rises again.
///
/// There only a meeting proved about a still root counts, as before #36371 ([`plane_net_piece`]),
/// and a wall that is a torus is read as one where that proves nothing
/// ([`exact_class_reading`]), its edges held to its circle ([`moved_edge_points`]).
///
/// # Errors
///
/// Those of the topology's queries; a cancellation.
pub(super) fn walls_not_followed(
    k: &Kernel,
    b: &mut Brep,
    moved: &[FaceId],
    surfaces: &[(FaceId, &Surface)],
) -> Result<BTreeSet<crate::topology::EdgeId>> {
    let surface_of = |face: FaceId| surfaces.iter().find(|(f, _)| *f == face).map(|(_, s)| *s);
    let analytic_at = |face: FaceId| surface_of(face).and_then(AnalyticSupport::of);
    let plane_of = |face: FaceId| match analytic_at(face).map(|s| s.implicit()) {
        Some(Implicit::Plane { origin, normal }) => Some((origin, normal)),
        _ => None,
    };
    let mut found = BTreeSet::new();
    for &face in moved {
        let own = plane_of(face);
        if own.is_none() && analytic_at(face).is_some() {
            continue;
        }
        for e in crate::topology::face::p4::edges(b, face, None, false, None)? {
            for beside in edge::faces(b, e, None)? {
                let followed = match (own, plane_of(beside)) {
                    // (two that move are taken where the wall is `face`)
                    (Some(_), _) if moved.contains(&beside) => Ok(true),
                    (Some(plane), _) => match surface_of(beside) {
                        Some(net) => cut_back(k, b, e, beside, net, plane),
                        None => Ok(false),
                    },
                    (None, Some(plane)) => turned_in_plane(k, b, e, face, plane),
                    (None, None) => Ok(true),
                };
                match followed {
                    Ok(true) => {}
                    Err(e) if e.is_cancelled() => return Err(e),
                    Ok(false) | Err(_) => {
                        found.insert(e);
                    }
                }
            }
        }
    }
    Ok(found)
}

/// Whether the face `wall` is turned about a line in the plane `(origin, normal)` of the flat face
/// beside it at its edge `e`, as at the end of a part turn: the plane holds the wall's profile there,
/// and meets the wall again only across that line.
///
/// # Errors
///
/// Those of the topology's queries, of the net and its axis and of the edge's evaluation.
fn turned_in_plane(
    k: &Kernel,
    b: &Brep,
    e: crate::topology::EdgeId,
    wall: FaceId,
    (origin, normal): (Vec3, Vec3),
) -> Result<bool> {
    let tolerance = b.tolerance();
    let (Some(surface), Some(curve)) = (
        crate::topology::face::p2::surface(b, wall)?,
        edge::curve(b, e)?,
    ) else {
        return Ok(false);
    };
    let ring = match analytic_of(k, surface, 0.0) {
        Ok(Some(found)) if found.exact => match found.implicit {
            Implicit::Torus { centre, axis, .. } => Some((centre, axis)),
            _ => None,
        },
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(_) | Err(_) => None,
    };
    let turned = match ring {
        Some(ring) => Some(ring),
        None => match net::Net::of(k, surface, tolerance)? {
            Some(net) => net.turned_about(k)?,
            None => None,
        },
    };
    let Some((centre, axis)) = turned else {
        return Ok(false);
    };
    let at = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
    // the line within the tolerance of the plane as far either way as the edge is from its point
    let along = axis * (at - centre).length();
    let off = |p: Vec3| (p - origin).dot(normal).abs();
    Ok(off(centre + along) <= tolerance && off(centre - along) <= tolerance)
}

/// Whether the plane `(origin, normal)` cuts the face `wall`, held as a net that is no torus,
/// back along itself from its edge `e`: `wall` leaves the edge towards one side of the plane at
/// each of [`SMOOTH_AT`], the same one, and the whole edge lies on the other, to the body's
/// tolerance. `false` for a wall held as anything else, and for one that would carry on, even from
/// the end of its net (a sweep's flat end moved out): it may lean over the plane, which then meets it
/// again on the far side of the lip. `false` too where the wall is not proved to run one way across
/// the plane ([`net::Net::runs_one_way`]): one that falls and rises again meets it more than once, or,
/// past the bottom of its dip, only beyond the crest, which would be cut away.
///
/// # Errors
///
/// Those of the topology's queries, of the binormals, of the edge's pieces, of the net and of the
/// torus's recognition.
fn cut_back(
    k: &Kernel,
    b: &mut Brep,
    e: crate::topology::EdgeId,
    wall: FaceId,
    net: &Surface,
    (origin, normal): (Vec3, Vec3),
) -> Result<bool> {
    if AnalyticSupport::of(net).is_some() {
        return Ok(false);
    }
    let normal = normal.unitize()?;
    let tolerance = b.tolerance();
    let held = match net::Net::of(k, net, tolerance)? {
        None => net::Net::of_kept_sweep(k, net, tolerance)?,
        held => held,
    };
    // (a net closed round its turn is followed whatever is said of its edge)
    if held.as_ref().is_some_and(net::Net::is_closed) {
        return Ok(true);
    }
    let mut beside = None;
    for edgeuse in edge::edgeuses(b, e, None, None)? {
        if eu::face(b, edgeuse)? == Some(wall) {
            beside = Some(edgeuse);
            break;
        }
    }
    let Some(beside) = beside else {
        return Ok(false);
    };
    let interval = edge::interval(b, e)?;
    let options = eu3::BinormalOptions::default();
    let (mut rises, mut falls) = (true, true);
    for t in SMOOTH_AT {
        // (on the curve and the surface alone: no trim is made for it)
        let at = eu3::evaluate_binormal(k, b, beside, interval.evaluate(t), true, &options)?;
        let into = at.binormal.dot(normal);
        rises &= into > 0.0;
        falls &= into < 0.0;
    }
    let side = match (rises, falls) {
        (true, false) => 1.0,
        (false, true) => -1.0,
        _ => return Ok(false),
    };
    // how far the edge lies on the side the wall runs to
    let past = edge_maximum(b, e, &|x| (x - origin).dot(normal) * side, tolerance)?;
    if past.is_none_or(|past| past > tolerance) {
        return Ok(false);
    }
    let torus = analytic_of(k, net, 0.0)?
        .is_some_and(|found| found.exact && matches!(found.implicit, Implicit::Torus { .. }));
    if torus {
        return Ok(false);
    }
    held.map_or(Ok(false), |held| held.runs_one_way(normal))
}

/// Whether the torus of the second of `faces` stands past the flat first one at their edge `e`,
/// as a lip round it: the plane is square to the torus's axis, the tube's top (or bottom) is
/// farther from its centre than the plane by more than the body's tolerance, and the two faces
/// meet there in a concave edge, so that the wall runs from the edge over that top. A round that
/// ends on the plane where it is tangent to it has its top there, and one that ends short of its
/// top meets the plane in a convex edge: neither stands past it. `false` for any other surfaces.
///
/// # Errors
///
/// Those of the surfaces' classes, of the topology's queries and of the edge's binormals.
fn stands_past(
    k: &Kernel,
    b: &mut Brep,
    e: crate::topology::EdgeId,
    [face, beside]: [FaceId; 2],
) -> Result<bool> {
    let tolerance = b.tolerance();
    let (Some(flat), Some(wall)) = (
        crate::topology::face::p2::surface(b, face)?,
        crate::topology::face::p2::surface(b, beside)?,
    ) else {
        return Ok(false);
    };
    let Some(Exact::Plane(flat)) = exact_class(k, flat, tolerance)? else {
        return Ok(false);
    };
    // (after an earlier move the wall is held as a revolution: recognised, not read off its label)
    let Some(ring) = analytic_of(k, wall, 0.0)?.filter(|found| found.exact) else {
        return Ok(false);
    };
    let Implicit::Torus {
        centre,
        axis,
        minor,
        ..
    } = ring.implicit
    else {
        return Ok(false);
    };
    if flat.normal.cross(axis).length() > EFF_ZERO {
        return Ok(false);
    }
    let lip = minor.abs() - flat.normal.dot(flat.point - centre).abs();
    if lip.is_nan() || lip <= tolerance {
        return Ok(false);
    }
    // on the outside of the part, where the faces' normals point out of it
    let outside = crate::topology::face::p2::outer_faceuse(b, face)?;
    for edgeuse in edge::edgeuses(b, e, None, None)? {
        if outside.is_some() && eu::faceuse(b, edgeuse)? == outside {
            return Ok(!eu2::is_convex_radial_sector(k, b, edgeuse, 1, false, 0.0)?);
        }
    }
    Ok(false)
}

/// Whether the surfaces of the faces `faces` of edge `e` are more than [`SMOOTH_DEG`] apart at
/// each of [`SMOOTH_AT`] along it, whichever way their normals point.
///
/// # Errors
///
/// Those of the evaluations and drops.
fn meet_at_an_angle(
    k: &Kernel,
    b: &Brep,
    e: crate::topology::EdgeId,
    faces: [FaceId; 2],
) -> Result<bool> {
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    let limit = det::cos(SMOOTH_DEG.to_radians());
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    let interval = edge::interval(b, e)?;
    for t in SMOOTH_AT {
        let p = curve.evaluate_point(k, interval.evaluate(t))?;
        let mut normals = Vec::new();
        for face in faces {
            let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
                return Ok(false);
            };
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let on = surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
            if !on.success {
                return Ok(false);
            }
            normals.push(surface.evaluate_normal(k, on.result_uv, Side::Left, Side::Left)?);
        }
        let [a, c] = normals.as_slice() else {
            return Ok(false);
        };
        // (a cosine that is not a number is not an angle)
        let cos = a.dot(*c).abs() / (a.length() * c.length());
        if cos.is_nan() || cos >= limit {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The torus `surface` is, or is the offset of, and its minor radius; `None` where it is held as
/// anything else.
fn torus_of(surface: &Surface) -> Option<(&Surface, f64)> {
    let mut carrier = surface;
    while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
        carrier = o.base_surface();
    }
    if !matches!(carrier.kind(), SurfaceKind::Torus(_)) {
        return None;
    }
    match AnalyticSupport::of(carrier)?.implicit() {
        Implicit::Torus { minor, .. } => Some((carrier, minor)),
        _ => None,
    }
}

/// `torus` with `sides` carried on round it by `margin`, or as far as they go where that is less,
/// those round its axis far enough to hold `runs`.
/// `torus` itself where they go nowhere: straight on is never the torus.
///
/// # Errors
///
/// Only a cancellation.
fn carried_round(
    k: &Kernel,
    torus: &Surface,
    sides: &[BoxSide],
    margin: f64,
    runs: &[AxisRun],
) -> Result<Surface> {
    let made = as_far_as_it_goes(margin, &|asked| {
        Ok(extended_to_hold(k, torus, sides, Continuity::Natural, asked, runs)?.surface)
    })?;
    Ok(made.unwrap_or_else(|| torus.clone()))
}

/// A torus as `extend` carries it on by `margin`, or by the longest of [`ROUND_TRIES`] shorter
/// reaches it is not refused at; `None` where there is none.
///
/// # Errors
///
/// Only a cancellation.
fn as_far_as_it_goes(
    margin: f64,
    extend: &dyn Fn(f64) -> Result<Surface>,
) -> Result<Option<Surface>> {
    let mut asked = margin;
    for _ in 0..ROUND_TRIES {
        match extend(asked) {
            Err(SolidError::ExtendRefused { distance, .. }) => {
                // as far as the refusal says it goes, else half as far
                asked = distance
                    .filter(|&d| d > 0.0 && d < 0.99 * asked)
                    .unwrap_or(0.5 * asked);
            }
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => break,
            Ok(made) => return Ok(Some(made)),
        }
    }
    Ok(None)
}

/// `base`, or the surface it is the offset of, as a torus: `base` itself where that is one, or a
/// surface of revolution or a B-spline proved to be one to its rounding ([`analytic_of`], exact),
/// a torus carried on round its tube once being kept as one of those. Such a `base` comes back as
/// the torus on its own parameters where its form proves that too, so that it is carried on from
/// the torus and not from its last span. `None` for any other surface, and where the recognition fails: the
/// surface is then taken as it is held.
///
/// # Errors
///
/// Only a cancellation.
fn as_torus<'a>(k: &Kernel, base: &'a Surface) -> Result<Option<std::borrow::Cow<'a, Surface>>> {
    use std::borrow::Cow;
    let mut carrier = base;
    while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
        carrier = o.base_surface();
    }
    match carrier.kind() {
        SurfaceKind::Torus(_) => return Ok(Some(Cow::Borrowed(base))),
        SurfaceKind::BSpline(_) | SurfaceKind::SurfOfRevolution(_) => {}
        _ => return Ok(None),
    }
    let found = match analytic_of(k, carrier, 0.0) {
        Ok(Some(found)) => found,
        Err(e) if e.is_cancelled() => return Err(e),
        _ => return Ok(None),
    };
    if !found.exact || !matches!(found.implicit, Implicit::Torus { .. }) {
        return Ok(None);
    }
    if let (false, Some(support)) = (
        matches!(base.kind(), SurfaceKind::OffsetSurface(_)),
        found.support,
    ) {
        let torus = match as_b_spline(k, base) {
            Ok(Some(form)) => support.build(k, form.into_owned()),
            Err(e) => Err(e),
            Ok(None) => return Ok(Some(Cow::Borrowed(base))),
        };
        match torus {
            Ok(torus) => return Ok(Some(Cow::Owned(torus))),
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => {}
        }
    }
    Ok(Some(Cow::Borrowed(base)))
}

/// Whether a move of the faces `moved` (each with its new surface) out of `b` would make a wall
/// beside it run on straight where it ought to go on curving: a face that stays, held as a net,
/// that is neither a plane, a quadric nor proved a revolved arc ([`exact_class_reading`]), beside a face
/// that does not move into the body as a plane. Moved in, such a wall only gets shorter; moved out
/// as a plane, it does not run on where its own surface still reaches the plane's new place
/// ([`reaches_plane`]), as after an earlier move in.
///
/// # Errors
///
/// Those of the topology's queries, the classes and the outward normal.
pub fn lengthens_a_net(k: &Kernel, b: &Brep, moved: &[(FaceId, &Surface)]) -> Result<bool> {
    let tolerance = b.tolerance();
    for &(face, new) in moved {
        // (the plane's new place, its normal out of the body)
        let plane = match (
            AnalyticSupport::of(new).map(|s| s.implicit()),
            crate::offset::offset_faces::outward_normal(k, b, face)?,
        ) {
            (Some(Implicit::Plane { origin, normal }), Some((at, out))) => {
                let across = normal.dot(out);
                if across != 0.0 && (origin - at).dot(normal) / across <= 0.0 {
                    continue;
                }
                (across != 0.0).then(|| (origin, normal * 1.0_f64.copysign(across)))
            }
            _ => None,
        };
        for e in crate::topology::face::p4::edges(b, face, None, false, None)? {
            for beside in edge::faces(b, e, None)? {
                if moved.iter().any(|(f, _)| *f == beside) {
                    continue;
                }
                let Some(surface) = crate::topology::face::p2::surface(b, beside)? else {
                    continue;
                };
                match exact_class_reading(k, surface, tolerance, true)? {
                    Some(Exact::Plane(_) | Exact::Quadric(_) | Exact::Torus(_)) => {}
                    Some(Exact::Net(_)) | None => {
                        let reaches = match plane {
                            Some(plane) => reaches_plane(k, b, e, surface, plane)?,
                            None => false,
                        };
                        if !reaches {
                            return Ok(true);
                        }
                    }
                }
            }
        }
    }
    Ok(false)
}

/// How many steps a wall is followed in from its edge to the end of its surface
/// ([`reaches_plane`]).
const WALL_STEPS: u32 = 16;

/// Whether `surface`, followed from the edge `e` of `b` along one of its parameters, comes to the
/// plane `(origin, normal)`, whose normal points away from the edge, without turning back on the
/// way: at both ends of the edge and at [`MOVED_AT`]. `false` where the edge has no curve or a
/// point of it does not lie on the surface.
///
/// # Errors
///
/// Those of the topology's queries and the evaluations.
fn reaches_plane(
    k: &Kernel,
    b: &Brep,
    e: crate::topology::EdgeId,
    surface: &Surface,
    (origin, normal): (Vec3, Vec3),
) -> Result<bool> {
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    let interval = edge::interval(b, e)?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for t in [0.0, 1.0].into_iter().chain(MOVED_AT) {
        let at = curve.evaluate_point(k, interval.evaluate(t))?;
        let on = surface.drop_point::<NoObject>(k, at, &domain, &DropPointOptions::default())?;
        if !on.success {
            return Ok(false);
        }
        let uv = on.result_uv;
        let ends = [
            Point2::new(domain.min.x, uv.y),
            Point2::new(domain.max.x, uv.y),
            Point2::new(uv.x, domain.min.y),
            Point2::new(uv.x, domain.max.y),
        ];
        let mut met = false;
        for end in ends {
            // (how far short of the plane)
            let mut short = (origin - at).dot(normal);
            for i in 1..=WALL_STEPS {
                let step = uv + (end - uv) * (f64::from(i) / f64::from(WALL_STEPS));
                let left = (origin - surface.evaluate_point(k, step)?).dot(normal);
                if left.is_nan() || left >= short {
                    break;
                }
                if left <= 0.0 {
                    met = true;
                    break;
                }
                short = left;
            }
            if met {
                break;
            }
        }
        if !met {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Where along each edge its place after the move is worked out ([`moved_edge_points`]).
const MOVED_AT: [f64; 3] = [0.25, 0.5, 0.75];

/// Where the edges between the faces `moved` (each with its new surface) and the tori beside them
/// must lie once they have moved: at [`MOVED_AT`] of each edge, the point of its meridian's circle
/// the new plane meets on the side the old one met it. A plane meets that circle twice, and where a
/// wall leans over the moved end the two are near each other: the other one cuts the wall's lip
/// off. `None` where one can't be told: a moved face that is no plane, a plane that touches the
/// circle, or one that misses it.
///
/// # Errors
///
/// Those of the topology's queries, the classes and the evaluations.
pub fn moved_edge_points(
    k: &Kernel,
    b: &Brep,
    moved: &[(FaceId, &Surface)],
) -> Result<Option<Vec<Vec3>>> {
    let tolerance = b.tolerance();
    let plane = |s: &Surface| match AnalyticSupport::of(s).map(|s| s.implicit()) {
        Some(Implicit::Plane { origin, normal }) => Some((origin, normal)),
        _ => None,
    };
    let mut points = Vec::new();
    for &(face, new) in moved {
        let Some(old) = crate::topology::face::p2::surface(b, face)? else {
            return Ok(None);
        };
        for e in crate::topology::face::p4::edges(b, face, None, false, None)? {
            for beside in edge::faces(b, e, None)? {
                if moved.iter().any(|(f, _)| *f == beside) {
                    continue;
                }
                let Some(surface) = crate::topology::face::p2::surface(b, beside)? else {
                    continue;
                };
                let Some(Exact::Torus(torus)) = exact_class_reading(k, surface, tolerance, true)?
                else {
                    continue;
                };
                let (Some(old), Some(new), Some(curve)) =
                    (plane(old), plane(new), edge::curve(b, e)?)
                else {
                    return Ok(None);
                };
                let interval = edge::interval(b, e)?;
                for t in MOVED_AT {
                    let at = curve.evaluate_point(k, interval.evaluate(t))?;
                    let Some(point) = moved_on_circle(&torus, at, old.1, new) else {
                        return Ok(None);
                    };
                    points.push(point);
                }
            }
        }
    }
    Ok(Some(points))
}

/// Where the plane `new` (a point and its normal) meets the circle of `torus` in the half-plane
/// of `at`, on the side the plane of normal `old` through `at` met it: the circle's radius there
/// points the same way along the plane's trace. `None` where it touches or misses the circle.
fn moved_on_circle(torus: &Implicit, at: Vec3, old: Vec3, new: (Vec3, Vec3)) -> Option<Vec3> {
    let &Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    } = torus
    else {
        return None;
    };
    let axis = axis.unitize().ok()?;
    let from = at - centre;
    let height = from.dot(axis);
    let out = (from - axis * height).unitize().ok()?;
    // in the half-plane, from the circle's centre: (away from the axis, along it)
    let (x, y) = (from.dot(out) - major, height);
    let (was, is) = (
        (old.dot(out), old.dot(axis)),
        (new.1.dot(out), new.1.dot(axis)),
    );
    let same_way = if was.0 * is.0 + was.1 * is.1 < 0.0 {
        -1.0
    } else {
        1.0
    };
    let size = (is.0 * is.0 + is.1 * is.1).sqrt();
    let is = (same_way * is.0 / size, same_way * is.1 / size);
    let side = y * was.0 - x * was.1;
    let depth = same_way * (new.0 - centre).dot(new.1) / size - is.0 * major;
    let half = (minor * minor - depth * depth).sqrt();
    // (not a number where the plane misses the circle)
    let told = side.abs() > 1e-9 * minor && half > 1e-9 * minor;
    let along = half * side.signum();
    let (x, y) = (is.0 * depth - is.1 * along, is.1 * depth + is.0 * along);
    (told && major + x > 0.0).then(|| centre + out * (major + x) + axis * y)
}

/// Whether an edge of `b` passes each of `points`, within the body's tolerance.
///
/// # Errors
///
/// Those of the topology's queries and the drops.
pub fn edges_pass(k: &Kernel, b: &Brep, points: &[Vec3]) -> Result<bool> {
    use crate::geom::global_solver::SolverOperation;
    let tolerance = b.tolerance();
    let edges = crate::topology::brep::p1::edges(b, None)?;
    for &point in points {
        let mut passed = false;
        for &e in &edges {
            let Some(curve) = edge::curve(b, e)? else {
                continue;
            };
            let interval = edge::interval(b, e)?;
            let dropped = curve.drop_point(
                k,
                &interval,
                point,
                None,
                f64::MAX,
                None,
                SolverOperation::Minimize,
            )?;
            passed = dropped.success && dropped.distance <= tolerance;
            if passed {
                break;
            }
        }
        if !passed {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A lower bound of the distance from each extended side of `base`'s B-spline to the same
/// side of `extended`, over the side's stations on `base`'s box: `None` where `base` is no
/// B-spline or the offset of one, a side's two rows differ in weights, or the bound is not positive. Each row is a
/// curve in the same parameter and basis, with the same weights, so the difference at a
/// station is a convex combination of the differences of their control points, and its length
/// is at least the least of those along their mean direction. Past the box's corners the
/// rows go on narrowing, to nothing at a ruled face's apex; the margin's one offset past the
/// reach is what stands for them.
///
/// # Errors
///
/// Those of the domains and the iso curves.
pub(super) fn shortest_across(
    k: &Kernel,
    base: &Surface,
    extended: &ExtendedSides,
) -> Result<Option<f64>> {
    // an offset surface is the offset of its base extended: the rows are its base's
    let (near_surface, far_surface) = match (base.kind(), extended.surface.kind()) {
        (SurfaceKind::OffsetSurface(a), SurfaceKind::OffsetSurface(b)) => {
            (a.base_surface(), b.base_surface())
        }
        _ => (base, &extended.surface),
    };
    let (SurfaceKind::BSpline(_), SurfaceKind::BSpline(net)) =
        (near_surface.kind(), far_surface.kind())
    else {
        return Ok(None);
    };
    let from = near_surface.natural_uv_domain_with_nurb(k)?;
    let to = far_surface.natural_uv_domain_with_nurb(k)?;
    let mut shortest = f64::INFINITY;
    for (&side, done) in BoxSide::ALL.iter().zip(&extended.sides) {
        if !matches!(done, SideExtension::Extended(_)) {
            continue;
        }
        let along = if side.is_u() {
            SurfParamType::U
        } else {
            SurfParamType::V
        };
        // the side's stations on the source's box, the row wherever it lies
        let box_of_row = if side.is_u() {
            Extent2d::from_points(
                Point2::new(to.min().x, from.min().y),
                Point2::new(to.max().x, from.max().y),
            )
        } else {
            Extent2d::from_points(
                Point2::new(from.min().x, to.min().y),
                Point2::new(from.max().x, to.max().y),
            )
        };
        let row = |at: f64| {
            let options = IsoCurveOptions {
                domain: Some(box_of_row),
                uv_iso_curve: false,
            };
            net.create_iso_parametric_curve(k, along, at, options)?
                .curve
                .canonical()
        };
        let (near, far) = (row(side.at(&from))?, row(side.at(&to))?);
        if near.control_points.len() != far.control_points.len() || near.weights != far.weights {
            return Ok(None);
        }
        let mut mean = Vec3::ZERO;
        for (a, b) in near.control_points.iter().zip(&far.control_points) {
            mean += *b - *a;
        }
        let Ok(direction) = mean.unitize() else {
            return Ok(None);
        };
        for (a, b) in near.control_points.iter().zip(&far.control_points) {
            shortest = shortest.min((*b - *a).dot(direction));
        }
    }
    Ok((shortest.is_finite() && shortest > 0.0).then_some(shortest))
}

/// A plane: a point on it and its unit normal, and the normal as its label gives it (the
/// exact plane, which the interval bounds read: [`plane_trace`], [`planes_line`]).
#[derive(Debug, Clone, Copy)]
struct Tangent {
    point: Vec3,
    normal: Vec3,
    raw: Vec3,
}

/// The point nearest `p` where the planes `a` and `b` meet: on their line of meeting, the
/// point `p + α a.n + β b.n` (`α + β c = h_a`, `α c + β = h_b`, `c = a.n·b.n`, `h` each
/// plane's height over `p`). Planes within `tangent_sine` of parallel meet only where they
/// are one plane (within `tolerance` apart; then at `p`'s foot on it), else not at all.
fn meeting_near(
    p: Vec3,
    a: Tangent,
    b: Tangent,
    tangent_sine: f64,
    tolerance: f64,
) -> Option<Vec3> {
    let c = a.normal.dot(b.normal);
    let h_a = (a.point - p).dot(a.normal);
    let h_b = (b.point - p).dot(b.normal);
    let det = 1.0 - c * c;
    if det <= (tangent_sine * tangent_sine).max(EFF_ZERO) {
        // one plane where the other's point lies on it, else apart
        return ((b.point - a.point).dot(a.normal).abs() <= tolerance).then(|| p + a.normal * h_a);
    }
    let alpha = (h_a - c * h_b) / det;
    let beta = (h_b - c * h_a) / det;
    Some(p + a.normal * alpha + b.normal * beta)
}

/// The point where the planes `a`, `b` and `c` meet, `None` where they meet in no one point
/// (two of them within `tangent_sine` of parallel: their triple product is below it).
fn corner_of(a: Tangent, b: Tangent, c: Tangent, tangent_sine: f64) -> Option<Vec3> {
    let bc = b.normal.cross(c.normal);
    let det = a.normal.dot(bc);
    if det.abs() <= tangent_sine.max(EFF_ZERO) {
        return None;
    }
    let (ha, hb, hc) = (
        a.point.dot(a.normal),
        b.point.dot(b.normal),
        c.point.dot(c.normal),
    );
    Some((bc * ha + c.normal.cross(a.normal) * hb + a.normal.cross(b.normal) * hc) * (1.0 / det))
}

/// A class a local operation's reach is bounded on: a plane, or a cone (a cylinder for
/// `tan_angle = 0`) or a sphere, as [`Implicit`] holds them, a bare B-spline net or the offset
/// of one ([`net::Net`]), or a torus ([`Implicit::Torus`]), whose sections are quartics: it is
/// bounded beside a plane ([`plane_torus_piece`]), beside a quadric or another torus and at a
/// corner with a plane and a quadric ([`quadric::meet`]), and its move where it is a ring
/// ([`torus_distance`]); refused anywhere else.
#[derive(Debug, Clone)]
enum Exact {
    Plane(Tangent),
    Quadric(Implicit),
    Net(std::rc::Rc<net::Net>),
    Torus(Implicit),
}

/// `surface`'s class: its analytic label (a plane, cylinder, cone or sphere) with its NURBS
/// form proved on that label's implicit equation ([`implicit::lies_on`], the owner's rule
/// for an exact class at bound 0). [`net::Net::of`] supplies the other exact nets, including
/// a round whose form is proved to be its definition and a plane stored as a NURBS.
/// A revolution's turn continues only within `tolerance` of its end. A torus label proved
/// on its form is [`Exact::Torus`]. Returns `None` when neither the label nor the net
/// supplies an exact form.
fn exact_class(k: &Kernel, surface: &Surface, tolerance: f64) -> Result<Option<Exact>> {
    exact_class_reading(k, surface, tolerance, false)
}

/// [`exact_class`]; with `tori`, a net proved to be a torus to its rounding ([`analytic_of`],
/// exact) is that torus and not a net (#38089). A torus's wall an earlier move carried on round
/// its tube is held as such a net, one that runs on past the wall's edges, so they lie along its
/// inner knots, where a meeting on a net is not bounded.
///
/// # Errors
///
/// Those of the net and the recognition.
fn exact_class_reading(
    k: &Kernel,
    surface: &Surface,
    tolerance: f64,
    tori: bool,
) -> Result<Option<Exact>> {
    if tori && AnalyticSupport::of(surface).is_none() {
        if let Some(found) = analytic_of(k, surface, 0.0)? {
            if found.exact && matches!(found.implicit, Implicit::Torus { .. }) {
                return Ok(Some(Exact::Torus(found.implicit)));
            }
        }
        // an arc whose centre is past the axis too, its `major` negative: the meeting is
        // certified on its tube's own circle, or on the equation, which holds `major` squared.
        // It is read off a dense grid, a moved wall holding more rounding than a proof of its
        // patches allows; the reach then has the body's tolerance to spare over that gap
        // (`record_extension_reach`)
        if let Some(arc) = arc_of(k, surface, 0.0)? {
            if !matches!(surface.kind(), SurfaceKind::OffsetSurface(_)) {
                return Ok(Some(Exact::Torus(arc)));
            }
        }
    }
    let Some(support) = AnalyticSupport::of(surface) else {
        return Ok(net::Net::of(k, surface, tolerance)?.map(|n| Exact::Net(std::rc::Rc::new(n))));
    };
    let equation = support.implicit();
    let Some(form) = as_b_spline(k, surface)? else {
        return Ok(None);
    };
    if !implicit::lies_on(&form, &equation)? {
        return Ok(None);
    }
    Ok(match equation {
        Implicit::Plane { origin, normal } => Some(Exact::Plane(Tangent {
            point: origin,
            normal: normal.unitize()?,
            raw: normal,
        })),
        Implicit::Cone { .. } | Implicit::Sphere { .. } => Some(Exact::Quadric(equation)),
        Implicit::Torus { .. } => Some(Exact::Torus(equation)),
    })
}

/// The most pieces [`beyond_surface`] proves a quadric over before it gives up.
const BEYOND_PIECES: usize = 256;

/// (not in the fork, solidcraft#18252) Whether every point of `extent`, grown by
/// `tolerance` on every side, lies past `surface` on the side away from the material of a
/// face moved onto it. `surface` must be a plane, cone, cylinder or sphere proved on its
/// implicit equation ([`exact_class`]). Its side is read at `at` from the face's outward
/// normal there, `outward`: the equation's gradient (a plane's normal) at `at` must make
/// less than 60 degrees with it, or with its opposite, or nothing is decided. Past a plane,
/// the box's signed height over it has the outward sign throughout; past a quadric, so has
/// the equation's value over the box, in rounded interval arithmetic, and where the outward
/// side is the negative one the box is on the quadric's own nappe ([`quadric::on_nappe`]),
/// the box halved across its widest side until every piece is proved (at most
/// [`BEYOND_PIECES`] of them). Any other surface, or a side or sign not decided, is `false`.
///
/// # Errors
///
/// Those of the surface's exact class.
pub fn beyond_surface(
    k: &Kernel,
    surface: &Surface,
    at: Vec3,
    outward: Vec3,
    extent: &crate::geom::extent3d::Extent3d,
    tolerance: f64,
) -> Result<bool> {
    let Some(class) = exact_class(k, surface, tolerance)? else {
        return Ok(false);
    };
    let (lo, hi) = (extent.min(), extent.max());
    let grow = Ivl::new(-tolerance, tolerance);
    let x: [Ivl; 3] = [
        Ivl::new(lo.x, hi.x) + grow,
        Ivl::new(lo.y, hi.y) + grow,
        Ivl::new(lo.z, hi.z) + grow,
    ];
    if x.iter().any(|v| !v.is_finite() || v.lo > v.hi) {
        return Ok(false);
    }
    // the sense of the gradient `g` that points out of the material: +1 or -1
    let sense = |g: Vec3| -> Option<f64> {
        let lengths = g.length() * outward.length();
        if lengths.is_nan() || lengths <= EFF_ZERO {
            return None;
        }
        let cosine = g.dot(outward) / lengths;
        if cosine >= 0.5 {
            Some(1.0)
        } else if cosine <= -0.5 {
            Some(-1.0)
        } else {
            None
        }
    };
    match class {
        Exact::Plane(plane) => {
            let Some(s) = sense(plane.raw) else {
                return Ok(false);
            };
            let o = [plane.point.x, plane.point.y, plane.point.z];
            let n = [plane.raw.x, plane.raw.y, plane.raw.z];
            let mut height = Ivl::from(0.0);
            for ((xi, oi), ni) in x.iter().zip(o).zip(n) {
                height = height + (*xi - Ivl::from(oi)) * Ivl::from(ni);
            }
            Ok(if s > 0.0 {
                height.lo > 0.0
            } else {
                height.hi < 0.0
            })
        }
        Exact::Quadric(q) => {
            let Some(g) = quadric::gradient_at(&q, at) else {
                return Ok(false);
            };
            let Some(s) = sense(Vec3::new(g.x.v.mid(), g.y.v.mid(), g.z.v.mid())) else {
                return Ok(false);
            };
            // the box halved across its widest side until each piece is proved: the
            // equation's projected form repeats a coordinate, so its value over a wide box
            // is far wider than its range there
            let mut pieces = vec![x];
            let mut tried = 0;
            while let Some(piece) = pieces.pop() {
                tried += 1;
                if tried > BEYOND_PIECES {
                    return Ok(false);
                }
                let Some((value, _)) = quadric::value_and_gradient(&q, piece) else {
                    return Ok(false);
                };
                let proved = if s > 0.0 {
                    value.lo > 0.0
                } else {
                    value.hi < 0.0 && quadric::on_nappe(&q, piece)
                };
                if proved {
                    continue;
                }
                // a point of the piece on the material side: not past
                if (s > 0.0 && value.hi <= 0.0) || (s < 0.0 && value.lo >= 0.0) {
                    return Ok(false);
                }
                let widest = (0..3)
                    .max_by(|&i, &j| {
                        let width = |n: usize| piece.get(n).map_or(0.0, |v| v.hi - v.lo);
                        width(i).total_cmp(&width(j))
                    })
                    .unwrap_or(0);
                let (mut low, mut high) = (piece, piece);
                if let (Some(l), Some(h), Some(v)) =
                    (low.get_mut(widest), high.get_mut(widest), piece.get(widest))
                {
                    let mid = v.mid();
                    *l = Ivl::new(v.lo, mid);
                    *h = Ivl::new(mid, v.hi);
                }
                pieces.push(low);
                pieces.push(high);
            }
            Ok(true)
        }
        Exact::Net(_) | Exact::Torus(_) => Ok(false),
    }
}

/// (tangency-labs/solidcraft#40939) As [`beyond_surface`], for a face on `own`, a cone or
/// cylinder about the axis of `surface`, also one: `boundary` holds points whose convex hull
/// holds the face's edges. Both radii are linear along the axis, so the face lies past the
/// surface when it does at the lowest and the highest of those points, however wide it is.
///
/// The box [`beyond_surface`] reads has corners outside a round face: a hole's chamfer of
/// radius 7 has them at 9.9 from the axis, and the hole drafted to 8 there was not shown to
/// pass it. How far `own`'s axis is from `surface`'s over the face is added to `tolerance`, so
/// a face about another axis is not shown past unless it lies clear by that much.
///
/// # Errors
///
/// Those of the surfaces' exact class.
pub fn coaxial_face_beyond(
    k: &Kernel,
    surface: &Surface,
    at: Vec3,
    outward: Vec3,
    own: &Surface,
    boundary: &[(Vec3, f64)],
    tolerance: f64,
) -> Result<bool> {
    let (
        Some(Exact::Quadric(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        })),
        Some(Exact::Quadric(Implicit::Cone {
            origin: own_origin,
            axis: own_axis,
            radius: own_radius,
            tan_angle: own_tan,
        })),
    ) = (
        exact_class(k, surface, tolerance)?,
        exact_class(k, own, tolerance)?,
    )
    else {
        return Ok(false);
    };
    // the side away from the material: +1 off the axis, -1 toward it
    let from_axis = (at - origin) - axis * (at - origin).dot(axis);
    let lengths = from_axis.length() * outward.length();
    if lengths.is_nan() || lengths <= EFF_ZERO {
        return Ok(false);
    }
    let cosine = from_axis.dot(outward) / lengths;
    if cosine.is_nan() || cosine.abs() < 0.5 {
        return Ok(false);
    }
    // the face's heights along the axis, from `origin`, and how far it reaches from `own_origin`
    let (mut low, mut high, mut reach) = (f64::INFINITY, f64::NEG_INFINITY, 0.0_f64);
    for &(p, error) in boundary {
        let height = (p - origin).dot(axis);
        let slack = 2.0 * error + tolerance;
        low = low.min(height - slack);
        high = high.max(height + slack);
        reach = reach.max((p - own_origin).length() + slack);
    }
    let held = low <= high && reach.is_finite();
    if !held {
        return Ok(false);
    }
    let along = own_axis.dot(axis);
    let own_height = (own_origin - origin).dot(axis);
    let beside = ((own_origin - origin) - axis * own_height).length();
    let turned = own_axis.cross(axis).length();
    if along.is_nan() || along.abs() < 0.5 {
        return Ok(false);
    }
    let own_tan = if along < 0.0 { -own_tan } else { own_tan };
    // how far a point of the face is from the same cone put on the axis of `surface`, and the
    // rounding of the lengths above
    let rounding = 64.0 * f64::EPSILON * (reach + (own_origin - origin).length() + radius.abs());
    let off = beside + 2.0 * turned * reach + tolerance + rounding;
    // moving a point by `off` changes its distance from the axis less the surface's radius
    // at its height by at most this
    let margin = off * (1.0 + tan_angle.abs());
    for h in [low, high] {
        let h = Ivl::from(h);
        let new = Ivl::from(radius) + Ivl::from(tan_angle) * h;
        let old = Ivl::from(own_radius) + Ivl::from(own_tan) * (h - Ivl::from(own_height));
        // both on their own nappes, and the face clear of the surface on the outward side
        let clear = if cosine > 0.0 {
            new.lo >= 0.0 && (old - new).lo > margin
        } else {
            old.lo >= -margin && (new - old).lo > margin
        };
        if !clear {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the plane `flat` touches the torus `ring` along a circle: square to its axis within
/// `tangent_sine`, and at its tube's top or bottom, where the tube's circle meets the plane at
/// an angle of sine at most `2 tangent_sine` (its cosine is `h / r`, for the plane's height
/// `h` over the torus's centre and the minor radius `r`) or the plane passes within `tolerance`
/// of there. Any other plane meets a torus along a curve at an angle, or touches it in points.
fn plane_touches_torus(flat: Tangent, ring: &Implicit, tangent_sine: f64, tolerance: f64) -> bool {
    let Implicit::Torus {
        centre,
        axis,
        minor,
        ..
    } = *ring
    else {
        return false;
    };
    let n = flat.normal;
    if n.cross(axis).length() > tangent_sine * axis.length() {
        return false;
    }
    let sine = (2.0 * tangent_sine).min(1.0);
    n.dot(flat.point - centre).abs() + tolerance >= minor.abs() * sqrt(1.0 - sine * sine)
}

/// The circle a ring torus touches a plane or a coaxial cylinder along ([`tangent_circle`]).
#[derive(Debug, Clone, Copy)]
struct TangentCircle {
    /// The torus's centre and axis, as stored.
    centre: Vec3,
    axis: Vec3,
    /// The circle's radius about the axis and its height over the centre along it.
    radius: Ivl,
    height: Ivl,
    /// Where on the tube it lies: its top or bottom (a plane) or its outer or inner side
    /// (a cylinder), as 1 or -1.
    side: f64,
    /// How far from the circle the two surfaces can meet, for how far off tangent they are.
    spread: f64,
}

/// The circle the ring torus `ring` touches `flat` along: a plane square to its axis at its
/// tube's top or bottom, or a cylinder about its axis at its tube's outer or inner side.
/// `None` for any other pair, and where the two are not proved within `tolerance` of tangent.
///
/// With `R`, `r` the radii, `w` a point's offset from the centre (at most `R + r` long where
/// the point is on the torus) and `θ` the angle between the plane's normal (the cylinder's
/// axis) and the torus's axis, the point's height along the one and the other (its distance
/// from the one and the other) differ by at most `√2 |w| sin θ`, and by how far the cylinder's
/// axis passes the centre. So a point on both surfaces is within `g` of the tube's extreme:
/// `g` is that, with the plane's height (the cylinder's radius) off the extreme and the
/// stored axes' slack ([`torus_axis_slack`], [`cylinder_axis_slack`]). The tube's points
/// within `g` of its extreme are within `√(2 r g)` of the circle across, hence every meeting
/// is within `√(2 r g) + g` of it.
fn tangent_circle(ring: &Implicit, flat: &Exact, tolerance: f64) -> Option<TangentCircle> {
    let Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    } = *ring
    else {
        return None;
    };
    // (a NaN fails the test)
    if !(minor > 0.0 && major > minor) {
        return None;
    }
    let (big, r, two) = (Ivl::from(major), Ivl::from(minor), Ivl::from(2.0));
    let far = big + r;
    let c = Dv::constant(centre);
    let length = |v: Dv| v.dot(v).v.sqrt();
    let sine = |n: Vec3| {
        let (n, a) = (Dv::constant(n), Dv::constant(axis));
        length(n.cross(a)) / (length(n) * length(a))
    };
    let slack = Ivl::from(torus_axis_slack(axis, major, minor)?);
    let (radius, height, side, off) = match flat {
        Exact::Plane(plane) => {
            let n = Dv::constant(plane.raw);
            let h = Dv::constant(plane.point).sub(c).dot(n).v / length(n);
            let above = (h.mid() > 0.0) == (plane.raw.dot(axis) > 0.0);
            let off = Ivl::new(h.mig(), h.mag()) - r;
            let (height, side) = if above {
                (r, 1.0)
            } else {
                (Ivl::from(-minor), -1.0)
            };
            (
                big,
                height,
                side,
                Ivl::from(off.mag()) + two * far * sine(plane.raw),
            )
        }
        Exact::Quadric(
            cylinder @ Implicit::Cone {
                origin,
                axis: along,
                radius,
                tan_angle: 0.0,
            },
        ) => {
            let past = length(c.sub(Dv::constant(*origin)).cross(Dv::constant(*along)))
                / length(Dv::constant(*along));
            let own = Ivl::from(cylinder_axis_slack(cylinder, c, (two * far).hi)?);
            let (outer, inner) = (big + r, big - r);
            let (outer_off, inner_off) = (Ivl::from(*radius) - outer, Ivl::from(*radius) - inner);
            let (at, side, off) = if outer_off.mag() <= inner_off.mag() {
                (outer, 1.0, outer_off)
            } else {
                (inner, -1.0, inner_off)
            };
            let off = Ivl::from(off.mag()) + past + own + two * far * sine(*along);
            (at, Ivl::from(0.0), side, off)
        }
        _ => return None,
    };
    let gap = Ivl::from((off + slack).mag());
    // (a NaN fails the test)
    if !(gap.hi <= tolerance && gap.hi < minor) {
        return None;
    }
    let spread = ((two * r * gap).sqrt() + gap).hi;
    spread.is_finite().then_some(TangentCircle {
        centre,
        axis,
        radius,
        height,
        side,
        spread,
    })
}

/// The certified upper bound of the reach over a piece where a torus and the surface beside it
/// touch along `circle` ([`tangent_circle`]): the distance `√((ρ − R)² + (h − h0)²)` from the
/// edge's points to the circle, and the circle's spread.
fn tangent_circle_piece(over: Dv, mid: Dv, dt: Ivl, circle: &TangentCircle) -> PieceBound {
    let still = |v: Ivl| Di {
        v,
        d: Ivl::from(0.0),
    };
    let squared = |x: Dv| {
        let y = x.sub(Dv::constant(circle.centre));
        let a = Dv::constant(circle.axis);
        let along = y.dot(a) / a.dot(a).sqrt();
        let rho = (y.dot(y) - along * along).sqrt() - still(circle.radius);
        let height = along - still(circle.height);
        rho * rho + height * height
    };
    let at = squared(mid);
    let upper =
        round_up(round_up(sqrt(mean_value(squared(over), at, dt).hi.max(0.0))) + circle.spread);
    if upper.is_finite() {
        PieceBound::Value {
            upper,
            // (steers the halving only: the spread is no length to halve away)
            lower: sqrt(at.v.lo.max(0.0)) + circle.spread,
            crosses: false,
        }
    } else {
        PieceBound::Unknown
    }
}

/// The ring torus `surface` is, its NURBS form proved on it ([`implicit::lies_on`]): a torus
/// label's, or a revolved arc's, as a round about a circle is built. `None` for any other
/// surface.
///
/// # Errors
///
/// Those of reading the arc and of the proof.
fn proved_torus(k: &Kernel, surface: &Surface) -> Result<Option<Implicit>> {
    use crate::surface::procedural_blend::exact::revolved_circle_torus;
    let Some((centre, axis, major, minor)) = revolved_circle_torus(surface)? else {
        return Ok(None);
    };
    let equation = Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    };
    let Some(form) = as_b_spline(k, surface)? else {
        return Ok(None);
    };
    Ok(implicit::lies_on(&form, &equation)?.then_some(equation))
}

/// Where the faces `faces` (their new classes `classes`) are a round about a circle and the
/// plane or cylinder it rolls on, tangent before the move and, on the same side of the tube,
/// after it (a round moved with both its supports: the three offsets are tangent again): the
/// circle the new surfaces touch along. Their meeting is that circle, which no transversal
/// certificate proves; a straight round's, a cylinder's ruling, is met in closed form by
/// [`plan_of`]. `given` are the moved and kept faces' new surfaces. `None` for every other
/// pair, a round moved alone among them: its new surface cuts its support twice or not at all.
///
/// # Errors
///
/// Those of [`proved_torus`] and [`exact_class`]; [`SolidError::NotFound`] for a dangling id.
fn tangent_round(
    k: &Kernel,
    b: &Brep,
    faces: [Option<FaceId>; 2],
    classes: [&Exact; 2],
    given: &[&[(FaceId, &Surface)]],
    tolerance: f64,
) -> Result<Option<TangentCircle>> {
    let (round, flat, flat_class) = match (faces, classes) {
        (
            [Some(f), Some(g)],
            [Exact::Torus(_) | Exact::Net(_), c @ (Exact::Plane(_) | Exact::Quadric(_))],
        ) => (f, g, c),
        (
            [Some(f), Some(g)],
            [c @ (Exact::Plane(_) | Exact::Quadric(_)), Exact::Torus(_) | Exact::Net(_)],
        ) => (g, f, c),
        _ => return Ok(None),
    };
    let old_round = crate::topology::face::p2::surface(b, round)?;
    let new_round = given
        .iter()
        .flat_map(|list| list.iter())
        .find(|(f, _)| *f == round)
        .map(|(_, s)| *s)
        .or(old_round);
    let (Some(old_round), Some(new_round)) = (old_round, new_round) else {
        return Ok(None);
    };
    let Some(ring) = proved_torus(k, new_round)? else {
        return Ok(None);
    };
    let Some(after) = tangent_circle(&ring, flat_class, tolerance) else {
        return Ok(None);
    };
    let Some(ring) = proved_torus(k, old_round)? else {
        return Ok(None);
    };
    let old_flat = match crate::topology::face::p2::surface(b, flat)? {
        Some(s) => exact_class(k, s, tolerance)?,
        None => None,
    };
    let before = old_flat.and_then(|c| tangent_circle(&ring, &c, tolerance));
    Ok(before
        .filter(|before| {
            before.axis.dot(after.axis) > 0.0 && (before.side > 0.0) == (after.side > 0.0)
        })
        .map(|_| after))
}

/// How far the plane `old` of a moved face could move and still meet the quadric `q` beside
/// it, when its new plane `new` (parallel to it) passes the quadric's extent along their
/// normal and `old` cut the quadric at an angle (strictly inside that extent, by more than
/// `tolerance`): the distance from `old` to the extent on the side the plane moved to.
/// `None` where the plane still meets the quadric, where `old` touched it (a plane moved off
/// a round it was tangent to: a wall closes that gap), or where the quadric has no extent
/// along the normal: a cone, or a cylinder whose axis is not parallel to the plane.
///
/// A sphere about `c` of radius `r` spans `n.c ± r` along a unit `n`; a cylinder about an
/// axis through `o` square to `n`, `n.o ± r`; a torus about `c` with major radius `R`, minor
/// radius `r` and its axis along `n`, `n.c ± r` (its tube's top and bottom), widened by
/// `R |n × axis|` for an axis within `EFF_ZERO` of `n`, which is above the lift of its major circle. The heights are measured against these closed
/// forms with `tolerance` (the B-rep's, far above their rounding) on either side, so a plane
/// within the tolerance of the extent is not decided here (the pieces' bounds decide it).
fn past_extent(old: Tangent, new: Tangent, q: &Implicit, tolerance: f64) -> Option<f64> {
    let n = new.normal;
    // the move keeps the plane's direction
    if old.normal.cross(n).length() > EFF_ZERO {
        return None;
    }
    let (middle, half) = match *q {
        Implicit::Sphere { centre, radius } => (n.dot(centre), radius.abs()),
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } if tan_angle.abs() <= EFF_ZERO && n.dot(axis).abs() <= EFF_ZERO => {
            (n.dot(origin), radius.abs())
        }
        // a torus square to the plane spans its centre's height ± its minor radius; an axis
        // tipped by up to EFF_ZERO lifts the major circle by up to `major` times the tip
        Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } if n.cross(axis).length() <= EFF_ZERO => (
            n.dot(centre),
            minor.abs() + major.abs() * n.cross(axis).length(),
        ),
        _ => return None,
    };
    let (lo, hi) = (middle - half, middle + half);
    let (was, now) = (n.dot(old.point), n.dot(new.point));
    // the old plane must cut the quadric at an angle
    if was <= lo + tolerance || was >= hi - tolerance {
        return None;
    }
    if now > hi + tolerance {
        Some(hi - was)
    } else if now < lo - tolerance {
        Some(was - lo)
    } else {
        None
    }
}

/// At each end of a planar ridge interrupted by the rim, its oriented
/// chord on the outside of A must run along nA × nB. A reflex ridge runs
/// the other way. The two planes fix the direction along the whole edge.
pub(super) fn convex_ridge(
    body: &Brep,
    rim: crate::topology::LoopId,
    a: FaceId,
    b: FaceId,
    outward: [Vec3; 2],
) -> Result<bool> {
    let Some(outer) = crate::topology::face::p2::outer_faceuse(body, a)? else {
        return Ok(false);
    };
    let [na, nb] = outward.map(Dv::constant);
    let direction = na.cross(nb);
    let mut ends = 0;
    for v in loopuse::loop_vertices(body, rim)?.into_iter().flatten() {
        for e in vertex_edges_between(body, v, a, b)? {
            if !convex_on_plane(body, e, outer, direction)? {
                return Ok(false);
            }
            ends += 1;
        }
    }
    Ok(ends == 2)
}

fn convex_on_plane(
    body: &Brep,
    e: crate::topology::EdgeId,
    outer: FaceuseId,
    direction: Dv,
) -> Result<bool> {
    let (Some(s), Some(t)) = edge::start_end_vertices(body, e)? else {
        return Ok(false);
    };
    let chord = Dv::constant(body.vertex(t)?.point).sub(Dv::constant(body.vertex(s)?.point));
    let dot = direction.dot(chord).v;
    for u in edge::edgeuses(body, e, None, None)? {
        if eu::faceuse(body, u)? == Some(outer) {
            return Ok(match eu::orientation(body, u)? {
                OrientType::Same => dot.lo > 0.0,
                OrientType::Opposite => dot.hi < 0.0,
                OrientType::Unknown => false,
            });
        }
    }
    Ok(false)
}

/// The inset ridge must miss the wall on the exterior side of the wedge.
/// A line missing the cylinder on the far side of its axis proves nothing
/// about the two halfspaces. Check the common normal pointing to the axis
/// lies strictly between the outward normals, so it separates both solids.
pub(super) fn ridge_misses_wall(
    k: &Kernel,
    wall: &Surface,
    a: &Surface,
    b: &Surface,
    outward: [Vec3; 2],
    tolerance: f64,
) -> Result<bool> {
    let (Some(Exact::Quadric(q)), Some(Exact::Plane(a)), Some(Exact::Plane(b))) = (
        exact_class(k, wall, tolerance)?,
        exact_class(k, a, tolerance)?,
        exact_class(k, b, tolerance)?,
    ) else {
        return Ok(false);
    };
    let Some(line) = planes_line(a.point, a, b, 0.0) else {
        return Ok(false);
    };
    Ok(outside_wedge(line, &q, outward, tolerance))
}

fn outside_wedge(line: Trace, q: &Implicit, outward: [Vec3; 2], tolerance: f64) -> bool {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle: 0.0,
    } = *q
    else {
        return false;
    };
    if line_with_quadric(Some(line), q, tolerance) != CornerMeeting::Nowhere {
        return false;
    }
    let [a, b] = outward.map(Dv::constant);
    let n = line.u.cross(Dv::constant(axis));
    let side = n.dot(Dv::constant(origin).sub(line.x0));
    // The axis projects beyond the whole disc, with tolerance. Check
    // the signed side separately from the absence of a corner.
    let clearance = Di::constant(radius) + Di::constant(tolerance);
    let outside = side * side - clearance * clearance * n.dot(n);
    let ridge = a.cross(b);
    let alpha = n.cross(b).dot(ridge);
    let beta = a.cross(n).dot(ridge);
    outside.v.lo > 0.0 && (side * alpha).v.lo > 0.0 && (side * beta).v.lo > 0.0
}

/// Whether the offset plane and cylinder cannot meet in a ball that contains the
/// entire original edge, its tolerance, the offset distance and the extension
/// margin. The separation and the edge's reach from the ball centre are both
/// enclosed, so an empty intersection search alone never identifies a pair as apart.
pub(super) fn plane_cylinder_apart_near_edge(
    k: &Kernel,
    b: &Brep,
    edge: crate::topology::EdgeId,
    plane: &Surface,
    cylinder: &Surface,
    offset_distance: f64,
    margin: f64,
) -> Result<bool> {
    let tolerance = b.edge(edge)?.tolerance.max(b.tolerance());
    let (Some(Exact::Plane(plane)), Some(Exact::Quadric(cylinder))) = (
        exact_class(k, plane, tolerance)?,
        exact_class(k, cylinder, tolerance)?,
    ) else {
        return Ok(false);
    };
    let Some(vertex) = edge::start_vertex(b, edge)? else {
        return Ok(false);
    };
    let centre = b.vertex(vertex)?.point;
    let Some(reach) = edge_hull_radius(k, b, edge, centre)? else {
        return Ok(false);
    };
    let radius =
        (Ivl::from(reach) + Ivl::from(tolerance) + Ivl::from(offset_distance) + Ivl::from(margin))
            .hi;
    Ok(quadric::plane_cylinder_apart_in_ball(
        plane.point,
        plane.raw,
        &cylinder,
        centre,
        radius,
    ))
}

/// (not in the fork, solidcraft#32232) Whether two walls that hang from the face `face`, on
/// its side away from `beyond`, meet only beyond it as far as can be told: their meeting is
/// enclosed, and no point of it is proved to lie under the face. A hole's wall and a side
/// drafted until its edge with the face touches the hole's rim are such walls: they meet in
/// an ellipse that touches the face from beyond at the point where the rims touch (`at`), so
/// under the face the two stay apart and solid remains on both sides of that point.
///
/// Decided for a plane face, one wall a plane ([`plane_of_class`]) and the other a cylinder on
/// its own equation ([`exact_class`], with `tolerance`), in rounded interval arithmetic, from
/// the least height of the walls' meeting over the face, along `beyond`
/// ([`quadric::plane_cylinder_rise`]):
/// - its enclosure reaches no farther under the face than the contact tolerance, so a
///   meeting too wide an enclosure says nothing of is not taken;
/// - its upper end is not under the face by more than the rounding of the walls: two copies
///   of one geometry differ by the rounding `within_contact_tol` allows at a tolerance of
///   zero (`docs/booleans.md` section 6, with the largest coordinate of `at` for the size),
///   and a wall moved by that much moves the height by `|u|` times it
///   ([`quadric::Rise::gain`]: a side leaning 0.2 per unit of height turns a hair between
///   the rims into a dip five times as deep). A meeting proved to dip deeper passes through
///   the body there, however little, and the walls are cut along it as before;
/// - it rises more than the contact tolerance over its least height (a wall along the face
///   meets the cylinder in a curve along it);
/// - the plane wall makes more than the kernel's angle for parallel directions with the
///   cylinder's axis: nearer it the two walls are tangent as far as the kernel tells, and
///   meet along a line.
///
/// `false` for any other faces, or where a step is not decided.
///
/// # Errors
///
/// Those of the surfaces' exact classes.
pub(crate) fn walls_meet_beyond_face(
    k: &Kernel,
    face: &Surface,
    beyond: Vec3,
    walls: [&Surface; 2],
    at: Vec3,
    tolerance: f64,
) -> Result<bool> {
    let Some(top) = plane_of_class(k, face, exact_class(k, face, tolerance)?.as_ref())? else {
        return Ok(false);
    };
    let (mut side, mut bore) = (None, None);
    for wall in walls {
        match exact_class(k, wall, tolerance)? {
            Some(Exact::Quadric(q @ Implicit::Cone { tan_angle: 0.0, .. })) => bore = Some(q),
            class => match plane_of_class(k, wall, class.as_ref())? {
                Some(plane) => side = Some(plane),
                None => return Ok(false),
            },
        }
    }
    let (Some(side), Some(bore)) = (side, bore) else {
        return Ok(false);
    };
    // the face's normal as its label gives it, turned to point beyond the face
    let along = top.normal.dot(beyond);
    let out = if along > 0.0 {
        top.raw
    } else if along < 0.0 {
        top.raw * -1.0
    } else {
        return Ok(false);
    };
    let Some(rise) = quadric::plane_cylinder_rise((top.point, out), (side.point, side.raw), &bore)
    else {
        return Ok(false);
    };
    let contact = crate::geom::tol::contact_tol_3d(k);
    let size = at.x.abs().max(at.y.abs()).max(at.z.abs());
    let sine = det::sin(crate::geom::tol::ANG_TOL_DEG.to_radians());
    let dip = -rise.least.hi / rise.gain.max(1.0);
    Ok(rise.steep > sine
        && rise.least.lo >= -contact
        && crate::geom::tol::within_contact_tol(dip, 0.0, size)
        && rise.swing.lo > contact)
}

/// Least signed height of a complete plane/cylinder section over another plane.
/// Reuses the rounded quadric proof, rather than a box of the cylinder (which loses
/// the correlation between an oblique end's axial and radial coordinates).
/// `None` means no closed elliptic section was proved, never an empty intersection.
pub(super) fn cylinder_section_height(
    k: &Kernel,
    plane: (Vec3, Vec3),
    section: &Surface,
    wall: &Surface,
    tolerance: f64,
) -> Result<Option<Ivl>> {
    let Some(end) = plane_of_class(k, section, exact_class(k, section, tolerance)?.as_ref())?
    else {
        return Ok(None);
    };
    let Some(Exact::Quadric(q)) = exact_class(k, wall, tolerance)? else {
        return Ok(None);
    };
    Ok(quadric::plane_cylinder_rise(plane, (end.point, end.raw), &q).map(|r| r.least))
}

/// The plane a surface of exact class `class` ([`exact_class`]) is proved to be: its
/// label's, with its form proved on it, or, of a surface kept as a bare net (a moved plane
/// face is one once the local operation has extended it), the plane that net is proved to
/// lie on ([`implicit::plane_of_net`]). `None` for any other surface.
///
/// # Errors
///
/// Those of the surface's form.
fn plane_of_class(k: &Kernel, surface: &Surface, class: Option<&Exact>) -> Result<Option<Tangent>> {
    match class {
        Some(Exact::Plane(plane)) => Ok(Some(*plane)),
        Some(Exact::Net(_)) => {
            let Some(form) = as_b_spline(k, surface)? else {
                return Ok(None);
            };
            let Some(Implicit::Plane { origin, normal }) = implicit::plane_of_net(&form)? else {
                return Ok(None);
            };
            Ok(Some(Tangent {
                point: origin,
                normal: normal.unitize()?,
                raw: normal,
            }))
        }
        _ => Ok(None),
    }
}

/// Bound the edge by the whole native spline's positive-weight control hull. Use
/// `X - w * centre` in one rounding before dividing by `w`, so a translation
/// does not inflate the rounding bound of the relative control points.
fn edge_hull_radius(
    k: &Kernel,
    b: &Brep,
    id: crate::topology::EdgeId,
    centre: Vec3,
) -> Result<Option<f64>> {
    let Some(curve) = edge::curve(b, id)? else {
        return Ok(None);
    };
    let line;
    let base = if let CurveKind::Line(c) = curve.kind() {
        line = c.base_with_nurb()?;
        Some(&*line)
    } else {
        curve.b_spline_base()
    };
    let Some(nurb) = base.and_then(|c| c.gw_nurb()) else {
        return Ok(None);
    };
    let (Some(&lo), Some(&hi)) = (
        nurb.knots().get(nurb.degree()),
        nurb.knots().get(nurb.cpts().len()),
    ) else {
        return Ok(None);
    };
    let interval = edge::interval(b, id)?;
    if nurb.cpts().is_empty() || !(lo <= interval.min() && interval.max() <= hi) {
        return Ok(None);
    }
    let mut radius = 0.0_f64;
    for cp in nurb.cpts() {
        k.check_cancelled(LOCAL_OP)?;
        let w = if cp.w == NOW { 1.0 } else { cp.w };
        if !w.is_finite() || w <= 0.0 || cp.z == NOZ {
            return Ok(None);
        }
        let delta = |x: f64, anchor: f64| {
            let shifted = (-anchor).mul_add(w, x);
            Ivl::outward_ulp(shifted, shifted).div_ulp(Ivl::from(w))
        };
        let length = box3::norm([
            delta(cp.x, centre.x),
            delta(cp.y, centre.y),
            delta(cp.z, centre.z),
        ]);
        if !length.is_finite() {
            return Ok(None);
        }
        radius = radius.max(length.hi);
    }
    Ok(Some(radius))
}

/// A certified upper bound on the distance from `x` to the surface of class `c` at a point
/// (a moved surface's move at a vertex); `None` for a net, whose move is bounded by the
/// meetings on it, and for a torus whose distance is not known ([`torus_distance`]: one
/// that is not a ring, or a point on its axis or its centre circle).
fn point_distance(x: Vec3, c: &Exact) -> Option<f64> {
    match c {
        Exact::Plane(t) => Some(plane_distance(x, *t)),
        Exact::Quadric(q) => Some(round_up(quadric_gap(q, Dv::constant(x)).hi)),
        Exact::Torus(t) => {
            let far = round_up(quadric_gap(t, Dv::constant(x)).hi);
            far.is_finite().then_some(far)
        }
        Exact::Net(_) => None,
    }
}

/// How two planes beside an edge meet, decided once for the whole edge from the planes
/// alone (the thresholds of [`meeting_near`]); two parallel quadrics are one or apart in the
/// same sense ([`quadric_pair`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlanePair {
    /// On a line.
    Line,
    /// They are one surface (two planes within the tangency tolerance of parallel and within
    /// the B-rep's tolerance apart; two quadrics as [`quadric_pair`] decides).
    One,
    /// Parallel and apart: they meet nowhere.
    Apart,
}

fn plane_pair(a: Tangent, b: Tangent, tangent_sine: f64, tolerance: f64) -> PlanePair {
    let c = a.normal.dot(b.normal);
    if 1.0 - c * c > (tangent_sine * tangent_sine).max(EFF_ZERO) {
        PlanePair::Line
    } else if (b.point - a.point).dot(a.normal).abs() <= tolerance {
        PlanePair::One
    } else {
        PlanePair::Apart
    }
}

/// How two quadrics beside an edge meet where they are parallel surfaces, decided once for
/// the whole edge from the quadrics alone, as [`plane_pair`] decides two planes: two spheres
/// about one centre, or two cones (cylinders) on one axis direction (the same, or its exact
/// negation) with one slope along it, exactly. Their radii then differ by one radial gap `g`
/// at every height (a cone's taken at one height on the first's axis), and the second's
/// centre or axis lies `e` off the first's, so the surfaces lie between `|g| / √(1 + t²)
/// − e` and `|g| + e` apart along their normals (`t` the slope along the axis line): one
/// surface ([`PlanePair::One`]) where `|g| + e ≤ tolerance`, apart ([`PlanePair::Apart`])
/// where `|g| / √(1 + t²) > tolerance + e`, each on outward enclosures of `g` and `e`. `None`
/// for any other pair, a gap between those bounds, or `e` past the tolerance:
/// [`quadric::meet`] decides it. Not within the tangency tolerance, as two planes are:
/// coaxial quadrics a small angle apart (a cylinder's half drafted 0.3 degrees beside the half
/// it was split from) meet on the edge.
fn quadric_pair(a: &Implicit, b: &Implicit, tolerance: f64) -> Option<PlanePair> {
    let i = Ivl::from;
    let enclosed = |p: Vec3| [i(p.x), i(p.y), i(p.z)];
    let dot = |x: [Ivl; 3], y: [Ivl; 3]| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
    let minus = |x: [Ivl; 3], y: [Ivl; 3]| [x[0] - y[0], x[1] - y[1], x[2] - y[2]];
    // the radial gap, the normals' scale √(1 + t²) and the offset, enclosed
    let (gap, scale, off) = match (*a, *b) {
        (
            Implicit::Sphere {
                centre: ca,
                radius: ra,
            },
            Implicit::Sphere {
                centre: cb,
                radius: rb,
            },
        ) => {
            let v = minus(enclosed(cb), enclosed(ca));
            (i(rb) - i(ra), i(1.0), dot(v, v).sqrt())
        }
        (
            Implicit::Cone {
                origin: oa,
                axis: aa,
                radius: ra,
                tan_angle: ta,
            },
            Implicit::Cone {
                origin: ob,
                axis: ab,
                radius: rb,
                tan_angle: tb,
            },
        ) => {
            // one axis direction and one slope along it: the second's height is the first's
            // less `z`, in the first's sense
            let sense = if ab == aa {
                1.0
            } else if ab == -aa {
                -1.0
            } else {
                return None;
            };
            if tb * sense != ta {
                return None;
            }
            let axis = enclosed(aa);
            let v = minus(enclosed(ob), enclosed(oa));
            let z = dot(v, axis);
            let perp = minus(v, [axis[0] * z, axis[1] * z, axis[2] * z]);
            // at height h on the first's axis the radii are ra + ta h and rb + ta (h − z)
            let slope = i(ta) * i(ta) * dot(axis, axis);
            (
                i(rb) - i(ta) * z - i(ra),
                (i(1.0) + slope).sqrt(),
                dot(perp, perp).sqrt(),
            )
        }
        _ => return None,
    };
    let e = off.hi;
    // a centre or axis not proved within the tolerance (or not a number): not one axis
    if !(e.is_finite() && gap.lo.is_finite() && gap.hi.is_finite()) || e > tolerance {
        return None;
    }
    if round_up(gap.mag() + e) <= tolerance {
        Some(PlanePair::One)
    } else if (i(gap.mig()) / scale).lo > round_up(tolerance + e) {
        Some(PlanePair::Apart)
    } else {
        None
    }
}

/// The ball a near-parallel pair's decision holds in: every point within `radius` of
/// `pivot`. [`local_extension_reach`] takes the decision only where the face's extension
/// lies inside it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Horizon {
    pivot: Vec3,
    radius: f64,
}

/// A ball about `a`'s origin in which the planes are separated. On `a` the height
/// `b.raw · (x − b.point)` starts at `h` and changes by at most
/// `|a.raw × b.raw| / |a.raw|` per unit of distance. Leave one tolerance on each plane.
/// A small angle alone proves nothing: a real crossing limits the radius, which must
/// cover the *whole extended face* before the corner can be omitted.
fn planes_apart_near(a: Tangent, b: Tangent, tolerance: f64) -> Option<Horizon> {
    use crate::geom::expansion;
    let (na, nb) = (Dv::constant(a.raw), Dv::constant(b.raw));
    let h = Dv::constant(a.point).sub(Dv::constant(b.point)).dot(nb).v;
    let room = Ivl::from(h.mig()) - Ivl::from(2.0 * tolerance) * nb.dot(nb).v.sqrt();
    if !(room.lo > 0.0 && room.is_finite()) {
        return None;
    }
    if expansion::cross(a.raw, b.raw)?
        .iter()
        .all(|c| expansion::is_zero(c))
    {
        return Some(Horizon {
            pivot: a.point,
            radius: f64::INFINITY,
        });
    }
    let cross = na.cross(nb);
    let slope = cross.dot(cross).v.sqrt() / na.dot(na).v.sqrt();
    let radius = (room / Ivl::from(slope.hi)).lo;
    (radius > 0.0 && radius.is_finite()).then_some(Horizon {
        pivot: a.point,
        radius,
    })
}

/// [`quadric_pair`]'s decision (holding everywhere), else [`near_parallel_cones`]'s (holding
/// within its [`Horizon`], which reaches `at`, a point of the face); `None` where neither
/// decides.
fn parallel_quadrics(
    a: &Implicit,
    b: &Implicit,
    tolerance: f64,
    at: Option<Vec3>,
) -> Option<(PlanePair, Option<Horizon>)> {
    if let Some(pair) = quadric_pair(a, b, tolerance) {
        return Some((pair, None));
    }
    near_parallel_cones(a, b, tolerance, at?).map(|(pair, horizon)| (pair, Some(horizon)))
}

/// Two cones (cylinders) whose axis directions or slopes are not exactly one, as
/// [`quadric_pair`] asks, but differ by a little (an offset computed apart from the surface
/// it moves off, its axis or slope a few roundings off), decided as [`quadric_pair`] decides
/// within a ball about `b`'s origin `o_b`: the turn and the slopes' difference are counted
/// with the axis offset `e`, as the ball's radius `D` scales them. `None` for any other
/// pair, and for cones the exact test decides (one axis vector or its negation, one slope).
///
/// Each equation's surface `P` (axis `a`, `|a|² = 1 + δ`, radius `r`, slope `t`) lies near
/// the circular cone `C` about its unit axis with radius `R = r + λ t s` (`λ = |a|`) at
/// height `s` from its origin: `ρ² = R² + δ s²` on `P`, so the radii at one height differ by
/// `n = |δ| s² / (ρ + |R|)`, at most `√|δ| |s|` and at most `|δ| s² / |R|`; from `C` to `P`
/// the same where `|R| ≥ √|δ| |s|` (with `δ < 0`, `P` has no point near `C`'s apex). From a
/// point of `b`'s surface within `D` of `o_b`:
/// 1. to `b`'s circular cone: `n_b`;
/// 2. turned about `o_b` onto `σ â` (`σ` the axes' sense): at most the chord `|b̂ − σ â|`
///    per unit of distance from `o_b`;
/// 3. to the cone about that axis with `a`'s slope `λ_a t_a` along `â`: the radii differ by
///    `|λ_b t_b − σ λ_a t_a|` per unit of height;
/// 4. that cone and `a`'s circular cone are exactly parallel, `e` (axis offset) and `g`
///    (radial gap) apart as in [`quadric_pair`];
/// 5. to `a`'s own surface: `n_a`, within `D + |o_b − o_a|` and the tolerance of `o_a`.
///
/// Each step's point stays within the tolerance of the last (every test below keeps the
/// sum under it), so steps 1 to 3 are taken within `D + tolerance` of `o_b`: in all at most
/// `m(D)`, enclosed. Apart where `|g| / √(1 + λ_a² t_a²) > tolerance + e + m(D)` and
/// `e + m(D) ≤ tolerance` (the axes still one within the tolerance over the ball, as
/// [`quadric_pair`] asks of `e`); no step from `C` to `P` is taken that way. One where
/// `|g| + e + m(D) ≤ tolerance`, both ways, so each cone with `δ < 0` keeps
/// `|R| ≥ √|δ| |s|` over the ball. `D` is the first of a fixed number of halvings, from
/// where one term alone would use the room, at which `m(D)` takes at most half of the
/// room each test has, so each holds strictly. A cone a real angle off (a half drafted 0.3
/// degrees beside the half it was split from, an axis turned as much) leaves no room past a
/// ball a fraction of a unit across and is left to [`quadric::meet`]; a cone a few
/// roundings off holds over a ball of radius about `tolerance × 10¹⁴`. A ball that does not
/// reach `at` (a point of the face: the edge's or the corner's vertex) decides nothing.
fn near_parallel_cones(
    a: &Implicit,
    b: &Implicit,
    tolerance: f64,
    at: Vec3,
) -> Option<(PlanePair, Horizon)> {
    let (
        Implicit::Cone {
            origin: oa,
            axis: aa,
            radius: ra,
            tan_angle: ta,
        },
        Implicit::Cone {
            origin: ob,
            axis: ab,
            radius: rb,
            tan_angle: tb,
        },
    ) = (*a, *b)
    else {
        return None;
    };
    // the axes' sense: the bound holds for either, the wrong one only fails it
    let along = aa.dot(ab);
    let sense = if along > 0.0 {
        1.0
    } else if along < 0.0 {
        -1.0
    } else {
        return None;
    };
    // one axis vector (or its negation) and one slope along it: `quadric_pair`'s to decide
    if (ab == aa || ab == -aa) && tb * sense == ta {
        return None;
    }
    let i = Ivl::from;
    let enclosed = |p: Vec3| [i(p.x), i(p.y), i(p.z)];
    let dot = |x: [Ivl; 3], y: [Ivl; 3]| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
    let minus = |x: [Ivl; 3], y: [Ivl; 3]| [x[0] - y[0], x[1] - y[1], x[2] - y[2]];
    let scaled = |x: [Ivl; 3], s: Ivl| [x[0] * s, x[1] * s, x[2] * s];
    let length = |x: [Ivl; 3]| dot(x, x).sqrt();
    // each axis's length and unit direction, enclosed
    let (la, lb) = (length(enclosed(aa)), length(enclosed(ab)));
    if !(la.lo > 0.0 && lb.lo > 0.0) {
        return None;
    }
    let unit_a = scaled(enclosed(aa), i(1.0) / la);
    let unit_b = scaled(enclosed(ab), i(1.0) / lb);
    let s = i(sense);
    // step 2's chord and step 3's slopes along the unit axes, per unit of distance
    let turn = length(minus(unit_b, scaled(unit_a, s))).hi;
    let (ka, kb) = (i(ta) * la, i(tb) * lb);
    let linear = round_up(turn + (kb - s * ka).mag());
    // `|δ|` (`norm_defect` is `−δ`, its sign kept for the apex guard)
    let (defect_a, defect_b) = (quadric::norm_defect(aa)?, quadric::norm_defect(ab)?);
    // step 4: `b`'s origin `z` along `â` and `e` off `a`'s axis, the radial gap and the
    // normals' scale
    let v = minus(enclosed(ob), enclosed(oa));
    let z = dot(v, unit_a);
    let e = length(minus(v, scaled(unit_a, z))).hi;
    let between = length(v).hi;
    let gap = i(rb) - i(ra) - ka * z;
    let scale = (i(1.0) + ka * ka).sqrt();
    let numbers = [linear, e, between, gap.lo, gap.hi, scale.lo];
    if !numbers.iter().all(|x| x.is_finite()) {
        return None;
    }
    let tol = i(tolerance);
    // above 0 (not a number is not)
    let positive = |x: f64| x > 0.0;
    // how far `b`'s steps run from `o_b` (`D` and the tolerance) and step 5 from `o_a`
    let reach_b = |d: f64| (i(d) + tol).hi;
    let reach_a = |d: f64| (i(d) + i(2.0) * tol + i(between)).hi;
    // the least `|R|` within `d` of a cone's origin (0 where it may vanish)
    let least = |r: f64, k: Ivl, d: f64| {
        let low = (i(r.abs()) - i(k.mag()) * i(d)).lo;
        if low > 0.0 {
            low
        } else {
            0.0
        }
    };
    // `n` within `d` of a cone's origin: `|δ| d² / |R|`, or `√|δ| d` where `R` may vanish
    let defect = |defect: Ivl, r: f64, k: Ivl, d: f64| -> f64 {
        let size = i(defect.mag());
        let root = (size.sqrt() * i(d)).hi;
        let low = least(r, k, d);
        if low > 0.0 {
            root.min((size * i(d) * i(d) / i(low)).hi)
        } else {
            root
        }
    };
    let moved = |d: f64| {
        let (db, da) = (reach_b(d), reach_a(d));
        let steps = i(defect(defect_b, rb, kb, db)) + i(linear) * i(db);
        (steps + i(defect(defect_a, ra, ka, da))).hi
    };
    // `C` to `P` (one surface, both ways) wants `|R| ≥ √|δ| |s|` of a cone with `δ < 0`
    let clear = |d: f64| {
        let clear_of = |defect: Ivl, r: f64, k: Ivl, d: f64| {
            !positive(defect.hi) || least(r, k, d) >= (i(defect.mag()).sqrt() * i(d)).hi
        };
        clear_of(defect_b, rb, kb, reach_b(d)) && clear_of(defect_a, ra, ka, reach_a(d))
    };
    // the first of 64 halvings, from where one term alone would take half of `room`, at
    // which the movement takes at most that (0: none)
    let radius = |room: Ivl, both_ways: bool| -> f64 {
        let half = (room * i(0.5)).lo;
        if !positive(half) {
            return 0.0;
        }
        let mut d = f64::INFINITY;
        if linear > 0.0 {
            d = d.min((i(half) / i(linear)).lo);
        }
        for (defect, r) in [(defect_a, ra), (defect_b, rb)] {
            let size = defect.mag();
            if size > 0.0 {
                d = d.min((i(half) * i(r.abs().max(half)) / i(size)).sqrt().lo);
            }
        }
        if d.is_infinite() {
            // nothing turns, tilts or bends: the bound is the same at every radius
            return if moved(0.0) <= half && (!both_ways || clear(0.0)) {
                f64::INFINITY
            } else {
                0.0
            };
        }
        for _ in 0..64 {
            if !positive(d) {
                return 0.0;
            }
            if moved(d) <= half && (!both_ways || clear(d)) {
                return d;
            }
            d *= 0.5;
        }
        0.0
    };
    // a ball that does not reach `at`, a point of the face, decides nothing there
    let need = length(minus(enclosed(at), enclosed(ob))).hi;
    let horizon =
        |radius: f64| (radius > 0.0 && radius >= need).then_some(Horizon { pivot: ob, radius });
    if let Some(h) = horizon(radius(tol - i(gap.mag()) - i(e), true)) {
        return Some((PlanePair::One, h));
    }
    let apart = radius(tol - i(e), false).min(radius(i(gap.mig()) / scale - tol - i(e), false));
    horizon(apart).map(|h| (PlanePair::Apart, h))
}

/// The rounding of a unit normal and a height over it, relative to the distance of the
/// point from the plane's point: the height's dot product (`gamma_4`), the difference
/// (`gamma_1`), and each normal component within [`certified::unit_error`] of exact
/// (`√3 < 2`).
fn height_rounding() -> f64 {
    certified::gamma(8) + 2.0 * certified::unit_error()
}

/// An upper bound on the distance from `x` to the plane `a`.
fn plane_distance(x: Vec3, a: Tangent) -> f64 {
    let d = x - a.point;
    d.dot(a.normal).abs() + height_rounding() * d.length() + f64::from_bits(1)
}

/// An upper bound on the distance from `x` to the line where the planes `a` and `b` meet
/// (`det = 1 − c²` above the tangency threshold, [`PlanePair::Line`]): the computed foot
/// ([`meeting_near`]) and the rounding of its solve, whose heights are each off by
/// [`height_rounding`] of their size and whose `α`, `β` divide by `det`, itself off by
/// `gamma_8`, so off by both over `det²`.
fn line_distance(x: Vec3, a: Tangent, b: Tangent, tangent_sine: f64, tolerance: f64) -> f64 {
    let c = a.normal.dot(b.normal);
    let det = 1.0 - c * c;
    let Some(foot) = meeting_near(x, a, b, tangent_sine, tolerance) else {
        return f64::INFINITY;
    };
    let size = (a.point - x).length() + (b.point - x).length();
    let solve = (4.0 * height_rounding() + certified::gamma(16)) * size / (det * det);
    let value = (foot - x).length();
    value + solve + certified::gamma(5) * value + f64::from_bits(1)
}

/// An upper bound on the distance from `p` to the corner `x` of the planes `a`, `b`, `c`
/// ([`corner_of`]): the computed distance and the rounding of the solve, its heights each
/// off by [`height_rounding`] of their size and the triple product `det` by `gamma_8`, so
/// off by both over `det²`.
fn corner_distance(p: Vec3, x: Vec3, planes: [Tangent; 3]) -> f64 {
    let [a, b, c] = planes;
    let det = a.normal.dot(b.normal.cross(c.normal)).abs();
    let size: f64 = planes
        .iter()
        .map(|t| t.point.dot(t.normal).abs() + t.point.length())
        .sum();
    let solve = (4.0 * height_rounding() + certified::gamma(16)) * size / (det * det);
    let value = (x - p).length();
    value + solve + certified::gamma(5) * (value + p.length() + x.length()) + f64::from_bits(1)
}

/// The most halvings a piece of an edge gets in [`edge_maximum`].
const MAX_HALVINGS: usize = 40;

/// The most pieces of one edge [`edge_maximum`] looks at.
const MAX_PIECES: usize = 4096;

/// A piece of an edge's curve: its homogeneous Bézier coefficients `[w x, w y, w z, w]`,
/// the absolute error each may carry, and how many times it was halved.
#[derive(Debug, Clone)]
struct Piece {
    cp: Vec<[f64; 4]>,
    err: f64,
    depth: usize,
}

/// Linear interpolation of homogeneous points.
fn lerp(a: [f64; 4], b: [f64; 4], s: f64) -> [f64; 4] {
    let mut out = a;
    for (o, (x, y)) in out.iter_mut().zip(a.iter().zip(b.iter())) {
        *o = (1.0 - s) * x + s * y;
    }
    out
}

/// The de Casteljau split of Bézier coefficients at `s`.
fn split_at(c: &[[f64; 4]], s: f64) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    let mut work = c.to_vec();
    let mut left = Vec::new();
    let mut right = Vec::new();
    while let (Some(&first), Some(&last)) = (work.first(), work.last()) {
        left.push(first);
        right.push(last);
        work = work
            .windows(2)
            .filter_map(|w| match w {
                [x, y] => Some(lerp(*x, *y, s)),
                _ => None,
            })
            .collect();
    }
    right.reverse();
    (left, right)
}

/// The Euclidean control points of a piece, each with a bound on its distance from the
/// exact one (the homogeneous error `e` through the division by the weight `w`, and the
/// division's own rounding); `None` where a weight is not certified positive (the convex
/// hull property needs positive weights).
fn euclidean(piece: &Piece) -> Option<Vec<(Vec3, f64)>> {
    let e = piece.err;
    piece
        .cp
        .iter()
        .map(|&[x, y, z, w]| {
            if !certified::above(w - e, 0.0) {
                return None;
            }
            let p = Vec3::new(x / w, y / w, z / w);
            let size = p.x.abs().max(p.y.abs()).max(p.z.abs());
            let err = 2.0 * (e * (1.0 + size) / (w - e) + certified::gamma(1) * size);
            (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some((p, err))
        })
        .collect()
}

/// The homogeneous Bézier pieces of edge `e`'s curve over the edge's interval, with the
/// error each coefficient may carry; `None` for an edge with no curve, a curve with no
/// exact NURB (a line, conic or B-spline has one), or a 2D one.
fn edge_pieces(b: &Brep, e: crate::topology::EdgeId) -> Result<Option<Vec<Piece>>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let line;
    let nurb = match curve.kind() {
        CurveKind::BSpline(c) => c.gw_nurb(),
        CurveKind::Ellipse(c) => c.base().gw_nurb(),
        CurveKind::Parabola(c) => c.base().gw_nurb(),
        CurveKind::Hyperbola(c) => c.base().gw_nurb(),
        CurveKind::Line(c) => {
            line = c.base_with_nurb()?;
            line.gw_nurb()
        }
        _ => None,
    };
    let Some(nurb) = nurb else {
        return Ok(None);
    };
    curve_pieces(nurb, edge::interval(b, e)?, None)
}

fn curve_pieces(
    nurb: &NlCurve,
    interval: crate::geom::extent1d::Extent1d,
    frame: Option<(&Kernel, Vec3)>,
) -> Result<Option<Vec<Piece>>> {
    if nurb.cpts().iter().any(|c| c.z == NOZ) {
        return Ok(None);
    }
    // Translate the homogeneous source before the first knot insertion. Each
    // coordinate takes one rounding of the local value, even far from the origin.
    let mut local;
    let nurb = if let Some((k, about)) = frame {
        // A ratio uses knots at most a degree apart. Adjacent spans can be
        // finite even when the difference across the whole knot vector overflows.
        let knots = nurb.knots();
        let mut later = knots.iter().skip(nurb.degree().max(1));
        let mut previous = f64::NEG_INFINITY;
        for &knot in knots {
            k.check_cancelled(LOCAL_OP)?;
            if !knot.is_finite()
                || knot < previous
                || later.next().is_some_and(|last| !(last - knot).is_finite())
            {
                return Ok(None);
            }
            previous = knot;
        }
        local = nurb.clone();
        for c in local.cpts_mut() {
            k.check_cancelled(LOCAL_OP)?;
            let w = if c.w == NOW { 1.0 } else { c.w };
            *c = CPoint::new(
                (-about.x).mul_add(w, c.x),
                (-about.y).mul_add(w, c.y),
                (-about.z).mul_add(w, c.z),
                c.w,
            );
            if c.z == NOZ {
                return Ok(None);
            }
        }
        &local
    } else {
        nurb
    };
    let control = |c: &CPoint| [c.x, c.y, c.z, if c.w == NOW { 1.0 } else { c.w }];
    let mut size = 0.0_f64;
    for c in nurb.cpts() {
        let cp = control(c);
        if let Some((k, _)) = frame {
            k.check_cancelled(LOCAL_OP)?;
            if cp.iter().any(|x| !x.is_finite()) {
                return Ok(None);
            }
        }
        size = cp.into_iter().fold(size, |m, x| m.max(x.abs()));
    }

    let segments = create_bez_segments(nurb).map_err(SolidError::nurbs_routine(LOCAL_OP))?;
    let degree = nurb.degree();
    let err = if frame.is_some() {
        // Extraction carries points between spans, through at most 1 + ... + (p - 1)
        // insertion levels (the same chain as in implicit::off_surface_bound).
        // Two de Casteljau trims add at most 2p levels. Each convex blend takes
        // gamma_8. The fused translation, intermediate scale and bound itself add
        // four roundings. Allow one subnormal step per rounding for underflow.
        let levels = degree * degree.saturating_sub(1) / 2 + 2 * degree;
        let count = 8 * levels + 4;
        #[allow(clippy::cast_precision_loss)] // bounded by the checked spline degree
        let underflow = count as f64 * f64::from_bits(1);
        let error = certified::gamma(count) * size + underflow;
        Ivl::outward_ulp(error, error).hi
    } else {
        #[allow(clippy::cast_precision_loss)] // a degree
        let extraction = (degree + 2) as f64 * certified::gamma(4) * size;
        extraction + 2.0 * certified::gamma(3) * size
    };
    let (lo, hi) = (interval.min(), interval.max());
    let mut pieces = Vec::new();
    for seg in segments {
        if let Some((k, _)) = frame {
            k.check_cancelled(LOCAL_OP)?;
        }
        let (Some(&k0), Some(&k1)) = (seg.knots().first(), seg.knots().last()) else {
            continue;
        };
        let (a, c) = (lo.max(k0), hi.min(k1));
        if !(a < c && k0 < k1) {
            continue;
        }
        let cp: Vec<[f64; 4]> = seg.cpts().iter().map(control).collect();
        let start = (a - k0) / (k1 - k0);
        let (_, right) = split_at(&cp, start);
        let cp = if frame.is_some() {
            split_at(&right, (c - a) / (k1 - a)).0
        } else if start < 1.0 {
            let end = (c - k0) / (k1 - k0);
            split_at(&right, (end - start) / (1.0 - start)).0
        } else {
            right
        };
        pieces.push(Piece { cp, err, depth: 0 });
    }
    Ok(Some(pieces))
}

/// A certified upper bound on the largest value over edge `e` of a convex function `f`
/// that is 1-Lipschitz (a distance to a plane or a line), given as an upper bound of its
/// value at a point: on each Bézier piece (positive weights) the curve lies in its control
/// points' hull, where `f` is largest at a control point, so the largest of `f` there, each
/// raised by its point's error, bounds the piece. A piece is halved while that bound exceeds
/// `f` at its end points (points of the curve) by more than `tolerance`, at most
/// [`MAX_HALVINGS`] times and over at most [`MAX_PIECES`] pieces; a piece whose bound is
/// below the largest bound found is dropped. The bound is the hull's whichever way it
/// stops: never a sample. `None` where the edge has no exact NURB or a weight is not
/// certified positive.
fn edge_maximum(
    b: &Brep,
    e: crate::topology::EdgeId,
    f: &dyn Fn(Vec3) -> f64,
    tolerance: f64,
) -> Result<Option<f64>> {
    let Some(mut work) = edge_pieces(b, e)?.filter(|w| !w.is_empty()) else {
        return Ok(None);
    };
    let size = work
        .iter()
        .flat_map(|p| p.cp.iter())
        .flat_map(|c| c.iter())
        .fold(0.0_f64, |m, x| m.max(x.abs()));
    let mut found = 0.0_f64;
    let mut seen = 0_usize;
    while let Some(piece) = work.pop() {
        seen += 1;
        let Some(points) = euclidean(&piece) else {
            return Ok(None);
        };
        // (`f64::max` drops a NaN: every value is checked first)
        let values: Vec<f64> = points.iter().map(|&(p, err)| f(p) + err).collect();
        if values.iter().any(|v| !v.is_finite()) {
            return Ok(None);
        }
        let upper = values.into_iter().fold(0.0_f64, f64::max);
        if upper <= found {
            continue;
        }
        let ends = [points.first(), points.last()]
            .into_iter()
            .flatten()
            .map(|&(p, _)| f(p))
            .fold(0.0_f64, f64::max);
        let settled = upper - ends <= tolerance;
        if settled || piece.depth >= MAX_HALVINGS || seen + work.len() >= MAX_PIECES {
            found = found.max(upper);
            continue;
        }
        let (left, right) = split_at(&piece.cp, 0.5);
        let err = piece.err + certified::gamma(3) * size;
        for cp in [left, right] {
            work.push(Piece {
                cp,
                err,
                depth: piece.depth + 1,
            });
        }
    }
    Ok(Some(found))
}

/// A value and its rate along the edge parameter, each enclosed over a set of parameters
/// in rounded interval arithmetic ([`Ivl`]): the forward-mode derivative of every
/// operation, so `d` encloses the rate of the exact value for every parameter `v` holds.
#[derive(Debug, Clone, Copy)]
struct Di {
    v: Ivl,
    d: Ivl,
}

impl Di {
    /// A number that does not move along the edge.
    fn constant(x: f64) -> Self {
        Self {
            v: Ivl::from(x),
            d: Ivl::from(0.0),
        }
    }

    /// Nothing known: the whole line for both.
    const fn whole() -> Self {
        Self {
            v: Ivl::whole(),
            d: Ivl::whole(),
        }
    }

    /// The root of a value certified positive (else nothing is known).
    fn sqrt(self) -> Self {
        if !self.v.is_positive() {
            return Self::whole();
        }
        let v = self.v.sqrt();
        Self {
            v,
            d: self.d / (Ivl::from(2.0) * v),
        }
    }

    /// Whether every value is of one sign, none zero.
    fn excludes_zero(self) -> bool {
        self.v.lo > 0.0 || self.v.hi < 0.0
    }
}

impl core::ops::Add for Di {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self {
            v: self.v + o.v,
            d: self.d + o.d,
        }
    }
}

impl core::ops::Sub for Di {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self {
            v: self.v - o.v,
            d: self.d - o.d,
        }
    }
}

impl core::ops::Mul for Di {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self {
            v: self.v * o.v,
            d: self.d * o.v + self.v * o.d,
        }
    }
}

impl core::ops::Div for Di {
    type Output = Self;
    fn div(self, o: Self) -> Self {
        let q = self.v / o.v;
        Self {
            v: q,
            d: (self.d - q * o.d) / o.v,
        }
    }
}

/// A point or vector of [`Di`] coordinates.
#[derive(Debug, Clone, Copy)]
struct Dv {
    x: Di,
    y: Di,
    z: Di,
}

impl Dv {
    fn constant(v: Vec3) -> Self {
        Self {
            x: Di::constant(v.x),
            y: Di::constant(v.y),
            z: Di::constant(v.z),
        }
    }

    /// The point `p` (enclosures of the value and of the rate).
    fn of(value: V3<Ivl>, rate: V3<Ivl>) -> Self {
        Self {
            x: Di {
                v: value.x,
                d: rate.x,
            },
            y: Di {
                v: value.y,
                d: rate.y,
            },
            z: Di {
                v: value.z,
                d: rate.z,
            },
        }
    }

    fn add(self, o: Self) -> Self {
        Self {
            x: self.x + o.x,
            y: self.y + o.y,
            z: self.z + o.z,
        }
    }

    fn sub(self, o: Self) -> Self {
        Self {
            x: self.x - o.x,
            y: self.y - o.y,
            z: self.z - o.z,
        }
    }

    fn scale(self, s: Di) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
            z: self.z * s,
        }
    }

    fn dot(self, o: Self) -> Di {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    fn cross(self, o: Self) -> Self {
        Self {
            x: self.y * o.z - self.z * o.y,
            y: self.z * o.x - self.x * o.z,
            z: self.x * o.y - self.y * o.x,
        }
    }
}

/// The trace of a plane in a normal section, or of two planes' line: the foot `x0` of the
/// edge point on it, its squared distance `foot2` from the point, and its direction `u`,
/// unit only within rounding (a point `x0 + τ u` is `|τ| |u|` from the foot, not `|τ|`).
#[derive(Debug, Clone, Copy)]
struct Trace {
    x0: Dv,
    foot2: Di,
    u: Dv,
    /// Whether the quadric's function rises along `u` at the meeting before the move, where
    /// that is told ([`crossing`]): the meeting taken is one where it does too.
    rises: Option<bool>,
}

/// Reads a face's surface as it stands before a move, where it is told.
type StandingOf<'a> = dyn FnMut(&Brep, Option<FaceId>) -> Result<Option<Implicit>> + 'a;

/// A face's surface before a move, where it is told, and whether it stays there.
type Stood = (Option<Implicit>, bool);

impl Trace {
    /// The same line, its meeting with a quadric taken where the quadric's function rises along
    /// it or falls, as `rises` says.
    fn rising(self, rises: Option<bool>) -> Self {
        Self { rises, ..self }
    }
}

/// The trace of the plane `(o, ν)` in the normal section of the edge at `p`, the plane
/// through `p` across the edge's tangent `t` (the plane of the outward binormal and the
/// face normal): the line along `d = ν × t` whose point nearest `p` is
/// `x0 = p + h (s ν − c t) / |d|²` (`h = (o − p)·ν`, `c = ν·t`, `s = t·t`; unchanged by the
/// scale of `ν` or `t`), at `|x0 − p|² = h² s / |d|²`. `None` where `|d|²` is not certified
/// apart from zero (the section within rounding of parallel to the plane).
fn plane_trace(p: Dv, t: Dv, o: Vec3, nu: Vec3) -> Option<Trace> {
    let nu = Dv::constant(nu);
    let h = Dv::constant(o).sub(p).dot(nu);
    section_trace(p, t, nu, h)
}

/// [`plane_trace`] of the plane `ν·(x − p) = h`, its normal `ν` and its height `h` over `p`
/// enclosed (a radical plane's, [`quadric::Radical`]).
fn section_trace(p: Dv, t: Dv, nu: Dv, h: Di) -> Option<Trace> {
    let c = nu.dot(t);
    let s = t.dot(t);
    let d = nu.cross(t);
    let dd = d.dot(d);
    if !dd.excludes_zero() {
        return None;
    }
    let x0 = p.add(nu.scale(s).sub(t.scale(c)).scale(h / dd));
    let length = dd.sqrt();
    Some(Trace {
        x0,
        foot2: h * h * s / dd,
        u: d.scale(Di::constant(1.0) / length),
        rises: None,
    })
}

/// The line where the planes `a` and `b` meet, as it passes the vertex `p`: the point
/// `x0 = p + α na + β nb` nearest `p` (`α |na|² + β c = ha`, `α c + β |nb|² = hb`, `c = na·nb`,
/// `h` each plane's height over `p`, the determinant `|na × nb|²`) and the unit direction
/// of `na × nb`. `None` where the planes are within `tangent_sine` of parallel (they meet
/// in no line near the vertex) or the determinant is not certified apart from zero.
fn planes_line(p: Vec3, a: Tangent, b: Tangent, tangent_sine: f64) -> Option<Trace> {
    let pv = Dv::constant(p);
    let (na, nb) = (Dv::constant(a.raw), Dv::constant(b.raw));
    let ha = Dv::constant(a.point).sub(pv).dot(na);
    let hb = Dv::constant(b.point).sub(pv).dot(nb);
    line_of(pv, (na, ha), (nb, hb), Some(tangent_sine))
}

/// [`planes_line`] of the planes `na·(x − p) = ha` and `nb·(x − p) = hb`, their normals and
/// heights over `p` enclosed (a radical plane's, [`quadric::Radical`]). With `tangent_sine`,
/// planes within it of parallel meet in no line near `p`, as faces do; without it (an
/// auxiliary plane, which is no face) only a determinant not certified apart from zero
/// gives `None`.
fn line_of(
    pv: Dv,
    (na, ha): (Dv, Di),
    (nb, hb): (Dv, Di),
    tangent_sine: Option<f64>,
) -> Option<Trace> {
    let (aa, bb, c) = (na.dot(na), nb.dot(nb), na.dot(nb));
    let d = na.cross(nb);
    let det = d.dot(d);
    let parallel = tangent_sine
        .is_some_and(|sine| det.v.lo <= (sine * sine).max(EFF_ZERO) * aa.v.hi * bb.v.hi);
    if parallel || !det.excludes_zero() {
        return None;
    }
    let alpha = (ha * bb - c * hb) / det;
    let beta = (hb * aa - c * ha) / det;
    let off = na.scale(alpha).add(nb.scale(beta));
    Some(Trace {
        x0: pv.add(off),
        foot2: off.dot(off),
        u: d.scale(Di::constant(1.0) / det.sqrt()),
        rises: None,
    })
}

/// `F(x0 + τ u) = A τ² + B τ + C` for the quadric's implicit function `F` (a cone's
/// `v.v − z² − (r + t z)²`, `v = x − origin`, `z = v·a`; a
/// sphere's `|v|² − r²`), with the cone's radius `r0 + rd τ` along the line (a sphere has
/// no nappe: `cone` false) and the discriminant `B² − 4 A C`; `None` for any other kind.
#[derive(Debug, Clone, Copy)]
struct AlongLine {
    a: Di,
    b: Di,
    c: Di,
    r0: Di,
    rd: Di,
    cone: bool,
    disc: Di,
    /// [`Trace::rises`].
    rises: Option<bool>,
}

impl AlongLine {
    fn new(a: Di, b: Di, c: Di, r0: Di, rd: Di, cone: bool) -> Self {
        let disc = b * b - Di::constant(4.0) * a * c;
        Self {
            a,
            b,
            c,
            r0,
            rd,
            cone,
            disc,
            rises: None,
        }
    }

    /// Whether the function rises at root `i` of the formula of `positive` ([`roots`]): there it
    /// has the slope `2 A τ + B`, which is `−sign(B) √disc` at `w / A` and `sign(B) √disc` at
    /// `C / w`, and `±√disc` at `(−B ± √disc) / 2A`.
    fn rises_at(positive: Option<bool>, i: usize) -> bool {
        (positive == Some(true)) == (i == 1)
    }

    /// Whether root `i` is told to be another crossing than the one before the move.
    fn turned(&self, positive: Option<bool>, i: usize) -> bool {
        self.rises
            .is_some_and(|rises| rises != Self::rises_at(positive, i))
    }

    /// The same over a piece, its discriminant's value enclosed by its mean-value form
    /// about the piece's middle `mid`, `dt` the piece about its middle ([`mean_value`]):
    /// the plain enclosure of `B² − 4 A C` grows with every operation's dependency, so a
    /// piece where the discriminant keeps one sign is not decided on it.
    fn centred(self, mid: &Self, dt: Ivl) -> Self {
        Self {
            disc: Di {
                v: mean_value(self.disc, mid.disc, dt),
                d: self.disc.d,
            },
            ..self
        }
    }

    /// Whether the point at `tau` is certified on the cone's nappe (`Some(true)`), certified
    /// off it (`Some(false)`), or neither; a sphere's every point is on it.
    fn on_nappe(&self, tau: Di) -> Option<bool> {
        if !self.cone {
            return Some(true);
        }
        let radius = self.r0 + self.rd * tau;
        if radius.v.lo >= 0.0 {
            Some(true)
        } else if radius.v.hi < 0.0 {
            Some(false)
        } else {
            None
        }
    }
}

fn along_line(q: &Implicit, line: &Trace) -> Option<AlongLine> {
    let two = Di::constant(2.0);
    match *q {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let defect = quadric::norm_defect(axis)?;
            let axis = Dv::constant(axis);
            let v = line.x0.sub(Dv::constant(origin));
            let (z0, zd) = (v.dot(axis), line.u.dot(axis));
            let (p0, pd) = (v.sub(axis.scale(z0)), line.u.sub(axis.scale(zd)));
            let t = Di::constant(tan_angle);
            let (r0, rd) = (Di::constant(radius) + t * z0, t * zd);
            let (mut a, mut b, mut c) = (
                pd.dot(pd) - rd * rd,
                two * (p0.dot(pd) - r0 * rd),
                p0.dot(p0) - r0 * r0,
            );
            // Match quadric::evaluate: |v - axis*z|² needs (1 - axis.axis)*z²
            // to equal v.v - z². Expand z = z0 + s*zd, preserving the previous
            // operations bit for bit when the axis is exactly unit.
            if defect.lo != 0.0 || defect.hi != 0.0 {
                let defect = Di {
                    v: defect,
                    d: Ivl::from(0.0),
                };
                a = a + defect * zd * zd;
                b = b + two * defect * z0 * zd;
                c = c + defect * z0 * z0;
            }
            Some(AlongLine {
                rises: line.rises,
                ..AlongLine::new(a, b, c, r0, rd, true)
            })
        }
        Implicit::Sphere { centre, radius } => {
            let v = line.x0.sub(Dv::constant(centre));
            let r = Di::constant(radius);
            Some(AlongLine {
                rises: line.rises,
                ..AlongLine::new(
                    line.u.dot(line.u),
                    two * v.dot(line.u),
                    v.dot(v) - r * r,
                    Di::constant(0.0),
                    Di::constant(0.0),
                    false,
                )
            })
        }
        _ => None,
    }
}

/// The distance from points of `x` to the quadric `q`, enclosed: a cone's (a cylinder's)
/// from its generator in the meridian half-plane, `|ρ − (r + t z)| / √(1 + t²)`; a sphere's
/// `||v| − r|`; a ring torus's `|dist(x, C) − r|` ([`torus_distance`]). The whole line for
/// any other kind, and where a torus's is not known.
fn quadric_gap(q: &Implicit, x: Dv) -> Ivl {
    let signed = match *q {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let a = Dv::constant(axis);
            let v = x.sub(Dv::constant(origin));
            let h = v.dot(a);
            let pv = v.sub(a.scale(h));
            let rho = pv.dot(pv).v.sqrt();
            let t = Ivl::from(tan_angle);
            (rho - (Ivl::from(radius) + t * h.v)) / (Ivl::from(1.0) + t * t).sqrt()
        }
        Implicit::Sphere { centre, radius } => {
            let v = x.sub(Dv::constant(centre));
            v.dot(v).v.sqrt() - Ivl::from(radius)
        }
        Implicit::Torus { .. } => torus_distance(q, x).map_or_else(Ivl::whole, |g| g.v),
        Implicit::Plane { .. } => Ivl::whole(),
    };
    Ivl::new(signed.mig(), signed.mag())
}

/// How a line's meeting with a quadric is taken over a set of edge parameters, decided on
/// the enclosures of the whole set so that it holds for each of them.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Plan {
    /// Real roots, from `w = −(B + sign(B) √disc) / 2` (`roots[0] = w / A`, `roots[1] = C / w`:
    /// no cancellation) when `positive` is `Some(sign of B)`, else `(−B ± √disc) / 2A`; the
    /// listed roots are certified on the cone's nappe (`r0 + rd τ ≥ 0`).
    Roots {
        positive: Option<bool>,
        roots: Vec<usize>,
    },
    /// No real root, the line within the B-rep's tolerance of the quadric at `τ = −B / 2A`
    /// (on the nappe): they touch there.
    Touch,
    /// No meeting: no real root and the line farther than the tolerance from the quadric,
    /// or every root on the other nappe.
    Apart,
    /// The roots not decided (the line within rounding of tangent to the quadric, or a root
    /// not certified on the nappe): every root lies within `|−B / 2A| + √disc⁺ / 2|A|` of the
    /// foot, which bounds the meeting, if any.
    Cover,
    /// Not decided on these enclosures (`A` not certified apart from zero).
    Unknown,
}

/// The discriminant `B² − 4 A C`.
const fn discriminant(q: &AlongLine) -> Di {
    q.disc
}

/// The two roots of `plan`'s formula (`None` where its divisor is not certified apart from
/// zero).
fn roots(q: &AlongLine, positive: Option<bool>) -> [Option<Di>; 2] {
    let sq = discriminant(q).sqrt();
    match positive {
        Some(up) => {
            let signed = if up { q.b + sq } else { q.b - sq };
            let w = signed * Di::constant(-0.5);
            [
                q.a.excludes_zero().then(|| w / q.a),
                w.excludes_zero().then(|| q.c / w),
            ]
        }
        None if q.a.excludes_zero() => {
            let two_a = Di::constant(2.0) * q.a;
            let minus_b = Di::constant(0.0) - q.b;
            [Some((minus_b + sq) / two_a), Some((minus_b - sq) / two_a)]
        }
        None => [None, None],
    }
}

/// The plan for a line's meeting with `quadric` over a set of parameters ([`Plan`]).
fn plan_of(line: &Trace, q: &AlongLine, quadric: &Implicit, tolerance: f64) -> Plan {
    let disc = discriminant(q);
    let fallback = if q.a.excludes_zero() {
        Plan::Cover
    } else {
        Plan::Unknown
    };
    if disc.v.lo > 0.0 {
        let positive = if q.b.v.lo > 0.0 {
            Some(true)
        } else if q.b.v.hi < 0.0 {
            Some(false)
        } else {
            None
        };
        let candidates = roots(q, positive);
        let mut valid = Vec::new();
        let mut off_nappe = 0;
        for (i, tau) in candidates.iter().enumerate() {
            match tau.map(|tau| q.on_nappe(tau)) {
                Some(Some(true)) => valid.push(i),
                Some(Some(false)) => off_nappe += 1,
                _ => {}
            }
        }
        // (solidcraft#39008) of two meetings, the one that crosses as the surfaces did; the one
        // there is where only the other is left, which the edge's mate then refuses
        if valid.iter().any(|&i| !q.turned(positive, i)) {
            valid.retain(|&i| !q.turned(positive, i));
        }
        return if !valid.is_empty() {
            Plan::Roots {
                positive,
                roots: valid,
            }
        } else if off_nappe == 2 {
            Plan::Apart
        } else {
            fallback
        };
    }
    if disc.v.hi < 0.0 && q.a.excludes_zero() {
        let tau = (Di::constant(0.0) - q.b) / (Di::constant(2.0) * q.a);
        let x = line.x0.add(line.u.scale(tau));
        let gap = quadric_gap(quadric, x);
        let nappe = q.on_nappe(tau);
        if gap.hi <= tolerance && nappe == Some(true) {
            return Plan::Touch;
        }
        if gap.lo > tolerance || nappe == Some(false) {
            return Plan::Apart;
        }
    }
    fallback
}

/// The squared distances from the edge point of the meetings `plan` takes (each a bound on
/// the reach: the meeting taken is the nearest), or `None` where the plan takes none or its
/// formula is not defined on these enclosures. A meeting at `τ` is `foot² + τ² |u|²` from
/// the point: `|u|²` enclosed as `u·u`, since the direction is unit only within rounding,
/// and an upper bound taken as if `|u| = 1` could sit an ulp below the distance.
fn planned(plan: &Plan, line: &Trace, q: &AlongLine) -> Option<Vec<Di>> {
    let unit = line.u.dot(line.u);
    match plan {
        Plan::Roots {
            positive,
            roots: which,
        } => {
            let taus = roots(q, *positive);
            which
                .iter()
                .map(|&i| {
                    let tau = taus.get(i).copied().flatten()?;
                    Some(line.foot2 + tau * tau * unit)
                })
                .collect()
        }
        Plan::Touch => {
            if !q.a.excludes_zero() {
                return None;
            }
            let tau = (Di::constant(0.0) - q.b) / (Di::constant(2.0) * q.a);
            Some(vec![line.foot2 + tau * tau * unit])
        }
        Plan::Cover => {
            if !q.a.excludes_zero() {
                return None;
            }
            let half = (Di::constant(0.0) - q.b) / (Di::constant(2.0) * q.a);
            let disc = discriminant(q).v.hi.max(0.0);
            let spread = Ivl::from(disc).sqrt() / (Ivl::from(2.0) * Ivl::from(q.a.v.mig()));
            let tau = round_up(half.v.mag() + spread.hi);
            if !tau.is_finite() {
                return None;
            }
            // (its rate is not known: the mean-value form falls back to the plain bound)
            let tau = Di {
                v: Ivl::from(tau),
                d: Ivl::whole(),
            };
            Some(vec![line.foot2 + tau * tau * unit])
        }
        Plan::Apart | Plan::Unknown => None,
    }
}

/// What a piece of an edge's parameters gives a bound.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PieceBound {
    /// An upper bound over the piece and a value the bounded quantity takes at its middle
    /// (a lower bound on its largest, which steers the halving only), and whether the two
    /// surfaces are certified to cross in every section of the piece ([`Plan::Roots`]).
    Value {
        upper: f64,
        lower: f64,
        crosses: bool,
    },
    /// No meeting anywhere on the piece.
    Apart,
    /// Not decided on the piece.
    Unknown,
}

/// The mean-value enclosure of `g` over a piece: `g(t) ∈ g(tm) + g'(ξ) (t − tm)`, `g'`
/// enclosed over the piece by `over.d` and `t − tm` by `dt`, met with the plain enclosure.
fn mean_value(over: Di, mid: Di, dt: Ivl) -> Ivl {
    let centred = mid.v + over.d * dt;
    let lo = over.v.lo.max(centred.lo);
    let hi = over.v.hi.min(centred.hi);
    if lo <= hi {
        Ivl::new(lo, hi)
    } else {
        over.v
    }
}

/// The certified upper bound of the reach over a piece where a plane `(o, ν)` and a
/// quadric meet in the edge's normal sections ([`local_extension_reach`]): the nearest root
/// in each section (of those that cross as `rises` says, [`Trace::rises`]), its squared distance
/// enclosed by its mean-value form over the piece.
fn plane_quadric_piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    (plane, rises): (Tangent, Option<bool>),
    quadric: &Implicit,
    tolerance: f64,
) -> PieceBound {
    let trace =
        |p: Dv, t: Dv| plane_trace(p, t, plane.point, plane.raw).map(|line| line.rising(rises));
    trace_quadric_piece(over, mid, dt, &trace, quadric, tolerance)
}

/// The square of an interval: `[0, mag²]` where it holds zero, so the two factors are not
/// taken apart as [`Ivl`]'s product takes them.
fn square(x: Ivl) -> Ivl {
    if x.lo > 0.0 || x.hi < 0.0 {
        x * x
    } else {
        Ivl::checked(0.0, x.mag() * x.mag())
    }
}

/// The torus `(c, a, R, r)`'s `dist(x, C)² − r²` at the points `x` (`C` its centre circle)
/// and its rate along the edge, enclosed: `(ρ − R)² + h² − r²`, `h² = ((x − c)·a)² / |a|²`,
/// `ρ² = |x − c|² − h²`. It is zero on the torus, negative inside its tube and positive
/// outside, so a sign change along a line holds a point of the torus. `None` for any other
/// kind.
fn torus_gap2(torus: &Implicit, x: Dv) -> Option<Di> {
    let Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    } = *torus
    else {
        return None;
    };
    let r = Di::constant(minor);
    Some(torus_circle2(centre, axis, major, x) - r * r)
}

/// `dist(x, C)²` of the points `x` from the circle `C` of radius `R` about `c` square to
/// `a`, and its rate along the edge, enclosed: `(ρ − R)² + h²`, as [`torus_gap2`] takes it.
/// Nothing is known (the whole line) at a point not proved off the axis.
fn torus_circle2(centre: Vec3, axis: Vec3, major: f64, x: Dv) -> Di {
    let y = x.sub(Dv::constant(centre));
    let a = Dv::constant(axis);
    let along = y.dot(a);
    let h2 = along * along / a.dot(a);
    let rho = (y.dot(y) - h2).sqrt() - Di::constant(major);
    rho * rho + h2
}

/// The signed distance of the points `x` from the ring torus `(c, a, R, r)`, `R > r > 0`,
/// and its rate along the edge, enclosed: `dist(x, C) − r` (`C` its centre circle,
/// [`torus_circle2`]), negative inside the tube. The point of `C` nearest a point off the
/// axis is the one in its meridian half-plane, `c0`, and the torus is the points at `r`
/// from their own; the point at `r` from `c0` on the ray from `c0` through `x` stays in
/// that half-plane (`ρ ≥ R − r > 0`), so it is on the torus, `|dist(x, C) − r|` from `x`.
/// The ring is measured about the stored axis's direction, and the enclosure is widened by
/// how far the torus's equation can lie from that ring ([`torus_axis_slack`]: nothing for
/// an axis of length 1 exactly), so its size bounds the distance from the equation's
/// surface, which the class is proved on ([`exact_class`]). `None` for any other kind, for a
/// torus that is not a ring (`R ≤ r`: its tube passes the axis) and for a slack not
/// bounded. Nothing is known (the whole line) at a point not proved off the axis and off
/// `C`.
fn torus_distance(torus: &Implicit, x: Dv) -> Option<Di> {
    let Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    } = *torus
    else {
        return None;
    };
    // (a NaN fails the test)
    if !(minor > 0.0 && major > minor) {
        return None;
    }
    let slack = torus_axis_slack(axis, major, minor)?;
    let signed = torus_circle2(centre, axis, major, x).sqrt() - Di::constant(minor);
    Some(Di {
        v: signed.v + Ivl::new(-slack, slack),
        d: signed.d,
    })
}

/// The distance from every point of `x` to the surface `c`, from below: a plane's height
/// over its normal's length; a cylinder's, a sphere's and a ring's distance
/// ([`quadric_gap`], a cylinder's less [`cylinder_axis_slack`]). 0 (nothing known) for a cone, whose own nappe that distance is not
/// measured to, for a net, and where the enclosure is not finite.
fn surface_gap(c: &Exact, x: Dv) -> f64 {
    let far = match c {
        Exact::Plane(flat) => {
            let n = Dv::constant(flat.raw);
            let height = x.sub(Dv::constant(flat.point)).dot(n).v / n.dot(n).v.sqrt();
            Ivl::new(height.mig(), height.mag())
        }
        Exact::Quadric(q @ Implicit::Cone { tan_angle: 0.0, .. }) => {
            let far = quadric_gap(q, x);
            let Some(slack) = cylinder_axis_slack(q, x, far.hi) else {
                return 0.0;
            };
            far - Ivl::from(slack)
        }
        Exact::Quadric(q @ Implicit::Sphere { .. }) | Exact::Torus(q) => quadric_gap(q, x),
        Exact::Quadric(_) | Exact::Net(_) => return 0.0,
    };
    if far.is_finite() {
        far.lo.max(0.0)
    } else {
        0.0
    }
}

/// How much nearer to the points `x` than [`quadric_gap`] says, `far` at the most, the
/// equation of the cylinder `c` can be, `|v|² − (v·a)² = r²` on its axis `a` as stored
/// (`|a|² = 1 + δ`), rounded up: `|δ| (|v| + (|v| + far)² / r)`, 0 for `δ = 0`. With `h` the
/// height along `a`'s direction and `ρ` the distance from the axis the equation is
/// `ρ² = r² + δ h²`, so its surface at the height `h` is at most `|δ| h² / r` from the radius
/// `r`, and a point of it nearer than `far` to `x` is at most `|v| + far` high. The projection
/// [`quadric_gap`] measures is `v` less `(v·a) a`, at most `|δ h|` off the one square to the
/// axis. `None` for any other kind, a radius that is not positive and a slack not bounded.
fn cylinder_axis_slack(c: &Implicit, x: Dv, far: f64) -> Option<f64> {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle: 0.0,
    } = *c
    else {
        return None;
    };
    let delta = quadric::norm_defect(axis)?.mag();
    if delta == 0.0 {
        return Some(0.0);
    }
    if radius.is_nan() || radius <= 0.0 {
        return None;
    }
    let v = x.sub(Dv::constant(origin));
    let high = Ivl::from(v.dot(v).v.sqrt().mag());
    let past = high + Ivl::from(far);
    let slack = (Ivl::from(delta) * (high + past * past / Ivl::from(radius))).hi;
    slack.is_finite().then_some(slack)
}

/// Whether the ring torus `ring` is proved farther than `tolerance` from every surface of
/// `others`, each taken whole. Every point of the torus's equation is within
/// `r + slack` of the ring's centre circle `C` ([`torus_axis_slack`]), so the torus is clear
/// of a surface that every point of `C` is farther than `r + slack + tolerance` from. `C`
/// is covered by boxes, halved from the cube about it: a box that holds no point of `C`
/// (its distance from `C` proved positive) is dropped, one whose every
/// point is proved that far from a surface ([`surface_gap`]) is done for it, any other is
/// halved. Not proved, `false`: a cone, a net, a torus that is no ring, a box that cannot be
/// halved, and more than [`MAX_INTERVALS`] boxes.
///
/// # Errors
///
/// A cancel.
fn ring_clear_of(k: &Kernel, ring: &Implicit, others: &[Exact], tolerance: f64) -> Result<bool> {
    let Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    } = *ring
    else {
        return Ok(false);
    };
    // (a NaN fails the test)
    if !(minor > 0.0 && major > minor) {
        return Ok(false);
    }
    let Some(slack) = torus_axis_slack(axis, major, minor) else {
        return Ok(false);
    };
    let reach = round_up(round_up(minor + slack) + tolerance);
    let side = round_up(major);
    let down = crate::blend::fillet_section::interval::round_down;
    let span = |c: f64| Ivl::new(down(c - side), round_up(c + side));
    let still = V3 {
        x: Ivl::from(0.0),
        y: Ivl::from(0.0),
        z: Ivl::from(0.0),
    };
    let whole = V3 {
        x: span(centre.x),
        y: span(centre.y),
        z: span(centre.z),
    };
    let mut boxes: Vec<(V3<Ivl>, Vec<usize>)> = vec![(whole, (0..others.len()).collect())];
    let mut seen = 0_usize;
    while let Some((x, open)) = boxes.pop() {
        k.check_cancelled(LOCAL_OP)?;
        seen += 1;
        if seen > MAX_INTERVALS {
            return Ok(false);
        }
        let at = Dv::of(x, still);
        // the box's squared distance from `C`, `(ρ − R)² + h²`, from below (`ρ²` and `h²`
        // are not negative, whatever their enclosures)
        let (y, a) = (at.sub(Dv::constant(centre)), Dv::constant(axis));
        let h2 = y.dot(a).v.square() / a.dot(a).v;
        let rho2 = y.dot(y).v - h2;
        let rho = Ivl::new(rho2.lo.max(0.0), rho2.hi.max(0.0)).sqrt() - Ivl::from(major);
        if (rho.square() + h2).lo > 0.0 {
            continue;
        }
        let open: Vec<usize> = open
            .into_iter()
            .filter(|&i| others.get(i).is_none_or(|c| surface_gap(c, at) <= reach))
            .collect();
        if open.is_empty() {
            continue;
        }
        // halve the longest side
        let width = |i: Ivl| i.hi - i.lo;
        let (wx, wy, wz) = (width(x.x), width(x.y), width(x.z));
        let halves = |i: Ivl| {
            let m = i.lo + 0.5 * (i.hi - i.lo);
            (i.lo < m && m < i.hi).then(|| (Ivl::new(i.lo, m), Ivl::new(m, i.hi)))
        };
        let parts = if wx >= wy && wx >= wz {
            halves(x.x).map(|(a, b)| (V3 { x: a, ..x }, V3 { x: b, ..x }))
        } else if wy >= wz {
            halves(x.y).map(|(a, b)| (V3 { y: a, ..x }, V3 { y: b, ..x }))
        } else {
            halves(x.z).map(|(a, b)| (V3 { z: a, ..x }, V3 { z: b, ..x }))
        };
        let Some((a, b)) = parts else {
            return Ok(false);
        };
        boxes.push((a, open.clone()));
        boxes.push((b, open));
    }
    Ok(true)
}

/// (solidcraft#32412) Whether the moved face `own`, whose new surface `new` is a ring torus
/// or a sphere, is proved clear of the faces that are not its neighbours: farther than
/// `tolerance` from the surface, taken whole, of every face that shares no edge with a
/// face on `new` (a ring's or a ball's face split along its seams is one surface in two
/// faces). A ring by [`ring_clear_of`]; a sphere by its centre's distance from the surface
/// ([`surface_gap`]) against its radius, and only beside a torus, where its move was
/// refused before and no edge's bound is asked otherwise. A face with no exact class is
/// not proved clear.
///
/// # Errors
///
/// Those of [`exact_class`]; a cancel; [`SolidError::NotFound`] for a dangling id.
fn moved_face_clear(
    k: &Kernel,
    b: &Brep,
    own: FaceId,
    new: &Exact,
    moved: &[(FaceId, &Surface)],
    kept: &[(FaceId, &Surface)],
    tolerance: f64,
) -> Result<bool> {
    let class = |g: FaceId| -> Result<Option<Exact>> {
        let given = moved.iter().chain(kept).find(|(f, _)| *f == g);
        match given {
            Some((_, s)) => exact_class(k, s, tolerance),
            None => match crate::topology::face::p2::surface(b, g)? {
                Some(s) => exact_class(k, s, tolerance),
                None => Ok(None),
            },
        }
    };
    moved_face_clear_by(k, b, own, new, &class, tolerance)
}

/// [`moved_face_clear`], the faces' classes read by `class`. A ball's neighbours are read
/// first, and no other face where none of them is a torus.
fn moved_face_clear_by(
    k: &Kernel,
    b: &Brep,
    own: FaceId,
    new: &Exact,
    class: &dyn Fn(FaceId) -> Result<Option<Exact>>,
    tolerance: f64,
) -> Result<bool> {
    let same = |c: &Exact| match (new, c) {
        (Exact::Torus(a), Exact::Torus(b)) | (Exact::Quadric(a), Exact::Quadric(b)) => a == b,
        _ => false,
    };
    let around = |f: FaceId| -> Result<Vec<FaceId>> {
        let mut near = Vec::new();
        for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
            near.extend(edge::faces(b, e, None)?);
        }
        Ok(near)
    };
    if !matches!(new, Exact::Torus(_)) {
        // a ball with no ring beside it is moved as it was: the faces around its piece of the
        // surface are read, and around each further piece they lead to. (A piece no edge leads
        // to is a moved face too, and is asked about itself.)
        let (mut on, mut seen, mut beside) = (vec![own], vec![own], false);
        while let Some(f) = on.pop() {
            for g in around(f)? {
                if seen.contains(&g) {
                    continue;
                }
                seen.push(g);
                match class(g)? {
                    Some(Exact::Torus(_)) => beside = true,
                    Some(c) if same(&c) => on.push(g),
                    _ => {}
                }
            }
        }
        if !beside {
            return Ok(true);
        }
    }
    // the faces on this surface, and the others with their classes
    let (mut on, mut off) = (vec![own], Vec::new());
    for g in b.faces().ids().collect::<Vec<_>>() {
        if g == own {
            continue;
        }
        match class(g)? {
            Some(c) if same(&c) => on.push(g),
            c => off.push((g, c)),
        }
    }
    let mut near: Vec<FaceId> = Vec::new();
    for f in &on {
        near.extend(around(*f)?);
    }
    let beside_a_torus = off
        .iter()
        .any(|(g, c)| near.contains(g) && matches!(c, Some(Exact::Torus(_))));
    let mut far: Vec<Exact> = Vec::new();
    for (g, c) in off {
        if near.contains(&g) {
            continue;
        }
        match c {
            Some(c) => far.push(c),
            None => return Ok(!matches!(new, Exact::Torus(_)) && !beside_a_torus),
        }
    }
    match new {
        Exact::Torus(ring) => ring_clear_of(k, ring, &far, tolerance),
        Exact::Quadric(Implicit::Sphere { centre, radius }) if beside_a_torus => {
            let reach = round_up(radius.abs() + tolerance);
            let at = Dv::constant(*centre);
            Ok(far.iter().all(|c| surface_gap(c, at) > reach))
        }
        _ => Ok(true),
    }
}

/// How far a point of the ring `(R, r)` about the direction of the stored axis `a` can lie
/// from the torus's equation on `a` as stored ([`Implicit::Torus`], `|a|² = 1 + δ`), rounded
/// up: `|δ| (r + 2 r² / (R − r))`, 0 for `δ = 0`. With `h` the height along `a`'s direction
/// and `ρ` the distance from the axis, the equation holds wherever
/// `(ρ̃ − R)² + (1 + δ) h² = r²`, `ρ̃² = ρ² − δ h²`. The ring's point `(R + r cos θ, r sin θ)`
/// and the equation's point `ρ̃ = R + r cos θ`, `h = r sin θ / √(1 + δ)` are in one meridian,
/// `|Δh| = r |sin θ| |1 − 1/√(1 + δ)| ≤ r |δ|` and `|Δρ| = |δ| h² / (ρ + ρ̃) ≤
/// 2 |δ| r² / (R − r)` apart, for `|δ| ≤ 1/2` (so `h² ≤ 2 r²`) and `2 |δ| r² ≤ (R − r)²`
/// (so `ρ` is real). `None` outside those, or where the defect is not known.
fn torus_axis_slack(axis: Vec3, major: f64, minor: f64) -> Option<f64> {
    let delta = quadric::norm_defect(axis)?.mag();
    if delta == 0.0 {
        return Some(0.0);
    }
    let (delta, r, two) = (Ivl::from(delta), Ivl::from(minor), Ivl::from(2.0));
    let room = Ivl::from(major) - r;
    // (a NaN fails each test)
    let small = delta.hi <= 0.5 && room.lo > 0.0 && (two * delta * r * r).hi <= (room * room).lo;
    if !small {
        return None;
    }
    let slack = (delta * (r + two * r * r / room)).hi;
    slack.is_finite().then(|| round_up(slack))
}

/// The parameter of the point of the line `x0 + τ u` on the torus near `x0`, predicted in
/// plain arithmetic: the meeting in `x0`'s meridian, on the side of the tube `x0` is on,
/// `ρ = R ± √(r² − h²)`, taken along `u`, then refined by Newton's method on
/// `(ρ − R)² + h² − r²`. A prediction only: [`plane_torus_piece`] certifies a meeting
/// near it. `None` where `x0` is above or below the tube or on the axis, or the line runs
/// within 60° of across the meridian's radial direction.
fn torus_root_near(torus: &Implicit, x0: Vec3, u: Vec3) -> Option<f64> {
    let Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    } = *torus
    else {
        return None;
    };
    let a = axis.unitize().ok()?;
    let at = |tau: f64| {
        let y = x0 + u * tau - centre;
        let h = y.dot(a);
        let radial = y - a * h;
        (h, radial, radial.length())
    };
    let (h, radial, rho) = at(0.0);
    let room = minor * minor - h * h;
    // (a NaN fails each test)
    let positive = |x: f64| x > 0.0;
    if !positive(room) || !positive(rho) {
        return None;
    }
    let out = radial * (1.0 / rho);
    let across = out.dot(u);
    if !positive(across.abs() - 0.5 * u.length()) {
        return None;
    }
    let side = if rho > major { 1.0 } else { -1.0 };
    let mut tau = (major + side * sqrt(room) - rho) / across;
    for _ in 0..32 {
        let (h, radial, rho) = at(tau);
        if !positive(rho) {
            return None;
        }
        let g = (rho - major) * (rho - major) + h * h - minor * minor;
        let dg = 2.0 * (rho - major) * radial.dot(u) / rho + 2.0 * h * a.dot(u);
        if !positive(dg.abs()) {
            return None;
        }
        let step = g / dg;
        tau -= step;
        if !positive(step.abs() - f64::EPSILON * (1.0 + tau.abs())) {
            break;
        }
    }
    tau.is_finite().then_some(tau)
}

/// The parameter [`plane_torus_piece`] looks for the meeting about: [`torus_root_near`] on
/// the plane's trace in the piece's middle section. `None` where the plane has no trace
/// there or the meeting is not predicted (the trace runs across the meridian, or its foot is
/// above or below the tube): a plane along the torus's axis, which is met as a quadric is
/// ([`quadric_pair_piece`]).
fn plane_torus_root(mid: (Dv, Dv), plane: Tangent, torus: &Implicit) -> Option<f64> {
    let line = plane_trace(mid.0, mid.1, plane.point, plane.raw)?;
    let middle = |d: Dv| Vec3::new(d.x.v.mid(), d.y.v.mid(), d.z.v.mid());
    torus_root_near(torus, middle(line.x0), middle(line.u))
}

/// The certified upper bound of the reach over a piece where a plane `(o, ν)` meets
/// a torus in the edge's normal sections ([`local_extension_reach`]). The plane's trace
/// there `x0 + τ u` (its foot and squared distance by their mean-value forms over the
/// piece) is a quartic's line on the torus, so its meeting is not solved but certified:
/// [`torus_root_near`] predicts it at `τm` in the middle section, and [`torus_gap2`]
/// enclosed over the whole piece (by its mean-value form) at `τm − δ` and `τm + δ` with
/// opposite signs holds a point
/// of the torus between them in every section of the piece (the gap is continuous along
/// the line). The nearest meeting in each section is then within
/// `√(|x0 − p|² + (|τm| + δ)² |u|²)` of the edge point. `δ` is tried from a rounding of the
/// part's size up to a tenth of it, four times wider each try; a piece no `δ` certifies is
/// undecided, and halved.
fn plane_torus_piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    plane: Tangent,
    torus: &Implicit,
    tolerance: f64,
) -> PieceBound {
    let Implicit::Torus { major, minor, .. } = *torus else {
        return PieceBound::Unknown;
    };
    let trace = |(p, t): (Dv, Dv)| plane_trace(p, t, plane.point, plane.raw);
    let (Some(line), Some(mline)) = (trace(over), trace(mid)) else {
        return PieceBound::Unknown;
    };
    let middle = |d: Dv| Vec3::new(d.x.v.mid(), d.y.v.mid(), d.z.v.mid());
    let Some(tau) = plane_torus_root(mid, plane, torus) else {
        return PieceBound::Unknown;
    };
    // the gap at `τ` over the piece, by its mean-value form about the middle section's
    let at = |tau: f64| {
        let t = Di::constant(tau);
        let on = |l: &Trace| torus_gap2(torus, l.x0.add(l.u.scale(t)));
        Some(mean_value(on(&line)?, on(&mline)?, dt))
    };
    let size = major.abs() + minor.abs() + tau.abs();
    let opposite = |a: Ivl, b: Ivl| (a.hi < 0.0 && b.lo > 0.0) || (a.lo > 0.0 && b.hi < 0.0);
    // from a rounding of the part's size up to a tenth of it, four times wider each try
    let certified = (0..20)
        .scan(1e-12 * size, |delta, _| {
            let tried = *delta;
            *delta *= 4.0;
            (tried <= 0.1 * size).then_some(tried.max(tolerance * 1e-3))
        })
        .find(|&delta| match (at(tau - delta), at(tau + delta)) {
            (Some(below), Some(above)) => opposite(below, above),
            _ => false,
        });
    let Some(delta) = certified else {
        return PieceBound::Unknown;
    };
    let far = Ivl::from(tau.abs() + delta);
    let uu = line.u.dot(line.u).v;
    let foot2 = mean_value(line.foot2, mline.foot2, dt);
    let upper = round_up(sqrt((foot2 + square(far) * uu).hi.max(0.0)));
    let mu = middle(mline.u);
    let lower = sqrt((mline.foot2.v.lo + tau * tau * mu.dot(mu)).max(0.0));
    PieceBound::Value {
        upper,
        lower,
        crosses: true,
    }
}

/// [`plane_quadric_piece`] of the plane whose trace in the normal section at `p` across `t`
/// is `trace(p, t)`.
fn trace_quadric_piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    trace: &dyn Fn(Dv, Dv) -> Option<Trace>,
    quadric: &Implicit,
    tolerance: f64,
) -> PieceBound {
    let trace = |(p, t): (Dv, Dv)| {
        let line = trace(p, t)?;
        let q = along_line(quadric, &line)?;
        Some((line, q))
    };
    let (Some((line, q)), Some((mline, mq))) = (trace(over), trace(mid)) else {
        return PieceBound::Unknown;
    };
    let q = q.centred(&mq, dt);
    let plan = plan_of(&line, &q, quadric, tolerance);
    if plan == Plan::Apart {
        return PieceBound::Apart;
    }
    let (Some(over), Some(mid)) = (planned(&plan, &line, &q), planned(&plan, &mline, &mq)) else {
        return PieceBound::Unknown;
    };
    // the mean-value form of each root the piece's plan takes, centred on the same formula
    // at the middle
    let upper = over
        .into_iter()
        .zip(mid)
        .map(|(g, m)| mean_value(g, m, dt).hi)
        .filter(|hi| hi.is_finite())
        .map(|hi| round_up(sqrt(hi.max(0.0))))
        .reduce(f64::min);
    match upper {
        Some(upper) => PieceBound::Value {
            upper,
            lower: attained(&mline, &mq, quadric, tolerance),
            crosses: matches!(plan, Plan::Roots { .. }),
        },
        None => PieceBound::Unknown,
    }
}

/// Whether the faces `faces`, as they stand in `b`, are a sphere and a cylinder tangent along
/// one circle exactly ([`quadric::Radical::touching`]): their edge is then that circle, and
/// once one moves the two new circles lie one on each side of it.
fn touching_before(
    k: &Kernel,
    b: &Brep,
    faces: [Option<FaceId>; 2],
    tolerance: f64,
) -> Result<bool> {
    let mut quadrics = Vec::new();
    for face in faces {
        let Some(face) = face else {
            return Ok(false);
        };
        let class = match crate::topology::face::p2::surface(b, face)? {
            Some(s) => exact_class(k, s, tolerance)?,
            None => None,
        };
        let Some(Exact::Quadric(q)) = class else {
            return Ok(false);
        };
        quadrics.push(q);
    }
    Ok(match quadrics.as_slice() {
        [a, c] => quadric::Radical::touching(a, c),
        _ => false,
    })
}

/// [`trace_quadric_piece`] of two quadrics that meet where each of their radical planes
/// `planes` meets its quadric ([`quadric::Radical::planes`]). Either plane's meeting may be
/// the one built (a sphere and a cylinder: the cut on the sphere's side, which need not be
/// the nearer), so the larger bound is taken, with the larger middle value and a crossing
/// only where every plane's is one; a plane apart adds nothing; apart where every plane is,
/// and not decided where any plane is not.
#[cfg(test)]
fn radical_piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    planes: &[quadric::Radical],
    tolerance: f64,
) -> PieceBound {
    radical_piece_rising(over, mid, dt, planes, None, tolerance)
}

/// [`radical_piece`], the meeting on each plane one where the quadric crosses the plane's trace
/// as `rises` says ([`Trace::rises`]).
fn radical_piece_rising(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    planes: &[quadric::Radical],
    rises: Option<bool>,
    tolerance: f64,
) -> PieceBound {
    let mut found = PieceBound::Apart;
    for radical in planes {
        let piece = radical_plane_piece(over, mid, dt, (radical, rises), tolerance);
        found = match (found, piece) {
            (PieceBound::Unknown, _) | (_, PieceBound::Unknown) => PieceBound::Unknown,
            (
                PieceBound::Value {
                    upper: a,
                    lower: c,
                    crosses: x,
                },
                PieceBound::Value {
                    upper: b,
                    lower: d,
                    crosses: y,
                },
            ) => PieceBound::Value {
                upper: a.max(b),
                lower: c.max(d),
                crosses: x && y,
            },
            (value @ PieceBound::Value { .. }, PieceBound::Apart)
            | (PieceBound::Apart, value @ PieceBound::Value { .. }) => value,
            (PieceBound::Apart, PieceBound::Apart) => PieceBound::Apart,
        };
    }
    found
}

/// One radical plane's [`trace_quadric_piece`]. A skewed plane (two cylinders whose axes
/// differ within rounding, [`quadric::Radical::is_skewed`]) holds the meeting only with an
/// allowance near the edge: the bound found on the bare plane is found again with the plane
/// widened for every meeting within twice that bound and the tolerance of the piece's points
/// ([`quadric::Radical::allowance`]), and kept only where it stays within that reach.
/// Otherwise, or apart on the bare plane (the allowance grows without end along the line),
/// the piece is not decided here.
fn radical_plane_piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    (radical, rises): (&quadric::Radical, Option<bool>),
    tolerance: f64,
) -> PieceBound {
    let piece = |half: f64| {
        let trace = |p: Dv, t: Dv| {
            let (nu, h) = radical.widened(p, half);
            section_trace(p, t, nu, h).map(|line| line.rising(rises))
        };
        trace_quadric_piece(over, mid, dt, &trace, radical.quadric(), tolerance)
    };
    let bare = piece(0.0);
    if !radical.is_skewed() {
        return bare;
    }
    let PieceBound::Value { upper, .. } = bare else {
        return PieceBound::Unknown;
    };
    let reach = 2.0 * upper + tolerance;
    let Some(half) = radical.allowance(over.0, reach) else {
        return PieceBound::Unknown;
    };
    match piece(half) {
        PieceBound::Value {
            upper,
            lower,
            crosses,
        } if upper <= reach => PieceBound::Value {
            upper,
            lower,
            crosses,
        },
        _ => PieceBound::Unknown,
    }
}

/// (solidcore#3710) Whether two cylinders on parallel axes that met along the old edge through
/// `at` (the faces' supports `before`) now cross (`after`) on two rulings proved to lie one on
/// each side of that edge: farther than `tolerance` from it along `across`, a binormal at `at`
/// (square to the axis). Two cylinders on one axis direction meet on the rulings through the
/// points where their radical plane's trace in a section square to the axis meets either of
/// them ([`cylinder_section`]); the section is the same at every point of the axis, so the
/// one at `at` decides for the whole length of the edge. Before, the two are proved to meet
/// in it nowhere farther than `tolerance` from `at`: they touched along the edge (two rounds
/// across an S-bend), rather than crossing on it at a small angle with their second meeting
/// beside it. `false` for any other pair, or where these are not decided in rounded interval
/// arithmetic.
pub(crate) fn cylinders_cross_apart(
    k: &Kernel,
    before: [&Surface; 2],
    after: [&Surface; 2],
    at: Vec3,
    across: Vec3,
    tolerance: f64,
) -> Result<bool> {
    let at = Dv::constant(at);
    let Some((_, old, old_along)) = cylinder_section(k, before, at, tolerance)? else {
        return Ok(false);
    };
    // the old meeting: its two roots `t = (−b ± √disc) / 2a` along the trace, whose point
    // `x0` is `√foot2` from `at` (a disc below zero: no meeting, the nearest point at `−b / 2a`)
    let two_a = Ivl::from(2.0) * old_along.a.v;
    if !two_a.is_positive() {
        return Ok(false);
    }
    let spread = Ivl::from(old_along.disc.v.hi.max(0.0)).sqrt() / two_a;
    let middle = Ivl::from((old_along.b.v / two_a).mag());
    let reach = old.foot2.v.sqrt() + (middle + spread) * old.u.dot(old.u).v.sqrt();
    if reach.hi.is_nan() || reach.hi > tolerance {
        return Ok(false);
    }
    let Some((axis, line, along)) = cylinder_section(k, after, at, tolerance)? else {
        return Ok(false);
    };
    if !discriminant(&along).v.is_positive() {
        return Ok(false);
    }
    let [Some(a), Some(b)] = roots(&along, None) else {
        return Ok(false);
    };
    let across = Dv::constant(across);
    // a root's height along `across` over `at`, square to the axis
    let side = |t: Di| {
        let d = line.x0.add(line.u.scale(t)).sub(at);
        d.sub(axis.scale(d.dot(axis))).dot(across).v
    };
    let margin = (across.dot(across).v.sqrt() * Ivl::from(tolerance)).hi;
    let (a, b) = (side(a), side(b));
    Ok((a.lo > margin && b.hi < -margin) || (b.lo > margin && a.hi < -margin))
}

/// Of two supports proved on cylinders ([`exact_class`]) whose axes have one stored line
/// direction ([`quadric::Radical::of`]) of unit length exactly (the cylinder's polynomial
/// [`along_line`] takes): the axis, their radical plane's trace in the section square to it
/// at `at`, and the first cylinder along that trace. `None` for any other pair, or a trace
/// not certified (coaxial cylinders have no radical plane).
fn cylinder_section(
    k: &Kernel,
    [first, second]: [&Surface; 2],
    at: Dv,
    tolerance: f64,
) -> Result<Option<(Dv, Trace, AlongLine)>> {
    let mut cylinders = Vec::new();
    for surface in [first, second] {
        match exact_class(k, surface, tolerance)? {
            Some(Exact::Quadric(q @ Implicit::Cone { tan_angle: 0.0, .. })) => cylinders.push(q),
            _ => return Ok(None),
        }
    }
    let [first @ Implicit::Cone { axis, .. }, second] = cylinders.as_slice() else {
        return Ok(None);
    };
    if !quadric::norm_defect(*axis).is_some_and(|d| d.lo == 0.0 && d.hi == 0.0) {
        return Ok(None);
    }
    let Some(radical) = quadric::Radical::of(first, second) else {
        return Ok(None);
    };
    // a skewed plane holds the meeting only with an allowance, and the section is not the same
    // all along the edge
    if radical.is_skewed() {
        return Ok(None);
    }
    let axis = Dv::constant(*axis);
    let (normal, height) = radical.over(at);
    let Some(line) = section_trace(at, axis, normal, height) else {
        return Ok(None);
    };
    Ok(along_line(radical.quadric(), &line).map(|along| (axis, line, along)))
}

/// The certified upper bound of the reach over a piece where a plane `(o, ν)` and a bare
/// net meet in the edge's normal sections ([`local_extension_reach`]): the plane's trace
/// `x0(s) + τ u(s)` there meets the net (or its extension) at a `τ` proved for every section
/// of the piece, `√(|x0 − p|² + τ²)` from the edge point; the same at the middle is the value
/// that steers the halving. `guess` carries Newton's last root from piece to piece.
///
/// `followed`: proved by [`net::line_meets_piece`], which takes the root's motion along the edge
/// out of the proof. A box about the still root ([`net::line_meets`]) is as wide as that motion,
/// and on a doubly curved net certifies only pieces so short that an edge has more of them than
/// [`MAX_INTERVALS`]. Not `followed` where the wall may not be built to the meeting found on its
/// net ([`walls_not_followed`]). A round that stays (solidcraft#39536) is tried so either way, and
/// about the still root where that proves nothing.
fn plane_net_piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    plane: Tangent,
    net: &net::Net,
    guess: &std::cell::Cell<Option<[f64; 3]>>,
    followed: bool,
) -> PieceBound {
    let (Some(line), Some(mline)) = (
        plane_trace(over.0, over.1, plane.point, plane.raw),
        plane_trace(mid.0, mid.1, plane.point, plane.raw),
    ) else {
        return PieceBound::Unknown;
    };
    let centred = |a: Dv, m: Dv| {
        [
            mean_value(a.x, m.x, dt),
            mean_value(a.y, m.y, dt),
            mean_value(a.z, m.z, dt),
        ]
    };
    let numbers = |a: Dv| Vec3::new(a.x.v.mid(), a.y.v.mid(), a.z.v.mid());
    let values = |a: Dv| [a.x.v, a.y.v, a.z.v];
    // `|x0 + τ u − p|² = |x0 − p|² + τ² |u|²` (`u` across the foot), `|u|` enclosed about 1
    let reach = |foot2: Ivl, tau: Ivl, u: [Ivl; 3]| {
        let along = round_up(tau.mag() * net::length_bound(u));
        round_up(sqrt(round_up(foot2.hi.max(0.0) + round_up(along * along))))
    };
    let u_over = centred(line.u, mline.u);
    let x0_over = centred(line.x0, mline.x0);
    let predicted = if followed || net.is_kept_round() {
        let derivs = |a: Dv| [a.x.d, a.y.d, a.z.d];
        let deriv_numbers = |a: Dv| Vec3::new(a.x.d.mid(), a.y.d.mid(), a.z.d.mid());
        let piece = net::LinePiece {
            x0_mid: values(mline.x0),
            u_mid: values(mline.u),
            x0_over,
            dx0_over: derivs(line.x0),
            u_over,
            du_over: derivs(line.u),
            mid_x0: numbers(mline.x0),
            mid_u: numbers(mline.u),
            mid_dx0: deriv_numbers(mline.x0),
            mid_du: deriv_numbers(mline.u),
            dt,
        };
        net::line_meets_piece(net, &piece, guess).unwrap_or(None)
    } else {
        None
    };
    let (tau, tau_mid) = if let Some(met) = predicted {
        met
    } else if net.is_closed() || (followed && !net.is_kept_round()) {
        return PieceBound::Unknown;
    } else {
        let at_middle = (numbers(mline.x0), numbers(mline.u));
        let Ok(Some(tau)) = net::line_meets(net, (x0_over, u_over), at_middle, guess) else {
            return PieceBound::Unknown;
        };
        let middle = (values(mline.x0), values(mline.u));
        let tau_mid = net::line_meets(net, middle, at_middle, guess);
        (tau, tau_mid.unwrap_or(None))
    };
    let upper = reach(mean_value(line.foot2, mline.foot2, dt), tau, u_over);
    // a meeting at the middle, from its own box: its distance only steers the halving (it
    // need not be the nearest meeting there, nor rounded down)
    let lower = match tau_mid {
        Some(tau) => sqrt(mline.foot2.v.lo.max(0.0) + tau.mig() * tau.mig()),
        None => 0.0,
    };
    if upper.is_finite() {
        PieceBound::Value {
            upper,
            lower,
            crosses: false,
        }
    } else {
        PieceBound::Unknown
    }
}

/// The certified upper bound of the reach over a piece where a quadric and a bare net (or
/// the offset of one, [`net::Net`]) meet in the edge's normal sections
/// ([`local_extension_reach`]): the section through the edge point `p` across its tangent
/// meets the quadric and the net (or its extension) at a point proved for every section of
/// the piece, its distance from `p` bounded ([`net::section_quadric_meets`], which takes the
/// root's motion along the edge out of the proof); its distance at the middle steers the
/// halving. `guess` carries Newton's last root from piece to piece. A thread's flank moved
/// beside its root and crest cylinders meets each of them so.
///
/// # Errors
///
/// A cancel.
fn quadric_net_piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    quadric: &Implicit,
    net: &net::Net,
    guess: &std::cell::Cell<Option<[f64; 2]>>,
    boundary_sides: &std::cell::Cell<Option<[bool; 4]>>,
) -> Result<PieceBound> {
    // the point and tangent (the point's rate) and their rates, over the piece and at its
    // middle
    let moving = |(p, t): (Dv, Dv)| net::Moving {
        p: [p.x.v, p.y.v, p.z.v],
        p_rate: [p.x.d, p.y.d, p.z.d],
        t: [t.x.v, t.y.v, t.z.v],
        t_rate: [t.x.d, t.y.d, t.z.d],
    };
    let found = net::section_quadric_meets(
        net,
        quadric,
        &moving(over),
        &moving(mid),
        dt,
        guess,
        boundary_sides,
    )?;
    Ok(match found {
        Some((upper, lower)) => PieceBound::Value {
            upper,
            lower,
            crosses: false,
        },
        None => PieceBound::Unknown,
    })
}

/// The certified upper bound of the reach over a piece of an edge that two nets join along,
/// each running on into the other (`rows`, [`net::joined_rows`]): their new surfaces hold one
/// row, the new edge, so every point `p(t)` of the piece is within
/// `|row − p(t_m)| + |p(t) − p(t_m)|` of it, the second term by the mean-value form. The first
/// term alone steers the halving. `None` where the nets share no row at the piece's middle:
/// one of them moved without the other, or they meet at an angle. `rows` carries the rows
/// from piece to piece, so they are proved one curve once.
///
/// # Errors
///
/// A cancel.
fn joined_nets_piece(
    k: &Kernel,
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    (a, b): (&net::Net, &net::Net),
    rows: &std::cell::Cell<Option<[usize; 2]>>,
    tolerance: f64,
) -> Result<Option<PieceBound>> {
    let (p, at_middle) = (over.0, mid.0);
    let at = Vec3::new(
        at_middle.x.v.mid(),
        at_middle.y.v.mid(),
        at_middle.z.v.mid(),
    );
    let joined = if let Some(joined) = rows.get() {
        joined
    } else {
        let Some(joined) = net::joined_rows(k, a, b, at, tolerance)? else {
            return Ok(None);
        };
        rows.set(Some(joined));
        joined
    };
    let Some(distance) = net::joined_row_distance(a, b, joined, at)? else {
        return Ok(Some(PieceBound::Unknown));
    };
    let along = net::length_bound([
        at_middle.x.v - Ivl::from(at.x) + p.x.d * dt,
        at_middle.y.v - Ivl::from(at.y) + p.y.d * dt,
        at_middle.z.v - Ivl::from(at.z) + p.z.d * dt,
    ]);
    Ok(Some(PieceBound::Value {
        upper: round_up(distance + along),
        lower: distance,
        crosses: false,
    }))
}

/// A piece's point and tangent with their rates, as the net certificates take them.
fn moving_of((p, t): (Dv, Dv)) -> net::Moving {
    net::Moving {
        p: [p.x.v, p.y.v, p.z.v],
        p_rate: [p.x.d, p.y.d, p.z.d],
        t: [t.x.v, t.y.v, t.z.v],
        t_rate: [t.x.d, t.y.d, t.z.d],
    }
}

/// The certified bound over a piece where two nets meet in the edge's normal sections: along
/// the boundary row they share where they are tangent, or where they cross
/// ([`net::section_nets_meet`]).
///
/// # Errors
///
/// A cancel.
fn net_pair_piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    first: &net::Net,
    second: &net::Net,
    guess: &std::cell::Cell<Option<[f64; 2]>>,
) -> Result<PieceBound> {
    let found =
        net::section_nets_meet(first, second, &moving_of(over), &moving_of(mid), dt, guess)?;
    Ok(match found {
        Some((upper, lower, crosses)) => PieceBound::Value {
            upper,
            lower,
            crosses,
        },
        None => PieceBound::Unknown,
    })
}

/// Two quadrics met in every normal section of an edge piece, proved by the shared
/// three-equation certificate. The midpoint's root only guides refinement; an unproved
/// section stays unknown and is subdivided, never classified as apart.
fn quadric_pair_piece(
    k: &Kernel,
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    a: &Implicit,
    b: &Implicit,
) -> Result<PieceBound> {
    quadric_pair_piece_turning(k, over, mid, dt, [a, b], None)
}

/// [`quadric_pair_piece`], its meeting one where the two cross as `turn` says
/// ([`crossing::edge_turn`]).
fn quadric_pair_piece_turning(
    k: &Kernel,
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    [a, b]: [&Implicit; 2],
    turn: Option<crossing::Sense>,
) -> Result<PieceBound> {
    let section = |at| quadric::Section::edge(at).turning(turn);
    let (over, mid) = (section(over), section(mid));
    let Some(meeting) = quadric::meet(k, a, b, over, mid, dt)? else {
        return Ok(PieceBound::Unknown);
    };
    let lower =
        quadric::meet(k, a, b, mid, mid, Ivl::from(0.0))?.map_or(0.0, |m| m.distance.lo.max(0.0));
    Ok(PieceBound::Value {
        upper: meeting.distance.hi,
        lower,
        crosses: meeting.transverse,
    })
}

/// A piece [`quadric_pair_piece`]'s certificate leaves undecided, no longer than `tolerance`,
/// bounded from an end whose section is proved, for an edge the certificate leaves without a bound
/// ([`quadric_pair_edge_again`]).
///
/// Two quadrics that touch at a point (a housing and a round, both tangent to the wall
/// between them where the three meet, drafted) cross along two branches through it. In the
/// edge's one section through that point the two meetings are one double root, which no
/// certificate of a regular root proves, in a piece of any size: the pieces on both sides
/// are proved, ever smaller, and the count runs out before the one between them is.
///
/// A piece is bounded here where a meeting is proved, crossing, in the section at one of
/// its ends: by that meeting's distance (the larger, where both ends are proved) plus the
/// piece's length. A proved meeting is a common point of the two surfaces, and every edge
/// point of the piece is within the piece's length of the edge point whose section holds
/// it. One end is enough, and no more can be asked: beside the touching section the two
/// meetings are too near each other to tell apart for about a sixth of the tolerance each
/// way (MEASURED on the drafted pillow's housing and round, in a model of the certificate:
/// 1e-6 to 2e-6), so the piece that holds it often has one end there.
///
/// ARGUED, not proved: no meeting is claimed in the piece's other sections. The piece is
/// no longer than the tolerance, so its edge points are one point to the B-rep, as the
/// halving's own stop takes them ([`Slack::Tolerance`]). Two quadrics tangent along the
/// edge, or apart, have no proved section at all and stay undecided.
///
/// An end's point and tangent are enclosed from the middle's and their rates over the piece
/// (`x(tm + d) ∈ x(tm) + x′ d`). Its section is taken through a point of the point's
/// enclosure across a vector of the tangent's, as numbers, and the enclosure's radius is
/// added to the distance: on a curved edge the enclosures are too wide for the certificate
/// beside the touching section (MEASURED in the same model: that edge is not bounded with
/// them), and the bound only needs a common point and its distance from an edge point of
/// the piece. The piece is not marked as crossing.
///
/// # Errors
///
/// A cancel.
fn quadric_pair_short_piece(
    k: &Kernel,
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    a: &Implicit,
    b: &Implicit,
    tolerance: f64,
) -> Result<PieceBound> {
    // the piece's length: at most its largest speed times the width of its parameters
    let rate = over.0;
    let speed = (rate.x.d.square() + rate.y.d.square() + rate.z.d.square()).sqrt();
    let length = (speed * (Ivl::from(dt.hi) - Ivl::from(dt.lo))).hi;
    // (a length not a number is not within the tolerance)
    let short = length <= tolerance;
    if !short {
        return Ok(PieceBound::Unknown);
    }
    // the section at an end, `d` from the middle: through a point of the end point's
    // enclosure across a vector of its tangent's, as numbers, and how far the end point may
    // be from that point. `d` is an end of `dt`, which is rounded outward: a rounding past
    // the span `over` was enclosed for. `length` is made from the same `dt`, so it covers
    // that much more of the edge; a `length` made from the span itself would not.
    let end = |d: f64| -> (quadric::Section, f64) {
        let d = Ivl::from(d);
        let enclosed = |piece: Dv, middle: Dv| {
            [
                (piece.x, middle.x),
                (piece.y, middle.y),
                (piece.z, middle.z),
            ]
            .map(|(o, m)| m.v + o.d * d)
        };
        let centre = |x: [Ivl; 3]| {
            let [x, y, z] = x.map(Ivl::mid);
            Dv::constant(Vec3::new(x, y, z))
        };
        let (point, tangent) = (enclosed(over.0, mid.0), enclosed(over.1, mid.1));
        let off = point
            .map(|x| (x - Ivl::from(x.mid())).mag())
            .into_iter()
            .fold(Ivl::from(0.0), |sum, r| sum + Ivl::from(r).square())
            .sqrt()
            .hi;
        (
            quadric::Section::edge((centre(point), centre(tangent))),
            off,
        )
    };
    // a crossing meeting proved in the section: its distance from the end point
    let proved = |(section, off): (quadric::Section, f64)| -> Result<Option<Ivl>> {
        let meeting = quadric::meet(k, a, b, section, section, Ivl::from(0.0))?;
        Ok(meeting
            .filter(|m| m.transverse)
            .map(|m| m.distance + Ivl::new(-off, off)))
    };
    let (low, high) = (proved(end(dt.lo))?, proved(end(dt.hi))?);
    let Some(first) = low.or(high) else {
        return Ok(PieceBound::Unknown);
    };
    let second = high.unwrap_or(first);
    Ok(PieceBound::Value {
        upper: round_up(first.hi.max(second.hi) + length),
        lower: first.lo.max(second.lo).max(0.0),
        crosses: false,
    })
}

/// What bounds a piece of an edge's parameters: its point and tangent over the piece and
/// at its middle, and the piece about its middle.
type PieceFn<'a> = dyn Fn((Dv, Dv), (Dv, Dv), Ivl) -> Result<PieceBound> + 'a;

/// What bounds an edge by a bound of its pieces ([`edge_interval_maximum`]'s answer: the
/// bound, whether a piece is apart, whether every piece crosses).
type EdgeFn<'a> = dyn Fn(&PieceFn<'_>) -> Result<Option<(f64, bool, bool)>> + 'a;

/// The bound of an edge between two quadrics that [`quadric_pair_piece`] leaves without one, taken
/// again: `edge` bounds the edge by a bound of its pieces ([`edge_interval_maximum`]), here the
/// certificate's, and where that leaves a piece undecided [`quadric_pair_short_piece`]'s. So two
/// quadrics that touch in one section of their edge and cross beside it are bounded across it.
///
/// `None` as before for an edge still not bounded, and for one no piece of which the
/// certificate proves on its own: two quadrics tangent all along their edge, crossing or
/// parting by a rounding from section to section, stay without a bound, though sections
/// of theirs may be proved.
///
/// # Errors
///
/// Those of `edge`; a cancel.
fn quadric_pair_edge_again(
    k: &Kernel,
    a: &Implicit,
    b: &Implicit,
    tolerance: f64,
    edge: &EdgeFn<'_>,
) -> Result<Option<(f64, bool, bool)>> {
    let certified = std::cell::Cell::new(false);
    let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| -> Result<PieceBound> {
        Ok(match quadric_pair_piece(k, over, mid, dt, a, b)? {
            PieceBound::Unknown => quadric_pair_short_piece(k, over, mid, dt, a, b, tolerance)?,
            bound => {
                if matches!(bound, PieceBound::Value { upper, .. } if upper.is_finite()) {
                    certified.set(true);
                }
                bound
            }
        })
    };
    let found = edge(&piece)?;
    Ok(found.filter(|_| certified.get()))
}

/// (solidcraft#35366: two ribs with round tops that cross) The bound of an edge between two
/// cylinders of one radius whose axis lines meet, each only to rounding, that
/// [`quadric_pair_piece`] and [`quadric_pair_edge_again`] leave without one: the cylinders meet
/// within two slabs, about the planes through the axes' meeting point across the sum and the
/// difference of the axes ([`quadric::Radical::crossing_cylinders`]), and each piece of the edge is
/// bounded as two radical planes' is ([`radical_piece`]), in closed form. `edge` bounds the edge by
/// a bound of its pieces ([`edge_interval_maximum`]).
///
/// The certificate proves a meeting, never that a section holds none. Where the two rounds
/// shrink (a draft that narrows two crossing ribs), the sections of a stretch of their old
/// edge pass the new, smaller meeting by, and that stretch was undecided however far it was
/// halved. Here such a section is apart, as a plane's is beside a quadric it passes.
///
/// A piece the planes leave undecided is the certificate's, and then a short piece's from a
/// proved end, as in the second pass ([`quadric_pair_piece`], [`quadric_pair_short_piece`]).
/// Where the two ellipses cross (the crest of two crossing rounds) the edge runs square to
/// the other ellipse's plane, so its normal section there is that plane, which has no trace
/// line in it: the piece that holds that point is undecided on the planes however short.
/// The certificate cannot prove it either (the two gradients are parallel there), but it
/// proves the sections beside it, and the short piece is bounded from one. An edge that
/// runs through a stretch apart and on to such a point needs both, piece by piece (MEASURED
/// on the draft's run: the one quarter of the old ellipse that is a single edge had no
/// bound from the planes, 41 pieces deep at the crest, nor from the second pass).
///
/// Not marked as crossing: the slabs hold the meeting, they do not prove an angle. `None`
/// for any other pair, and for an edge still not bounded. The second pass keeps an edge
/// only where the certificate proves a piece of it on its own, since two quadrics tangent
/// all along an edge can cross by a rounding; here the pair is two cylinders of one radius
/// on crossing axes, which touch at two points and nowhere along an edge, so an edge the
/// slabs and short pieces bound between them is kept.
///
/// # Errors
///
/// Those of `edge`; a cancel.
fn crossing_cylinders_edge(
    k: &Kernel,
    a: &Implicit,
    b: &Implicit,
    tolerance: f64,
    edge: &EdgeFn<'_>,
) -> Result<Option<(f64, bool, bool)>> {
    let Some(planes) = quadric::Radical::crossing_cylinders(a, b, tolerance) else {
        return Ok(None);
    };
    let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| -> Result<PieceBound> {
        let bound = match radical_piece_rising(over, mid, dt, &planes, None, tolerance) {
            // a section along one of the planes: the certificate, then a short piece
            PieceBound::Unknown => match quadric_pair_piece(k, over, mid, dt, a, b)? {
                PieceBound::Unknown => quadric_pair_short_piece(k, over, mid, dt, a, b, tolerance)?,
                bound => bound,
            },
            bound => bound,
        };
        Ok(match bound {
            PieceBound::Value { upper, lower, .. } => PieceBound::Value {
                upper,
                lower,
                crosses: false,
            },
            bound => bound,
        })
    };
    Ok(edge(&piece)?.map(|(reach, apart, _)| (reach, apart, false)))
}

/// The reach at one edge point (a piece's middle, whose `line` and `q` are point
/// enclosures): the distance of the meeting nearest the point, from the plan decided there
/// ([`plan_of`]), the low end of its enclosure: a value the reach takes, so at most its
/// largest. 0 where the nearest meeting is not decided there: a [`Plan::Cover`] (its bound covers
/// both roots, it is not a meeting) or a root certified neither on nor off the nappe.
///
/// The piece's own plan is not used for this: on a piece the roots may be undecided while
/// at its middle they are not, and the cover's value at the middle (`|−B/2A| + √disc/2|A|`,
/// the far root's distance where the roots are apart) would mark every piece as settled at
/// the first one's bound.
fn attained(line: &Trace, q: &AlongLine, quadric: &Implicit, tolerance: f64) -> f64 {
    let plan = plan_of(line, q, quadric, tolerance);
    // every root of the formula is a meeting the plan takes or certified off the nappe
    let off_nappe = |tau: Option<Di>| tau.and_then(|tau| q.on_nappe(tau)) == Some(false);
    let decided = match &plan {
        Plan::Roots {
            positive,
            roots: listed,
        } => roots(q, *positive)
            .into_iter()
            .enumerate()
            .all(|(i, tau)| listed.contains(&i) || off_nappe(tau) || q.turned(*positive, i)),
        Plan::Touch => true,
        Plan::Apart | Plan::Cover | Plan::Unknown => false,
    };
    if !decided {
        return 0.0;
    }
    planned(&plan, line, q)
        .and_then(|found| {
            found
                .iter()
                .map(|g| g.v.lo)
                .filter(|lo| lo.is_finite())
                .reduce(f64::min)
        })
        .map_or(0.0, |lo| sqrt(lo.max(0.0)))
}

/// The certified upper bound of the distance of a piece of the edge from a quadric or a
/// ring torus (a moved surface's move): the signed `ρ − (r + t z)` (a cone's, scaled by
/// `1 / √(1 + t²)`), `|v| − r` (a sphere's) or `dist(x, C) − r` (a ring torus's,
/// [`torus_distance`]), by its mean-value form.
fn quadric_distance_piece(over: Dv, mid: Dv, dt: Ivl, quadric: &Implicit) -> PieceBound {
    let signed = |p: Dv| -> Option<(Di, f64)> {
        match *quadric {
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } => {
                let a = Dv::constant(axis);
                let v = p.sub(Dv::constant(origin));
                let h = v.dot(a);
                let pv = v.sub(a.scale(h));
                let rho = pv.dot(pv).sqrt();
                let t = Di::constant(tan_angle);
                let g = rho - (Di::constant(radius) + t * h);
                Some((g, 1.0 + tan_angle * tan_angle))
            }
            Implicit::Sphere { centre, radius } => {
                let v = p.sub(Dv::constant(centre));
                Some((v.dot(v).sqrt() - Di::constant(radius), 1.0))
            }
            Implicit::Torus { .. } => torus_distance(quadric, p).map(|g| (g, 1.0)),
            Implicit::Plane { .. } => None,
        }
    };
    let (Some((g, scale)), Some((m, _))) = (signed(over), signed(mid)) else {
        return PieceBound::Unknown;
    };
    let enclosed = mean_value(g, m, dt);
    // the scale's root, rounded down: dividing by it rounds the bound up
    let root = Ivl::from(scale).sqrt().lo;
    if !(enclosed.lo.is_finite() && enclosed.hi.is_finite() && root > 0.0) {
        return PieceBound::Unknown;
    }
    PieceBound::Value {
        upper: round_up(enclosed.mag() / root),
        lower: m.v.mig() / root,
        crosses: false,
    }
}

/// A circle edge about a cone's axis ([`coaxial_circle`]): the distance `rho` of its
/// points from the axis and their height `h` along it over the cone's origin, the same at
/// every point, each enclosed with the rounding of the point it is read from and of the
/// proof that the edge holds it.
#[derive(Debug, Clone, Copy)]
struct Coaxial {
    rho: Ivl,
    h: Ivl,
}

/// `x` widened by `slack` on both sides.
fn widened(x: Ivl, slack: f64) -> Ivl {
    x + Ivl::new(-slack, slack)
}

/// The edge `e` as a circle about the axis of the cone (or cylinder) `quadric`
/// ([`Coaxial`]): an elliptic edge whose curve is proved on the cylinder of radius `ρ₀`
/// about the axis through its start and on the plane across the axis there, at height `h₀`
/// ([`implicit::curve_distance_bound`], which accepts it where [`implicit::curve_lies_on`]
/// does), so that every point of it is as far from the axis and as high along it as the
/// start, to what that proof allows. The proof accepts each Bernstein coefficient of the
/// equation within its rounding, not zero, so a point may lie off the plane by `dh` and off
/// the cylinder by `dr`, radially at its height, both from [`implicit::curve_distance_bound`]
/// (the coefficients' rounding over the least weight, and the Bézier decomposition's);
/// with `|a|² = 1 + δ` for the stored axis `a` the cylinder's radius at height `s` is
/// `√(ρ₀² + δ s²)` ([`implicit::distance_bound`]). So every point's height is in
/// `h₀ ± dh` and its distance from the axis in `√(ρ₀² + δ s²) ± dr`, `s` over those heights,
/// each widened by the rounding of a height over the axis as a unit normal
/// ([`height_rounding`]) at the start's distance from the cone's origin. `None` for any
/// other edge or quadric, a start on the axis, or a curve not proved on both.
fn coaxial_circle(
    b: &Brep,
    e: crate::topology::EdgeId,
    quadric: &Implicit,
) -> Result<Option<Coaxial>> {
    let Implicit::Cone { origin, axis, .. } = *quadric else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let CurveKind::Ellipse(circle) = curve.kind() else {
        return Ok(None);
    };
    let Some(cn) = edge_nurbs(b, e)? else {
        return Ok(None);
    };
    let start = edge::interval(b, e)?.min();
    let Some((p, _)) = point_and_tangent(&cn, Ivl::from(start))? else {
        return Ok(None);
    };
    let a = Dv::constant(axis);
    let v = p.sub(Dv::constant(origin));
    let h = v.dot(a);
    let pv = v.sub(a.scale(h));
    let size = round_up(sqrt(v.dot(v).v.hi.max(0.0)));
    let (rho0, h0) = (pv.dot(pv).sqrt().v.mid(), h.v.mid());
    if !(rho0 > 0.0 && rho0.is_finite() && h0.is_finite()) {
        return Ok(None);
    }
    let across = Implicit::Plane {
        origin: origin + axis * h0,
        normal: axis,
    };
    let around = Implicit::Cone {
        origin,
        axis,
        radius: rho0,
        tan_angle: 0.0,
    };
    // `norm_defect` is `−δ`
    let Some(defect) = quadric::norm_defect(axis) else {
        return Ok(None);
    };
    let base = circle.base();
    let off = |a: &Implicit, delta: [f64; 2]| {
        implicit::curve_distance_bound(base, a, delta)
            .ok()
            .flatten()
    };
    let (Some(dh), Some(dr)) = (
        off(&across, [0.0, 0.0]),
        off(&around, [-defect.hi, -defect.lo]),
    ) else {
        return Ok(None);
    };
    let slack = round_up(height_rounding() * size) + f64::from_bits(1);
    let h = widened(Ivl::from(h0), round_up(dh + slack));
    let delta = Ivl::new(-defect.hi, -defect.lo);
    let radius = (Ivl::from(rho0).square() + delta * h.square()).sqrt();
    let rho = widened(radius, round_up(dr + slack));
    Ok((rho.lo > 0.0 && rho.is_finite() && h.is_finite()).then_some(Coaxial { rho, h }))
}

/// [`quadric_distance_piece`] of every piece of a circle about the cone's axis: its
/// `ρ − (r + t h)`, scaled by `1 / √(1 + t²)`, is the same all round.
fn coaxial_shift(circle: Coaxial, quadric: &Implicit) -> PieceBound {
    let Implicit::Cone {
        radius, tan_angle, ..
    } = *quadric
    else {
        return PieceBound::Unknown;
    };
    let g = circle.rho - (Ivl::from(radius) + Ivl::from(tan_angle) * circle.h);
    let root = Ivl::from(1.0 + tan_angle * tan_angle).sqrt().lo;
    if !(g.is_finite() && root > 0.0) {
        return PieceBound::Unknown;
    }
    PieceBound::Value {
        upper: round_up(g.mag() / root),
        lower: g.mig() / root,
        crosses: false,
    }
}

/// [`plane_quadric_piece`] of every piece of a circle about the cone's axis, beside a plane
/// across that axis (its normal's cross product with the axis zero). The circle's normal
/// section is the plane through the axis, where the plane's trace is the radial line at
/// the plane's height `hp` and the cone's section the lines at `±ρc` from the axis,
/// `ρc = r + t hp`: for `ρc > 0` both roots are on the nappe, the nearest
/// `√((hp − h)² + (ρc − ρ)²)` from the circle, the same all round, and the two cross.
/// `Unknown` (left to the pieces) for any other plane, or the plane at or past the apex.
fn coaxial_plane_meeting(circle: Coaxial, plane: Tangent, quadric: &Implicit) -> PieceBound {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *quadric
    else {
        return PieceBound::Unknown;
    };
    let tilt = plane.normal.cross(axis);
    if tilt.x != 0.0 || tilt.y != 0.0 || tilt.z != 0.0 {
        return PieceBound::Unknown;
    }
    let v = Dv::constant(plane.point).sub(Dv::constant(origin));
    let size = round_up(sqrt(v.dot(v).v.hi.max(0.0)));
    let slack = round_up(height_rounding() * size) + f64::from_bits(1);
    let hp = widened(v.dot(Dv::constant(axis)).v, slack);
    let across = Ivl::from(radius) + Ivl::from(tan_angle) * hp;
    if !(across.lo > 0.0 && across.is_finite() && hp.is_finite()) {
        return PieceBound::Unknown;
    }
    let d2 = (hp - circle.h).square() + (across - circle.rho).square();
    PieceBound::Value {
        upper: round_up(sqrt(d2.hi.max(0.0))),
        lower: sqrt(d2.lo.max(0.0)),
        crosses: true,
    }
}

/// The bound over a piece of an edge beside two surfaces turned about one line, where they
/// meet on `circle` ([`net::Net::meeting_circle`]): the distance of the edge's point from
/// that circle, `√((h − h*)² + (ρ − ρ*)²)` for its height `h` along the axis and distance
/// `ρ` from it, its square enclosed by its mean-value form over the piece.
fn coaxial_net_piece(over: Dv, mid: Dv, dt: Ivl, circle: &net::MeetingCircle) -> PieceBound {
    let still = |v: Ivl| Di {
        v,
        d: Ivl::from(0.0),
    };
    let square = |x: Dv| {
        let a = Dv::constant(circle.axis);
        let v = x.sub(Dv::constant(circle.origin));
        let h = v.dot(a);
        let radial = v.sub(a.scale(h));
        let up = h - still(circle.h);
        let out = radial.dot(radial).sqrt() - still(circle.rho);
        up * up + out * out
    };
    let at = square(mid);
    let enclosed = mean_value(square(over), at, dt);
    if !enclosed.hi.is_finite() {
        return PieceBound::Unknown;
    }
    PieceBound::Value {
        upper: round_up(sqrt(enclosed.hi.max(0.0))),
        lower: sqrt(at.v.lo.max(0.0)),
        crosses: false,
    }
}

/// The most halvings of an edge's parameter interval in [`edge_interval_maximum`].
const MAX_INTERVAL_HALVINGS: usize = 40;

/// The most parameter intervals of one edge [`edge_interval_maximum`] looks at.
const MAX_INTERVALS: usize = 1 << 14;

/// The edge's curve as NURBS data for [`curve_derivs_over`]: a B-spline, line or conic;
/// `None` for any other kind or one whose data do not agree (or a weight not positive).
fn edge_nurbs(b: &Brep, e: crate::topology::EdgeId) -> Result<Option<NurbsCurve>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let line;
    let base = match curve.kind() {
        CurveKind::BSpline(c) => c,
        CurveKind::Ellipse(c) => c.base(),
        CurveKind::Parabola(c) => c.base(),
        CurveKind::Hyperbola(c) => c.base(),
        CurveKind::Line(c) => {
            line = c.base_with_nurb()?;
            &*line
        }
        _ => return Ok(None),
    };
    match NurbsCurve::of(base) {
        Ok(n) => Ok(Some(n)),
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(None),
    }
}

/// The edge point and tangent over the parameters `s`, each with its rate (from the
/// curve's derivatives to order 2 enclosed over `s`, [`curve_derivs_over`], about a point
/// near `s`, [`curve_derivs_over_about`]); `None` where no piece of the curve covers `s`.
///
/// Over a range the derivatives are enclosed about the curve's point at its middle, which
/// is added back to the point: a rational edge's enclosures are of the size of the edge
/// near `s`, not of its distance from the origin, which the quotient's weight terms
/// would otherwise carry into every derivative.
fn point_and_tangent(cn: &NurbsCurve, s: Ivl) -> Result<Option<(Dv, Dv)>> {
    let enclosed = |found: Result<Vec<V3<Ivl>>>| match found {
        Ok(d) => Ok(Some(d)),
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(None),
    };
    // at a single parameter the enclosures are the rounding's only
    if s.lo >= s.hi {
        let Some(ders) = enclosed(curve_derivs_over(cn, s, 2, None))? else {
            return Ok(None);
        };
        let (Some(&d0), Some(&d1), Some(&d2)) = (ders.first(), ders.get(1), ders.get(2)) else {
            return Ok(None);
        };
        return Ok(Some((Dv::of(d0, d1), Dv::of(d1, d2))));
    }
    let Some(middle) = enclosed(curve_derivs_over(cn, Ivl::from(s.mid()), 0, None))? else {
        return Ok(None);
    };
    let Some(c) = middle.first().map(|p| [p.x.mid(), p.y.mid(), p.z.mid()]) else {
        return Ok(None);
    };
    if !c.iter().all(|x| x.is_finite()) {
        return Ok(None);
    }
    let Some(ders) = enclosed(curve_derivs_over_about(cn, s, 2, None, c))? else {
        return Ok(None);
    };
    let [cx, cy, cz] = c;
    let (Some(&moved), Some(&d1), Some(&d2)) = (ders.first(), ders.get(1), ders.get(2)) else {
        return Ok(None);
    };
    let d0 = V3 {
        x: moved.x + Ivl::from(cx),
        y: moved.y + Ivl::from(cy),
        z: moved.z + Ivl::from(cz),
    };
    Ok(Some((Dv::of(d0, d1), Dv::of(d1, d2))))
}

/// What an edge's bound in [`local_extension_reach`] is of: a moved face's surface's distance
/// from the edge (the shift), or how far past the edge its two new surfaces meet
/// (the reach), by the faces whose surfaces they are, the pair in id order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EdgeQuantity {
    Shift(Option<FaceId>),
    Meeting(Option<FaceId>, Option<FaceId>),
}

/// A bound [`edge_interval_maximum`] found, with what it was found on, as bits
/// ([`bound_inputs`]).
#[derive(Debug, Clone)]
struct EdgeBound {
    on: Vec<u64>,
    bound: Option<(f64, bool, bool)>,
}

/// Everything an edge's bound is a function of besides the quantity, as bits: the edge's
/// interval, the tolerance, the curve's degree, knots and homogeneous control points (each
/// list after its length), and the bits of the surfaces the quantity is of ([`exact_bits`]).
/// Two asks with the same bits ask the same function of the same numbers.
fn bound_inputs(
    cn: &NurbsCurve,
    interval: crate::geom::extent1d::Extent1d,
    tolerance: f64,
    surfaces: &[u64],
) -> Vec<u64> {
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    let mut on = vec![
        interval.min().to_bits(),
        interval.max().to_bits(),
        tolerance.to_bits(),
        count(cn.p),
        count(cn.n),
        count(cn.u.len()),
    ];
    on.extend(cn.u.iter().map(|x| x.to_bits()));
    on.push(count(cn.pw.len()));
    on.extend(cn.pw.iter().map(|x| x.to_bits()));
    on.push(count(surfaces.len()));
    on.extend_from_slice(surfaces);
    on
}

/// The bits of a surface's exact class an edge's bound is of ([`EdgeBounds`]): a tag for
/// its kind, then its data; `None` for a class no edge's bound by pieces is of (a plane or a
/// torus as a quadric's [`Implicit`]), which is then bounded and not recorded.
fn exact_bits(c: &Exact) -> Option<Vec<u64>> {
    let v = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    let mut bits = Vec::new();
    match c {
        Exact::Plane(t) => {
            bits.push(0);
            bits.extend(v(t.point));
            bits.extend(v(t.normal));
            bits.extend(v(t.raw));
        }
        Exact::Quadric(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        }) => {
            bits.push(1);
            bits.extend(v(*origin));
            bits.extend(v(*axis));
            bits.extend([radius.to_bits(), tan_angle.to_bits()]);
        }
        Exact::Quadric(Implicit::Sphere { centre, radius }) => {
            bits.push(2);
            bits.extend(v(*centre));
            bits.push(radius.to_bits());
        }
        Exact::Net(n) => {
            bits.extend(n.bits());
        }
        Exact::Torus(Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        }) => {
            bits.push(4);
            bits.extend(v(*centre));
            bits.extend(v(*axis));
            bits.extend([major.to_bits(), minor.to_bits()]);
        }
        Exact::Quadric(Implicit::Plane { .. } | Implicit::Torus { .. }) | Exact::Torus(_) => {
            return None;
        }
    }
    Some(bits)
}

/// The edge bounds one local operation has found ([`local_extension_reach`]), by edge and
/// quantity: an edge is met from both its faces, and the second takes the first's bound
/// rather than bounding the edge again, the same function of the same curve, so the same
/// bits. Kept by the operation (the offset executive, from its local surfaces being set
/// until its relations are cleared), never across operations.
///
/// (not in the fork, solidcraft#18252) With them, the edges and vertices of the recesses the
/// move covers (`covered_recess`): a moved face's edges with such a recess, and their ends,
/// have no image, so they ask for no reach.
#[derive(Debug, Clone, Default)]
pub struct EdgeBounds {
    held: BTreeMap<(crate::topology::EdgeId, EdgeQuantity), EdgeBound>,
    covered_edges: BTreeSet<crate::topology::EdgeId>,
    covered_vertices: BTreeSet<crate::topology::VertexId>,
}

impl EdgeBounds {
    /// Forgets every bound and every covered edge and vertex.
    pub fn clear(&mut self) {
        self.held.clear();
        self.covered_edges.clear();
        self.covered_vertices.clear();
    }

    /// (solidcraft#18252) Notes `edges` and `vertices` as covered by the move: they have no
    /// image and ask for no reach.
    pub(super) fn cover(
        &mut self,
        edges: impl IntoIterator<Item = crate::topology::EdgeId>,
        vertices: impl IntoIterator<Item = crate::topology::VertexId>,
    ) {
        self.covered_edges.extend(edges);
        self.covered_vertices.extend(vertices);
    }

    /// Whether edge `e` is covered by the move ([`Self::cover`]).
    fn covers_edge(&self, e: crate::topology::EdgeId) -> bool {
        self.covered_edges.contains(&e)
    }

    /// Whether vertex `v` is covered by the move ([`Self::cover`]).
    fn covers_vertex(&self, v: crate::topology::VertexId) -> bool {
        self.covered_vertices.contains(&v)
    }
}

#[cfg(test)]
impl EdgeBounds {
    /// How many bounds are held.
    pub(super) fn held(&self) -> usize {
        self.held.len()
    }

    /// Holds a bound for edge `e` (its shift by no face, on no inputs).
    pub(super) fn hold(&mut self, e: crate::topology::EdgeId) {
        let bound = EdgeBound {
            on: Vec::new(),
            bound: None,
        };
        self.held.insert((e, EdgeQuantity::Shift(None)), bound);
    }
}

/// A piece of an edge's parameters `[t0, t1]` with a certified upper bound on it, ordered by
/// that bound (the most is taken first in [`edge_interval_maximum`]); `halvable` false
/// where a halving left a half undecided, so the piece keeps its own bound.
#[derive(Debug, Clone, Copy)]
struct Bounded {
    upper: f64,
    t0: f64,
    t1: f64,
    depth: usize,
    halvable: bool,
}

impl PartialEq for Bounded {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o).is_eq()
    }
}

impl Eq for Bounded {}

impl PartialOrd for Bounded {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Bounded {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.upper.total_cmp(&o.upper)
    }
}

/// The edge's parameter interval cut at the curve's knots, each piece at depth 0: one per
/// polynomial span, as the mean-value form needs the point and its tangent continuous on
/// each piece.
fn spans(cn: &NurbsCurve, interval: crate::geom::extent1d::Extent1d) -> Vec<(f64, f64, usize)> {
    let (lo, hi) = (interval.min(), interval.max());
    let mut cuts: Vec<f64> = cn.u.iter().copied().filter(|&k| lo < k && k < hi).collect();
    cuts.dedup();
    let mut ends = vec![lo];
    ends.extend(cuts);
    ends.push(hi);
    ends.windows(2)
        .filter_map(|w| match w {
            [a, c] if a < c => Some((*a, *c, 0)),
            _ => None,
        })
        .collect()
}

/// A certified upper bound on the largest value over edge `e` of what `f` bounds on each
/// piece of its parameters (given the point and tangent over the piece, at its middle, and
/// the piece about its middle), whether some piece is apart, and whether the surfaces cross
/// on every piece ([`PieceBound::Value`]'s `crosses`; none apart).
///
/// Every piece is decided first: an undecided one is halved until each piece is bounded or
/// apart, at most [`MAX_INTERVAL_HALVINGS`] times; an edge with a piece still undecided
/// there, or past [`MAX_INTERVALS`] pieces looked at, is `None`, as is one with no NURBS
/// curve. Then the bounded piece with the largest bound is halved while that bound exceeds
/// the largest middle value found (a value the quantity takes) by more than `tolerance`,
/// within the same caps; the answer is the largest bound left, which bounds every piece.
/// A halving that leaves a half undecided keeps the piece's own bound. Deciding first, the
/// caps are never spent tightening some pieces' bounds while another piece is still
/// undecided: taken depth first, an edge of several spans (a full circle's four) could
/// spend them on the spans taken first and leave a later one undecided, refusing the whole
/// edge, though every piece was bounded or apart within the caps. Taking the largest bound
/// first spends them where the answer is.
///
/// Each edge is met from both its faces, and the second asks for the same bound: `bounds`
/// holds what the local operation has found ([`EdgeBounds`]), and a bound is taken from it
/// for the same quantity `of` where everything it is a function of has the same bits
/// ([`bound_inputs`]: the curve, interval, tolerance, and `surfaces`, the bits of the
/// surfaces `f` is of). With no `surfaces` the edge is bounded and nothing recorded.
#[allow(clippy::too_many_arguments)] // kernel, edge, certificate and cache
fn edge_interval_maximum(
    k: &Kernel,
    b: &Brep,
    e: crate::topology::EdgeId,
    f: &dyn Fn((Dv, Dv), (Dv, Dv), Ivl) -> Result<PieceBound>,
    tolerance: f64,
    bounds: &mut EdgeBounds,
    of: EdgeQuantity,
    surfaces: Option<&[u64]>,
) -> Result<Option<(f64, bool, bool)>> {
    edge_interval_maximum_to(
        k,
        b,
        e,
        f,
        tolerance,
        Slack::Tolerance,
        bounds,
        of,
        surfaces,
    )
}

/// How near the largest bound found must come to the largest value attained before the
/// halving in [`interval_maximum`] stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slack {
    /// Within the B-rep's tolerance.
    Tolerance,
    /// Within the value attained, or the tolerance where that is less: for a moved net's
    /// meeting, whose bound is only the length its surfaces are extended by. A moved net's
    /// move beside the edge is the reach itself (its meetings lie on it), and the margin
    /// the executive extends by is the reach and that move together, so a bound within the
    /// move of the reach at most doubles an extension that is already at least twice the
    /// reach; a longer extension still holds every meeting, and the meetings are found by
    /// the intersection, not placed by the bound. Halving on to the tolerance would only
    /// tighten a length nothing measures, and on a helical edge, whose reach is the same
    /// all along it, it halves every piece down to [`MAX_INTERVALS`].
    Attained,
    /// Within a sixteenth of the value attained, or the tolerance where that is more: for a
    /// moved torus's move, its meeting with a plane, and any torus's meeting with a curved
    /// surface beside it, proved piece by piece on its quartic; and for a quadric moved
    /// beside a kept net, its move there and their meeting. Those bounds too are only
    /// lengths to extend by, and a ring's edge is as far from its moved surfaces all along
    /// it, as a spring's edge is from its moved wall, so halving on to the tolerance halves
    /// every piece down to [`MAX_INTERVALS`] as well.
    Part,
}

/// [`edge_interval_maximum`] halving to `slack`.
#[allow(clippy::too_many_arguments)] // the edge, the bound, its slack and its record
fn edge_interval_maximum_to(
    k: &Kernel,
    b: &Brep,
    e: crate::topology::EdgeId,
    f: &dyn Fn((Dv, Dv), (Dv, Dv), Ivl) -> Result<PieceBound>,
    tolerance: f64,
    slack: Slack,
    bounds: &mut EdgeBounds,
    of: EdgeQuantity,
    surfaces: Option<&[u64]>,
) -> Result<Option<(f64, bool, bool)>> {
    let Some(cn) = edge_nurbs(b, e)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let Some(surfaces) = surfaces else {
        return interval_maximum(k, &cn, interval, f, tolerance, slack);
    };
    let mut on = bound_inputs(&cn, interval, tolerance, surfaces);
    on.push(match slack {
        Slack::Tolerance => 0,
        Slack::Attained => 1,
        Slack::Part => 2,
    });
    if let Some(found) = bounds.held.get(&(e, of)) {
        if found.on == on {
            return Ok(found.bound);
        }
    }
    let bound = interval_maximum(k, &cn, interval, f, tolerance, slack)?;
    bounds.held.insert((e, of), EdgeBound { on, bound });
    Ok(bound)
}

/// [`edge_interval_maximum`]'s bound over `interval` of the curve `cn`.
fn interval_maximum(
    k: &Kernel,
    cn: &NurbsCurve,
    interval: crate::geom::extent1d::Extent1d,
    f: &dyn Fn((Dv, Dv), (Dv, Dv), Ivl) -> Result<PieceBound>,
    tolerance: f64,
    slack: Slack,
) -> Result<Option<(f64, bool, bool)>> {
    let mut undecided = spans(cn, interval);
    // the bound on a piece; a bound that is not finite bounds nothing
    let bound_of = |t0: f64, t1: f64| -> Result<PieceBound> {
        k.check_cancelled(LOCAL_OP)?;
        let tm = 0.5 * (t0 + t1);
        let over = point_and_tangent(cn, Ivl::new(t0, t1))?;
        let mid = point_and_tangent(cn, Ivl::from(tm))?;
        Ok(match (over, mid) {
            (Some(over), Some(mid)) => match f(over, mid, Ivl::checked(t0 - tm, t1 - tm))? {
                PieceBound::Value { upper, .. } if !upper.is_finite() => PieceBound::Unknown,
                bound => bound,
            },
            _ => PieceBound::Unknown,
        })
    };
    let halves = |t0: f64, t1: f64, depth: usize| {
        let tm = 0.5 * (t0 + t1);
        (depth < MAX_INTERVAL_HALVINGS && t0 < tm && tm < t1).then_some(tm)
    };
    let (mut best, mut apart, mut seen) = (0.0_f64, false, 0_usize);
    let mut crosses = true;
    let mut bounded: std::collections::BinaryHeap<Bounded> = std::collections::BinaryHeap::new();
    // every piece decided: bounded or apart
    while let Some((t0, t1, depth)) = undecided.pop() {
        seen += 1;
        match bound_of(t0, t1)? {
            PieceBound::Apart => apart = true,
            PieceBound::Value {
                upper,
                lower,
                crosses: c,
            } => {
                crosses &= c;
                best = best.max(lower);
                bounded.push(Bounded {
                    upper,
                    t0,
                    t1,
                    depth,
                    halvable: true,
                });
            }
            PieceBound::Unknown => {
                let tm =
                    halves(t0, t1, depth).filter(|_| seen + undecided.len() + 2 <= MAX_INTERVALS);
                let Some(tm) = tm else {
                    return Ok(None);
                };
                undecided.push((t0, tm, depth + 1));
                undecided.push((tm, t1, depth + 1));
            }
        }
    }
    // the largest bound tightened: it bounds every piece left
    while let Some(top) = bounded.pop() {
        let tm = halves(top.t0, top.t1, top.depth).filter(|_| seen + 2 <= MAX_INTERVALS);
        let within = match slack {
            Slack::Tolerance => tolerance,
            Slack::Attained => tolerance.max(best),
            Slack::Part => tolerance.max(best / 16.0),
        };
        let Some(tm) = tm.filter(|_| top.halvable && top.upper > best + within) else {
            return Ok(Some((top.upper, apart, crosses && !apart)));
        };
        seen += 2;
        let mut parts = Vec::with_capacity(2);
        let mut decided = true;
        for (t0, t1) in [(top.t0, tm), (tm, top.t1)] {
            match bound_of(t0, t1)? {
                PieceBound::Apart => apart = true,
                PieceBound::Value { upper, lower, .. } => {
                    best = best.max(lower);
                    parts.push(Bounded {
                        upper,
                        t0,
                        t1,
                        depth: top.depth + 1,
                        halvable: true,
                    });
                }
                PieceBound::Unknown => decided = false,
            }
        }
        if decided {
            bounded.extend(parts);
        } else {
            bounded.push(Bounded {
                halvable: false,
                ..top
            });
        }
    }
    // every piece apart
    Ok(Some((0.0, apart, false)))
}

/// How the line where two planes meet passes a quadric at a corner
/// ([`corner_with_quadric`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum CornerMeeting {
    /// A certified upper bound on the distance from the vertex of the meeting nearest it.
    Within(f64),
    /// No meeting near: the planes parallel, or their line apart from the quadric.
    Nowhere,
    /// Nothing is bounded: the meeting is not decided on the enclosures.
    Uncertified,
}

impl CornerMeeting {
    /// The meeting at the vertex of two ways the same surfaces may meet (two radical planes,
    /// [`quadric::Radical::planes`]), either of which may be the one built: the larger of
    /// two bounds, the one where the other plane meets nowhere near, nowhere where neither
    /// does, and not decided where either is not.
    fn either(self, other: Self) -> Self {
        match (self, other) {
            (Self::Within(a), Self::Within(b)) => Self::Within(a.max(b)),
            (Self::Uncertified, _) | (_, Self::Uncertified) => Self::Uncertified,
            (Self::Within(a), Self::Nowhere) | (Self::Nowhere, Self::Within(a)) => Self::Within(a),
            (Self::Nowhere, Self::Nowhere) => Self::Nowhere,
        }
    }
}

/// How the line where the planes `a` and `b` meet passes the quadric `q` (the corner of the
/// three surfaces, [`plan_of`]), from the vertex `p`: within a certified distance of it at
/// the meeting nearest it, nowhere near, or not decided ([`CornerMeeting`]).
fn corner_with_quadric(
    p: Vec3,
    a: Tangent,
    b: Tangent,
    (q, rises): (&Implicit, Option<bool>),
    tangent_sine: f64,
    tolerance: f64,
) -> CornerMeeting {
    let line = planes_line(p, a, b, tangent_sine).map(|line| line.rising(rises));
    line_with_quadric(line, q, tolerance)
}

/// A plane parallel to the cylinder axis can touch it along a whole ruling.
/// Its normal must be exactly perpendicular, even for a very small tilt.
fn tangent_ruling(p: Vec3, plane: Tangent, q: &Implicit, tolerance: f64) -> Option<Trace> {
    use crate::geom::expansion;
    let Implicit::Cone { origin, axis, .. } = *q else {
        return None;
    };
    if !expansion::is_zero(&expansion::dot(axis, plane.raw)?) {
        return None;
    }
    let n = Dv::constant(plane.raw);
    let h = Dv::constant(plane.point).sub(Dv::constant(origin)).dot(n);
    ruling_in_plane(p, q, (n, h), tolerance)
}

/// The common ruling of two cylinders, enclosed first on the bare radical
/// plane and, for axes differing within rounding, widened at the meeting.
struct CylinderRuling {
    radical: quadric::Radical,
    line: Trace,
}

impl CylinderRuling {
    /// Use the exactly unit axis for the radical plane, so its normal is
    /// perpendicular to that axis. Check the actual circle separation too:
    /// a plane between disjoint circles can be close to just one of them.
    fn of(p: Vec3, a: &Implicit, b: &Implicit, tolerance: f64) -> Option<Self> {
        let cylinder = |q: &Implicit| match *q {
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle: 0.0,
            } if radius > 0.0 => Some((origin, axis, radius)),
            _ => None,
        };
        let (oa, axis, ra) = cylinder(a)?;
        let (ob, _, rb) = cylinder(b)?;
        let (first, second, origin) = if quadric::norm_defect(axis)?.mag() == 0.0 {
            (a, b, oa)
        } else {
            (b, a, ob)
        };
        let radical = quadric::Radical::of(first, second)?;
        let (n, h) = radical.over(Dv::constant(origin));
        let distance = n.dot(n).v.sqrt();
        let (r, s) = (Ivl::from(ra), Ivl::from(rb));
        let gap = (distance - (r + s))
            .hi
            .max((Ivl::from((r - s).mag()) - distance).hi);
        if gap > tolerance {
            return None;
        }
        let line = ruling_in_plane(p, radical.quadric(), (n, h), tolerance)?;
        Some(Self { radical, line })
    }

    /// As in [`corner_with_cylinders`], a skewed plane holds the crossing
    /// only within the ball for which its height allowance was computed.
    fn meet(
        &self,
        p: Vec3,
        tolerance: f64,
        intersect: impl Fn(Trace) -> Result<CornerMeeting>,
    ) -> Result<CornerMeeting> {
        let bare = intersect(self.line)?;
        if !self.radical.is_skewed() {
            return Ok(bare);
        }
        let CornerMeeting::Within(upper) = bare else {
            return Ok(CornerMeeting::Uncertified);
        };
        let reach = 2.0 * upper + tolerance;
        let Some(half) = self.radical.allowance(Dv::constant(p), reach) else {
            return Ok(CornerMeeting::Uncertified);
        };
        let q = self.radical.quadric();
        let Implicit::Cone { origin, .. } = *q else {
            return Ok(CornerMeeting::Uncertified);
        };
        let plane = self.radical.widened(Dv::constant(origin), half);
        let Some(line) = ruling_in_plane(p, q, plane, tolerance) else {
            return Ok(CornerMeeting::Uncertified);
        };
        Ok(match intersect(line)? {
            CornerMeeting::Within(upper) if upper <= reach => CornerMeeting::Within(upper),
            _ => CornerMeeting::Uncertified,
        })
    }
}

/// For a unit axis a perpendicular to n, the radial vector v in the plane
/// n·v = h satisfies ((n × a)·v)² = r² |n|² − h². Independently rounded
/// offsets can put the plane just outside or just inside the cylinder.
/// Within the operation tolerance take the foot for a miss ([`Plan::Touch`])
/// and enclose both rulings for a cut ([`Plan::Cover`]). Intersecting this
/// line with the third surface avoids a singular three-surface Jacobian.
fn ruling_in_plane(
    p: Vec3,
    cylinder: &Implicit,
    (n, h): (Dv, Di),
    tolerance: f64,
) -> Option<Trace> {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle: 0.0,
    } = *cylinder
    else {
        return None;
    };
    let defect = quadric::norm_defect(axis)?;
    if radius <= 0.0 || defect.lo != 0.0 || defect.hi != 0.0 {
        return None;
    }
    let nn = n.dot(n).v;
    let r = Ivl::from(radius);
    let spread = r * r * nn - h.v * h.v;
    if !spread.is_finite() || nn.lo <= 0.0 {
        return None;
    }
    let gap = Ivl::new(h.v.mig(), h.v.mag()) / nn.sqrt() - r;
    if !gap.is_finite() || (spread.mig() > 0.0 && gap.mag() > tolerance) {
        return None;
    }
    let width = if spread.hi < 0.0 {
        0.0
    } else {
        spread.sqrt().hi
    };
    let shift = Di {
        v: Ivl::new(-width, width),
        d: Ivl::from(0.0),
    };
    let m = n.cross(Dv::constant(axis));
    let pv = Dv::constant(p);
    let op = Dv::constant(origin).sub(pv);
    line_of(pv, (n, op.dot(n) + h), (m, op.dot(m) + shift), None)
}

/// Where the plane `a` and two cylinders on one axis direction, `q` and another (or a
/// cylinder `q` and a cone on its axis line, or equal-absolute-slope cones), meet at a
/// corner, from the vertex `p`: where
/// the line of `a` and their radical plane `radical` meets `q` ([`quadric::Radical`],
/// [`corner_with_quadric`]). The radical plane is no face,
/// so a plane a small angle off it still meets it on a line, however far from the vertex
/// (the tangency tolerance does not apply); a line not established on the enclosures (the
/// two planes' determinant not certified apart from zero) is not decided, never nowhere.
/// A skewed plane ([`quadric::Radical::is_skewed`]) is widened as [`radical_plane_piece`]
/// widens it, its meeting kept only within that reach, and nowhere is not decided for it
/// ([`corner_missed_near`] proves it within a ball).
#[cfg(test)]
fn corner_with_cylinders(
    p: Vec3,
    a: Tangent,
    radical: &quadric::Radical,
    q: &Implicit,
    tolerance: f64,
) -> CornerMeeting {
    corner_with_cylinders_rising(p, a, radical, (q, None), tolerance)
}

/// [`corner_with_cylinders`], its meeting one where `q` crosses the line of the two planes as
/// `rises` says ([`Trace::rises`]).
fn corner_with_cylinders_rising(
    p: Vec3,
    a: Tangent,
    radical: &quadric::Radical,
    (q, rises): (&Implicit, Option<bool>),
    tolerance: f64,
) -> CornerMeeting {
    let pv = Dv::constant(p);
    let na = Dv::constant(a.raw);
    let ha = Dv::constant(a.point).sub(pv).dot(na);
    let meeting = |half: f64| match line_of(pv, (na, ha), radical.widened(pv, half), None) {
        Some(line) => line_with_quadric(Some(line.rising(rises)), q, tolerance),
        None => CornerMeeting::Uncertified,
    };
    let bare = meeting(0.0);
    if !radical.is_skewed() {
        return bare;
    }
    let CornerMeeting::Within(upper) = bare else {
        return CornerMeeting::Uncertified;
    };
    let reach = 2.0 * upper + tolerance;
    let Some(half) = radical.allowance(pv, reach) else {
        return CornerMeeting::Uncertified;
    };
    match meeting(half) {
        CornerMeeting::Within(upper) if upper <= reach => CornerMeeting::Within(upper),
        _ => CornerMeeting::Uncertified,
    }
}

/// (solidcraft#29697) The ball about the vertex `p` in which the plane `a` and the two quadrics
/// of a skewed radical plane ([`quadric::Radical::is_skewed`]) are proved to share no point:
/// a hole's wall that stops short of a shelled part's side, whose stored axis is a rounding
/// off the hole's. [`corner_with_cylinders`] cannot say so, since the allowance grows with the
/// distance from `p`; the ball says how far it was counted. `None` for a plane that is not
/// skewed, or where nothing is proved.
///
/// The line of `a` and the bare radical plane passes `q` by `gap` beyond the tolerance.
/// Raising the radical plane by `d` moves that line within `a`, across itself, by
/// `d |n_a| / |n_a × n|`, and the distance from `q` changes by no more, so half of `gap`
/// leaves the height `room = gap |n_a × n| / (2 |n_a|)`. The allowance is quadratic in the
/// distance with no negative coefficient, so where `reach` spends `spent` of it,
/// `reach √(room / spent)` spends at most `room` (for `spent ≤ room`). This only picks the
/// radius: the proof is the last step, the line with the plane widened for the whole ball
/// still apart from `q`.
fn corner_missed_near(
    p: Vec3,
    a: Tangent,
    radical: &quadric::Radical,
    q: &Implicit,
    tolerance: f64,
) -> Option<Horizon> {
    if !radical.is_skewed() {
        return None;
    }
    let pv = Dv::constant(p);
    let na = Dv::constant(a.raw);
    let ha = Dv::constant(a.point).sub(pv).dot(na);
    let (n, h) = radical.over(pv);
    let line = line_of(pv, (na, ha), (n, h), None)?;
    let along = along_line(q, &line)?;
    if !along.a.excludes_zero() {
        return None;
    }
    // the line's point nearest the quadric's axis
    let nearest = (Di::constant(0.0) - along.b) / (Di::constant(2.0) * along.a);
    let gap = quadric_gap(q, line.x0.add(line.u.scale(nearest))) - Ivl::from(tolerance);
    let cross = na.cross(n);
    let lean = cross.dot(cross).v.sqrt() / na.dot(na).v.sqrt();
    let room = (Ivl::from(gap.lo) * lean * Ivl::from(0.5)).lo;
    let reach = round_up(sqrt(line.foot2.v.hi.max(0.0))) + tolerance;
    let spent = radical.allowance(pv, reach)?;
    if !(room > 0.0 && spent > 0.0) {
        return None;
    }
    let radius = reach * sqrt(room / spent);
    let half = radical.allowance(pv, radius)?;
    let widened = line_of(pv, (na, ha), radical.widened(pv, half), None)?;
    (line_with_quadric(Some(widened), q, tolerance) == CornerMeeting::Nowhere)
        .then_some(Horizon { pivot: p, radius })
}

/// [`corner_with_quadric`] on the line where two planes meet near the vertex, `None` where
/// they meet in no line near it.
fn line_with_quadric(line: Option<Trace>, q: &Implicit, tolerance: f64) -> CornerMeeting {
    let Some(line) = line else {
        return CornerMeeting::Nowhere;
    };
    let Some(along) = along_line(q, &line) else {
        return CornerMeeting::Uncertified;
    };
    let plan = plan_of(&line, &along, q, tolerance);
    if plan == Plan::Apart {
        return CornerMeeting::Nowhere;
    }
    let upper = planned(&plan, &line, &along)
        .and_then(|found| found.iter().map(|g| g.v.hi).reduce(f64::min))
        .filter(|upper| upper.is_finite());
    match upper {
        Some(upper) => CornerMeeting::Within(round_up(sqrt(upper.max(0.0)))),
        None => CornerMeeting::Uncertified,
    }
}

/// The line a straight edge's curve runs on, from its first control point `a` to its last
/// `b`, with `dev`, a certified upper bound on how far the curve lies from that line.
#[derive(Debug, Clone, Copy)]
struct StraightEdge {
    a: Vec3,
    b: Vec3,
    dev: f64,
}

/// The edges at `vertex` between the faces `f` and `g` (one use on each) whose curves are
/// straight: every control point of the curve's Bézier pieces within the B-rep's
/// `tolerance` of the line through the first and the last ([`StraightEdge`]). The curve
/// lies in its pieces' hulls, so within the largest of those distances, each raised by its
/// point's error and the rounding of the cross product, of the line.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the Bézier extraction.
fn straight_edges_between(
    b: &Brep,
    vertex: crate::topology::VertexId,
    f: FaceId,
    g: FaceId,
    tolerance: f64,
) -> Result<Vec<StraightEdge>> {
    let mut found = Vec::new();
    for e in vertex_edges_between(b, vertex, f, g)? {
        let Some(pieces) = edge_pieces(b, e)? else {
            continue;
        };
        // every piece's control points, or none where a weight is not certified positive
        let Some(points) = pieces.iter().map(euclidean).collect::<Option<Vec<_>>>() else {
            continue;
        };
        let points: Vec<(Vec3, f64)> = points.into_iter().flatten().collect();
        let (Some(&(a, _)), Some(&(z, _))) = (points.first(), points.last()) else {
            continue;
        };
        let d = z - a;
        let length = d.length();
        if !certified::above(length, 0.0) {
            continue;
        }
        let mut dev = 0.0_f64;
        for &(c, err) in &points {
            let v = c - a;
            let off = v.cross(d).length() / length;
            let rounding = certified::gamma(8) * (v.length() + off);
            dev = dev.max(off + rounding + err);
        }
        let dev = round_up(dev);
        if dev <= tolerance {
            found.push(StraightEdge { a, b: z, dev });
        }
    }
    Ok(found)
}

/// Edges shared by the two faces at this vertex, each once in vertex-use order.
fn vertex_edges_between(
    b: &Brep,
    vertex: crate::topology::VertexId,
    f: FaceId,
    g: FaceId,
) -> Result<Vec<crate::topology::EdgeId>> {
    use crate::topology::{vertex as vx, vertexuse as vu};
    let mut seen: Vec<crate::topology::EdgeId> = Vec::new();
    let mut found = Vec::new();
    for use_ in vx::vertexuses(b, vertex)? {
        if !vu::is_edge_vertexuse(b, use_)? {
            continue;
        }
        let Some(edgeuse) = vu::edgeuse(b, use_)? else {
            continue;
        };
        let Some(e) = eu::edge(b, edgeuse)? else {
            continue;
        };
        if seen.contains(&e) {
            continue;
        }
        seen.push(e);
        let this = eu::face(b, edgeuse)?;
        let across = match eu::radial(b, edgeuse)? {
            Some(r) if r != edgeuse => eu::face(b, r)?,
            _ => None,
        };
        let between = matches!((this, across), (Some(x), Some(y))
            if (x == f && y == g) || (x == g && y == f));
        if between {
            found.push(e);
        }
    }
    Ok(found)
}

/// A kept spline and quadric with a common rail. Lift the net's own UV trim to its
/// boundary row and prove that row on the quadric to rounding. Bound a crossing of
/// the moved plane inside the trim.
fn kept_rail_corner(
    k: &Kernel,
    b: &Brep,
    at: &Corner,
    p: Vec3,
    (quadric, face, net): (FaceId, FaceId, &net::Net),
    plane: Tangent,
    support: &Implicit,
) -> Result<Option<f64>> {
    k.check_cancelled(LOCAL_OP)?;
    let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
        return Ok(None);
    };
    let Some(form) = as_b_spline(k, surface)? else {
        return Ok(None);
    };
    if !net.keeps_trim_parameters(&form) {
        return Ok(None);
    }
    let mut nearest = None;
    for e in vertex_edges_between(b, at.vertex, quadric, face)? {
        k.check_cancelled(LOCAL_OP)?;
        for eu in edge::edgeuses(b, e, None, Some(EntityRef::Face(face)))? {
            k.check_cancelled(LOCAL_OP)?;
            let (Some(trim), _) = eu::uv_trim_curve(b, eu)? else {
                continue;
            };
            let Some((rail, interval)) = net.boundary_trim(trim)? else {
                continue;
            };
            let Some(nurb) = rail.gw_nurb() else {
                continue;
            };
            if !implicit::curve_lies_on(&rail, support)? {
                continue;
            }
            let Some(pieces) = curve_pieces(nurb, interval, Some((k, p)))? else {
                continue;
            };
            for piece in pieces {
                k.check_cancelled(LOCAL_OP)?;
                if let Some(reach) = rail_piece_crossing(piece, plane, p, support) {
                    nearest = Some(nearest.map_or(reach, |old: f64| old.min(reach)));
                }
            }
        }
    }
    Ok(nearest)
}

/// Opposite endpoint signs prove a point of the trimmed Bézier piece lies on the
/// moved plane. Keep a bracket by halving, and bound its distance by the convex hull.
fn rail_piece_crossing(
    mut piece: Piece,
    plane: Tangent,
    p: Vec3,
    support: &Implicit,
) -> Option<f64> {
    let normal = Dv::constant(plane.raw);
    let normal_length = normal.dot(normal).v.sqrt();
    let origin = Dv::constant(plane.point).sub(Dv::constant(p));
    let side = |&(point, error): &(Vec3, f64)| {
        let h = Dv::constant(point).sub(origin).dot(normal).v;
        let slack = (Ivl::from(error) * normal_length).hi;
        if h.lo > slack {
            Some(true)
        } else if h.hi < -slack {
            Some(false)
        } else {
            None
        }
    };
    let points = euclidean(&piece)?;
    let first = side(points.first()?)?;
    if side(points.last()?)? == first {
        return None;
    }
    let size = piece
        .cp
        .iter()
        .flatten()
        .map(|x| x.abs())
        .fold(0.0, f64::max);
    let split_rounding = certified::gamma(piece.cp.len().saturating_mul(3)) * size;
    for _ in 0..MAX_HALVINGS {
        let (left, right) = split_at(&piece.cp, 0.5);
        let err = round_up(piece.err + split_rounding);
        let left = Piece {
            cp: left,
            err,
            depth: piece.depth + 1,
        };
        let Some(middle) = euclidean(&left).and_then(|points| side(points.last()?)) else {
            break;
        };
        piece = if middle == first {
            Piece { cp: right, ..left }
        } else {
            left
        };
    }
    let points = euclidean(&piece)?;
    let bounds = points
        .iter()
        .map(|&(v, error)| {
            let slack = Ivl::checked(-error, error);
            [v.x, v.y, v.z].map(|x| Ivl::from(x) + slack)
        })
        .reduce(|[a, b, c], [d, e, f]| [a.hull(d), b.hull(e), c.hull(f)])?;
    // The implicit cone equation also contains the opposite nappe.
    let [x, y, z] = bounds;
    let bounds = [x + Ivl::from(p.x), y + Ivl::from(p.y), z + Ivl::from(p.z)];
    if !quadric::on_nappe(support, bounds) {
        return None;
    }
    let reach = points
        .into_iter()
        .map(|(point, error)| {
            round_up(net::length_bound([point.x, point.y, point.z].map(Ivl::from)) + error)
        })
        .reduce(f64::max)?;
    reach.is_finite().then_some(reach)
}

/// Where the line of a kept straight edge ([`StraightEdge`]) meets the plane `(o, ν)`,
/// from the vertex `p`: [`line_meets_plane`] on the line from the edge's first control
/// point along its unit direction (unit within rounding).
fn straight_edge_meets_plane(
    p: Vec3,
    line: StraightEdge,
    plane: Tangent,
    tangent_sine: f64,
) -> CornerMeeting {
    let a = Dv::constant(line.a);
    let d = Dv::constant(line.b).sub(a);
    let dd = d.dot(d);
    if !dd.excludes_zero() {
        return CornerMeeting::Uncertified;
    }
    let u = d.scale(Di::constant(1.0) / dd.sqrt());
    line_meets_plane(Dv::constant(p), a, u, line.dev, plane, tangent_sine)
}

/// Where the line `a + s u` meets the plane `(o, ν)`, from `p`: its point `M = x0 + τ u`
/// (`x0 = a + u (u·(p − a))`, the foot of `p` where `|u| = 1`, a point of the line in any
/// case; `τ = (o − x0)·ν / (u·ν)`) at `|M − p|`, enclosed as it is, so it holds whatever
/// `|u|` (the direction is unit only within rounding), raised by the curve's distance `dev`
/// from the line over the sine of their angle, `|u·ν| / (|u| |ν|)`; nowhere near where the
/// line is within `tangent_sine` of parallel to the plane (as two planes' line,
/// [`planes_line`]); not decided where the enclosures do not settle it.
fn line_meets_plane(
    pv: Dv,
    a: Dv,
    u: Dv,
    dev: f64,
    plane: Tangent,
    tangent_sine: f64,
) -> CornerMeeting {
    let x0 = a.add(u.scale(pv.sub(a).dot(u)));
    let nu = Dv::constant(plane.raw);
    let nn = nu.dot(nu).sqrt();
    let un = u.dot(nu);
    if !un.excludes_zero() || !nn.excludes_zero() {
        return CornerMeeting::Nowhere;
    }
    if un.v.mag() <= tangent_sine * nn.v.lo {
        return CornerMeeting::Nowhere;
    }
    let tau = Dv::constant(plane.point).sub(x0).dot(nu) / un;
    let to = x0.add(u.scale(tau)).sub(pv);
    let far = to.dot(to).v.hi.max(0.0);
    let slack = (Ivl::from(dev) * nn.v * u.dot(u).v.sqrt() / Ivl::from(un.v.mig())).hi;
    let reach = round_up(round_up(sqrt(far)) + slack);
    if reach.is_finite() {
        CornerMeeting::Within(reach)
    } else {
        CornerMeeting::Uncertified
    }
}

/// The corner of `three` surfaces at the vertex of `at`, faces `faces`, where two of them
/// are kept (not `is_moved`) and share a straight edge there ([`straight_edges_between`])
/// and the third's new surface is a plane: faces that keep their surfaces keep their edges,
/// so the three new surfaces meet on that edge's line, where it crosses the plane
/// ([`straight_edge_meets_plane`]), whether the two kept surfaces are one (a round drawn
/// as two faces, split along a ruling: their meeting with the plane is no one point) or
/// two that cross along the line. Each such edge is taken, the largest meeting kept;
/// nowhere near where every line runs past the plane. A pair whose third's new surface is
/// a quadric is left to the surfaces' classes' own constructions (a [`corner`]'s arms
/// below: [`parallel_quadrics`], [`quadric::Radical`] or [`quadric::meet`]), which decide
/// the same three surfaces' meeting without a plane's closed form. `None` means no kept
/// pair shares a straight edge with a plane third: a different construction decides the
/// corner. `Some(Uncertified)` means such an edge exists but its meeting is not certified.
///
/// # Errors
///
/// Those of [`straight_edges_between`].
fn kept_straight_edge_corner(
    b: &Brep,
    at: &Corner,
    p: Vec3,
    is_moved: &dyn Fn(Option<FaceId>) -> bool,
    faces: [Option<FaceId>; 3],
    three: [&Exact; 3],
) -> Result<Option<CornerMeeting>> {
    let mut reach: Option<f64> = None;
    let mut any = false;
    let [fa, fc, fd] = faces;
    let [a, c, d] = three;
    // each pair of the three, with the third
    for ((fx, _), (fy, _), (_, z)) in [
        ((fa, a), (fc, c), (fd, d)),
        ((fa, a), (fd, d), (fc, c)),
        ((fc, c), (fd, d), (fa, a)),
    ] {
        let (Some(fx), Some(fy)) = (fx, fy) else {
            continue;
        };
        // a moved face's edge moves with it
        if is_moved(Some(fx)) || is_moved(Some(fy)) {
            continue;
        }
        let lines = straight_edges_between(b, at.vertex, fx, fy, at.tolerance)?;
        if lines.is_empty() {
            continue;
        }
        // the third's new surface is not a plane: this closed form is the plane's; a
        // quadric third is decided by the surfaces' classes' own constructions (`corner`),
        // where this pair's straight edge does not take it
        let Exact::Plane(plane) = *z else {
            continue;
        };
        for line in lines {
            any = true;
            match straight_edge_meets_plane(p, line, plane, at.tangent_sine) {
                CornerMeeting::Within(r) => reach = Some(reach.map_or(r, |m| m.max(r))),
                CornerMeeting::Nowhere => {}
                CornerMeeting::Uncertified => return Ok(Some(CornerMeeting::Uncertified)),
            }
        }
    }
    Ok(match (any, reach) {
        (false, _) => None,
        (true, Some(r)) => Some(CornerMeeting::Within(r)),
        (true, None) => Some(CornerMeeting::Nowhere),
    })
}

/// How far past its face the surface of `faceuse` must be extended in a local operation
/// for the surfaces of its neighbours to meet its own ([`LocalReach::reach`]), how far the
/// surfaces moved there ([`LocalReach::shift`]), and the edges across which they never
/// meet ([`LocalReach::apart`]) (module docs of [`extension_reach`], with each face's
/// offset replaced by the surface it takes): the faces in `moved` take the surface given
/// with them, every other keeps its own (the copy given with it in `kept`, else the face's
/// surface). Where every surface stays, the reach and the move are zero. `None` for a face
/// with no neighbour (every edge a lamina edge or a seam).
///
/// # A certified bound
///
/// Each is a certified upper bound, found on exact geometry, on control points or in
/// rounded interval arithmetic, never at samples. Where a surface beside an edge moves, the
/// edge's two new surfaces must be of the classes [`exact_class`] names: two quadrics,
/// or a plane and another supported class. The new edge crosses the edge's normal section at each point `p` (the plane
/// through `p` across the edge's tangent: of the outward binormal and the face normal) where
/// the traces of the two new surfaces there meet, the meeting nearest `p`; the reach is the
/// largest distance from `p` of those meetings (a meeting farther than the nearest bounds
/// it too).
///
/// Two planes: how they meet is decided once for the edge from the planes ([`PlanePair`]):
///
/// - on a line `L`: the meeting of each edge point is its foot on `L`, and the reach is the
///   largest distance of an edge point from `L`;
/// - one plane: the largest distance of an edge point from it;
/// - apart (parallel, beyond the B-rep's tolerance): no extension of either makes them
///   meet; the edge adds nothing and is listed in [`LocalReach::apart`] (a step's wall
///   closes such a gap, or the edge's offset fails where it finds no meeting).
///
/// A distance to a plane or a line is convex, so over the edge it is largest at a control
/// point of the edge's Bézier pieces ([`edge_maximum`]).
///
/// A plane and a cylinder, cone or sphere: the plane's trace `x0 + τ u` meets the quadric's
/// where `A τ² + B τ + C = 0` ([`plane_trace`], [`along_line`]), exact at any angle between
/// the surfaces, so in both limits: across a tangent edge it gives the second-order
/// meeting (a round of radius `r` beside a plane moved `δ` into it is met `√(2 r δ)` from
/// the old edge, where tangent planes give nothing). The edge point, its tangent and their
/// rates are enclosed over pieces of the edge's parameters ([`curve_derivs_over`]), the
/// root's squared distance over each piece by its mean-value form ([`plane_quadric_piece`],
/// [`Plan`]), and the pieces halved to the B-rep's tolerance ([`edge_interval_maximum`]).
/// Pieces where the trace passes the quadric beyond the tolerance (a plane moved off a round,
/// which bends away from it) are apart: listed, adding nothing. Where the discriminant,
/// enclosed by its mean-value form, is positive on every piece and a root lies on the nappe
/// ([`Plan::Roots`]), the trace cuts the quadric in every section: the surfaces cross along
/// the edge, even where its faces
/// were tangent in the input, and the edge is listed in [`LocalReach::crossing`].
///
/// Two quadrics: two spheres about one centre, or two cones (cylinders) about one axis at one
/// angle, are parallel surfaces, decided once for the edge from the quadrics as two planes
/// are ([`quadric_pair`]): one surface, met as far as the edge is from it (a quadric's
/// distance, as for the move below); or apart, listed and adding nothing (a piece of a
/// split cylinder or sphere moved off the piece it was split from: a step's wall closes the
/// gap). Two cones whose axes or slopes are a little off one are decided so within a ball
/// ([`near_parallel_cones`]), and the decision stands only where the face's extension lies
/// inside the ball ([`extension_within`]); else the operation is refused. Two cylinders on
/// one axis direction otherwise meet where the first meets their radical plane
/// ([`quadric::Radical`]), as a plane and a quadric do above: in closed form, a round
/// tangent to a bore included (its gradient parallel to the bore's there, which no
/// Newton-type certificate proves); a cone and a cylinder on one axis line (a countersink
/// and its hole) where the cylinder meets the plane square to the axis at which the cone's
/// radius is the cylinder's, on the cone's own nappe wherever its apex has moved; a sphere and a
/// cylinder whose axis line holds its centre (a pin's ball end) where the cylinder meets the
/// farther of the two planes square to the axis on which they meet, in closed form too, a moved
/// ball tangent to the pin's side, or one that misses it, left to the certificate below. Any
/// other two: [`quadric_pair_piece`] proves a root of
/// both implicit equations and the normal-section plane, uniformly over each edge piece,
/// with a displacement box
/// certified by Krawczyk's operator ([`quadric::meet`]). Both cones' positive-radius
/// sides are checked on the root box. Only a section Jacobian whose determinant excludes
/// zero marks a crossing. An unproved meeting, including an unresolved tangent or
/// separated pair, remains unknown and is subdivided or refused, never marked apart.
/// An edge left without a bound so is taken once more, a piece no longer than the tolerance bounded
/// from an end whose section is proved ([`quadric_pair_edge_again`]): two quadrics that touch in
/// one section of their edge and cross beside it.
///
/// The move is the largest distance of an edge point from a moved surface beside it,
/// bounded the same way (a plane's on control points, a quadric's by the mean-value form of
/// [`quadric_distance_piece`]). At each vertex of the face where a face moves, the reach is
/// the largest distance from the vertex of the points where the face's surface and two
/// others of the faces at the vertex meet, for every two of them, not only its edge
/// neighbours there: where four or more faces meet and one across the vertex moves, the
/// vertex splits and the face's new edges run to the split points, which are among these
/// meetings. Every pair is taken, so the reach bounds the split points from above. Three
/// planes meet at [`corner_of`]; two planes and a quadric where the planes' line meets it
/// ([`corner_with_quadric`]); where they meet in no one point, the edges' meetings stand.
/// A plane and two cylinders on one axis direction, or a cone and a cylinder on one axis
/// line, meet where the line of the plane and their radical plane meets the (first)
/// cylinder ([`quadric::Radical`], [`line_with_quadric`]), and a plane, a sphere and a
/// cylinder whose axis holds its centre where it meets the farther of their two (or, both
/// kept and tangent, their one). A cylinder tangent to a plane or another
/// cylinder along a ruling meets the third surface (quadric or net) where the
/// ruling does ([`tangent_ruling`], [`CylinderRuling`]). Any
/// other plane and two quadrics by the same three-equation certificate, on the plane at
/// the vertex ([`quadric::meet`]); a plane and two parallel quadrics
/// ([`parallel_quadrics`]) meet in no one point, and the edges' meetings stand; so do three
/// quadrics two of which are parallel (#25355: one quadric in two faces beside a third, a
/// pin's side in two faces where another pin touches it; or every two parallel). Where two
/// quadrics are kept and share a straight edge at the vertex (a round drawn as two faces split along a ruling, or two surfaces
/// crossing along a line), and the third's new surface a plane: faces that keep their
/// surfaces keep their edges, so the three meet where that edge's line crosses the plane
/// ([`kept_straight_edge_corner`]); a quadric third is decided by the constructions above
/// (the quadrics' parallel, radical plane or certificate arms), not by that closed form. A
/// surface at the vertex moved adds its distance from the
/// vertex to the move.
///
/// A plane and a bare B-spline net ([`net::Net`]: a B-spline surface, extrusion or surface
/// of revolution with no label and no definition, or an offset surface of one): the plane's
/// trace `x0 + τ u` meets the net, or the
/// extension the executive builds past its sides, at a `(u, v, τ)` proved by Krawczyk's
/// operator for every section of a piece of the edge's parameters ([`plane_net_piece`],
/// [`net::line_meets`]); the meeting is `√(|x0 − p|² + τ²)` from `p`, `|τ|` its arc length
/// along the plane's trace, and the pieces are halved as above. A moved net's move is at
/// most the reach of an edge beside it, whose meetings lie on it. At a vertex, two planes'
/// line meets a net ([`corner_with_net`]), a plane meets a quadric and a net, or two
/// nets, and two quadrics meet a net ([`net::plane_quadric_and_net_meet`],
/// [`net::plane_and_nets_meet`], [`net::quadrics_and_net_meet`]), each at a point proved
/// the same way. When only the plane moves across the kept edge shared by the quadric
/// and the net, its lifted UV trim can bound the corner ([`kept_rail_corner`]). Two quadrics that
/// are one surface or parallel (a thread's root cylinder in half-turn pieces) meet a net
/// in no one point, and the edges' meetings stand.
///
/// Two offset nets that run on into each other across an edge (a helical wall stored in
/// half-turn pieces) store no row in common, and are tangent along it: where the normal
/// sections prove nothing, both hold the row they are proved to join along, so where both
/// moved alike the new edge is that row ([`net::joined_rows`], [`joined_nets_piece`]), and at
/// the edge's end a quadric meets them where the row, continued, crosses it
/// ([`net::quadric_and_joined_nets_meet`]).
///
/// A quadric and a net: the edge's normal section, the plane through `p` across the edge's
/// tangent, meets both at a point proved by Krawczyk's operator for every section of a piece
/// of the edge's parameters, on the quadric's own nappe and on the net as built
/// ([`quadric_net_piece`], [`net::section_quadric_meets`]); its distance from `p` is
/// bounded by the enclosures' difference, and the pieces are halved as above. A net here is
/// also the offset of one ([`net::Net`]): a moved B-spline face's new surface is the
/// `OffsetSurface` of its net, a thread's flank moved beside its root and crest cylinders.
///
/// A plane beside a torus at an edge: in each normal section the plane's trace
/// meets the torus between two points where the tube's gap has opposite signs
/// ([`plane_torus_piece`]), and past the tube's top or bottom (a plane square to its axis)
/// nowhere, refused naming the room ([`past_extent`]); where that meeting is not predicted
/// in the meridian (a plane along the torus's axis: an elbow's end face), the plane is met
/// as a quadric is, its height in a quadric's equation's place ([`quadric_pair_piece`]).
/// A torus beside a quadric or another
/// torus: the edge's normal section meets both at a point proved by Krawczyk's operator for
/// every section of a piece, as two quadrics' ([`quadric_pair_piece`]); a tangent meeting (a
/// round beside the wall it is tangent to) is not proved there. A moved ring torus's move is
/// the edge's distance from it, `|dist(x, C) − r|` from its centre circle `C`, by its
/// mean-value form ([`quadric_distance_piece`], [`torus_distance`]).
///
/// A round about a circle beside the plane or the coaxial cylinder it rolls on, tangent before
/// the move and after it (moved with both): the circle they touch along, in closed form
/// ([`tangent_round`]).
///
/// Anything else beside an edge or at a vertex where something moves (two curved
/// quadrics without a certified meeting, any
/// three faces at the vertex but those above, even three that all stay, a net
/// [`net::Net::of`] turns away, a torus beside a net or tangent to its neighbour (but for
/// a round moved with both faces it rolls on, above), moved and not a ring, or at a vertex with a net, a blend or sweep, a plane not proved on its label,
/// an edge curve with no NURBS form), a meeting with a net that is not proved, and a piece
/// left undecided past the caps, has no certified bound here:
/// [`OffsetFailure::ReachUncertified`].
///
/// A surface of revolution beside a plane, cylinder, cone, sphere or torus turned about the
/// same line, crossing it along the edge (not tangent), where those sections are not proved:
/// they meet on a circle about that line,
/// proved once on the surface's own net, and the edge's distance from the circle bounds the
/// reach.
///
/// An edge's bound by pieces is taken from `bounds` where the operation already found it from
/// the edge's other face ([`EdgeBounds`]), and recorded there otherwise.
///
/// # Errors
///
/// [`OffsetFailure::ReachUncertified`] as above; [`SolidError::InvalidInput`] for a
/// vanishing plane normal; those of the exact classes' proof ([`implicit::lies_on`]) and
/// of the Bézier extraction; a cancel; [`SolidError::NotFound`] for a dangling id.
pub fn local_extension_reach(
    k: &Kernel,
    b: &Brep,
    faceuse: FaceuseId,
    moved: &[(FaceId, &Surface)],
    kept: &[(FaceId, &Surface)],
    tangency_tol_radians: f64,
    bounds: &mut EdgeBounds,
) -> Result<Option<LocalReach>> {
    local_extension_reach_across(
        k,
        b,
        faceuse,
        moved,
        kept,
        &[],
        tangency_tol_radians,
        bounds,
        &Rounds::ALL,
        false,
        false,
        &BTreeSet::new(),
    )
}

/// [`local_extension_reach`] where the move leaves out the faces `bands` (each with its two
/// neighbours: a band the move closes, `set_eliminated_bands`): across an edge onto such a
/// band, the surface met is the band's other neighbour's, which the face's new surface meets
/// directly once the band is gone (solidcraft#19904). `round`: the tori and other revolved arcs
/// the operation carries on round their tubes ([`carries_round`]). `tori`: whether a face held as
/// a net that is a torus, or another revolved arc, is read as that ([`exact_class_reading`]).
/// `turned_over`: whether a face is turned by a right angle or more, so that how the faces crossed
/// before tells nothing.
/// `not_followed`: the edges where a wall may not be built to the meeting found on its net
/// ([`walls_not_followed`]).
///
/// # Errors
///
/// Those of [`local_extension_reach`].
#[allow(clippy::too_many_lines, clippy::too_many_arguments)] // the edges' and the corners' bounds
pub fn local_extension_reach_across(
    k: &Kernel,
    b: &Brep,
    faceuse: FaceuseId,
    moved: &[(FaceId, &Surface)],
    kept: &[(FaceId, &Surface)],
    bands: &[(FaceId, [FaceId; 2])],
    tangency_tol_radians: f64,
    bounds: &mut EdgeBounds,
    round: &Rounds,
    tori: bool,
    turned_over: bool,
    not_followed: &BTreeSet<crate::topology::EdgeId>,
) -> Result<Option<LocalReach>> {
    let tangent_sine = det::sin(tangency_tol_radians.abs().min(crate::math::PI / 2.0));
    let tolerance = b.tolerance();
    let own_face = b.faceuse(faceuse)?.face;
    let is_moved = |f: Option<FaceId>| f.is_some_and(|f| moved.iter().any(|(m, _)| *m == f));
    let uncertified = || match own_face {
        Some(face) => Failure::new(LOCAL_OP, OffsetFailure::ReachUncertified { face }).into_error(),
        None => Failure::new(
            LOCAL_OP,
            OffsetFailure::Defect {
                why: "the face use whose extension reach is asked has no face, though the kernel \
                      links every face use to its face",
            },
        )
        .with_status(crate::error::SM_ERR_NULL_POINTER)
        .into_error(),
    };
    // each face's exact class, proved once
    let mut classes: Vec<(FaceId, Option<Exact>)> = Vec::new();
    let mut class_of = |b: &Brep, face: Option<FaceId>| -> Result<Exact> {
        let face = face.ok_or_else(uncertified)?;
        if let Some((_, c)) = classes.iter().find(|(f, _)| *f == face) {
            return c.clone().ok_or_else(uncertified);
        }
        let given = moved
            .iter()
            .chain(kept)
            .find(|(f, _)| *f == face)
            .map(|(_, s)| *s);
        let surface = match given {
            Some(s) => Some(s),
            None => crate::topology::face::p2::surface(b, face)?,
        };
        let c = match surface {
            Some(s) => match exact_class_reading(k, s, tolerance, tori)? {
                // (solidcraft#11377) a swept wall the move keeps, a spring's flank beside
                // a moved wall, and (solidcraft#39536) a round it keeps, beside a moved end:
                // the executive extends its net
                None if !is_moved(Some(face)) => {
                    let net = match net::Net::of_kept_sweep(k, s, tolerance)? {
                        None => net::Net::of_kept_round(k, s, tolerance)?,
                        swept => swept,
                    };
                    net.map(|n| Exact::Net(std::rc::Rc::new(n)))
                }
                found => found,
            },
            None => None,
        };
        classes.push((face, c.clone()));
        c.ok_or_else(uncertified)
    };
    // (solidcraft#39008) each face's surface as it stands, before the move, where it is a plane,
    // a quadric or a torus, read once
    let mut stood: Vec<(FaceId, Option<Implicit>)> = Vec::new();
    let mut standing = |b: &Brep, face: Option<FaceId>| -> Result<Option<Implicit>> {
        let Some(face) = face.filter(|_| !turned_over) else {
            return Ok(None);
        };
        if let Some((_, was)) = stood.iter().find(|(f, _)| *f == face) {
            return Ok(*was);
        }
        let class = match crate::topology::face::p2::surface(b, face)? {
            Some(s) => exact_class_reading(k, s, tolerance, tori)?,
            None => None,
        };
        let was = match class {
            Some(Exact::Plane(t)) => Some(crossing::plane_of(&t)),
            Some(Exact::Quadric(q) | Exact::Torus(q)) => Some(q),
            Some(Exact::Net(_)) | None => None,
        };
        stood.push((face, was));
        Ok(was)
    };
    // A face with no neighbour (every edge a seam or a lamina edge) meets no other surface:
    // nothing is bounded for it, whatever its class, so it is decided before any bound is
    // asked (a torus offset whole has no certified class, and needs none).
    let mut met = false;
    for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
        for edgeuse in loopuse::edgeuses(b, lu, None, None)? {
            met |= match eu::radial(b, edgeuse)? {
                Some(r) => r != edgeuse && eu::face(b, r)? != own_face,
                None => false,
            };
        }
    }
    if !met {
        return Ok(None);
    }
    let own_moved = is_moved(own_face);
    // (solidcraft#32412) a moved ring, or a ball moved beside a ring, that reaches a face
    // which is not its neighbour grows onto that face between its edges, which no edge's
    // bound sees. Its new surface is proved clear of every such face's surface
    // ([`moved_face_clear`]), or the move stays refused, as it was.
    if let Some((own, s)) = own_face.and_then(|face| moved.iter().find(|(f, _)| *f == face)) {
        if let Some(new @ (Exact::Torus(_) | Exact::Quadric(Implicit::Sphere { .. }))) =
            exact_class(k, s, tolerance)?
        {
            if !moved_face_clear(k, b, *own, &new, moved, kept, tolerance)? {
                return Err(uncertified());
            }
        }
    }
    let mut found = LocalReach::default();
    // the balls the near-parallel pairs' decisions hold in, checked against the face's
    // extension once its margin is known
    let mut horizons: Vec<Horizon> = Vec::new();
    // (solidcraft#39040) the axis the face's new surface turns about, if it has one
    let turning = match own_face {
        Some(face) => match moved.iter().chain(kept).find(|(f, _)| *f == face) {
            Some((_, given)) => turns::Turning::of(k, given)?,
            None => match crate::topology::face::p2::surface(b, face)? {
                Some(own) => turns::Turning::of(k, own)?,
                None => None,
            },
        },
        None => None,
    };
    for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
        let mut before = loopuse::edgeuses(b, lu, None, None)?.last().copied();
        for edgeuse in loopuse::edgeuses(b, lu, None, None)? {
            let last = before.replace(edgeuse);
            let Some(e) = eu::edge(b, edgeuse)? else {
                continue;
            };
            // the corner at the edge use's start (the loop closes: every vertex once)
            let start = match eu::vertexuse(b, edgeuse)? {
                Some(vu) => crate::topology::vertexuse::vertex(b, vu)?,
                None => None,
            };
            // (solidcraft#18252) a corner of a recess the move covers has no image
            let start = start.filter(|v| !bounds.covers_vertex(*v));
            if let Some(vertex) = start {
                let at = Corner {
                    vertex,
                    own: own_face,
                    tangent_sine,
                    tolerance,
                };
                corner(
                    k,
                    b,
                    &at,
                    &is_moved,
                    &mut class_of,
                    &mut standing,
                    &uncertified,
                    &mut found,
                    &mut horizons,
                )?;
                if let (Some(turning), Some(last)) = (&turning, last) {
                    let beside = |u: EdgeuseId| -> Result<Option<FaceId>> {
                        Ok(match eu::radial(b, u)? {
                            Some(r) => eu::face(b, r)?.filter(|f| Some(*f) != own_face),
                            None => None,
                        })
                    };
                    if let (Some(f), Some(g)) = (beside(last)?, beside(edgeuse)?) {
                        let (f_moved, g_moved) = (is_moved(Some(f)), is_moved(Some(g)));
                        if own_moved || f_moved || g_moved {
                            let p = crate::topology::vertex::point(b, vertex)?;
                            let (c, d) = (class_of(b, Some(f))?, class_of(b, Some(g))?);
                            found.runs.extend(turning.runs(
                                p,
                                own_moved,
                                [(&c, f_moved), (&d, g_moved)],
                                tangent_sine,
                                tolerance,
                            ));
                        }
                    }
                }
            }
            let (radial, seam) = match eu::radial(b, edgeuse)? {
                Some(r) if r != edgeuse && eu::face(b, r)? != own_face => (Some(r), false),
                Some(r) if r != edgeuse => (None, true),
                _ => (None, false),
            };
            let other_face = match radial {
                Some(r) => eu::face(b, r)?,
                None => None,
            };
            // across a band the move leaves out, the face beyond it
            let other_face = match bands.iter().find(|(g, _)| Some(*g) == other_face) {
                Some(&(_, [x, y])) if Some(x) == own_face => Some(y),
                Some(&(_, [x, _])) => Some(x),
                None => other_face,
            };
            let other_moved = radial.is_some() && is_moved(other_face);
            // where both surfaces stay they meet at the edge: nothing to reach; (solidcraft#18252)
            // nor at an edge between a moved face and a recess the move covers, which has no
            // image
            if !(own_moved || other_moved) || bounds.covers_edge(e) {
                continue;
            }
            let own = class_of(b, own_face)?;
            let hull = |f: &dyn Fn(Vec3) -> f64| -> Result<f64> {
                edge_maximum(b, e, f, tolerance)?.ok_or_else(uncertified)
            };
            let pieces_to = |f: &dyn Fn((Dv, Dv), (Dv, Dv), Ivl) -> Result<PieceBound>,
                             slack: Slack,
                             bounds: &mut EdgeBounds,
                             of: EdgeQuantity,
                             surfaces: Option<&[u64]>|
             -> Result<(f64, bool, bool)> {
                let found =
                    edge_interval_maximum_to(k, b, e, f, tolerance, slack, bounds, of, surfaces)?;
                k.check_cancelled(LOCAL_OP)?;
                found.ok_or_else(uncertified)
            };
            let pieces = |f: &dyn Fn((Dv, Dv), (Dv, Dv), Ivl) -> Result<PieceBound>,
                          bounds: &mut EdgeBounds,
                          of: EdgeQuantity,
                          surfaces: Option<&[u64]>|
             -> Result<(f64, bool, bool)> {
                let found = edge_interval_maximum(k, b, e, f, tolerance, bounds, of, surfaces)?;
                k.check_cancelled(LOCAL_OP)?;
                found.ok_or_else(uncertified)
            };
            // a moved net's move is bounded by the meetings on it, below
            let shift_of = |c: &Exact,
                            beside_net: bool,
                            face: Option<FaceId>,
                            bounds: &mut EdgeBounds|
             -> Result<Option<f64>> {
                match c {
                    Exact::Plane(t) => hull(&|x| plane_distance(x, *t)).map(Some),
                    Exact::Quadric(q) | Exact::Torus(q) => {
                        // a circle about a cone's axis is as far from it all round
                        let circle = coaxial_circle(b, e, q)?;
                        let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                            Ok(match circle {
                                Some(circle) => coaxial_shift(circle, q),
                                None => quadric_distance_piece(over.0, mid.0, dt, q),
                            })
                        };
                        let surfaces = exact_bits(c);
                        let of = EdgeQuantity::Shift(face);
                        // a torus's move, and a quadric's along a net (a spring's wall
                        // along its flank), to within a part of it ([`Slack::Part`])
                        let slack = if beside_net || matches!(c, Exact::Torus(_)) {
                            Slack::Part
                        } else {
                            Slack::Tolerance
                        };
                        Ok(Some(
                            pieces_to(&piece, slack, bounds, of, surfaces.as_deref())?.0,
                        ))
                    }
                    Exact::Net(_) => Ok(None),
                }
            };
            let other = match radial {
                Some(_) => Some(class_of(b, other_face)?),
                None => None,
            };
            let mut net_moved = false;
            if own_moved {
                let beside_net = matches!(other, Some(Exact::Net(_)));
                match shift_of(&own, beside_net, own_face, bounds)? {
                    Some(shift) => found.shift = found.shift.max(shift),
                    None => net_moved = true,
                }
            }
            let Some(other) = other else {
                // a moved net's move is bounded by its meetings with its neighbours; across a
                // seam the face meets itself, its own surface on both sides, so the seam adds
                // no meeting to bound (#22809: a drafted extrusion's closed side), but a lamina
                // edge leaves the move unbounded
                if net_moved && !seam {
                    return Err(uncertified());
                }
                continue;
            };
            if other_moved {
                let beside_net = matches!(own, Exact::Net(_));
                match shift_of(&other, beside_net, other_face, bounds)? {
                    Some(shift) => found.shift = found.shift.max(shift),
                    None => net_moved = true,
                }
            }
            // a round about a circle moved with the face it rolls on: tangent again
            if let Some(circle) = tangent_round(
                k,
                b,
                [own_face, other_face],
                [&own, &other],
                &[moved, kept],
                tolerance,
            )? {
                let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                    Ok(tangent_circle_piece(over.0, mid.0, dt, &circle))
                };
                let pair =
                    EdgeQuantity::Meeting(own_face.min(other_face), own_face.max(other_face));
                let (reach, _, _) = pieces_to(&piece, Slack::Part, bounds, pair, None)?;
                found.reach = found.reach.max(reach);
                if net_moved {
                    found.shift = found.shift.max(reach);
                }
                continue;
            }
            // surfaces turned about one line, where the normal sections are not proved: they
            // meet on a circle about it, which the edge is as far from however it is turned
            let coaxial = |q: &Implicit,
                           n: &net::Net,
                           bounds: &mut EdgeBounds|
             -> Result<Option<(f64, bool, bool)>> {
                let Some(cn) = edge_nurbs(b, e)? else {
                    return Ok(None);
                };
                let interval = edge::interval(b, e)?;
                let middle = 0.5 * (interval.min() + interval.max());
                let Some((p, _)) = point_and_tangent(&cn, Ivl::from(middle))? else {
                    return Ok(None);
                };
                // only where the faces as they stand cross along the edge: moved off a
                // tangency, they cross or part, and which side the faces keep is not
                // proved here
                let standing = |face: Option<FaceId>| -> Result<Option<Exact>> {
                    let Some(face) = face else {
                        return Ok(None);
                    };
                    match crate::topology::face::p2::surface(b, face)? {
                        Some(s) => exact_class(k, s, tolerance),
                        None => Ok(None),
                    }
                };
                let (Some(first), Some(second)) = (standing(own_face)?, standing(other_face)?)
                else {
                    return Ok(None);
                };
                let ((Exact::Net(net), beside) | (beside, Exact::Net(net))) = (first, second)
                else {
                    return Ok(None);
                };
                let beside = match beside {
                    Exact::Plane(t) => Implicit::Plane {
                        origin: t.point,
                        normal: t.raw,
                    },
                    Exact::Quadric(s) | Exact::Torus(s) => s,
                    Exact::Net(_) => return Ok(None),
                };
                let at_edge = Vec3::new(p.x.v.mid(), p.y.v.mid(), p.z.v.mid());
                if !net.crosses_at(&beside, at_edge, tangent_sine)? {
                    return Ok(None);
                }
                let Some(circle) = n.meeting_circle(k, q, [p.x.v, p.y.v, p.z.v])? else {
                    return Ok(None);
                };
                let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                    Ok(coaxial_net_piece(over.0, mid.0, dt, &circle))
                };
                let pair =
                    EdgeQuantity::Meeting(own_face.min(other_face), own_face.max(other_face));
                // a length to extend by ([`Slack::Part`]), not recorded
                pieces_to(&piece, Slack::Part, bounds, pair, None).map(Some)
            };
            // (solidcraft#39008) the two as they stand, where one is curved and neither a net, a
            // plane's normal turned as its new one's: which way they cross along the edge names
            // the meeting to reach
            let was = match (&own, &other) {
                (Exact::Plane(_), Exact::Plane(_)) | (Exact::Net(_), _) | (_, Exact::Net(_)) => {
                    None
                }
                // (across a band the move leaves out, the two do not meet at the edge)
                _ if !bands.is_empty() => None,
                _ => standing(b, own_face)?
                    .zip(standing(b, other_face)?)
                    .map(|(first, second)| {
                        let as_new = |was: Implicit, new: &Exact| match new {
                            Exact::Plane(t) => crossing::turned_as(was, t),
                            _ => was,
                        };
                        [as_new(first, &own), as_new(second, &other)]
                    }),
            };
            // of own's gradient and the other's, in that order
            let turn = match was {
                Some(was) => crossing::edge_turn(b, e, was, tangent_sine)?,
                None => None,
            };
            let own_first = own_face <= other_face;
            // the sense of two of them, `own` the first or the second
            let sense = |turn: Option<bool>, own_is_first: bool| {
                turn.map(|turn| crossing::Sense {
                    turn: turn == own_is_first,
                    stays: if own_is_first {
                        [!own_moved, !other_moved]
                    } else {
                        [!other_moved, !own_moved]
                    },
                })
            };
            let (reach, apart, crosses) = match (&own, &other) {
                (&Exact::Plane(a), &Exact::Plane(c)) => {
                    match plane_pair(a, c, tangent_sine, tolerance) {
                        PlanePair::Line => (
                            hull(&|x| line_distance(x, a, c, tangent_sine, tolerance))?,
                            false,
                            false,
                        ),
                        PlanePair::One => (hull(&|x| plane_distance(x, a))?, false, false),
                        PlanePair::Apart => (0.0, true, false),
                    }
                }
                (&Exact::Plane(plane), Exact::Quadric(q))
                | (Exact::Quadric(q), &Exact::Plane(plane)) => {
                    // a moved plane past where the kept quadric beside it ends meets it
                    // nowhere: refused, naming how far it could move
                    let plane_face = if matches!(own, Exact::Plane(_)) {
                        own_face
                    } else {
                        other_face
                    };
                    let quadric_face = if plane_face == own_face {
                        other_face
                    } else {
                        own_face
                    };
                    if let (Some(face), Some(side)) = (plane_face, quadric_face) {
                        if is_moved(Some(face)) && !is_moved(Some(side)) {
                            let old = match crate::topology::face::p2::surface(b, face)? {
                                Some(s) => exact_class(k, s, tolerance)?,
                                None => None,
                            };
                            if let Some(Exact::Plane(old)) = old {
                                if let Some(largest) = past_extent(old, plane, q, tolerance) {
                                    return Err(Failure::new(
                                        LOCAL_OP,
                                        OffsetFailure::PastSide {
                                            face,
                                            side,
                                            largest,
                                        },
                                    )
                                    .into_error());
                                }
                            }
                        }
                    }
                    // a circle about a cone's axis beside a plane across it meets it as far
                    // all round
                    let closed = coaxial_circle(b, e, q)?
                        .map(|circle| coaxial_plane_meeting(circle, plane, q))
                        .filter(|bound| *bound != PieceBound::Unknown);
                    // along the trace `ν × t` the quadric rises by `∇q·(ν × t) = −(ν × ∇q)·t`
                    let rises = turn.map(|turn| turn != matches!(own, Exact::Plane(_)));
                    let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                        Ok(closed.unwrap_or_else(|| {
                            plane_quadric_piece(over, mid, dt, (plane, rises), q, tolerance)
                        }))
                    };
                    let pair =
                        EdgeQuantity::Meeting(own_face.min(other_face), own_face.max(other_face));
                    // the plane's, then the quadric's: the same from either face
                    let surfaces = exact_bits(&Exact::Plane(plane))
                        .zip(exact_bits(&Exact::Quadric(*q)))
                        .map(|(mut a, c)| {
                            a.extend(c);
                            a
                        });
                    pieces(&piece, bounds, pair, surfaces.as_deref())?
                }
                (&Exact::Plane(plane), Exact::Torus(torus))
                | (Exact::Torus(torus), &Exact::Plane(plane)) => {
                    // a moved plane past the tube's top or bottom meets the torus nowhere,
                    // refused naming how far it could move (measured on the torus as it is
                    // given: a moved torus's tube where it now is)
                    let (plane_face, torus_face) = if matches!(own, Exact::Plane(_)) {
                        (own_face, other_face)
                    } else {
                        (other_face, own_face)
                    };
                    if let (Some(face), Some(side)) = (plane_face, torus_face) {
                        let old = match crate::topology::face::p2::surface(b, face)? {
                            Some(s) => exact_class(k, s, tolerance)?,
                            None => None,
                        };
                        if let Some(Exact::Plane(old)) = old {
                            if let Some(largest) = past_extent(old, plane, torus, tolerance) {
                                return Err(Failure::new(
                                    LOCAL_OP,
                                    OffsetFailure::PastSide {
                                        face,
                                        side,
                                        largest,
                                    },
                                )
                                .into_error());
                            }
                        }
                    }
                    // a moved torus that touched the plane along the edge (its tube's top or
                    // bottom circle on the plane, a round's rim): the new surfaces cross on
                    // both sides of that circle or part, and which side the faces keep is
                    // not proved here; refused, as every moved torus was
                    if is_moved(torus_face) {
                        let class = |f: FaceId| -> Result<Option<Exact>> {
                            match crate::topology::face::p2::surface(b, f)? {
                                Some(s) => exact_class(k, s, tolerance),
                                None => Ok(None),
                            }
                        };
                        let touched = match (plane_face, torus_face) {
                            (Some(face), Some(side)) => match (class(face)?, class(side)?) {
                                (Some(Exact::Plane(flat)), Some(Exact::Torus(ring))) => {
                                    plane_touches_torus(flat, &ring, tangent_sine, tolerance)
                                }
                                _ => true,
                            },
                            _ => true,
                        };
                        if touched {
                            return Err(uncertified());
                        }
                    }
                    // where the trace's meeting is not predicted (a plane along the tube's
                    // axis, an elbow's end face, runs across its meridians), the plane is
                    // met as a quadric is, by the three-equation certificate; a piece with
                    // a prediction is bounded as before, and halved where that fails
                    let flat = Implicit::Plane {
                        origin: plane.point,
                        normal: plane.raw,
                    };
                    let flat_first = sense(turn, matches!(own, Exact::Plane(_)));
                    let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                        if plane_torus_root(mid, plane, torus).is_some() {
                            Ok(plane_torus_piece(over, mid, dt, plane, torus, tolerance))
                        } else {
                            quadric_pair_piece_turning(k, over, mid, dt, [&flat, torus], flat_first)
                        }
                    };
                    let pair =
                        EdgeQuantity::Meeting(own_face.min(other_face), own_face.max(other_face));
                    // the plane's, then the torus's: the same from either face
                    let surfaces = exact_bits(&Exact::Plane(plane))
                        .zip(exact_bits(&Exact::Torus(*torus)))
                        .map(|(mut a, c)| {
                            a.extend(c);
                            a
                        });
                    // a moved torus's meeting to within a part of the reach
                    // ([`Slack::Part`]); a kept one's as before
                    let slack = if is_moved(torus_face) {
                        Slack::Part
                    } else {
                        Slack::Tolerance
                    };
                    pieces_to(&piece, slack, bounds, pair, surfaces.as_deref())?
                }
                // a torus beside a quadric or another torus: their meeting in every normal
                // section of a piece, proved by the three-equation certificate as for two
                // quadrics ([`quadric::meet`] takes a torus's quartic as a quadric's
                // equation), on the faces in id order: the same from either face. A tangent
                // meeting is not proved there and stays refused
                (Exact::Quadric(a) | Exact::Torus(a), Exact::Torus(c))
                | (Exact::Torus(a), Exact::Quadric(c)) => {
                    let (q, r) = if own_face <= other_face {
                        (a, c)
                    } else {
                        (c, a)
                    };
                    // one torus in two faces (a ring's face split along its seams) is met
                    // where it stands, as far as it is from the edge, as one quadric in two
                    // faces is
                    let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                        if q == r {
                            Ok(quadric_distance_piece(over.0, mid.0, dt, q))
                        } else {
                            let turn = sense(turn, own_first);
                            quadric_pair_piece_turning(k, over, mid, dt, [q, r], turn)
                        }
                    };
                    let pair =
                        EdgeQuantity::Meeting(own_face.min(other_face), own_face.max(other_face));
                    let (first, second) = if own_face <= other_face {
                        (&own, &other)
                    } else {
                        (&other, &own)
                    };
                    let surfaces = exact_bits(first).zip(exact_bits(second)).map(|(mut a, c)| {
                        a.extend(c);
                        a
                    });
                    // to within a part of the reach ([`Slack::Part`])
                    pieces_to(&piece, Slack::Part, bounds, pair, surfaces.as_deref())?
                }
                (Exact::Net(a), Exact::Net(c)) => {
                    // two nets (the drafted walls of an extruded outline, each moved to its
                    // own certified net): the meeting is bounded in the normal sections,
                    // along the row they share where they are tangent, in the pair's id order
                    let guess = std::cell::Cell::new(None);
                    let rows = std::cell::Cell::new(None);
                    let (first, second) = if own_face <= other_face {
                        (a, c)
                    } else {
                        (c, a)
                    };
                    let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                        let found = net_pair_piece(over, mid, dt, first, second, &guess)?;
                        // offset nets share no stored row (a helical wall in half-turn
                        // pieces, every piece moved): the row they are proved to join along
                        if !(matches!(found, PieceBound::Unknown)
                            && (first.is_offset() || second.is_offset()))
                        {
                            return Ok(found);
                        }
                        let nets = (&**first, &**second);
                        let joined = joined_nets_piece(k, over, mid, dt, nets, &rows, tolerance)?;
                        Ok(joined.unwrap_or(found))
                    };
                    let pair =
                        EdgeQuantity::Meeting(own_face.min(other_face), own_face.max(other_face));
                    let mut surfaces = first.bits();
                    surfaces.extend(second.bits());
                    let slack = if net_moved {
                        Slack::Attained
                    } else {
                        Slack::Tolerance
                    };
                    pieces_to(&piece, slack, bounds, pair, Some(surfaces.as_slice()))?
                }
                (Exact::Torus(q), Exact::Net(n)) | (Exact::Net(n), Exact::Torus(q)) => {
                    match coaxial(q, n, bounds)? {
                        Some(found) => found,
                        None => return Err(uncertified()),
                    }
                }
                (&Exact::Plane(plane), Exact::Net(n)) | (Exact::Net(n), &Exact::Plane(plane)) => {
                    let guess = std::cell::Cell::new(None);
                    let followed = n.is_closed() || !not_followed.contains(&e);
                    let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                        Ok(plane_net_piece(over, mid, dt, plane, n, &guess, followed))
                    };
                    let pair =
                        EdgeQuantity::Meeting(own_face.min(other_face), own_face.max(other_face));
                    // recorded under the plane's bits and the net's ([`net::Net::bits`]),
                    // the same from either face: the second face takes the first's bound
                    let surfaces = exact_bits(&Exact::Plane(plane)).map(|mut b| {
                        b.extend(n.bits());
                        b
                    });
                    // a moved net's reach to within the move ([`Slack::Attained`])
                    let slack = if net_moved {
                        Slack::Attained
                    } else {
                        Slack::Tolerance
                    };
                    match pieces_to(&piece, slack, bounds, pair, surfaces.as_deref()) {
                        Err(err) if reach_uncertified(&err) => {
                            let flat = Implicit::Plane {
                                origin: plane.point,
                                normal: plane.raw,
                            };
                            match coaxial(&flat, n, bounds)? {
                                Some(found) => found,
                                None => return Err(err),
                            }
                        }
                        found => found?,
                    }
                }
                (Exact::Quadric(q), Exact::Net(n)) | (Exact::Net(n), Exact::Quadric(q)) => {
                    let guess = std::cell::Cell::new(None);
                    let boundary_sides = std::cell::Cell::new(None);
                    let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                        k.work_counters.add_reach_net_section();
                        quadric_net_piece(over, mid, dt, q, n, &guess, &boundary_sides)
                    };
                    // recorded under the quadric's bits and the net's ([`net::Net::bits`]),
                    // the same from either face: the second face takes the first's bound
                    let pair =
                        EdgeQuantity::Meeting(own_face.min(other_face), own_face.max(other_face));
                    let surfaces = exact_bits(&Exact::Quadric(*q)).map(|mut b| {
                        b.extend(n.bits());
                        b
                    });
                    // a moved net's reach to within the move ([`Slack::Attained`]); a kept
                    // one's, beside a moved quadric (a spring's flank beside its wall, their
                    // edge a helix), to within a part of the reach ([`Slack::Part`])
                    let slack = if net_moved {
                        Slack::Attained
                    } else {
                        Slack::Part
                    };
                    match pieces_to(&piece, slack, bounds, pair, surfaces.as_deref()) {
                        Err(err) if reach_uncertified(&err) => match coaxial(q, n, bounds)? {
                            Some(found) => found,
                            None => return Err(err),
                        },
                        found => found?,
                    }
                }
                (Exact::Quadric(a), Exact::Quadric(c)) => {
                    let pair =
                        EdgeQuantity::Meeting(own_face.min(other_face), own_face.max(other_face));
                    let (first, second) = if own_face <= other_face {
                        (&own, &other)
                    } else {
                        (&other, &own)
                    };
                    let surfaces = exact_bits(first).zip(exact_bits(second)).map(|(mut a, c)| {
                        a.extend(c);
                        a
                    });
                    // decided on the faces in id order: the same from either face
                    let (q, r) = if own_face <= other_face {
                        (a, c)
                    } else {
                        (c, a)
                    };
                    // a point of the edge for a near-parallel pair's ball to reach
                    let at = match start {
                        Some(v) => Some(crate::topology::vertex::point(b, v)?),
                        None => None,
                    };
                    match parallel_quadrics(q, r, tolerance, at) {
                        Some((PlanePair::Apart, horizon)) => {
                            horizons.extend(horizon);
                            (0.0, true, false)
                        }
                        // one surface: met where it stands, as far as it is from the edge
                        Some((PlanePair::One, horizon)) => {
                            horizons.extend(horizon);
                            let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                                Ok(quadric_distance_piece(over.0, mid.0, dt, q))
                            };
                            pieces(&piece, bounds, pair, surfaces.as_deref())?
                        }
                        // two cylinders on one axis direction, or a cone and a cylinder on
                        // one axis line: the radical plane's meeting with the first cylinder
                        // (the cylinder), in closed form, a tangent meeting included; a
                        // sphere and a cylinder whose axis holds its centre: the farther of
                        // their two planes' meetings with the cylinder (one moves: a moved
                        // one tangent to a kept one is not decided there)
                        _ => {
                            // (solidcraft#18252) a moved quadric that passes the kept one
                            // beside it near an end of their edge: said so
                            let misses = |err: SolidError| -> Result<SolidError> {
                                let (start, end) = edge::start_end_vertices(b, e)?;
                                let sides = [(own_face, a), (other_face, c)];
                                let named = side_misses_face(b, sides, &[start, end], &is_moved)?;
                                Ok(named.unwrap_or(err))
                            };
                            if let Some(planes) = quadric::Radical::planes(q, r, false) {
                                // a skewed plane's piece it does not decide goes to the
                                // certificate, as the pair would without the plane
                                let skewed = planes.iter().any(quadric::Radical::is_skewed);
                                let rises = match was {
                                    Some([x, y]) => {
                                        let was = if own_first { [x, y] } else { [y, x] };
                                        crossing::radical_rises(b, e, was, tangent_sine)?
                                    }
                                    None => None,
                                };
                                let piece = |over, mid, dt| match radical_piece_rising(
                                    over, mid, dt, &planes, rises, tolerance,
                                ) {
                                    PieceBound::Unknown if skewed => {
                                        quadric_pair_piece(k, over, mid, dt, a, c)
                                    }
                                    found => Ok(found),
                                };
                                let (reach, apart, crosses) =
                                    match pieces(&piece, bounds, pair, surfaces.as_deref()) {
                                        Err(err) if skewed && reach_uncertified(&err) => {
                                            return Err(misses(err)?);
                                        }
                                        found => found?,
                                    };
                                // a sphere and a cylinder: crossing at an angle where they
                                // were tangent along their axis circle exactly (the old edge
                                // on it, the new circles one on each side) and are met in
                                // every section, in closed form, where a wide piece's
                                // enclosures only cover the meeting; otherwise not marked,
                                // so the mate never takes a side ([`quadric::Radical::crosses`])
                                if planes.iter().all(quadric::Radical::crosses) {
                                    let touched =
                                        touching_before(k, b, [own_face, other_face], tolerance)?;
                                    (reach, apart, touched && !apart)
                                } else {
                                    (reach, apart, crosses)
                                }
                            } else {
                                let piece = |over, mid, dt| {
                                    let turn = sense(turn, true);
                                    quadric_pair_piece_turning(k, over, mid, dt, [a, c], turn)
                                };
                                match pieces(&piece, bounds, pair, surfaces.as_deref()) {
                                    Err(err) if reach_uncertified(&err) => {
                                        // a refusal `misses` names stays
                                        let err = misses(err)?;
                                        if !reach_uncertified(&err) {
                                            return Err(err);
                                        }
                                        // the two may touch in one section of the edge: its pieces
                                        // again, a short one the certificate leaves bounded from a
                                        // proved end; nothing recorded, the record is the first
                                        // pass's
                                        let again =
                                            quadric_pair_edge_again(k, a, c, tolerance, &|f| {
                                                let unrecorded = &mut EdgeBounds::default();
                                                edge_interval_maximum(
                                                    k, b, e, f, tolerance, unrecorded, pair, None,
                                                )
                                            })?;
                                        k.check_cancelled(LOCAL_OP)?;
                                        // (solidcraft#35366) or two cylinders of one radius whose
                                        // axes meet, each to rounding (two crossing ribs' round
                                        // tops): on their two planes, in closed form, a section
                                        // with no meeting apart; on the faces in id order, nothing
                                        // recorded
                                        let bound = match again {
                                            None => {
                                                crossing_cylinders_edge(k, q, r, tolerance, &|f| {
                                                    let unrecorded = &mut EdgeBounds::default();
                                                    edge_interval_maximum(
                                                        k, b, e, f, tolerance, unrecorded, pair,
                                                        None,
                                                    )
                                                })?
                                            }
                                            bounded => bounded,
                                        };
                                        k.check_cancelled(LOCAL_OP)?;
                                        match bound {
                                            Some(bound) => bound,
                                            None => return Err(err),
                                        }
                                    }
                                    found => found?,
                                }
                            }
                        }
                    }
                }
            };
            if apart && !found.apart.contains(&e) {
                found.apart.push(e);
            }
            if crosses && !found.crossing.contains(&e) {
                found.crossing.push(e);
            }
            found.reach = found.reach.max(reach);
            // each meeting lies on the moved net: no farther from the edge point than it
            if net_moved {
                found.shift = found.shift.max(reach);
            }
        }
    }
    if !horizons.is_empty() {
        let face = own_face.ok_or_else(uncertified)?;
        let given: Vec<(FaceId, &Surface)> = moved.iter().chain(kept).copied().collect();
        let within = extension_within(k, b, face, &given, &found, tolerance, round)?;
        // a decision taken where the extension could leave its ball has no bound here
        if !horizons
            .iter()
            .all(|h| within.as_ref().is_some_and(|f| f(h.pivot) <= h.radius))
        {
            return Err(uncertified());
        }
    }
    Ok(Some(found))
}

/// The farthest a point of `face`'s surface, as it stands and as the executive extends it,
/// can lie from a point, as a function of the point, rounded up: the farthest corner of
/// the box holding the control nets of `face`'s surface and of its given surface (a moved
/// or kept face's, else its own) extended on every side by the margin the executive gives
/// it ([`extended_by_margin`], the executive's own construction, with
/// `record_extension_reach`'s margin `max(reach + shift, tolerance)`), grown by the gap
/// between each stored form and the surface its exact class names ([`form_gap`]) and the
/// box corners' rounding. `None` for a box not made or not finite, or a gap not bounded.
///
/// The extension is built, not estimated from the margin: it extends each side by the
/// margin at the side's middle, by more where the rows narrow along it (asked again,
/// scaled by the shortest length across), and a corner patch by both of its sides' at
/// once, so a scalar margin past the face's box would miss its corners (by up to `√2`
/// times the margin in a flat face's plane) and a side asked again.
///
/// ARGUED, not checked by a certificate: the box holds each stored NURBS form by the
/// convex hull property (its corners are the nets' Euclidean points, each a rounding of
/// `H / W`: within an ulp of their size, counted below), and the executive extends this
/// face's given surface by this margin (the face's recorded reach). The decisions are on
/// the exact classes' implicit surfaces ([`Implicit`]), which the stored forms lie within
/// [`form_gap`] of, so the gap is added: the old surface's, the given surface's, and the
/// extension's own (its NURBS form is made anew, so its gap is computed against the given
/// surface's class, [`form_gap_from`], not taken from the form it extends; an extension
/// [`implicit::distance_bound`] does not take, one off that class's surface past
/// [`implicit::lies_on`]'s rounding, refuses). For the kernel's cylinder r 50, z 0 to 100
/// the bound is `2.53·10⁻⁵` (MEASURED by a unit test): the square root of
/// [`lies_on`](implicit::lies_on)'s rounding, the bound near a cone's apex, taken
/// everywhere. That is above the tolerance, so the margin's floor does not absorb it, but
/// it is far below a near-parallel ball's radius (about `tolerance × 10¹⁴`).
///
/// # Errors
///
/// Those of the face's surface, of its extension, of the boxes and of [`form_gap`].
fn extension_within(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    given: &[(FaceId, &Surface)],
    found: &LocalReach,
    tolerance: f64,
    round: &Rounds,
) -> Result<Option<impl Fn(Vec3) -> f64>> {
    let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
        return Ok(None);
    };
    let domain = crate::topology::face::p2::uv_domain(b, face)?;
    let new = given
        .iter()
        .find(|(f, _)| *f == face)
        .map_or(surface, |(_, s)| *s);
    // the executive's margin for the face (`record_extension_reach`) and its extension
    let extension = carried_on_by_margin(
        k,
        new,
        (found.reach + found.shift).max(tolerance),
        round,
        &found.runs,
    )?;
    let extended_domain = extension.natural_uv_domain_with_nurb(k)?;
    let net_box = |s: &Surface, d: &Extent2d| -> Result<Option<[f64; 6]>> {
        Ok(s.calculate_bounding_box(k, d, [true, false, false], false)?
            .normal_box
            .map(|bx| [bx.min.x, bx.min.y, bx.min.z, bx.max.x, bx.max.y, bx.max.z]))
    };
    let (Some(own), Some(far)) = (
        net_box(surface, &domain)?,
        net_box(&extension, &extended_domain)?,
    ) else {
        return Ok(None);
    };
    // the box holding both nets
    let mut ends = own;
    for (n, (e, f)) in ends.iter_mut().zip(far).enumerate() {
        *e = if n < 3 { e.min(f) } else { e.max(f) };
    }
    let [x0, y0, z0, x1, y1, z1] = ends;
    // the stored forms' gaps from their classes' surfaces: the old surface's, the given
    // one's, and the extension's own form's (made anew, from the given surface's class)
    let Some(mut gap) = form_gap(k, surface)? else {
        return Ok(None);
    };
    let mut more = vec![form_gap_from(k, &extension, new)?];
    if !std::ptr::eq(new, surface) {
        more.push(form_gap(k, new)?);
    }
    for g in more {
        let Some(g) = g else {
            return Ok(None);
        };
        gap = round_up(gap + g);
    }
    // the corners' own rounding (each `H / W`, rounded once): an ulp of the largest
    let rounded = ends.iter().fold(0.0_f64, |m, x| m.max(x.abs())) * 2.0 * f64::EPSILON;
    let margin = round_up(gap + rounded);
    let ordered = x0 <= x1 && y0 <= y1 && z0 <= z1;
    if !(ordered && margin.is_finite() && ends.iter().all(|x| x.is_finite())) {
        return Ok(None);
    }
    Ok(Some(move |p: Vec3| {
        let i = Ivl::from;
        let side = |lo: f64, hi: f64, c: f64| {
            let far = (i(lo) - i(c)).mag().max((i(hi) - i(c)).mag());
            i(far) * i(far)
        };
        let squared = side(x0, x1, p.x) + side(y0, y1, p.y) + side(z0, z1, p.z);
        let far = round_up(squared.sqrt().hi + margin);
        // not a number: past any radius
        if far.is_nan() {
            f64::INFINITY
        } else {
            far
        }
    }))
}

/// How far the surface `surface`'s stored NURBS form can lie from the surface its exact
/// class names ([`exact_class`]), ARGUED as [`implicit::distance_bound`] derives it from
/// [`implicit::lies_on`]'s acceptance: `0` for a surface with no analytic label (a bare
/// net is its own form); `None` for a torus, a surface with no NURBS form, or a form the
/// bound does not take (a cone's axis short of unit length with the form reaching the band
/// about its apex where the surface has no point). A cone's `|a|² − 1` is enclosed by
/// [`quadric::norm_defect`], exactly 0 for a cardinal axis.
///
/// # Errors
///
/// Those of making the NURBS form and of the Bézier decomposition.
fn form_gap(k: &Kernel, surface: &Surface) -> Result<Option<f64>> {
    form_gap_from(k, surface, surface)
}

/// [`form_gap`] of `surface`'s stored form from the surface `class`'s exact class names:
/// a face's surface extended ([`extended_by_margin`]) against the class of the surface it
/// extends, whose implicit surface the decisions are on (`0` where `class` has no analytic
/// label: a bare net and its extension are their own forms).
///
/// # Errors
///
/// As [`form_gap`].
fn form_gap_from(k: &Kernel, surface: &Surface, class: &Surface) -> Result<Option<f64>> {
    let Some(support) = AnalyticSupport::of(class) else {
        return Ok(Some(0.0));
    };
    let Some(form) = as_b_spline(k, surface)? else {
        return Ok(None);
    };
    let equation = support.implicit();
    let delta = match equation {
        // `norm_defect` is `−δ`
        Implicit::Cone { axis, .. } => match quadric::norm_defect(axis) {
            Some(d) => [-d.hi, -d.lo],
            None => return Ok(None),
        },
        _ => [0.0, 0.0],
    };
    implicit::distance_bound(&form, &equation, delta)
}

/// Whether every two of `quadrics` are parallel ([`parallel_quadrics`], either way round):
/// the balls their near-parallel decisions hold in (each reaching the vertex `p`), `None`
/// where two are not.
fn every_two_parallel(quadrics: &[Implicit], tolerance: f64, p: Vec3) -> Option<Vec<Horizon>> {
    let mut near = Vec::new();
    for (n, a) in quadrics.iter().enumerate() {
        for c in quadrics.iter().skip(n + 1) {
            for (x, y) in [(a, c), (c, a)] {
                near.extend(parallel_quadrics(x, y, tolerance, Some(p))?.1);
            }
        }
    }
    Some(near)
}

/// (#25355) Whether two of `quadrics` are parallel ([`parallel_quadrics`], either way round):
/// the balls the first such pair's near-parallel decisions hold in (each reaching the vertex
/// `p`), `None` where no two are.
fn two_parallel(quadrics: &[Implicit], tolerance: f64, p: Vec3) -> Option<Vec<Horizon>> {
    for (n, a) in quadrics.iter().enumerate() {
        for c in quadrics.iter().skip(n + 1) {
            if let (Some((_, there)), Some((_, back))) = (
                parallel_quadrics(a, c, tolerance, Some(p)),
                parallel_quadrics(c, a, tolerance, Some(p)),
            ) {
                return Some(there.into_iter().chain(back).collect());
            }
        }
    }
    None
}

/// Whether `e` is the reach's refusal without a reason of its own
/// ([`OffsetFailure::ReachUncertified`]).
pub fn reach_uncertified(e: &SolidError) -> bool {
    matches!(
        e.offset_failure(),
        Some(OffsetFailure::ReachUncertified { .. })
    )
}

/// (not in the fork, solidcraft#18252) Of the two faces of an edge whose surfaces `sides`
/// (the moved one's new surface, the kept one's own) have no certified meeting along it, the
/// refusal that says why, where one is proved: exactly one of them moves, and their surfaces
/// have no common point within more than the B-rep tolerance of one of the edge's `ends`
/// ([`quadric::apart_near`]), so the kept face does not reach the moved one there
/// ([`OffsetFailure::SideMissesFace`]). `None` otherwise: the refusal stays
/// [`OffsetFailure::ReachUncertified`].
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn side_misses_face(
    b: &Brep,
    sides: [(Option<FaceId>, &Implicit); 2],
    ends: &[Option<crate::topology::VertexId>],
    is_moved: &dyn Fn(Option<FaceId>) -> bool,
) -> Result<Option<SolidError>> {
    let [(first, q), (second, r)] = sides;
    let (face, side) = match (is_moved(first), is_moved(second)) {
        (true, false) => (first, second),
        (false, true) => (second, first),
        _ => return Ok(None),
    };
    let (Some(face), Some(side)) = (face, side) else {
        return Ok(None);
    };
    for &vertex in ends.iter().flatten() {
        let p = crate::topology::vertex::point(b, vertex)?;
        let clear = quadric::apart_near(q, r, p).filter(|&h| h > b.tolerance());
        if let Some(clear) = clear {
            let why = OffsetFailure::SideMissesFace {
                face,
                side,
                vertex,
                clear,
            };
            return Ok(Some(Failure::new(LOCAL_OP, why).into_error()));
        }
    }
    Ok(None)
}

/// (not in the fork, solidcraft#18252) The reason a corner of a plane and two quadrics, the
/// `three` surfaces of `faces` at `vertex`, has no proved meeting, where one is shown: one
/// quadric moves and the other stays, and the two have no common point near the vertex
/// ([`side_misses_face`]). `None` otherwise: the corner is refused as
/// [`OffsetFailure::ReachUncertified`].
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn corner_refusal(
    b: &Brep,
    vertex: crate::topology::VertexId,
    faces: [Option<FaceId>; 3],
    three: [&Exact; 3],
    is_moved: &dyn Fn(Option<FaceId>) -> bool,
) -> Result<Option<SolidError>> {
    let mut walls = Vec::new();
    for (&f, c) in faces.iter().zip(three) {
        match c {
            Exact::Plane(_) => {}
            Exact::Quadric(q) => walls.push((f, q)),
            _ => return Ok(None),
        }
    }
    let &[first, second] = walls.as_slice() else {
        return Ok(None);
    };
    side_misses_face(b, [first, second], &[Some(vertex)], is_moved)
}

/// (not in the fork, solidcraft#29693) The circle in which the plane through `at` with the unit
/// normal `n` cuts the cone `q` (a cylinder is one with `tan_angle = 0`) whose axis is square to
/// it: its centre, its radius and the radius's change per unit of height along `n`. `None` for
/// another surface, or an axis tilted by more than what moves a point by `tolerance` over the
/// sizes in play.
fn section_circle(at: Vec3, n: Vec3, q: &Implicit, tolerance: f64) -> Option<(Vec3, f64, f64)> {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *q
    else {
        return None;
    };
    let along = (at - origin).dot(n) / axis.dot(n);
    let centre = origin + axis * along;
    let scale = [origin, centre, at]
        .iter()
        .flat_map(|v| [v.x.abs(), v.y.abs(), v.z.abs()])
        .fold(radius.abs(), f64::max);
    let square = n.cross(axis).length() * scale <= tolerance;
    let slope = tan_angle / axis.dot(n);
    square.then_some((centre, radius + tan_angle * along, slope))
}

/// A kept cone and a kept cylinder that cross in a moved plane's old place and lie side by side
/// in its new one ([`sections_apart`]): their circles in the new plane.
#[derive(Debug, Clone, Copy)]
pub(super) struct SectionsApart {
    /// The way the plane moves, a unit vector.
    pub(super) up: Vec3,
    /// How far it moves.
    pub(super) rise: f64,
    /// The cone's circle: its centre and radius, and the radius's change per unit of height
    /// along `up`, below 0.
    pub(super) side: (Vec3, f64, f64),
    /// The cylinder's circle: its centre and radius.
    pub(super) wall: (Vec3, f64),
}

/// (not in the fork, solidcraft#29693) Where the plane `planes[0]` moves to the parallel
/// `planes[1]`, the cone `side` narrowing on the way and the cylinder `wall`, both square to it,
/// are circles that cross in the old plane and lie outside each other in the new one, by more
/// than `tolerance`, the side's still of a radius over `tolerance` ([`section_circle`]). The
/// side's radius is linear in the height, so the two part once. `None` for anything else.
///
/// # Errors
///
/// Those of the surfaces' exact classes.
pub(super) fn sections_apart(
    k: &Kernel,
    planes: [&Surface; 2],
    side: &Surface,
    wall: &Surface,
    tolerance: f64,
) -> Result<Option<SectionsApart>> {
    let class = |s: &Surface| exact_class(k, s, tolerance);
    let (
        Some(Exact::Plane(old)),
        Some(Exact::Plane(new)),
        Some(Exact::Quadric(side)),
        Some(Exact::Quadric(wall)),
    ) = (
        class(planes[0])?,
        class(planes[1])?,
        class(side)?,
        class(wall)?,
    )
    else {
        return Ok(None);
    };
    if sections_part(old, new, &side, &wall, tolerance).is_none() {
        return Ok(None);
    }
    let n = new.normal;
    let up = if n.dot(new.point - old.point) > 0.0 {
        n
    } else {
        n * -1.0
    };
    let circle = |q: &Implicit| section_circle(new.point, up, q, tolerance);
    let (Some(side), Some((centre, radius, straight))) = (circle(&side), circle(&wall)) else {
        return Ok(None);
    };
    let between = centre - side.0;
    let apart = (between - up * between.dot(up)).length() - side.1 - radius;
    let left = straight == 0.0 && side.2 < 0.0 && side.1 > tolerance && apart > tolerance;
    Ok(left.then_some(SectionsApart {
        up,
        rise: up.dot(new.point - old.point),
        side,
        wall: (centre, radius),
    }))
}

/// (not in the fork, solidcraft#29693) Whether `surfaces` are one cone or cylinder square to `up`
/// between the heights `heights` over `at`: at both ends their circles ([`section_circle`]) are
/// the same within `tolerance`, and so at every height between, where centres and radii are
/// linear.
///
/// # Errors
///
/// Those of the surfaces' exact classes.
pub(super) fn one_cone(
    k: &Kernel,
    surfaces: [&Surface; 2],
    at: Vec3,
    up: Vec3,
    heights: [f64; 2],
    tolerance: f64,
) -> Result<bool> {
    let (Some(Exact::Quadric(a)), Some(Exact::Quadric(b))) = (
        exact_class(k, surfaces[0], tolerance)?,
        exact_class(k, surfaces[1], tolerance)?,
    ) else {
        return Ok(false);
    };
    Ok(heights.iter().all(|&h| {
        let circle = |q: &Implicit| section_circle(at + up * h, up, q, tolerance);
        let (Some((p, r, _)), Some((q, t, _))) = (circle(&a), circle(&b)) else {
            return false;
        };
        p.distance(q) <= tolerance && (r - t).abs() <= tolerance
    }))
}

/// (not in the fork, solidcraft#29693) Whether `surface` runs along the unit vector `up` near
/// `at`: a plane or cylinder that is its own image moved that way, within `tolerance` over the
/// sizes in play.
///
/// # Errors
///
/// Those of the surface's exact class.
pub(super) fn runs_along(
    k: &Kernel,
    surface: &Surface,
    up: Vec3,
    at: Vec3,
    tolerance: f64,
) -> Result<bool> {
    Ok(match exact_class(k, surface, tolerance)? {
        Some(Exact::Plane(plane)) => {
            let size = (at - plane.point).length().max(1.0);
            plane.normal.dot(up).abs() * size <= tolerance
        }
        Some(Exact::Quadric(q)) => {
            section_circle(at, up, &q, tolerance).is_some_and(|(_, _, slope)| slope == 0.0)
        }
        _ => false,
    })
}

/// (not in the fork, solidcraft#29693) Whether the band of the cylinder `wall` (a point of its
/// axis and its radius) along `up`, between the heights `heights` over that point, lies more than
/// `tolerance` (less than 0: up to so far past the face) inside the material of the face on `surface` whose outward normal at `at` is
/// `outward`. Exact for a plane, and for a cone or cylinder whose axis runs along `up`, where the
/// two are circles about fixed centres at each height, of radii linear in it: the band's two ends
/// decide. For another surface, whether [`beyond_surface`] proves it of the band's box; `false`
/// where nothing is decided.
///
/// # Errors
///
/// Those of the surface's exact class.
pub(super) fn band_within(
    k: &Kernel,
    surface: &Surface,
    (at, outward): (Vec3, Vec3),
    up: Vec3,
    (centre, radius): (Vec3, f64),
    heights: [f64; 2],
    tolerance: f64,
) -> Result<bool> {
    let ends = heights.map(|h| centre + up * h);
    match exact_class(k, surface, tolerance)? {
        Some(Exact::Plane(plane)) => {
            let out = if plane.normal.dot(outward) > 0.0 {
                plane.normal
            } else {
                plane.normal * -1.0
            };
            // the farthest a circle square to `up` reaches along the normal
            let reach = radius * out.cross(up).length();
            return Ok(ends
                .iter()
                .all(|&p| out.dot(p - plane.point) + reach < -tolerance));
        }
        Some(Exact::Quadric(q)) => {
            let sections = ends.map(|p| section_circle(p, up, &q, tolerance));
            if let [Some(low), Some(high)] = sections {
                let across = at - low.0;
                let solid_inside = (across - up * across.dot(up)).dot(outward) > 0.0;
                return Ok([(ends[0], low), (ends[1], high)]
                    .iter()
                    .all(|(p, (other, r, _))| {
                        let d = (*p - *other).length();
                        let room = if solid_inside {
                            r - d - radius
                        } else {
                            d - r - radius
                        };
                        *r > 0.0 && room > tolerance
                    }));
            }
        }
        _ => {}
    }
    let grow = tolerance.max(0.0);
    let extent = super::covered_recess::band_box(centre, up, radius, heights, grow);
    beyond_surface(k, surface, at, outward * -1.0, &extent, grow)
}

/// (not in the fork, solidcraft#29693) How far the plane `old` of a moved face could move towards
/// its new plane `new` before the two kept cones `a` and `c` (a cylinder is one with
/// `tan_angle = 0`), which cross in `old`, no longer meet in it, where `new` is at or past
/// that: a notch in a cone's top rim ends in the cone's side at some height, and a top raised
/// past it has no corner there.
///
/// With both axes square to the plane, each is a circle in it, about a fixed centre, whose
/// radius changes linearly with the plane's height `s`: `r + m s`. The circles cross while
/// `|r_a - r_c| < d < r_a + r_c`, `d` the distance between the axes, so they part at the
/// nearest root of `r_a + r_c = d` or `r_a - r_c = ±d` on the side the plane moves to.
/// Neither radius reaches zero before it, as circles one of which is a point do not cross.
/// `None` for other surfaces, a plane that turns, an axis tilted by more than what moves a
/// point by `tolerance` over the sizes in play, circles that do not cross in `old`, or a
/// plane that stops short of where they part by more than `tolerance`.
fn sections_part(
    old: Tangent,
    new: Tangent,
    a: &Implicit,
    c: &Implicit,
    tolerance: f64,
) -> Option<f64> {
    let n = new.normal;
    if old.normal.cross(n).length() > EFF_ZERO {
        return None;
    }
    let (centre_a, ra, ma) = section_circle(old.point, n, a, tolerance)?;
    let (centre_c, rc, mc) = section_circle(old.point, n, c, tolerance)?;
    let between = centre_c - centre_a;
    let d = (between - n * between.dot(n)).length();
    let crossing = (ra - rc).abs() < d && d < ra + rc;
    if !crossing {
        return None;
    }
    let moved = n.dot(new.point) - n.dot(old.point);
    let largest = [
        (d - ra - rc) / (ma + mc),
        (d - ra + rc) / (ma - mc),
        (-d - ra + rc) / (ma - mc),
    ]
    .into_iter()
    .filter(|s| s.is_finite() && s * moved > 0.0)
    .map(f64::abs)
    .min_by(f64::total_cmp)?;
    // within the tolerance of where they part they touch: no corner to resolve there either
    (moved.abs() >= largest - tolerance).then_some(largest)
}

/// The most bands of heights [`ruling_meets`] tries (as many as Krawczyk's operator widens
/// its box, `KRAWCZYK_STEPS`; two decide a ruling tangent to rounding).
const RULING_BANDS: usize = 8;

/// Where the plane `plane` and two quadrics `a` and `c` meet at a corner, from the vertex `p`,
/// where the plane is tangent to one of them, a cone (a cylinder is one with `tan_angle = 0`),
/// along a ruling: a round and the wall it rounds, each drafted, crossed by a third face.
/// Krawczyk's operator cannot prove that meeting ([`quadric::meet`]): the cone's gradient is
/// parallel to the plane's normal all along the ruling, so the three gradients are dependent at the
/// corner.
///
/// Each cone of the two is taken as the ruled one, on either side of its axis
/// ([`ruling_meets`]); every bound found holds, and the smallest is returned. `None` where
/// the plane is tangent to neither within `tolerance`, or the ruling's meeting with the other
/// quadric is not decided.
fn tangent_ruling_meet(
    plane: Tangent,
    a: &Implicit,
    c: &Implicit,
    p: Vec3,
    tolerance: f64,
) -> Option<f64> {
    let mut best: Option<f64> = None;
    for (ruled, other) in [(a, c), (c, a)] {
        for sigma in [1.0, -1.0] {
            if let Some(reach) = ruling_meets(plane, ruled, other, p, sigma, tolerance) {
                best = Some(best.map_or(reach, |least| least.min(reach)));
            }
        }
    }
    best
}

/// [`tangent_ruling_meet`] for the cone `ruled`, its generator on the side `sigma` (1 or −1)
/// of its axis that the plane's normal leans to, and the quadric `other`.
///
/// With `v = x − o`, `z = a·v` and `a·a = 1 − δ` (`δ` kept exactly), the cone's polynomial is
/// `|v⊥|² = ρ(z)² − μ z²` for `v⊥` the part of `v` square to the axis and `ρ(z) = r + t z`:
/// `μ = δ / (1 − δ)` for the one [`quadric::meet`] takes and `δ² / (1 − δ)` for the
/// projected form `|v − a z|² − ρ²`, so `|μ| ≤ |δ| / (1 − |δ|)` holds whichever a line is
/// met on ([`along_line`]), and its radius `R(z)` is within `|μ| z² / ρ` of `ρ` where
/// `ρ > 0`. Split the plane's normal `ν = m a / (a·a) + S e`
/// (`m = ν·a`, `e` a unit vector square to `a`). A point of the cone at height `z` and angle
/// `θ` from `e` about the axis is `S R (cos θ − σ)` higher over the plane than the
/// generator's point `g(z) = o + z a / (a·a) + σ R e`, whose own height is
/// `H(z) = h₀ + κ z + σ S (R − ρ)`, `h₀ = ν·(o − q) + σ S r`, `κ = m / (a·a) + σ S t`. So a
/// point of the cone at height `z` is on the plane exactly where
/// `σ S R (1 − σ cos θ) = H(z)`, at `R √(2 (1 − σ cos θ)) = √(2 R σH / S)` from `g(z)`: the
/// plane's whole section of the cone at that height, at any angle between them, and none
/// where `σH < 0`. `h₀ = κ = 0` is the plane tangent along the generator, its section the
/// generator alone.
///
/// Over the heights `Z` of the points within `h` of `p` (`a·(p − o) ± |a| h`), where `ρ > 0`
/// and `|H| ≤ tolerance |ν|` (the generator within the B-rep's tolerance of the plane: they
/// touch along it, as a line that near a quadric does, [`Plan::Touch`]), every point of the
/// section is therefore within `W = √(2 R [σH]⁺ / S) + |μ| Z² / ρ` of the straight line
/// `o + z a / (a·a) + σ ρ(z) e` at its own height. A common point of the three surfaces
/// there is on a line `x₀′ + τ D`, `x₀′` within `W` of that line's point at `p`'s height and
/// `D = a / (a·a) + σ t e`, and on `other`: `τ` is a root of that line's quadratic
/// ([`along_line`], taken over the box of `x₀′`; [`plan_of`]), and the point is within the
/// root's enclosure. The bound `d` is the farthest such point from `p` (the nearest root's
/// where two are certified, as at a corner of two planes and a quadric). It holds within
/// `h` of `p`, so it is returned where `d ≤ h`; else `h = 2 d` is tried, from `h = 0`, at
/// most [`RULING_BANDS`] times.
///
/// It bounds the meeting if there is one: surfaces tangent to rounding may share no point,
/// as with [`Plan::Cover`]. `None` for a ruled surface that is no cone, an axis along the
/// plane's normal, a plane farther than the tolerance from the generator, a band that
/// reaches the apex, or a meeting with `other` not decided or apart. All in rounded
/// interval arithmetic.
fn ruling_meets(
    plane: Tangent,
    ruled: &Implicit,
    other: &Implicit,
    p: Vec3,
    sigma: f64,
    tolerance: f64,
) -> Option<f64> {
    type V = [Ivl; 3];
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *ruled
    else {
        return None;
    };
    let iv = |v: Vec3| -> V { [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)] };
    let sub = |x: V, y: V| -> V { [x[0] - y[0], x[1] - y[1], x[2] - y[2]] };
    let add = |x: V, y: V| -> V { [x[0] + y[0], x[1] + y[1], x[2] + y[2]] };
    let scale = |x: V, s: Ivl| -> V { [x[0] * s, x[1] * s, x[2] * s] };
    let dot = |x: V, y: V| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
    let norm2 = |x: V| x[0].square() + x[1].square() + x[2].square();
    let still = |x: V| -> Dv {
        let [x, y, z] = x.map(|v| Di {
            v,
            d: Ivl::from(0.0),
        });
        Dv { x, y, z }
    };
    let (one, two, sign) = (Ivl::from(1.0), Ivl::from(2.0), Ivl::from(sigma));
    let (o, ax, nu, pv) = (iv(origin), iv(axis), iv(plane.raw), iv(p));
    let (r, t) = (Ivl::from(radius), Ivl::from(tan_angle));
    let delta = quadric::norm_defect(axis)?;
    let aa = one - delta;
    // |μ| at most, for |δ| below 1 (a divisor holding zero gives the whole line, and one
    // below zero a bound of the wrong sign: an axis that far from unit is refused below)
    let defect = Ivl::from(delta.mag());
    let room = one - defect;
    let mu = if delta.mag() == 0.0 {
        0.0
    } else {
        (defect / room).hi
    };
    let m = dot(nu, ax);
    let across = sub(nu, scale(ax, m / aa));
    let s2 = norm2(across);
    if !(aa.is_positive() && room.is_positive() && s2.is_positive() && mu.is_finite()) {
        return None;
    }
    let s = s2.sqrt();
    let e = scale(across, one / s);
    let h0 = dot(nu, sub(o, iv(plane.point))) + sign * s * r;
    let kappa = m / aa + sign * s * t;
    let limit = (Ivl::from(tolerance) * norm2(nu).sqrt()).lo;
    // the straight line at the vertex's height, and its direction per unit of height
    let zp = dot(ax, sub(pv, o));
    let zc = Ivl::from(zp.mid());
    let base = add(add(o, scale(ax, zc / aa)), scale(e, sign * (r + t * zc)));
    let along = add(scale(ax, one / aa), scale(e, sign * t));
    let bound = |h: f64| -> Option<f64> {
        let half = (aa.sqrt() * Ivl::from(h)).hi;
        let z = zp + Ivl::new(-half, half);
        let rho = r + t * z;
        let lost = Ivl::from(mu) * z.square();
        if !(rho.is_positive() && (rho.square() - lost).is_positive()) {
            return None;
        }
        let slip = (lost / rho).hi;
        let swing = Ivl::new(-slip, slip);
        let height = h0 + kappa * z + s * swing;
        // (a height not a number is not within the limit)
        let touching = height.mag() <= limit;
        if !touching {
            return None;
        }
        let around = rho + swing;
        let strip = (two * around * sign * height / s).hi.max(0.0);
        let width = round_up(Ivl::from(strip).sqrt().hi + slip);
        if !width.is_finite() {
            return None;
        }
        let x0 = base.map(|x| x + Ivl::new(-width, width));
        let from = sub(x0, pv);
        // (no foot of `p`: the distance is taken on the points themselves, below)
        let line = Trace {
            x0: still(x0),
            foot2: Di {
                v: norm2(from),
                d: Ivl::from(0.0),
            },
            u: still(along),
            rises: None,
        };
        let q = along_line(other, &line)?;
        let middle = || (Di::constant(0.0) - q.b) / (Di::constant(2.0) * q.a);
        let taus: Vec<Ivl> = match plan_of(&line, &q, other, tolerance) {
            Plan::Roots {
                positive,
                roots: which,
            } => {
                let found = roots(&q, positive);
                which
                    .iter()
                    .map(|&i| found.get(i).copied().flatten().map(|tau| tau.v))
                    .collect::<Option<_>>()?
            }
            Plan::Touch => vec![middle().v],
            Plan::Cover => {
                let disc = discriminant(&q).v.hi.max(0.0);
                let spread = (Ivl::from(disc).sqrt() / (two * Ivl::from(q.a.v.mig()))).hi;
                vec![middle().v + Ivl::new(-spread, spread)]
            }
            Plan::Apart | Plan::Unknown => return None,
        };
        let mut nearest = f64::INFINITY;
        for tau in taus {
            let far = norm2(add(from, scale(along, tau))).sqrt().hi;
            if !far.is_finite() {
                return None;
            }
            nearest = nearest.min(far);
        }
        nearest.is_finite().then_some(nearest)
    };
    let mut h = 0.0_f64;
    for _ in 0..RULING_BANDS {
        let d = bound(h)?;
        if d <= h {
            return Some(d);
        }
        h = round_up(2.0 * d);
    }
    None
}

/// (not in the fork, solidcraft#29693) The reason a corner of a plane and two quadrics, the
/// `three` surfaces of `faces`, has no proved meeting, where the plane's face moves and the
/// quadrics' stay, and the two no longer meet in the moved plane ([`sections_part`]):
/// [`OffsetFailure::PastSide`], naming the quadric of the smaller section (the notch) and how
/// far the plane could move. `None` otherwise.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the old plane's exact class.
fn corner_sections_part(
    k: &Kernel,
    b: &Brep,
    faces: [Option<FaceId>; 3],
    three: [&Exact; 3],
    is_moved: &dyn Fn(Option<FaceId>) -> bool,
    tolerance: f64,
) -> Result<Option<SolidError>> {
    let mut plane = None;
    let mut walls = Vec::new();
    for (&f, c) in faces.iter().zip(three) {
        let Some(f) = f else {
            return Ok(None);
        };
        match c {
            Exact::Plane(t) if is_moved(Some(f)) => plane = Some((f, *t)),
            Exact::Quadric(q) if !is_moved(Some(f)) => walls.push((f, q)),
            _ => return Ok(None),
        }
    }
    let (Some((face, new)), &[(first, a), (second, c)]) = (plane, walls.as_slice()) else {
        return Ok(None);
    };
    let old = match crate::topology::face::p2::surface(b, face)? {
        Some(s) => exact_class(k, s, tolerance)?,
        None => None,
    };
    let Some(Exact::Plane(old)) = old else {
        return Ok(None);
    };
    let Some(largest) = sections_part(old, new, a, c, tolerance) else {
        return Ok(None);
    };
    let radius = |q: &Implicit| match *q {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => radius + tan_angle * (old.point - origin).dot(axis),
        _ => f64::INFINITY,
    };
    let side = if radius(a) <= radius(c) {
        first
    } else {
        second
    };
    let why = OffsetFailure::PastSide {
        face,
        side,
        largest,
    };
    Ok(Some(Failure::new(LOCAL_OP, why).into_error()))
}

/// (not in the fork, solidcraft#18252) The reason a corner of two planes and a cone or
/// cylinder, the `three` surfaces of `faces` at `vertex` (`p`), whose planes' line is proved
/// apart from the quadric ([`CornerMeeting::Nowhere`] on a line `line` says exists), has
/// nowhere to go: the quadric's face stays, a plane's face moves, its old plane crossed the
/// quadric at the vertex (more than `tangent_sine` from tangent: a sharp edge, not a tangent
/// one the move carries along), and its new plane and the quadric have no common point within
/// more than the B-rep tolerance of the vertex ([`quadric::plane_apart_near`]): the moved
/// plane passes the kept wall there (a notch through the rim of a drafted block's side,
/// passed leaning in or left inside the top leaning out), so the vertex has no image and the
/// wall would have to be cut back or closed ([`OffsetFailure::SideMissesFace`]). `None`
/// otherwise: the corner adds no reach, as before.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the old plane's exact class.
#[allow(clippy::too_many_arguments)] // the corner's context
fn corner_passes_wall(
    k: &Kernel,
    b: &Brep,
    vertex: crate::topology::VertexId,
    p: Vec3,
    faces: [Option<FaceId>; 3],
    three: [&Exact; 3],
    is_moved: &dyn Fn(Option<FaceId>) -> bool,
    tangent_sine: f64,
) -> Result<Option<SolidError>> {
    let mut wall = None;
    let mut planes = Vec::new();
    for (&f, c) in faces.iter().zip(three) {
        match c {
            Exact::Plane(t) => planes.push((f, *t)),
            Exact::Quadric(q) => wall = Some((f, *q)),
            _ => return Ok(None),
        }
    }
    let (Some((side, q)), [_, _]) = (wall, planes.as_slice()) else {
        return Ok(None);
    };
    let Some(side) = side.filter(|_| !is_moved(side)) else {
        return Ok(None);
    };
    let Some(gradient) = quadric::gradient_at(&q, p) else {
        return Ok(None);
    };
    let g = [gradient.x.v, gradient.y.v, gradient.z.v];
    for (face, plane) in planes {
        let Some(face) = face.filter(|_| is_moved(face)) else {
            continue;
        };
        // the old plane, crossing the wall at the vertex
        let old = match crate::topology::face::p2::surface(b, face)? {
            Some(s) => exact_class(k, s, b.tolerance())?,
            None => None,
        };
        let Some(Exact::Plane(old)) = old else {
            continue;
        };
        let n = [old.raw.x, old.raw.y, old.raw.z].map(Ivl::from);
        let cross = [
            n[1] * g[2] - n[2] * g[1],
            n[2] * g[0] - n[0] * g[2],
            n[0] * g[1] - n[1] * g[0],
        ];
        let square = |v: [Ivl; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
        let sine = (tangent_sine * tangent_sine).max(EFF_ZERO);
        let bound = Ivl::from(sine) * square(n) * square(g);
        // (a bound not a number decides nothing: not transverse)
        let transverse = square(cross).lo > bound.hi;
        if !transverse {
            continue;
        }
        let clear =
            quadric::plane_apart_near(plane.point, plane.raw, &q, p).filter(|&h| h > b.tolerance());
        if let Some(clear) = clear {
            let why = OffsetFailure::SideMissesFace {
                face,
                side,
                vertex,
                clear,
            };
            return Ok(Some(Failure::new(LOCAL_OP, why).into_error()));
        }
    }
    Ok(None)
}

/// A vertex of a face whose corner [`corner`] bounds, with the tolerances it decides by.
#[derive(Debug, Clone, Copy)]
struct Corner {
    vertex: crate::topology::VertexId,
    own: Option<FaceId>,
    tangent_sine: f64,
    tolerance: f64,
}

/// The reach and the move at a vertex of the face ([`local_extension_reach`]): where a face
/// there moves, every face there must be of a class (`class_of`), and the meetings of the
/// face's surface with every two others (three planes; two planes and a quadric or a net; a
/// plane, a quadric and a net; a plane and two nets; a quadric and two nets that share a
/// boundary row; two quadrics and a net, nowhere for
/// one or parallel quadrics; a plane and two quadrics, on a kept
/// straight edge where present and its third's new surface a plane, nowhere for parallel
/// quadrics, on the radical plane of two
/// cylinders on one axis direction or of a cone and a cylinder on one axis line, or the farther
/// of the two of a sphere and a cylinder whose axis holds its centre
/// ([`quadric::Radical::planes`]), otherwise by [`quadric::meet`], or on the ruling a
/// plane touches one of them along where that proves nothing ([`tangent_ruling_meet`]);
/// three quadrics nowhere where two are parallel; a torus with a plane and a quadric, with
/// two planes (nowhere for parallel planes), with a plane and another torus or with two more
/// curved surfaces (nowhere for two parallel quadrics), and three quadrics no two of which
/// are parallel, by [`quadric::meet`] except where two cylinders meet along a
/// tangent ruling ([`CylinderRuling`]), one torus in two faces and a third nowhere;
/// anything else, or a meeting with a net not proved, is `refuse`d), and each moved
/// surface's distance from the vertex (a moved net's: the farthest meeting found on it
/// there), are taken into `found`. Decisions about near-parallel pairs record their
/// balls of validity in `horizons`.
#[allow(clippy::too_many_arguments)] // the corner's context and its two outputs
fn corner(
    k: &Kernel,
    b: &Brep,
    at: &Corner,
    is_moved: &dyn Fn(Option<FaceId>) -> bool,
    class_of: &mut dyn FnMut(&Brep, Option<FaceId>) -> Result<Exact>,
    standing: &mut StandingOf<'_>,
    refuse: &dyn Fn() -> SolidError,
    found: &mut LocalReach,
    horizons: &mut Vec<Horizon>,
) -> Result<()> {
    let around = faces_around(b, at.vertex, at.own)?;
    // a corner of faces that all stay stays: it adds nothing
    if !(is_moved(at.own) || around.iter().any(|&f| is_moved(Some(f)))) {
        return Ok(());
    }
    let p = crate::topology::vertex::point(b, at.vertex)?;
    let a = class_of(b, at.own)?;
    let mut others = Vec::new();
    // a moved net's move at the vertex is bounded by the meetings on it, below
    let mut moved_nets = Vec::new();
    if is_moved(at.own) && matches!(a, Exact::Net(_)) {
        moved_nets.push(None);
    }
    for &f in &around {
        let c = class_of(b, Some(f))?;
        if is_moved(Some(f)) {
            match point_distance(p, &c) {
                Some(shift) => found.shift = found.shift.max(shift),
                // a moved torus whose distance from the vertex is not known has no bound
                None if matches!(c, Exact::Torus(_)) => return Err(refuse()),
                None => moved_nets.push(Some(f)),
            }
        }
        others.push((f, c));
    }
    // one face besides the own one (a seam's end, the own face on both sides of the seam):
    // no three surfaces meet here, only the two along the edges through the vertex, whose
    // pieces bound the meeting up to their ends, the vertex included (#22809: a drafted
    // extrusion's closed side under its cap)
    if others.len() < 2 {
        return Ok(());
    }
    let certified = |meeting| match meeting {
        CornerMeeting::Within(reach) => Ok(Some(reach)),
        CornerMeeting::Nowhere => Ok(None),
        CornerMeeting::Uncertified => Err(refuse()),
    };
    // the largest meeting on each moved net, `None` until one is found
    let mut on_nets: Vec<Option<f64>> = vec![None; moved_nets.len()];
    for (i, (fc, c)) in others.iter().enumerate() {
        for (fd, d) in others.iter().skip(i + 1) {
            let three = [&a, c, d];
            let planes: Vec<Tangent> = three
                .iter()
                .filter_map(|x| match x {
                    Exact::Plane(t) => Some(*t),
                    _ => None,
                })
                .collect();
            let quadrics: Vec<Implicit> = three
                .iter()
                .filter_map(|x| match x {
                    Exact::Quadric(q) => Some(*q),
                    _ => None,
                })
                .collect();
            let nets: Vec<&net::Net> = three
                .iter()
                .filter_map(|x| match x {
                    Exact::Net(n) => Some(&**n),
                    _ => None,
                })
                .collect();
            // a torus is bounded at a corner with a plane and a quadric, with two planes, with
            // a plane and another torus, or with two more curved surfaces, below
            let tori: Vec<Implicit> = three
                .iter()
                .filter_map(|x| match x {
                    Exact::Torus(t) => Some(*t),
                    _ => None,
                })
                .collect();
            // one torus in two faces (a ring's face split along its seams) and a plane or a
            // quadric meet in no one point: the edges' meetings stand, as for one quadric in
            // two faces below
            let one_torus = tori
                .iter()
                .enumerate()
                .any(|(i, t)| tori.iter().skip(i + 1).any(|u| u == t));
            if one_torus && nets.is_empty() {
                continue;
            }
            let torus_corner = matches!(
                (planes.len(), quadrics.len(), nets.len(), tori.len()),
                (1, 1, 0, 1)
                    | (2, 0, 0, 1)
                    | (1, 0, 0, 2)
                    | (0, 2, 0, 1)
                    | (0, 1, 0, 2)
                    | (0, 0, 0, 3)
            );
            if !tori.is_empty() && !torus_corner {
                return Err(refuse());
            }
            // three surfaces that all stay meet at the vertex as it stands: they add nothing,
            // as a corner of faces that all stay (#29698: a square pad's two kept sides, whose
            // edge runs within tolerance of a kept cylinder and parallel to its axis, meet the
            // cylinder along the whole edge, and their line with it has no certified plan)
            if !(is_moved(at.own) || is_moved(Some(*fc)) || is_moved(Some(*fd))) {
                continue;
            }
            // (solidcraft#39008) the three as they stand, in the order of the new ones above, a
            // plane's normal turned as its new one's
            let mut were_planes = Vec::new();
            let mut were_quadrics = Vec::new();
            let mut were_tori = Vec::new();
            if nets.is_empty() && planes.len() < 3 {
                for (f, x) in [at.own, Some(*fc), Some(*fd)].into_iter().zip(three) {
                    let was = standing(b, f)?;
                    let stays = !is_moved(f);
                    match x {
                        Exact::Plane(t) => {
                            let was = was.map(|was| crossing::turned_as(was, t));
                            were_planes.push((was, stays));
                        }
                        Exact::Quadric(_) => were_quadrics.push((was, stays)),
                        Exact::Torus(_) => were_tori.push((was, stays)),
                        Exact::Net(_) => {}
                    }
                }
            }
            let stood = |of: &[Stood], i: usize| of.get(i).copied().unwrap_or((None, false));
            let was = |of: &[Stood], i: usize| stood(of, i).0;
            let turn = |three| crossing::corner_turn(p, three, at.tangent_sine);
            // of the first two in a section on the third
            let sense = |[(a, first), (c, second), (e, _)]: [Stood; 3]| {
                turn([a, c, e]).map(|turn| crossing::Sense {
                    turn,
                    stays: [first, second],
                })
            };
            let reach = match (planes.as_slice(), quadrics.as_slice(), nets.as_slice()) {
                (&[x, y, z], [], []) => corner_of(x, y, z, at.tangent_sine)
                    .map(|meeting| corner_distance(p, meeting, [x, y, z])),
                // a plane, a torus and a quadric (solidcraft#29694: a notch across the rim
                // of a half torus's flat face): where the torus and the quadric meet in the
                // plane, proved by Krawczyk's operator as for two quadrics
                (&[plane], [q], []) => {
                    let [t] = tori.as_slice() else {
                        return Err(refuse());
                    };
                    let section =
                        quadric::Section::corner(p, plane.point, plane.raw).turning(sense([
                            stood(&were_tori, 0),
                            stood(&were_quadrics, 0),
                            stood(&were_planes, 0),
                        ]));
                    match quadric::meet(k, t, q, section, section, Ivl::from(0.0))? {
                        Some(meeting) => Some(meeting.distance.hi),
                        None => return Err(refuse()),
                    }
                }
                // two planes and a torus (a ring through a block's edge): where the torus
                // meets the planes' line, proved the same way with the first plane in the
                // quadric's place; planes that meet in no line near the vertex meet the
                // torus in no one point, as they do a quadric ([`corner_with_quadric`])
                (&[x, y], [], []) => {
                    let [t] = tori.as_slice() else {
                        return Err(refuse());
                    };
                    if planes_line(p, x, y, at.tangent_sine).is_none() {
                        None
                    } else {
                        let flat = Implicit::Plane {
                            origin: x.point,
                            normal: x.raw,
                        };
                        let section = quadric::Section::corner(p, y.point, y.raw).turning(sense([
                            stood(&were_tori, 0),
                            stood(&were_planes, 0),
                            stood(&were_planes, 1),
                        ]));
                        match quadric::meet(k, t, &flat, section, section, Ivl::from(0.0))? {
                            Some(meeting) => Some(meeting.distance.hi),
                            None => return Err(refuse()),
                        }
                    }
                }
                // a plane and two tori (two rings crossing in a flat face): where the tori
                // meet in the plane, proved the same way
                (&[plane], [], []) => {
                    let [t, u] = tori.as_slice() else {
                        return Err(refuse());
                    };
                    let section =
                        quadric::Section::corner(p, plane.point, plane.raw).turning(sense([
                            stood(&were_tori, 0),
                            stood(&were_tori, 1),
                            stood(&were_planes, 0),
                        ]));
                    match quadric::meet(k, t, u, section, section, Ivl::from(0.0))? {
                        Some(meeting) => Some(meeting.distance.hi),
                        None => return Err(refuse()),
                    }
                }
                // three curved surfaces, a torus among them (a ring where two bosses cross):
                // where all three meet, proved the same way with the third's equation in the
                // plane's place; two parallel quadrics meet the torus in no one point, and
                // the edges' meetings stand
                (&[], _, []) if !tori.is_empty() => {
                    let curved: Vec<Implicit> = quadrics.iter().chain(&tori).copied().collect();
                    let [a, c, e] = curved.as_slice() else {
                        return Err(refuse());
                    };
                    if let Some(near) = two_parallel(&quadrics, at.tolerance, p) {
                        horizons.extend(near);
                        None
                    } else {
                        let section = quadric::Section::surfaces(p, *e);
                        match quadric::meet(k, a, c, section, section, Ivl::from(0.0))? {
                            Some(meeting) => Some(meeting.distance.hi),
                            None => return Err(refuse()),
                        }
                    }
                }
                (&[x, y], [q], []) => {
                    let rises = turn([
                        was(&were_quadrics, 0),
                        was(&were_planes, 0),
                        was(&were_planes, 1),
                    ]);
                    let meeting =
                        corner_with_quadric(p, x, y, (q, rises), at.tangent_sine, at.tolerance);
                    match meeting {
                        CornerMeeting::Within(reach) => Some(reach),
                        // (solidcraft#18252) the planes' line apart from the quadric at a
                        // corner of three faces: a moved plane that passes a kept wall
                        // there is refused naming the wall, where that is proved
                        CornerMeeting::Nowhere
                            if others.len() == 2
                                && planes_line(p, x, y, at.tangent_sine).is_some() =>
                        {
                            let faces = [at.own, Some(*fc), Some(*fd)];
                            let named = corner_passes_wall(
                                k,
                                b,
                                at.vertex,
                                p,
                                faces,
                                three,
                                is_moved,
                                at.tangent_sine,
                            )?;
                            if let Some(named) = named {
                                return Err(named);
                            }
                            None
                        }
                        CornerMeeting::Nowhere => None,
                        CornerMeeting::Uncertified => return Err(refuse()),
                    }
                }
                (&[x, y], [], [n]) => {
                    let hit = corner_with_net(p, x, y, n, at.tangent_sine, at.tolerance, horizons)?;
                    certified(hit)?
                }
                (&[x], [q], [n]) => {
                    let mut quadric = None;
                    let mut net = None;
                    for (face, surface) in [at.own, Some(*fc), Some(*fd)].into_iter().zip(three) {
                        match surface {
                            Exact::Quadric(_) if !is_moved(face) => quadric = face,
                            Exact::Net(_) if !is_moved(face) => net = face,
                            _ => {}
                        }
                    }
                    // Opposite signs on the shared trim identify a corner on the kept edge.
                    let rail = match (quadric, net, others.len()) {
                        (Some(qf), Some(nf), 2) => {
                            kept_rail_corner(k, b, at, p, (qf, nf, n), x, q)?
                        }
                        _ => None,
                    };
                    if rail.is_some() {
                        rail
                    } else {
                        let via_ruling = match tangent_ruling(p, x, q, at.tolerance) {
                            Some(line) => match line_with_net(line, n)? {
                                CornerMeeting::Within(reach) => Some(reach),
                                CornerMeeting::Nowhere | CornerMeeting::Uncertified => None,
                            },
                            None => None,
                        };
                        match via_ruling {
                            Some(reach) => Some(reach),
                            None => Some(
                                net::plane_quadric_and_net_meet(n, q, x.point, x.raw, p)?
                                    .ok_or_else(refuse)?,
                            ),
                        }
                    }
                }
                (&[x], [], [m, n]) => {
                    let meeting = net::plane_and_nets_meet(m, n, x.point, x.raw, p)?;
                    // two nets tangent along the row they share: the row crosses the plane
                    // at the corner
                    let meeting = if let Some(reach) = meeting {
                        Some(reach)
                    } else {
                        let mut nearest: Option<f64> = None;
                        for side in m.shared_rows(n, at.tolerance) {
                            if let Some(reach) = m.row_meets(side, x.point, x.raw, p)? {
                                nearest = Some(nearest.map_or(reach, |d| d.min(reach)));
                            }
                        }
                        nearest
                    };
                    Some(meeting.ok_or_else(refuse)?)
                }
                // a quadric and two nets that run on into each other (solidcraft#11377: a
                // spring's helical walls, stored in half-turn pieces, at the seam between two
                // of them): where the row the nets share crosses the quadric; nets that share
                // no row at the vertex stay refused
                (&[], [q], [m, n]) => {
                    let meeting = net::quadric_and_joined_nets_meet(m, n, q, p, at.tolerance)?;
                    Some(meeting.ok_or_else(refuse)?)
                }
                // two quadrics and a net: where the net crosses the quadrics' meeting; one
                // quadric surface (a cylinder in pieces, each its own copy) or two parallel
                // ones meet the net in no one point, and the edges' meetings stand, as for a
                // plane below (parallel taken either way round: the same from every face).
                // A moved net's move there is then the edges' too: the face's edges through
                // the vertex beside the net bound it over their whole length, ends included
                // (a moved net's shift is the reach of an edge beside it)
                (&[], [a, c], [n]) => {
                    // (#30105) parallel as the edges and the corners of quadrics take it: a
                    // piece's axis a few roundings off its neighbour's (the root of a thread on
                    // a tilted rod, or of an M16 thread along Z) is one surface within the ball
                    // its decision holds in
                    if let Some(near) = two_parallel(&[*a, *c], at.tolerance, p) {
                        horizons.extend(near);
                        for (on, which) in on_nets.iter_mut().zip(&moved_nets) {
                            if which.is_none_or(|w| w == *fc || w == *fd) {
                                *on = Some(on.unwrap_or(0.0));
                            }
                        }
                        None
                    } else {
                        let via_ruling = match CylinderRuling::of(p, a, c, at.tolerance) {
                            Some(ruling) => {
                                match ruling.meet(p, at.tolerance, |line| line_with_net(line, n))? {
                                    CornerMeeting::Within(reach) => Some(reach),
                                    CornerMeeting::Nowhere | CornerMeeting::Uncertified => None,
                                }
                            }
                            None => None,
                        };
                        match via_ruling {
                            Some(reach) => Some(reach),
                            None => {
                                Some(net::quadrics_and_net_meet(n, a, c, p)?.ok_or_else(refuse)?)
                            }
                        }
                    }
                }
                // two or more quadrics: the kept straight edge's meeting, if any (its third
                // a plane); a quadric third falls through to the surfaces' own constructions
                (_, [_, _, ..], []) => {
                    let faces = [at.own, Some(*fc), Some(*fd)];
                    match kept_straight_edge_corner(b, at, p, is_moved, faces, three)? {
                        Some(CornerMeeting::Within(reach)) => Some(reach),
                        Some(CornerMeeting::Nowhere) => None,
                        Some(CornerMeeting::Uncertified) => return Err(refuse()),
                        None => match (
                            planes.as_slice(),
                            quadrics.as_slice(),
                            every_two_parallel(&quadrics, at.tolerance, p),
                        ) {
                            // parallel quadrics and a plane meet in no one point, as three
                            // planes two of which are parallel; so do three quadrics every two
                            // of which are parallel (one surface or apart: two apart share no
                            // point, and three that are one surface no one point): the edges'
                            // meetings stand (parallel taken either way round: the same from
                            // every face)
                            (&[_], [_, _], Some(near)) | (&[], [_, _, _], Some(near)) => {
                                horizons.extend(near);
                                None
                            }
                            // (#25355) three quadrics two of which are parallel meet in no one
                            // point either: one quadric in two faces (a pin's side in two faces
                            // that meet where another pin's side touches it, each its own copy
                            // of the one cylinder) and the third share only the curve
                            // where that quadric meets the third, and two apart share no point.
                            // The edges' meetings stand, as for a net beside one quadric in
                            // pieces
                            (&[], [a, c, e], None) => {
                                let section = quadric::Section::surfaces(p, *e);
                                if let Some(near) = two_parallel(&quadrics, at.tolerance, p) {
                                    horizons.extend(near);
                                    None
                                } else if let Some(meeting) =
                                    quadric::meet(k, a, c, section, section, Ivl::from(0.0))?
                                {
                                    Some(meeting.distance.hi)
                                } else if let Some((ruling, other)) =
                                    [(a, c, e), (a, e, c), (c, e, a)].into_iter().find_map(
                                        |(x, y, other)| {
                                            CylinderRuling::of(p, x, y, at.tolerance)
                                                .map(|ruling| (ruling, other))
                                        },
                                    )
                                {
                                    certified(ruling.meet(p, at.tolerance, |line| {
                                        Ok(line_with_quadric(Some(line), other, at.tolerance))
                                    })?)?
                                } else {
                                    return Err(refuse());
                                }
                            }
                            (&[plane], [a, c], _) => {
                                // whether the two quadrics stay: a sphere tangent to a cylinder
                                // then meets it on their edge as it stands
                                let kept = faces
                                    .iter()
                                    .zip(three)
                                    .all(|(&f, x)| !matches!(x, Exact::Quadric(_)) || !is_moved(f));
                                // two cylinders on one axis direction, or a cone and a
                                // cylinder on one axis line: where the plane's line with
                                // their radical plane meets the (first) cylinder; a sphere
                                // and a cylinder whose axis holds its centre: the farther
                                // of their two planes' meetings
                                let planes = quadric::Radical::planes(a, c, kept);
                                let skewed = planes.as_ref().is_some_and(|planes| {
                                    planes.iter().any(quadric::Radical::is_skewed)
                                });
                                let pair = [was(&were_quadrics, 0), was(&were_quadrics, 1)];
                                let rises = match was(&were_planes, 0) {
                                    Some(Implicit::Plane { normal, .. }) => {
                                        crossing::radical_rises_at(p, normal, pair, at.tangent_sine)
                                    }
                                    _ => None,
                                };
                                let decided = planes.as_ref().map(|planes| {
                                    planes
                                        .iter()
                                        .map(|radical| {
                                            let on = radical.quadric();
                                            corner_with_cylinders_rising(
                                                p,
                                                plane,
                                                radical,
                                                (on, rises),
                                                at.tolerance,
                                            )
                                        })
                                        .fold(CornerMeeting::Nowhere, CornerMeeting::either)
                                });
                                if let Some(CornerMeeting::Within(reach)) = decided {
                                    Some(reach)
                                } else if decided == Some(CornerMeeting::Nowhere) {
                                    None
                                } else if decided.is_some() && !skewed {
                                    return Err(refuse());
                                } else {
                                    // A plane within tolerance of a cylinder's crown can
                                    // still cut it on two distinct rulings. Keep the certified
                                    // crossing near the vertex before enclosing both together.
                                    let section =
                                        quadric::Section::corner(p, plane.point, plane.raw)
                                            .turning(sense([
                                                stood(&were_quadrics, 0),
                                                stood(&were_quadrics, 1),
                                                stood(&were_planes, 0),
                                            ]));
                                    let meeting =
                                        quadric::meet(k, a, c, section, section, Ivl::from(0.0))?;
                                    if let Some(meeting) = meeting {
                                        Some(meeting.distance.hi)
                                    } else if let Some((line, other)) =
                                        [(a, c), (c, a)].into_iter().find_map(|(q, other)| {
                                            tangent_ruling(p, plane, q, at.tolerance)
                                                .map(|line| (line, other))
                                        })
                                    {
                                        certified(line_with_quadric(
                                            Some(line),
                                            other,
                                            at.tolerance,
                                        ))?
                                    } else {
                                        // (solidcraft#18252) none: the corner's own reason,
                                        // where one is proved
                                        let named =
                                            corner_refusal(b, at.vertex, faces, three, is_moved)?;
                                        // (solidcraft#29693) or the moved plane past where
                                        // the two kept walls cross
                                        let named = match named {
                                            Some(named) => Some(named),
                                            None => corner_sections_part(
                                                k,
                                                b,
                                                faces,
                                                three,
                                                is_moved,
                                                at.tolerance,
                                            )?,
                                        };
                                        if let Some(named) = named {
                                            return Err(named);
                                        }
                                        // (solidcraft#29697) or nowhere within a ball, as
                                        // nowhere on a plane that is not skewed
                                        let near = planes
                                            .iter()
                                            .flatten()
                                            .map(|radical| {
                                                let on = radical.quadric();
                                                corner_missed_near(
                                                    p,
                                                    plane,
                                                    radical,
                                                    on,
                                                    at.tolerance,
                                                )
                                            })
                                            .collect::<Option<Vec<_>>>()
                                            .filter(|near| !near.is_empty());
                                        if let Some(near) = near {
                                            horizons.extend(near);
                                            None
                                        } else {
                                            // neither named nor proved to be nowhere: a plane
                                            // tangent to one of the two along a ruling (a drafted
                                            // round and the wall it rounds), which the certificate
                                            // cannot prove, meets the other on that ruling
                                            let ruling =
                                                tangent_ruling_meet(plane, a, c, p, at.tolerance);
                                            Some(ruling.ok_or_else(refuse)?)
                                        }
                                    }
                                }
                            }
                            _ => return Err(refuse()),
                        },
                    }
                }
                _ => return Err(refuse()),
            };
            if let Some(reach) = reach {
                found.reach = found.reach.max(reach);
                for (on, which) in on_nets.iter_mut().zip(&moved_nets) {
                    // the own face is in every triple
                    if which.is_none_or(|w| w == *fc || w == *fd) {
                        *on = Some(on.map_or(reach, |r: f64| r.max(reach)));
                    }
                }
            }
        }
    }
    // a moved net at the vertex with no meeting found on it has no bounded move there
    for on in on_nets {
        found.shift = found.shift.max(on.ok_or_else(refuse)?);
    }
    Ok(())
}

/// Where the planes `a` and `b` and the net `n` meet at a corner, from the vertex `p`: within
/// a certified distance of it, nowhere near, or not proved
/// ([`CornerMeeting`]). Where a boundary row of the net lies on one of the planes and passes
/// the vertex (each within the B-rep's `tolerance`, [`net::Net::rows_through`]), that row
/// is where the plane and the net meet to that tolerance. The corner is where the row
/// crosses the other plane ([`net::Net::row_meets`]); the planes' line itself may run
/// along the net. There is no crossing if the planes are separated over the entire row,
/// including its continuation ([`planes_apart_near`]); a finite separation ball must also
/// cover the extended face. Without such a row, intersect the planes' line with the net
/// ([`net::line_meets`]).
///
/// # Errors
///
/// A cancel.
fn corner_with_net(
    p: Vec3,
    a: Tangent,
    b: Tangent,
    n: &net::Net,
    tangent_sine: f64,
    tolerance: f64,
    horizons: &mut Vec<Horizon>,
) -> Result<CornerMeeting> {
    let mut through = n
        .rows_through(a, tolerance, p)?
        .into_iter()
        .map(|side| (side, b))
        .collect::<Vec<_>>();
    through.extend(
        n.rows_through(b, tolerance, p)?
            .into_iter()
            .map(|side| (side, a)),
    );
    if let Some(&(side, other)) = through.first() {
        if let Some(ball) = planes_apart_near(a, b, tolerance) {
            if ball.radius.is_infinite() {
                return Ok(CornerMeeting::Nowhere);
            }
            if n.closed_row_within(side, ball)? {
                horizons.push(ball);
                return Ok(CornerMeeting::Nowhere);
            }
        }
        return Ok(match n.row_meets(side, other.point, other.raw, p)? {
            Some(reach) if reach.is_finite() => CornerMeeting::Within(reach),
            _ => CornerMeeting::Uncertified,
        });
    }
    let Some(line) = planes_line(p, a, b, tangent_sine) else {
        return Ok(CornerMeeting::Nowhere);
    };
    line_with_net(line, n)
}

/// Distance from the vertex to a certified crossing of a line with a net.
/// The line can be the intersection of two planes or a cylinder ruling.
fn line_with_net(line: Trace, n: &net::Net) -> Result<CornerMeeting> {
    let values = |d: Dv| [d.x.v, d.y.v, d.z.v];
    let numbers = |d: Dv| Vec3::new(d.x.v.mid(), d.y.v.mid(), d.z.v.mid());
    let at = (numbers(line.x0), numbers(line.u));
    // On a closed net the grid point closest to the line can be on the far
    // side. Start at the foot nearest the vertex, with zero travel along u.
    let start = if n.is_closed() {
        n.foot(at.0, None)?.map(|[u, v]| [u, v, 0.0])
    } else {
        None
    };
    let guess = std::cell::Cell::new(start);
    let Some(tau) = net::line_meets(n, (values(line.x0), values(line.u)), at, &guess)? else {
        return Ok(CornerMeeting::Uncertified);
    };
    // `|u|` enclosed about 1, as on an edge ([`plane_net_piece`])
    let along = round_up(tau.mag() * net::length_bound(values(line.u)));
    let reach = round_up(sqrt(round_up(
        line.foot2.v.hi.max(0.0) + round_up(along * along),
    )));
    Ok(if reach.is_finite() {
        CornerMeeting::Within(reach)
    } else {
        CornerMeeting::Uncertified
    })
}

/// What [`local_extension_reach`] finds for a face: certified upper bounds on how far its
/// surface must reach past it and how far the surfaces beside it moved, and the edges
/// across which its new surface and its neighbour's never meet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocalReach {
    /// How far past the face its neighbours' new surfaces meet its own.
    pub reach: f64,
    /// How far the surfaces beside the face moved from its edges and vertices.
    pub shift: f64,
    /// The edges whose two new surfaces never meet across them, along the whole edge or a
    /// piece of it: parallel planes or parallel quadrics apart, or a plane whose trace passes
    /// a quadric beyond the tolerance (a plane moved off a round). No extension makes them
    /// meet there, and they add nothing to the reach.
    pub apart: Vec<crate::topology::EdgeId>,
    /// The edges where a plane and a quadric, the two new surfaces, are certified to cross
    /// in every normal section ([`Plan::Roots`] on every piece), or a sphere and a cylinder
    /// on one axis line met in every section on circles apart
    /// ([`quadric::Radical::crosses`]): they meet at an angle, even where the faces were
    /// tangent in the input.
    pub crossing: Vec<crate::topology::EdgeId>,
    /// Where the face's corners go round the axis its new surface turns about
    /// ([`turns::Turning::runs`]), for its extension to hold them.
    pub runs: Vec<AxisRun>,
}

/// Every face at `vertex` other than `own` (each once): its edge neighbours at the vertex
/// and, where four or more faces meet, those across the vertex from it, which share no
/// edge with it.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn faces_around(
    b: &Brep,
    vertex: crate::topology::VertexId,
    own: Option<FaceId>,
) -> Result<Vec<FaceId>> {
    use crate::topology::{vertex as vx, vertexuse as vu};
    let mut around: Vec<FaceId> = Vec::new();
    for use_ in vx::vertexuses(b, vertex)? {
        if !vu::is_edge_vertexuse(b, use_)? {
            continue;
        }
        let Some(edgeuse) = vu::edgeuse(b, use_)? else {
            continue;
        };
        let Some(f) = eu::face(b, edgeuse)?.filter(|f| Some(*f) != own) else {
            continue;
        };
        if !around.contains(&f) {
            around.push(f);
        }
    }
    Ok(around)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::brep::p1 as bp1;
    use crate::topology::EdgeId;

    /// [`super::plane_net_piece`], the meeting followed along the edge.
    fn plane_net_piece(
        over: (Dv, Dv),
        mid: (Dv, Dv),
        dt: Ivl,
        plane: Tangent,
        net: &net::Net,
        guess: &std::cell::Cell<Option<[f64; 3]>>,
    ) -> PieceBound {
        super::plane_net_piece(over, mid, dt, plane, net, guess, true)
    }

    #[test]
    fn a_translated_rail_encloses_the_inserted_knot() {
        // The middle knot is inserted halfway between the two inner controls.
        let bump = det::powi(2.0, -33);
        let expected = 0.375 + 0.5 * bump;
        let interval = crate::geom::extent1d::Extent1d::from_raw(0.25, 0.75);
        let kernel = Kernel::default();
        for (height, weight) in [(0.0, 1.0), (1e6, 1.0), (1e6, 2.0)] {
            let curve = NlCurve::new(
                [0.0, 0.25, 0.5 + bump, 1.0]
                    .into_iter()
                    .zip([1.0, weight, weight, 1.0])
                    .map(|(z, w)| CPoint::new(w, 0.0, w * (height + z), w))
                    .collect(),
                2,
                vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            )
            .unwrap();
            let frame = Some((&kernel, Vec3::new(1.0, 0.0, height)));
            let pieces = curve_pieces(&curve, interval, frame).unwrap().unwrap();
            assert_eq!(pieces.len(), 2);
            for (piece, knot) in [(&pieces[0], 2), (&pieces[1], 0)] {
                assert_eq!(piece.cp.len(), 3);
                assert_eq!(piece.cp[knot][3], weight);
                let gap = (piece.cp[knot][2] - weight * expected).abs();
                assert!(gap <= piece.err, "at {height}, {gap:e} > {:e}", piece.err);
                // The enclosure must resolve the perturbation at the middle knot.
                assert!(piece.err < 0.5 * weight * bump, "at {height}: {piece:?}");
            }
        }
    }

    #[test]
    fn cancellation_stops_the_edge_hull_diagnostic() {
        use crate::kernel::CancelToken;

        let mut k = Kernel::default();
        let (body, _) = box_faceuses(&mut k, false);
        let edge = body.edge_list()[0];
        let start = edge::start_vertex(&body, edge).unwrap().unwrap();
        let centre = body.vertex(start).unwrap().point;
        assert!(edge_hull_radius(&k, &body, edge, centre).unwrap().is_some());

        k.set_cancel_token(CancelToken::after_polls(2));
        let error = edge_hull_radius(&k, &body, edge, centre).unwrap_err();
        assert!(error.is_cancelled(), "{error}");
    }

    #[test]
    fn a_plane_cylinder_gap_requires_a_strict_finite_bound() {
        let cylinder = |axis, radius| Implicit::Cone {
            origin: Vec3::ZERO,
            axis,
            radius,
            tan_angle: 0.0,
        };
        let apart = |z, q: Implicit, reach| {
            quadric::plane_cylinder_apart_in_ball(Vec3::Z * z, Vec3::Z, &q, Vec3::Z, reach)
        };
        let unit = cylinder(Vec3::X, 1.0);
        assert!(apart(1.25, unit, 2.0));
        assert!(!apart(1.0, unit, 2.0));
        assert!(!apart(0.75, unit, 2.0));
        for reach in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e200] {
            assert!(!apart(1.25, unit, reach));
        }
        assert!(!apart(1.25, cylinder(Vec3::X, 1e200), 2.0));
        assert!(!apart(1.25, cylinder(Vec3::X * 1e-200, 1.0), 2.0));
    }

    /// A hole of radius 5 about the vertical line through (50, 20), under a top at z = 25, and a
    /// side leaning 0.2 per unit of height whose top edge is x = 55, tangent to the hole's rim
    /// at T = (55, 20, 25). Leaning in going up, x = 60 - 0.2 z, the side meets the hole's wall
    /// where 50 + 5 cos φ = 60 - 0.2 z: at z = 50 - 25 cos φ, an ellipse from 25 (at T) up to
    /// 75. Leaning out, x = 50 + 0.2 z, it meets it at z = 25 cos φ, from -25 up to 25 at T:
    /// under the top all round. The heights over the top are the least and the swing, 25:
    /// 0 and -50. The side's plane makes asin(0.2 / √1.04) with the axis.
    #[test]
    fn a_plane_meets_a_cylinder_at_heights_in_closed_form() {
        let bore = |axis, tan_angle| Implicit::Cone {
            origin: Vec3::new(50.0, 20.0, 0.0),
            axis,
            radius: 5.0,
            tan_angle,
        };
        let top = |out: f64| (Vec3::new(0.0, 0.0, 25.0), Vec3::Z * out);
        let rise = |out, wall, normal, q: Implicit| {
            quadric::plane_cylinder_rise(top(out), (wall, normal), &q)
        };
        let holds = |i: Ivl, x: f64| i.lo <= x && x <= i.hi && i.hi - i.lo < 1e-12;
        let (leaning_in, leaning_out) = (Vec3::new(1.0, 0.0, 0.2), Vec3::new(1.0, 0.0, -0.2));
        let (foot_in, foot_out) = (Vec3::new(60.0, 0.0, 0.0), Vec3::new(50.0, 0.0, 0.0));
        // any length of the top's normal gives the same heights
        for out in [1.0, 2.0, 0.125] {
            let r = rise(out, foot_in, leaning_in, bore(Vec3::Z, 0.0)).unwrap();
            assert!(holds(r.least, 0.0), "{:?}", r.least);
            assert!(holds(r.swing, 25.0), "{:?}", r.swing);
            let steep = 0.2 / sqrt(1.04);
            assert!((r.steep - steep).abs() < 1e-15, "{}", r.steep);
            let r = rise(out, foot_out, leaning_out, bore(Vec3::Z, 0.0)).unwrap();
            assert!(holds(r.least, -50.0), "{:?}", r.least);
            assert!(holds(r.swing, 25.0), "{:?}", r.swing);
        }
        // seen from under the top, the meeting that touches it from above lies 50 deep
        let under = rise(-1.0, foot_in, leaning_in, bore(Vec3::Z, 0.0)).unwrap();
        assert!(holds(under.least, -50.0), "{:?}", under.least);
        // an axis a rounding off unit length: the radius is enclosed over the wall's reach
        let long = rise(
            1.0,
            foot_in,
            leaning_in,
            bore(Vec3::Z * (1.0 + 4.0 * f64::EPSILON), 0.0),
        )
        .unwrap();
        assert!(
            long.least.lo <= 0.0 && 0.0 <= long.least.hi,
            "{:?}",
            long.least
        );
        assert!(long.least.hi - long.least.lo < 1e-9, "{:?}", long.least);
        // a wall along the axis meets the cylinder in lines, a cone is not taken, and nothing
        // is said of a degenerate plane
        assert!(rise(1.0, Vec3::X * 55.0, Vec3::X, bore(Vec3::Z, 0.0)).is_none());
        assert!(rise(1.0, foot_in, leaning_in, bore(Vec3::Z, 0.1)).is_none());
        assert!(rise(0.0, foot_in, leaning_in, bore(Vec3::Z, 0.0)).is_none());
        assert!(rise(1.0, foot_in, Vec3::ZERO, bore(Vec3::Z, 0.0)).is_none());
        assert!(rise(f64::NAN, foot_in, leaning_in, bore(Vec3::Z, 0.0)).is_none());
        // sizes past what a square holds, a radius whose square is zero, and no numbers:
        // nothing is enclosed
        let sized = |radius: f64, far: f64| {
            let q = Implicit::Cone {
                origin: Vec3::new(50.0, 20.0, 0.0),
                axis: Vec3::Z,
                radius,
                tan_angle: 0.0,
            };
            quadric::plane_cylinder_rise(top(1.0), (foot_in * far, leaning_in), &q)
        };
        for (radius, far) in [
            (1e200, 1.0),
            (1e-200, 1.0),
            (f64::INFINITY, 1.0),
            (5.0, f64::INFINITY),
            (f64::NAN, 1.0),
        ] {
            assert!(sized(radius, far).is_none(), "{radius} {far}");
        }
        // the height moves five times as far as the hole's wall: u = (-5, 0, 0); the bound
        // is an upper one, a few roundings over
        let r = rise(1.0, foot_in, leaning_in, bore(Vec3::Z, 0.0)).unwrap();
        assert!((r.gain - 5.0).abs() < 1e-12, "{}", r.gain);
    }

    /// The same hole, top and side as surfaces: the walls meet only beyond the top where the
    /// side leans in going up and the body is under the top. The side through a point `e`
    /// inside the rim dips `e / 0.2` under the top: the walls pass through each other there,
    /// unless `e` is within the rounding of the surfaces (32 roundings of the largest
    /// coordinate, 2e-13 at 55), and a side that stops short of the rim does not reach the
    /// wall under the top either. At a lean of 1 degree the same hair is a dip 57 times as
    /// deep, and the rounding allowed under the top grows with it, so the hair that is told
    /// stays the same. Leaning out, or with the body over
    /// the top, the meeting lies in the body; a side along the axis is tangent to the wall,
    /// and one leaning less than the angle for parallel directions counts as tangent. The
    /// side kept as a bilinear net, as the local operation keeps a moved plane it has
    /// extended, is read as the plane it lies on; a net on no plane is not.
    #[test]
    fn a_holes_wall_and_a_leaning_side_meet_only_beyond_the_top_they_touch_at() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as Patch;
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let at = Vec3::new(55.0, 20.0, 25.0);
        let top = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(0.0, 0.0, 25.0),
            Vec3::Z,
        ));
        let frame = Axis2Placement::from_stored(Vec3::new(50.0, 20.0, 0.0), Vec3::X, Vec3::Y);
        let bore = Surface::from(Cone::create_canonical_cylinder(&k, &frame, 5.0).unwrap());
        let side = |inside: f64, lean: f64| {
            Surface::from(crate::surface::plane::Plane::from_normal(
                Point3::new(55.0 - inside, 20.0, 25.0),
                Vec3::new(1.0, 0.0, lean),
            ))
        };
        let beyond = |side: &Surface, out: Vec3| {
            walls_meet_beyond_face(&k, &top, out, [side, &bore], at, 1e-5).unwrap()
        };
        assert!(beyond(&side(0.0, 0.2), Vec3::Z));
        assert!(
            walls_meet_beyond_face(&k, &top, Vec3::Z, [&bore, &side(0.0, 0.2)], at, 1e-5).unwrap()
        );
        assert!(beyond(&side(1e-14, 0.2), Vec3::Z));
        assert!(beyond(&side(-1e-6, 0.2), Vec3::Z));
        assert!(!beyond(&side(1e-9, 0.2), Vec3::Z));
        assert!(!beyond(&side(1e-6, 0.2), Vec3::Z));
        let one_degree = 0.017_455_064_928_217_585;
        assert!(beyond(&side(0.0, one_degree), Vec3::Z));
        assert!(beyond(&side(5e-14, one_degree), Vec3::Z));
        assert!(!beyond(&side(1e-9, one_degree), Vec3::Z));
        assert!(!beyond(&side(0.0, -0.2), Vec3::Z));
        assert!(!beyond(&side(0.0, 0.2), Vec3::Z * -1.0));
        assert!(!beyond(&side(0.0, 0.0), Vec3::Z));
        assert!(!beyond(&side(0.0, 0.001), Vec3::Z));
        // the side x = 60 - 0.2 z as a net over y in [0, 40], z in [0, 25], and the same net
        // with one corner 1 off its plane
        let net = |corner: f64| {
            let row =
                |y: f64, x: f64| vec![CPoint::new(60.0, y, 0.0, NOW), CPoint::new(x, y, 25.0, NOW)];
            let patch = Patch::new(
                vec![row(0.0, 55.0), row(40.0, corner)],
                1,
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap();
            Surface::from(BSplineSurface::from_gw_nurb(&patch))
        };
        assert!(beyond(&net(55.0), Vec3::Z));
        assert!(!beyond(&net(54.0), Vec3::Z));
        // two planes, or a face that is no plane, are not this case
        assert!(!walls_meet_beyond_face(
            &k,
            &top,
            Vec3::Z,
            [&side(0.0, 0.2), &side(1.0, 0.2)],
            at,
            1e-5
        )
        .unwrap());
        assert!(
            !walls_meet_beyond_face(&k, &bore, Vec3::Z, [&side(0.0, 0.2), &bore], at, 1e-5)
                .unwrap()
        );
    }

    /// The basin's ruled side: rows 46 long at its rim and 20 at its floor.
    #[test]
    fn a_narrowing_side_is_short_of_its_distance_where_it_narrows() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        use crate::surface::extend::Continuity;
        let k = Kernel::default();
        let base = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 1,
                v_degree: 1,
                control_points: &[
                    Point3::new(20.0, 4.0, 30.0),
                    Point3::new(20.0, 50.0, 30.0),
                    Point3::new(30.0, 20.0, 10.0),
                    Point3::new(30.0, 40.0, 10.0),
                ],
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[2, 2],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        let made = base
            .extended_sides_keeping_parameters(&k, &BoxSide::ALL, Continuity::Ruled, 11.24)
            .unwrap();
        // the rows are 33 at the side's middle, where the extension meets its distance, and
        // 20 at the floor, so the v sides reach 11.24 * 20 / 33 at the floor's end
        let shortest = shortest_across(&k, &base, &made).unwrap().unwrap();
        assert!((shortest - 11.24 * 20.0 / 33.0).abs() <= 1e-6, "{shortest}");
    }

    fn box_faceuses(k: &mut Kernel, inset: bool) -> (Brep, Vec<(FaceId, FaceuseId)>) {
        let brep = crate::primitive::api_primitives::create_box(
            k,
            Point3::new(0.0, 0.0, 0.0),
            1.0,
            2.0,
            3.0,
        )
        .unwrap();
        let faceuses = bp1::faces(&brep, None)
            .unwrap()
            .into_iter()
            .map(|f| {
                let fu = super::super::p2::select_offset_faceuse(&brep, f, false, inset, OP);
                (f, fu.unwrap())
            })
            .collect();
        (brep, faceuses)
    }

    /// Across a box's edges (sector angle a right angle) the offsets meet `d` past each
    /// edge, and at its corners `d` past both: `d·√2` from the vertex. Offset inward they meet
    /// as far inside: the same distance from the face.
    #[test]
    fn a_box_offset_either_way_reaches_its_corners_offset() {
        for inset in [false, true] {
            let mut k = Kernel::default();
            let (mut brep, faceuses) = box_faceuses(&mut k, inset);
            for (_, fu) in faceuses {
                let reach = extension_reach(&k, &mut brep, fu, 0.25, &[], 1e-3)
                    .unwrap()
                    .unwrap();
                assert!((reach - 0.25 * sqrt(2.0)).abs() < 1e-12, "{reach}");
            }
        }
    }

    /// A box shelled open at one face: that face stays where it is, and each wall's offset
    /// meets it at the wall's edge (a right angle, `β = 0`). A wall's corner on the open face
    /// lies `d` from its vertex, and its other corners `d·√2`.
    #[test]
    fn an_unmoved_face_is_met_where_it_stands() {
        let mut k = Kernel::default();
        let (mut brep, faceuses) = box_faceuses(&mut k, true);
        let (open, _) = faceuses[0];
        for &(_, fu) in faceuses.iter().filter(|(f, _)| *f != open) {
            let reach = extension_reach(&k, &mut brep, fu, 0.25, &[open], 1e-3)
                .unwrap()
                .unwrap();
            assert!((reach - 0.25 * sqrt(2.0)).abs() < 1e-12, "{reach}");
        }
    }

    /// The signed reach: `d·cot(α/2)` for equal offsets (a right angle `d`, a tangent edge
    /// `0`), `0` for a knife edge (no meeting); an unmoved neighbour at a right angle is met at
    /// the edge, at 60° between normals `dF·c·sin / (1 − c²)` inside.
    #[test]
    fn signed_reach_is_the_foot_of_the_offsets_meeting() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let out = Vec3::X;
        assert!((signed_reach(up, Vec3::X, out, 0.5, 0.5, 1e-3) - 0.5).abs() < 1e-15);
        assert!((signed_reach(up, -Vec3::X, out, 0.5, 0.5, 1e-3) + 0.5).abs() < 1e-15);
        assert_eq!(signed_reach(up, up, out, 0.5, 0.5, 1e-3), 0.0);
        assert_eq!(signed_reach(up, -up, out, 0.5, 0.5, 1e-3), 0.0);
        assert_eq!(signed_reach(up, up, out, 0.5, 0.0, 1e-3), 0.0);
        assert!(signed_reach(up, Vec3::X, out, 0.5, 0.0, 1e-3).abs() < 1e-15);
        let half = sqrt(3.0) / 2.0;
        let tilted = Vec3::new(half, 0.0, 0.5);
        let expected = -0.5 * 0.5 * half / (1.0 - 0.25);
        assert!((signed_reach(up, tilted, out, 0.5, 0.0, 1e-3) - expected).abs() < 1e-15);
        // within the tangency tolerance of tangent, offsets 0.5 apart never meet near
        let nearly = Vec3::new(1e-4, 0.0, (1.0 - 1e-8_f64).sqrt());
        assert_eq!(signed_reach(up, nearly, out, 0.5, 0.0, 1e-3), 0.0);
        assert!(signed_reach(up, nearly, out, 0.5, 0.0, 1e-5).abs() > 1e3);
    }

    /// The corner's foot: perpendicular edges each reached `1` and `2` past put the corner
    /// at `(1, 2)`; edges at 60° reached `d` past both put it on the bisector, `d / cos 30°`
    /// from the vertex, as reached `d` inside; parallel edges, or edges within the tangency
    /// tolerance of tangent, take the larger reach.
    #[test]
    fn corner_reach_is_the_foot_of_the_offset_corner() {
        let end = |reach: f64, outward: Vec3| End { reach, outward };
        let square = corner_reach(end(1.0, Vec3::X), end(2.0, Vec3::Y), 1e-3);
        assert!((square - sqrt(5.0)).abs() < 1e-12);
        let half = sqrt(3.0) / 2.0;
        let sixty = Vec3::new(0.5, half, 0.0);
        let acute = corner_reach(end(1.0, Vec3::X), end(1.0, sixty), 1e-3);
        assert!((acute - 1.0 / half).abs() < 1e-12, "{acute}");
        let inside = corner_reach(end(-1.0, Vec3::X), end(-1.0, sixty), 1e-3);
        assert!((inside - 1.0 / half).abs() < 1e-12, "{inside}");
        let parallel = corner_reach(end(1.0, Vec3::X), end(-3.0, Vec3::X), 1e-3);
        assert_eq!(parallel, 3.0);
        // edges 1e-4 off tangent, within a tolerance of 1e-3: no corner, not 1e4 off
        let nearly = Vec3::new((1.0 - 1e-8_f64).sqrt(), 1e-4, 0.0);
        let tangent = corner_reach(end(1.0, Vec3::X), end(2.0, nearly), 1e-3);
        assert_eq!(tangent, 2.0);
    }

    /// A moved input is refused: an offset that is not finite.
    #[test]
    fn a_non_finite_offset_is_refused() {
        let mut k = Kernel::default();
        let (mut brep, faceuses) = box_faceuses(&mut k, false);
        assert!(extension_reach(&k, &mut brep, faceuses[0].1, f64::NAN, &[], 1e-3).is_err());
    }

    /// The box's face whose plane has unit normal `n` (outward), with its upward face use.
    fn box_face(brep: &Brep, n: Vec3) -> (FaceId, FaceuseId) {
        for f in bp1::faces(brep, None).unwrap() {
            let surface = brep.face(f).unwrap().surface.as_ref().unwrap();
            let SurfaceKind::Plane(plane) = surface.kind() else {
                continue;
            };
            let z = plane.position().z_axis();
            let fu = super::super::p2::select_offset_faceuse(brep, f, false, false, OP).unwrap();
            let up = brep.faceuse(fu).unwrap().orientation != OrientType::Opposite;
            let outward = if up { z } else { -z };
            if (outward - n).length() < 1e-12 {
                return (f, fu);
            }
        }
        panic!("no face of normal {n:?}");
    }

    /// The box [0, 1] x [0, 2] x [0, 3] with its top (z = 3) moved to `top`: each face's
    /// (reach, move).
    fn moved_top(top: &Surface) -> [(f64, f64); 4] {
        let k = Kernel::default();
        let mut kk = Kernel::default();
        let (brep, _) = box_faceuses(&mut kk, false);
        let (top_face, top_fu) = box_face(&brep, Vec3::Z);
        let moved = [(top_face, top)];
        let at = |n: Vec3| {
            let fu = if n == Vec3::Z {
                top_fu
            } else {
                box_face(&brep, n).1
            };
            let found =
                local_extension_reach(&k, &brep, fu, &moved, &[], 1e-3, &mut EdgeBounds::default())
                    .unwrap()
                    .unwrap();
            (found.reach, found.shift)
        };
        [at(Vec3::Z), at(-Vec3::Y), at(-Vec3::X), at(-Vec3::Z)]
    }

    /// The top raised by `h`: the sides meet it `h` above their top edges (and corners), the
    /// top meets the sides `h` above its old edges, both moved `h`; the bottom meets
    /// sides that stay: nothing to reach, nothing moved.
    #[test]
    fn a_raised_top_is_met_as_far_as_it_rose() {
        let h = 0.5;
        let top = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(0.0, 0.0, 3.0 + h),
            Vec3::Z,
        ));
        let [top, front, left, bottom] = moved_top(&top);
        for (reach, shift) in [top, front, left] {
            assert!((reach - h).abs() < 1e-12, "{reach}");
            assert!((shift - h).abs() < 1e-12, "{shift}");
        }
        assert_eq!(bottom, (0.0, 0.0));
    }

    /// The top tilted by `θ` about the line `y = 1, z = 3`: `z = 3 + (y - 1) tan θ`. The
    /// front (y = 0) meets it `tan θ` below its top edge, and moves `sin θ` there (the
    /// edge's distance from the tilted plane); the left side (x = 0) meets it at its
    /// corners `tan θ` off (along its top edge only `|y - 1| sin θ`); the top's own meetings
    /// are `tan θ` from its old edges at the front and back.
    #[test]
    fn a_tilted_top_is_met_by_its_tangent_at_the_corners() {
        let theta: f64 = 0.3;
        let (s, c) = (det::sin(theta), det::cos(theta));
        let top = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(0.5, 1.0, 3.0),
            Vec3::new(0.0, -s, c),
        ));
        let [top, front, left, bottom] = moved_top(&top);
        let t = det::tan(theta);
        for (name, (reach, shift)) in [("top", top), ("front", front), ("left", left)] {
            assert!((reach - t).abs() < 1e-12, "{name} reach {reach}");
            assert!((shift - s).abs() < 1e-12, "{name} move {shift}");
        }
        assert_eq!(bottom, (0.0, 0.0));
    }

    /// The pyramid on the square [-1, 1]² with its apex at (0, 0, 1), its side y = -1..0
    /// (`z = 1 + y`) moved in by `δ` along its normal: `z = 1 + y - a`, `a = δ √2`. Four
    /// sides meet at the apex, and the side across it (`z = 1 - y`) shares no edge with the
    /// moved one: its edge neighbours (`z = 1 ∓ x`) and the base stay. The moved side cuts
    /// the apex off, and the side across meets it on a new edge from
    /// (±a/2, a/2, 1 - a/2), `a √3 / 2 = δ √(3/2)` from the apex; the move there is `δ`
    /// (the apex's distance from the moved plane). With only its edge neighbours read, the
    /// side across had neither.
    #[test]
    fn a_side_across_a_four_face_vertex_from_a_moved_one_reaches_its_split() {
        let k = Kernel::default();
        let mut kk = Kernel::default();
        let brep =
            crate::primitive::api_primitives::create_pyramid(&mut kk, Point3::ZERO, 2.0, 1.0)
                .unwrap();
        let s = sqrt(0.5);
        let delta = 0.1;
        let (moved_face, _) = box_face(&brep, Vec3::new(0.0, -s, s));
        let (_, across) = box_face(&brep, Vec3::new(0.0, s, s));
        let n = Vec3::new(0.0, -s, s);
        let plane = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(0.0, 0.0, 1.0) - n * delta,
            n,
        ));
        let moved = [(moved_face, &plane)];
        let found = local_extension_reach(
            &k,
            &brep,
            across,
            &moved,
            &[],
            1e-3,
            &mut EdgeBounds::default(),
        )
        .unwrap()
        .unwrap();
        let (reach, shift) = (found.reach, found.shift);
        assert!((reach - delta * sqrt(1.5)).abs() < 1e-12, "{reach}");
        assert!((shift - delta).abs() < 1e-12, "{shift}");
    }

    /// Nothing moved: every face meets its neighbours at its edges.
    #[test]
    fn a_body_nothing_moves_in_needs_no_extension() {
        let k = Kernel::default();
        let mut kk = Kernel::default();
        let (brep, faceuses) = box_faceuses(&mut kk, false);
        for (_, fu) in faceuses {
            let found =
                local_extension_reach(&k, &brep, fu, &[], &[], 1e-3, &mut EdgeBounds::default())
                    .unwrap();
            assert_eq!(found, Some(LocalReach::default()));
        }
    }

    /// A 20 mm cube with its vertical edge at x = y = 20 rounded r 5 (a cylinder about
    /// (15, 15)), and its faces: the round, the face on x = 20 and the bottom.
    fn rounded_cube(k: &mut Kernel) -> (Brep, FaceId, FaceId, FaceId) {
        use crate::blend::fillet_executive::api::fillet_edges;
        use crate::topology::vertex;
        let mut b = crate::primitive::api_primitives::create_box(k, Point3::ZERO, 20.0, 20.0, 20.0)
            .unwrap();
        let e = b
            .edges()
            .ids()
            .find(|&e| {
                let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                [s, t].into_iter().flatten().all(|v| {
                    let p = vertex::point(&b, v).unwrap();
                    p.x == 20.0 && p.y == 20.0
                })
            })
            .unwrap();
        fillet_edges(k, &mut b, &[e], 5.0, 1, 1, 1.0).unwrap();
        let mut round = None;
        let mut side = None;
        let mut bottom = None;
        for f in bp1::faces(&b, None).unwrap() {
            let face = b.face(f).unwrap();
            let surface = face.surface.as_ref().unwrap();
            let p = surface
                .evaluate_point(k, face.uv_domain.evaluate(0.5, 0.5))
                .unwrap();
            match surface.kind() {
                SurfaceKind::Cone(_) => round = Some(f),
                SurfaceKind::Plane(_) if (p.x - 20.0).abs() < 1e-9 => side = Some(f),
                SurfaceKind::Plane(_) if p.z.abs() < 1e-9 => bottom = Some(f),
                _ => {}
            }
        }
        (b, round.unwrap(), side.unwrap(), bottom.unwrap())
    }

    fn faceuse_of(b: &Brep, f: FaceId) -> FaceuseId {
        super::super::p2::select_offset_faceuse(b, f, false, false, OP).unwrap()
    }

    /// The reach of `f` with `moved` and `kept`, refused: its reason.
    fn refusal(
        k: &Kernel,
        b: &Brep,
        f: FaceId,
        moved: &[(FaceId, &Surface)],
        kept: &[(FaceId, &Surface)],
    ) -> Option<OffsetFailure> {
        let fu = faceuse_of(b, f);
        let e = local_extension_reach(k, b, fu, moved, kept, 1e-3, &mut EdgeBounds::default())
            .unwrap_err();
        match e.failure().map(|f| &f.reason) {
            Some(crate::error::Reason::Offset(why)) => Some(*why),
            _ => None,
        }
    }

    /// Each face's reach with `moved`.
    fn reach_of(k: &Kernel, b: &Brep, f: FaceId, moved: &[(FaceId, &Surface)]) -> LocalReach {
        local_extension_reach(
            k,
            b,
            faceuse_of(b, f),
            moved,
            &[],
            1e-3,
            &mut EdgeBounds::default(),
        )
        .unwrap()
        .unwrap()
    }

    /// [`reach_of`] for a move that turns a face over, so that how the faces crossed before it
    /// tells nothing about the meeting to reach (`turned_over`).
    fn reach_of_turned_over(
        k: &Kernel,
        b: &Brep,
        f: FaceId,
        moved: &[(FaceId, &Surface)],
    ) -> LocalReach {
        local_extension_reach_across(
            k,
            b,
            faceuse_of(b, f),
            moved,
            &[],
            &[],
            1e-3,
            &mut EdgeBounds::default(),
            &Rounds::ALL,
            false,
            true,
            &BTreeSet::new(),
        )
        .unwrap()
        .unwrap()
    }

    /// `x` is a certified upper bound of `want` within the B-rep's tolerance.
    fn bounds(b: &Brep, x: f64, want: f64) -> bool {
        x >= want - 1e-9 && x <= want + b.tolerance() + 1e-6
    }

    /// The edge of `b` between faces `f` and `g`.
    fn edge_between(b: &Brep, f: FaceId, g: FaceId) -> EdgeId {
        crate::topology::face::p4::edges(b, f, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                edge::edgeuses(b, e, None, None)
                    .unwrap()
                    .into_iter()
                    .any(|u| eu::face(b, u).unwrap() == Some(g))
            })
            .unwrap()
    }

    /// A plane `z = h` moved off a sphere r 50 about the origin, which it cut at an angle,
    /// is past the sphere above z = 50 or below z = -50: the room is 50 ∓ h (#18564). Within
    /// the sphere, or from a plane that touched it, nothing is decided here; nor for a cone,
    /// whose extent is unbounded. A cylinder r 20 along x spans z = ±20.
    #[test]
    #[allow(clippy::float_cmp)] // exact differences of short decimals
    fn a_plane_moved_past_a_quadrics_extent_names_its_room() {
        let at = |z: f64| Tangent {
            point: Vec3::new(0.0, 0.0, z),
            normal: Vec3::Z,
            raw: Vec3::Z,
        };
        let ball = Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, 0.0),
            radius: 50.0,
        };
        let tol = 1e-5;
        assert_eq!(past_extent(at(30.0), at(55.0), &ball, tol), Some(20.0));
        assert_eq!(past_extent(at(30.0), at(-60.0), &ball, tol), Some(80.0));
        assert_eq!(past_extent(at(30.0), at(49.0), &ball, tol), None);
        // a plane that touched the sphere at its top, moved off it: a wall closes that gap
        assert_eq!(past_extent(at(50.0), at(51.0), &ball, tol), None);
        let rod = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::X,
            radius: 20.0,
            tan_angle: 0.0,
        };
        assert_eq!(past_extent(at(10.0), at(25.0), &rod, tol), Some(10.0));
        assert_eq!(past_extent(at(20.0), at(25.0), &rod, tol), None);
        let upright = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::Z,
            radius: 20.0,
            tan_angle: 0.0,
        };
        assert_eq!(past_extent(at(10.0), at(1e4), &upright, tol), None);
        let cone = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::X,
            radius: 20.0,
            tan_angle: 0.2,
        };
        assert_eq!(past_extent(at(10.0), at(1e4), &cone, tol), None);
        // a torus about z (R 30, r 8) spans z = ±8; one about x has no extent along z here
        let ring = |axis: Vec3| Implicit::Torus {
            centre: Vec3::new(0.0, 0.0, 0.0),
            axis,
            major: 30.0,
            minor: 8.0,
        };
        assert_eq!(
            past_extent(at(0.0), at(-9.0), &ring(Vec3::Z), tol),
            Some(8.0)
        );
        assert_eq!(
            past_extent(at(2.0), at(9.0), &ring(Vec3::Z), tol),
            Some(6.0)
        );
        assert_eq!(past_extent(at(0.0), at(-3.2), &ring(Vec3::Z), tol), None);
        assert_eq!(past_extent(at(0.0), at(9.0), &ring(Vec3::X), tol), None);
        // an axis tipped within EFF_ZERO lifts a wide torus's major circle (R 1e8 by 5e-13:
        // 5e-5 above r 8): a plane 8.00002 up still meets it, and its room counts the lift
        let tipped = Implicit::Torus {
            centre: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(5e-13, 0.0, 1.0).unitize_or_z(),
            major: 1e8,
            minor: 8.0,
        };
        assert_eq!(past_extent(at(0.0), at(8.00002), &tipped, 1e-6), None);
        let room = past_extent(at(0.0), at(9.0), &tipped, 1e-6);
        assert!(
            room.is_some_and(|r| (8.00005..8.0001).contains(&r)),
            "{room:?}"
        );
    }

    fn plane_at_x(x: f64) -> Surface {
        Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(x, 0.0, 0.0),
            Vec3::X,
        ))
    }

    /// The round's side face (x = 20, tangent to the round along y = 15) moved into the
    /// body by 0.1 meets the round `√(2 r δ − δ²) = √0.99` along it from the old tangent
    /// line (`½ s² / r ≈ δ`), `√(2 r δ) = 1` from the old edge's points, where the tangent
    /// planes, parallel, give nothing; the side's other edges, across right angles, reach
    /// 0.1. The round, which stays, is reached as far at that edge, and the bottom as far
    /// at its corner there (the moved side's line on the bottom meets the round's cylinder
    /// 1 from the vertex). Each moved 0.1. The side and the round cross along their tangent
    /// edge, on every piece of it; the bottom, whose edges with them stay, lists nothing.
    #[test]
    fn a_plane_moved_into_a_round_is_reached_where_it_meets_it() {
        let mut k = Kernel::default();
        let (b, round, side, bottom) = rounded_cube(&mut k);
        let tangent = edge_between(&b, side, round);
        let into = plane_at_x(19.9);
        let moved = [(side, &into)];
        for f in [side, round, bottom] {
            let found = reach_of(&k, &b, f, &moved);
            assert!(bounds(&b, found.reach, 1.0), "{f:?}: {found:?}");
            assert!(bounds(&b, found.shift, 0.1), "{f:?}: {found:?}");
            assert!(found.apart.is_empty(), "{f:?}: {found:?}");
            let crossing: &[EdgeId] = if f == bottom { &[] } else { &[tangent] };
            assert_eq!(found.crossing, crossing, "{f:?}: {found:?}");
        }
    }

    /// The round given the coaxial cylinder r 5.1 (moved out 0.1): the side faces, which
    /// stay, meet it `√(5.1² − 5²) ≈ 1.005` past their tangent edges, the bottom 0.1 past
    /// its arc and `√1.01` at its corners, where the sides' lines on it meet the cylinder.
    /// Each moved 0.1 (the arc's and the tangent lines' distance from the cylinder).
    #[test]
    fn a_round_moved_out_is_reached_on_its_cylinder() {
        let mut k = Kernel::default();
        let (b, round, side, bottom) = rounded_cube(&mut k);
        let wider = Surface::from(
            crate::primitive::api_primitives::create_cylinder_surface(
                &k,
                Point3::new(15.0, 15.0, -1.0),
                5.1,
                22.0,
            )
            .unwrap(),
        );
        let moved = [(round, &wider)];
        let want = sqrt(5.1 * 5.1 - 25.0);
        for f in [side, round, bottom] {
            let found = reach_of(&k, &b, f, &moved);
            assert!(bounds(&b, found.reach, want), "{f:?}: {found:?}");
            assert!(bounds(&b, found.shift, 0.1), "{f:?}: {found:?}");
        }
        // the round crosses both sides, x = 20 and y = 20, along its tangent edges, on every
        // piece of them
        let other_side = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let face = b.face(f).unwrap();
                let surface = face.surface.as_ref().unwrap();
                let p = surface
                    .evaluate_point(&k, face.uv_domain.evaluate(0.5, 0.5))
                    .unwrap();
                matches!(surface.kind(), SurfaceKind::Plane(_)) && (p.y - 20.0).abs() < 1e-9
            })
            .unwrap();
        let tangent = [
            edge_between(&b, side, round),
            edge_between(&b, other_side, round),
        ];
        assert_eq!(reach_of(&k, &b, side, &moved).crossing, tangent[..1]);
        let at_round = reach_of(&k, &b, round, &moved);
        assert!(
            tangent.iter().all(|e| at_round.crossing.contains(e)),
            "{at_round:?}"
        );
    }

    /// A cylinder r 1 from z 0 to 2 (its side one face meeting itself across its seam,
    /// plane caps), its side, caps and seam edge (the edge whose uses are all the side's),
    /// and the coaxial cylinder `r` from z −1 to 3 for the side.
    fn seamed_cylinder(k: &mut Kernel, r: f64) -> (Brep, FaceId, [FaceId; 2], EdgeId, Surface) {
        use crate::primitive::api_primitives as ap;
        let b = ap::create_cylinder(k, Point3::ZERO, 1.0, 2.0).unwrap();
        let wider = Surface::from(
            ap::create_cylinder_surface(k, Point3::new(0.0, 0.0, -1.0), r, 4.0).unwrap(),
        );
        let faces = bp1::faces(&b, None).unwrap();
        let curved = |f: &FaceId| {
            let surface = b.face(*f).unwrap().surface.as_ref().unwrap();
            matches!(surface.kind(), SurfaceKind::Cone(_))
        };
        let side = *faces.iter().find(|f| curved(f)).unwrap();
        let caps: Vec<FaceId> = faces.iter().copied().filter(|f| !curved(f)).collect();
        assert_eq!(caps.len(), 2, "{faces:?}");
        let seams: Vec<EdgeId> = b
            .edges()
            .ids()
            .filter(|&e| edge::faces(&b, e, None).unwrap() == [side])
            .collect();
        assert_eq!(seams.len(), 1, "the side's seam");
        (b, side, [caps[0], caps[1]], seams[0], wider)
    }

    /// The side of a cylinder r 1 given the coaxial cylinder r 2 (moved out 1, across its
    /// seam): each cap's trace in the normal section of its circle, the radial line, meets
    /// the cylinder r 2 1 past the circle, so the side and both caps reach 1, and each
    /// moved 1. The seam is no meeting of two surfaces: the side continues across it, so it
    /// adds nothing beyond the side's own move there (the seam line r 1 is 1 from the
    /// cylinder r 2) and is not apart.
    #[test]
    fn a_seamed_cylinder_moved_out_is_reached_and_its_seam_adds_only_the_move() {
        let mut k = Kernel::default();
        let (b, side, caps, seam, wider) = seamed_cylinder(&mut k, 2.0);
        let moved = [(side, &wider)];
        for f in [side, caps[0], caps[1]] {
            let found = reach_of(&k, &b, f, &moved);
            assert!(bounds(&b, found.reach, 1.0), "{f:?}: {found:?}");
            assert!(bounds(&b, found.shift, 1.0), "{f:?}: {found:?}");
            assert!(found.apart.is_empty(), "{f:?}: {found:?}");
        }
        let Some(Exact::Quadric(q)) = exact_class(&k, &wider, 0.0).unwrap() else {
            panic!("the cylinder r 2 is a quadric");
        };
        let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
            Ok(quadric_distance_piece(over.0, mid.0, dt, &q))
        };
        let (at_seam, apart, _) = edge_interval_maximum(
            &Kernel::default(),
            &b,
            seam,
            &piece,
            b.tolerance(),
            &mut EdgeBounds::default(),
            EdgeQuantity::Shift(None),
            None,
        )
        .unwrap()
        .unwrap();
        assert!(bounds(&b, at_seam, 1.0), "{at_seam}");
        assert!(!apart);
    }

    /// A cap circle of a cylinder r 1 (z 0 and z 2) about the axis of a cylinder or cone is
    /// bounded in closed form, its shift `|1 − (r + t z)| / √(1 + t²)` and its meeting with a
    /// plane across the axis at `zp`, `√((zp − z)² + (r + t zp − 1)²)`, each within the
    /// tolerance of that value and never above the halving's bound; on the cone through the
    /// circle the meeting with the circle's own plane is 0, which the halving does not reach
    /// (#27232), and the two cross, where the halving may leave the crossing undecided. A
    /// plane at or past the apex, or tilted, is left to the halving.
    #[test]
    fn a_circle_about_a_cones_axis_is_bounded_in_closed_form() {
        let mut k = Kernel::default();
        let (b, side, caps, _, _) = seamed_cylinder(&mut k, 2.0);
        let tol = b.tolerance();
        let plane = |z: f64| Tangent {
            point: Vec3::new(0.0, 0.0, z),
            normal: Vec3::Z,
            raw: Vec3::Z,
        };
        let cone = |radius: f64, tan_angle: f64| Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::Z,
            radius,
            tan_angle,
        };
        let search = |e: EdgeId, f: &dyn Fn((Dv, Dv), (Dv, Dv), Ivl) -> Result<PieceBound>| {
            let of = EdgeQuantity::Shift(None);
            edge_interval_maximum(
                &Kernel::default(),
                &b,
                e,
                f,
                tol,
                &mut EdgeBounds::default(),
                of,
                None,
            )
            .unwrap()
        };
        for cap in caps {
            let e = edge_between(&b, side, cap);
            for (radius, tan_angle) in [(1.0, 0.0), (0.5, 0.0), (2.5, 0.0), (1.0, 0.1), (1.0, -0.2)]
            {
                let q = cone(radius, tan_angle);
                let circle = coaxial_circle(&b, e, &q)
                    .unwrap()
                    .expect("a coaxial circle");
                let z = circle.h.mid();
                assert!((z.abs() < 1e-12 || (z - 2.0).abs() < 1e-12) && circle.rho.mid() == 1.0);
                let shift = |_: (Dv, Dv), _: (Dv, Dv), _: Ivl| Ok(coaxial_shift(circle, &q));
                let (closed, _, _) = search(e, &shift).unwrap();
                // every point of the edge, not only its start, has its distance from the
                // axis and its height in the circle's, and its shift under the bound
                let cn = edge_nurbs(&b, e).unwrap().unwrap();
                let span = edge::interval(&b, e).unwrap();
                for i in 0..=64 {
                    let t = span.min() + (span.max() - span.min()) * f64::from(i) / 64.0;
                    let (p, _) = point_and_tangent(&cn, Ivl::from(t)).unwrap().unwrap();
                    let h = p.dot(Dv::constant(Vec3::Z));
                    let rho = p.sub(Dv::constant(Vec3::Z).scale(h));
                    let (rho, h) = (rho.dot(rho).sqrt().v, h.v);
                    let inside = |x: Ivl, of: Ivl| of.lo <= x.lo && x.hi <= of.hi;
                    assert!(
                        inside(rho, circle.rho) && inside(h, circle.h),
                        "{t}: {rho:?} {h:?} {circle:?}"
                    );
                    let g = rho - (Ivl::from(radius) + Ivl::from(tan_angle) * h);
                    let at = g.mig() / (1.0 + tan_angle * tan_angle).sqrt();
                    assert!(at <= closed, "{radius} {tan_angle} {t}: {at} {closed}");
                }
                let want =
                    (1.0 - (radius + tan_angle * z)).abs() / (1.0 + tan_angle * tan_angle).sqrt();
                assert!(
                    bounds(&b, closed, want),
                    "{radius} {tan_angle} {z}: {closed} {want}"
                );
                let halved = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                    Ok(quadric_distance_piece(over.0, mid.0, dt, &q))
                };
                if let Some((found, _, _)) = search(e, &halved) {
                    assert!(
                        closed <= found + 1e-12,
                        "{radius} {tan_angle}: {closed} {found}"
                    );
                }
                for zp in [0.0, 2.0, 0.5, -0.3, 3.0] {
                    let meeting = coaxial_plane_meeting(circle, plane(zp), &q);
                    let closed_piece = |_: (Dv, Dv), _: (Dv, Dv), _: Ivl| Ok(meeting);
                    let (closed, apart, crosses) = search(e, &closed_piece).unwrap();
                    let across = radius + tan_angle * zp;
                    let want = det::hypot(zp - z, across - 1.0);
                    assert!(
                        bounds(&b, closed, want),
                        "{radius} {tan_angle} {z} {zp}: {closed}"
                    );
                    let halved = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                        Ok(plane_quadric_piece(
                            over,
                            mid,
                            dt,
                            (plane(zp), None),
                            &q,
                            tol,
                        ))
                    };
                    if let Some((found, was_apart, was_crossing)) = search(e, &halved) {
                        assert!(
                            closed <= found + 1e-12,
                            "{radius} {tan_angle} {zp}: {closed} {found}"
                        );
                        // the closed form certifies the crossing the halving may leave undecided
                        let case = format!("{radius} {tan_angle} {z} {zp}: {was_crossing}");
                        assert!(!apart && !was_apart && crosses, "{case}");
                    }
                }
            }
        }
        // at the apex (r 1 closing at z 2), past it, and a plane off square: no closed form
        let e = edge_between(&b, side, caps[0]);
        let q = cone(1.0, -0.5);
        let circle = coaxial_circle(&b, e, &q).unwrap().unwrap();
        assert_eq!(
            coaxial_plane_meeting(circle, plane(2.0), &q),
            PieceBound::Unknown
        );
        assert_eq!(
            coaxial_plane_meeting(circle, plane(3.0), &q),
            PieceBound::Unknown
        );
        let tilted = Tangent {
            point: Vec3::new(0.0, 0.0, 0.5),
            normal: Vec3::new(0.6, 0.0, 0.8),
            raw: Vec3::new(0.6, 0.0, 0.8),
        };
        assert_eq!(
            coaxial_plane_meeting(circle, tilted, &q),
            PieceBound::Unknown
        );
        // a circle off the axis is no coaxial circle
        let off = Implicit::Cone {
            origin: Vec3::new(0.25, 0.0, 0.0),
            axis: Vec3::Z,
            radius: 1.0,
            tan_angle: 0.0,
        };
        assert!(coaxial_circle(&b, e, &off).unwrap().is_none());
    }

    /// An edge's bound is taken from [`EdgeBounds`] only for the same quantity on the same
    /// inputs: the seam of a cylinder r 1 against the cylinder r 2, its pieces counted. The
    /// second ask gives the first's bits and bounds no piece; another surface, tolerance or
    /// quantity bounds the edge again, as does an ask after a clear or with no surfaces.
    #[test]
    fn an_edge_bound_is_reused_only_on_the_same_inputs() {
        let mut k = Kernel::default();
        let (b, side, _, seam, wider) = seamed_cylinder(&mut k, 2.0);
        let c = exact_class(&k, &wider, 0.0).unwrap().unwrap();
        let Exact::Quadric(q) = c else {
            panic!("the cylinder r 2 is a quadric");
        };
        let calls = std::cell::Cell::new(0_usize);
        let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
            calls.set(calls.get() + 1);
            Ok(quadric_distance_piece(over.0, mid.0, dt, &q))
        };
        let ask = |bounds: &mut EdgeBounds, tol: f64, of: EdgeQuantity, on: Option<&[u64]>| {
            let before = calls.get();
            let found =
                edge_interval_maximum(&Kernel::default(), &b, seam, &piece, tol, bounds, of, on)
                    .unwrap()
                    .unwrap();
            (found.0.to_bits(), found.1, calls.get() - before)
        };
        let surfaces = exact_bits(&c).unwrap();
        let mut other = surfaces.clone();
        *other.last_mut().unwrap() ^= 1;
        let (tol, shift) = (b.tolerance(), EdgeQuantity::Shift(Some(side)));
        let mut held = EdgeBounds::default();
        let first = ask(&mut held, tol, shift, Some(&surfaces));
        assert!(first.2 > 0, "{first:?}");
        assert_eq!(
            ask(&mut held, tol, shift, Some(&surfaces)),
            (first.0, first.1, 0)
        );
        assert!(ask(&mut held, tol, shift, Some(&other)).2 > 0);
        assert_eq!(ask(&mut held, tol, shift, Some(&other)).2, 0);
        assert!(ask(&mut held, 2.0 * tol, shift, Some(&other)).2 > 0);
        let none = EdgeQuantity::Shift(None);
        assert!(ask(&mut held, tol, none, Some(&surfaces)).2 > 0);
        assert_eq!(
            ask(&mut held, tol, none, Some(&surfaces)),
            (first.0, first.1, 0)
        );
        held.clear();
        assert_eq!(held.held(), 0);
        assert_eq!(ask(&mut held, tol, none, Some(&surfaces)), first);
        for _ in 0..2 {
            assert_eq!(ask(&mut EdgeBounds::default(), tol, shift, None), first);
        }
        let mut unrecorded = EdgeBounds::default();
        assert_eq!(ask(&mut unrecorded, tol, shift, None), first);
        assert_eq!(unrecorded.held(), 0);
    }

    /// What a bound is recorded on ([`bound_inputs`]) tells curves apart by their bits: a
    /// line from 0 to 1 against the same line with its first knot −0 (equal as numbers), a
    /// control point moved, or a weight changed; the same curve gives the same bits.
    #[test]
    fn a_changed_curve_is_another_bound() {
        let line = |u0: f64, x1: f64, w1: f64| NurbsCurve {
            p: 1,
            n: 2,
            u: vec![u0, 0.0, 1.0, 1.0],
            pw: vec![0.0, 0.0, 0.0, 1.0, x1 * w1, 0.0, 0.0, w1],
        };
        let interval = crate::geom::extent1d::Extent1d::from_raw(0.0, 1.0);
        let on = |c: &NurbsCurve| bound_inputs(c, interval, 1e-5, &[7]);
        let base = on(&line(0.0, 1.0, 1.0));
        assert_eq!(on(&line(0.0, 1.0, 1.0)), base);
        for other in [
            line(-0.0, 1.0, 1.0),
            line(0.0, 1.5, 1.0),
            line(0.0, 1.0, 2.0),
        ] {
            assert_ne!(on(&other), base, "{other:?}");
        }
        assert_ne!(
            bound_inputs(&line(0.0, 1.0, 1.0), interval, 1e-5, &[8]),
            base
        );
    }

    /// The side of a cylinder r 1 given the coaxial cylinder one rounding wider: every
    /// face is reached with no refusal, by a certified bound (the true meetings are a
    /// rounding past the circles: the bound stays within the B-rep's tolerance of that
    /// rounding when its pieces converge within the caps, and is a bound past them), and
    /// the move, a rounding along the seam and the circles, within the tolerance.
    #[test]
    fn a_seamed_cylinder_a_rounding_wider_is_reached() {
        let mut k = Kernel::default();
        let r = f64::from_bits(1.0_f64.to_bits() + 1);
        let (b, side, caps, _, wider) = seamed_cylinder(&mut k, r);
        let moved = [(side, &wider)];
        for f in [side, caps[0], caps[1]] {
            let found = local_extension_reach(
                &k,
                &b,
                faceuse_of(&b, f),
                &moved,
                &[],
                1e-3,
                &mut EdgeBounds::default(),
            )
            .unwrap()
            .unwrap();
            assert!(found.reach >= 0.0 && found.reach < 1e-3, "{f:?}: {found:?}");
            assert!(bounds(&b, found.shift, 0.0), "{f:?}: {found:?}");
            assert!(found.apart.is_empty(), "{f:?}: {found:?}");
        }
    }

    /// The side moved out by 0.1, off the round: the plane x = 20.1 passes the cylinder,
    /// whose trace bends away from it, 0.1 off: no extension makes them meet, so their edge
    /// adds nothing and is listed apart (for the side and the round), and the bottom's
    /// corner there has no meeting. The side's other edges reach 0.1; the round reaches
    /// nothing.
    #[test]
    fn a_plane_moved_off_a_round_is_apart() {
        let mut k = Kernel::default();
        let (b, round, side, bottom) = rounded_cube(&mut k);
        let off = plane_at_x(20.1);
        let moved = [(side, &off)];
        let at_side = reach_of(&k, &b, side, &moved);
        assert!(bounds(&b, at_side.reach, 0.1), "{at_side:?}");
        assert_eq!(at_side.apart.len(), 1, "{at_side:?}");
        let at_round = reach_of(&k, &b, round, &moved);
        assert!(bounds(&b, at_round.reach, 0.0), "{at_round:?}");
        assert_eq!(at_round.apart, at_side.apart);
        let at_bottom = reach_of(&k, &b, bottom, &moved);
        assert!(bounds(&b, at_bottom.reach, 0.1), "{at_bottom:?}");
        assert!(at_bottom.apart.is_empty(), "{at_bottom:?}");
        for found in [at_side, at_round, at_bottom] {
            assert!(bounds(&b, found.shift, 0.1), "{found:?}");
            assert!(found.crossing.is_empty(), "{found:?}");
        }
    }

    /// The round replaced by its chord plane x + y = 35 (through both tangent lines): the
    /// bottom's and the round's arc edge (centre (15, 15), r 5) lies off the planes'
    /// line z = 0, x + y = 35 by `(x + y − 35) / √2`, at most `5 − 5 / √2` at the arc's
    /// middle and 0 at its ends, and off the chord plane as far: both bounds hold it
    /// from above, within the B-rep's tolerance. The side meets the chord plane on its old
    /// tangent edge: nothing to reach, nothing moved.
    #[test]
    fn a_curved_edge_between_planes_is_bounded_on_its_control_points() {
        let mut k = Kernel::default();
        let (b, round, side, bottom) = rounded_cube(&mut k);
        let chord = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(17.5, 17.5, 0.0),
            Vec3::new(1.0, 1.0, 0.0).unitize().unwrap(),
        ));
        let moved = [(round, &chord)];
        let want = 5.0 - 5.0 / sqrt(2.0);
        let slack = b.tolerance() + 1e-9;
        for f in [bottom, round] {
            let fu = faceuse_of(&b, f);
            let found =
                local_extension_reach(&k, &b, fu, &moved, &[], 1e-3, &mut EdgeBounds::default())
                    .unwrap()
                    .unwrap();
            for (name, x) in [("reach", found.reach), ("move", found.shift)] {
                assert!(
                    x >= want - 1e-9 && x <= want + slack,
                    "{f:?} {name}: {x} vs {want}"
                );
            }
            assert!(found.apart.is_empty());
        }
        let fu = faceuse_of(&b, side);
        let found =
            local_extension_reach(&k, &b, fu, &moved, &[], 1e-3, &mut EdgeBounds::default())
                .unwrap()
                .unwrap();
        assert!(found.reach <= slack && found.shift <= slack, "{found:?}");
    }

    /// The bottom moved down 0.1: the side x = 20 meets it 0.1 down; at their corner with
    /// the round (20, 15, 0) the side's line on the moved bottom is tangent to the round's
    /// cylinder, roots undecided within rounding, bounded on both: still 0.1 from the
    /// vertex, to the rounding. The round meets the moved bottom 0.1 below its arc.
    #[test]
    fn a_corner_tangent_to_a_round_is_bounded_on_both_roots() {
        let mut k = Kernel::default();
        let (b, round, side, bottom) = rounded_cube(&mut k);
        let lower = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(0.0, 0.0, -0.1),
            Vec3::Z,
        ));
        let moved = [(bottom, &lower)];
        for f in [side, round] {
            let found = reach_of(&k, &b, f, &moved);
            assert!(bounds(&b, found.reach, 0.1), "{f:?}: {found:?}");
            assert!(bounds(&b, found.shift, 0.1), "{f:?}: {found:?}");
        }
    }

    /// The plane 3x + 4y = 25 touches the radius-5 cylinder along (3, 4, z).
    /// From (3, 4, 2) the nearest crossing with the radius-13 sphere is at z = 12.
    #[test]
    fn a_tangent_ruling_meets_a_third_surface_at_its_near_root() {
        let cylinder = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 5.0,
            tan_angle: 0.0,
        };
        let sphere = Implicit::Sphere {
            centre: Vec3::ZERO,
            radius: 13.0,
        };
        let p = Vec3::new(3.0, 4.0, 2.0);
        let n = Vec3::new(3.0, 4.0, 0.0);
        let ruling = |point, raw: Vec3| {
            let plane = Tangent {
                point,
                normal: raw.unitize().unwrap(),
                raw,
            };
            tangent_ruling(p, plane, &cylinder, 1e-6)
        };
        let hit = line_with_quadric(ruling(p, n), &sphere, 1e-6);
        let CornerMeeting::Within(reach) = hit else {
            panic!("{hit:?}");
        };
        assert!((10.0..10.000_001).contains(&reach), "{reach}");
        assert!(ruling(p + Vec3::X, n).is_none());
        assert!(ruling(p - Vec3::X, n).is_none());
        assert!(ruling(p, n + Vec3::Z * f64::EPSILON).is_none());
    }

    /// Translating the wall and changing the radius round independently. At
    /// -0.1 the wall misses, at +0.1 it cuts the circle in two distinct points.
    #[test]
    fn a_translated_tangent_ruling_covers_both_sides_of_touch() {
        let p = Vec3::new(0.0, 105.0, 2.0);
        let cylinder = |radius| Implicit::Cone {
            origin: Vec3::new(0.0, 100.0, 0.0),
            axis: Vec3::Z,
            radius,
            tan_angle: 0.0,
        };
        let wall = |d| Tangent {
            point: p + Vec3::Y * d,
            normal: Vec3::Y,
            raw: Vec3::Y,
        };
        let tolerance = 1e-6;
        for d in [-0.1, 0.1, -0.3] {
            let r = 5.0 + d;
            let y = wall(d).point.y;
            let h = y - 100.0;
            let line = tangent_ruling(p, wall(d), &cylinder(r), tolerance).unwrap();
            let x = sqrt(((r - h) * (r + h)).max(0.0));
            assert!(line.x0.x.v.lo <= -x && line.x0.x.v.hi >= x, "{d}: {line:?}");
            assert!(line.x0.y.v.lo <= y && line.x0.y.v.hi >= y, "{line:?}");
            assert!(line.foot2.v.hi >= det::powi(y - p.y, 2) + x * x);
            assert!(line.foot2.v.hi < d * d + tolerance);
        }
        for d in [-2.0 * tolerance, 2.0 * tolerance] {
            assert!(tangent_ruling(p, wall(d), &cylinder(5.0), tolerance).is_none());
        }
        for r in [-5.0_f64, 0.0] {
            assert!(tangent_ruling(p, wall(r.abs() - 5.0), &cylinder(r), tolerance).is_none());
        }
    }

    /// Two internally tangent cylinders and a plane share (x, 0.6, 1).
    /// The bare rational net x² + y² = 1 crosses that line at x = ±0.8.
    #[test]
    fn tangent_rulings_meet_a_curved_b_spline() {
        let mut k = Kernel::default();
        let (b, side, ..) = seamed_cylinder(&mut k, 1.0);
        let surface = bare_net(&k, &b, side);
        let tolerance = b.tolerance();
        let net = net::Net::of(&k, &surface, tolerance).unwrap().unwrap();
        let p = Vec3::new(0.7, 0.6, 1.0);
        let cylinder = |radius| Implicit::Cone {
            origin: Vec3::new(0.0, 0.6 - radius, 1.0),
            axis: Vec3::X,
            radius,
            tan_angle: 0.0,
        };
        let plane = Tangent {
            point: p,
            normal: Vec3::Y,
            raw: Vec3::Y,
        };
        let (a, c) = (cylinder(1.0), cylinder(2.0));
        let intersect = |line| line_with_net(line, &net);
        let pair = |a, c| {
            CylinderRuling::of(p, a, c, tolerance)
                .unwrap()
                .meet(p, tolerance, intersect)
                .unwrap()
        };
        for hit in [
            intersect(tangent_ruling(p, plane, &a, tolerance).unwrap()).unwrap(),
            pair(&a, &c),
            pair(&c, &a),
        ] {
            let CornerMeeting::Within(reach) = hit else {
                panic!("{hit:?}");
            };
            assert!((0.1..0.100_001).contains(&reach), "{reach}");
        }
    }

    #[test]
    fn near_tangent_transverse_plane_cylinder_net_falls_back_to_direct_meet() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as Patch;

        let k = Kernel::default();
        // Exact Bezier patch for N(u, v) = (0.0001 + u^2, v, u) on u in [-0.1, 0.1], v in [0.9, 1.1].
        let row = |x: f64, z: f64| vec![CPoint::new(x, 0.9, z, NOW), CPoint::new(x, 1.1, z, NOW)];
        let patch = Patch::new(
            vec![row(0.0101, -0.1), row(-0.0099, 0.0), row(0.0101, 0.1)],
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_gw_nurb(&patch));
        let tolerance = 1e-6;
        let net = net::Net::of(&k, &surface, tolerance).unwrap().unwrap();
        let cyl = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 1.0,
            tan_angle: 0.0,
        };
        let plane = Tangent {
            point: Vec3::new(0.0, 0.999_999_5, 0.0),
            normal: Vec3::Y,
            raw: Vec3::Y,
        };
        let p = Vec3::new(0.001, 0.999_999_5, 0.03);
        let line = tangent_ruling(p, plane, &cyl, tolerance).unwrap();
        assert_eq!(
            line_with_net(line, &net).unwrap(),
            CornerMeeting::Uncertified
        );
        let direct = net::plane_quadric_and_net_meet(&net, &cyl, plane.point, plane.raw, p)
            .unwrap()
            .unwrap();
        assert!(
            direct < 1e-3,
            "expected certified transverse crossing near p, got {direct}"
        );
    }

    /// The same two planes bound a convex block and the reflex edge of
    /// a notch. Their outward normals are +X and +Z in both solids.
    #[test]
    fn a_bar_attachment_requires_a_convex_exterior_ridge() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::face::p2::outer_faceuse;

        let mut k = Kernel::default();
        let block = create_box(&mut k, Vec3::ZERO, 2.0, 4.0, 2.0).unwrap();
        let blank = create_box(&mut k, Vec3::ZERO, 4.0, 4.0, 4.0).unwrap();
        let cut = create_box(&mut k, Vec3::new(2.0, -1.0, 2.0), 3.0, 6.0, 3.0).unwrap();
        let notch = boolean_difference(&mut k, blank, cut).unwrap();
        for (body, convex) in [(&block, true), (&notch, false)] {
            let on_ridge = |v| {
                let p = body.vertex(v).unwrap().point;
                (p.x - 2.0).abs() < 1e-9 && (p.z - 2.0).abs() < 1e-9
            };
            let edge = body
                .edge_list()
                .iter()
                .copied()
                .find(|&e| {
                    let (s, t) = edge::start_end_vertices(body, e).unwrap();
                    on_ridge(s.unwrap()) && on_ridge(t.unwrap())
                })
                .unwrap();
            let faces = edge::faces(body, edge, None).unwrap();
            let a = faces.into_iter().find(|&f| {
                let s = body.face(f).unwrap().surface.as_ref().unwrap();
                matches!(s.kind(), SurfaceKind::Plane(p) if p.position().z_axis().x.abs() > 0.99)
            }).unwrap();
            let outer = outer_faceuse(body, a).unwrap().unwrap();
            let direction = Dv::constant(Vec3::X).cross(Dv::constant(Vec3::Z));
            assert_eq!(
                convex_on_plane(body, edge, outer, direction).unwrap(),
                convex
            );
        }
    }

    #[test]
    fn a_missed_ridge_only_separates_the_bar_on_the_exterior_side() {
        let plane = |n| Tangent {
            point: Vec3::ZERO,
            normal: n,
            raw: n,
        };
        let line = planes_line(Vec3::ZERO, plane(Vec3::X), plane(Vec3::Z), 0.0).unwrap();
        let cylinder = |d| Implicit::Cone {
            origin: Vec3::new(d, 0.0, d),
            axis: (Vec3::X - Vec3::Z).unitize().unwrap(),
            radius: 1.0,
            tan_angle: 0.0,
        };
        let outward = [Vec3::X, Vec3::Z];
        // Both axes miss the ridge by sqrt(2), but only the first is outside.
        assert!(outside_wedge(line, &cylinder(1.0), outward, 1e-6));
        assert!(!outside_wedge(line, &cylinder(-1.0), outward, 1e-6));
        assert!(!outside_wedge(
            line,
            &cylinder(1.0),
            [Vec3::X, -Vec3::Z],
            1e-6
        ));
    }

    /// The corner of the planes z = 0 and x = 0.2 with the unit sphere about the origin,
    /// at the vertex (0, 0, 0): their line along y meets it at y = ±√0.96, both 1 from the
    /// vertex; the planes x = 1.1 and z = 0 pass the sphere: no corner; parallel planes
    /// meet in no line: no corner.
    #[test]
    fn a_line_of_two_planes_meets_a_quadric_at_its_nearest_root() {
        let plane = |o: Vec3, n: Vec3| Tangent {
            point: o,
            normal: n,
            raw: n,
        };
        let sphere = Implicit::Sphere {
            centre: Vec3::ZERO,
            radius: 1.0,
        };
        let floor = plane(Vec3::ZERO, Vec3::Z);
        let cut = |x: f64| plane(Vec3::new(x, 0.0, 0.0), Vec3::X);
        let at =
            |a: Tangent| corner_with_quadric(Vec3::ZERO, floor, a, (&sphere, None), 1e-3, 1e-9);
        let CornerMeeting::Within(r) = at(cut(0.2)) else {
            panic!("no corner");
        };
        assert!((r - 1.0).abs() < 1e-12, "{r}");
        assert_eq!(at(cut(1.1)), CornerMeeting::Nowhere);
        assert_eq!(
            at(plane(Vec3::new(0.0, 0.0, 1.0), Vec3::Z)),
            CornerMeeting::Nowhere
        );
    }

    /// A kept straight edge along z through (10, 0), from the vertex (10, 0, 10), and a
    /// plane tilted 3 degrees about the line x = 5 on z = 10: the line crosses it at
    /// z = 10 + 5 tan 3 degrees, 5 tan 3 degrees from the vertex; an edge 0.4 off the vertex
    /// adds its foot's distance. A plane along the line, or within the tangency tolerance
    /// of it, meets it nowhere near.
    #[test]
    fn a_kept_straight_edge_meets_a_moved_plane_where_its_line_crosses_it() {
        let (s, c) = (
            det::sin(3.0_f64.to_radians()),
            det::cos(3.0_f64.to_radians()),
        );
        let tilted = Tangent {
            point: Vec3::new(5.0, 0.0, 10.0),
            normal: Vec3::new(-s, 0.0, c),
            raw: Vec3::new(-s, 0.0, c),
        };
        let edge = |x: f64| StraightEdge {
            a: Vec3::new(x, 0.0, 0.0),
            b: Vec3::new(x, 0.0, 10.0),
            dev: 0.0,
        };
        let p = Vec3::new(10.0, 0.0, 10.0);
        let want = 5.0 * s / c;
        let CornerMeeting::Within(r) = straight_edge_meets_plane(p, edge(10.0), tilted, 1e-3)
        else {
            panic!("no meeting");
        };
        assert!(r >= want && r - want < 1e-12, "{r} {want}");
        let CornerMeeting::Within(r) = straight_edge_meets_plane(p, edge(10.4), tilted, 1e-3)
        else {
            panic!("no meeting");
        };
        let want = (0.16 + det::powi(5.4 * s / c, 2)).sqrt();
        assert!(r >= want && r - want < 1e-12, "{r} {want}");
        // the curve's distance from its line, over the sine of the line's angle to the plane
        let off = StraightEdge {
            dev: 1e-6,
            ..edge(10.0)
        };
        let CornerMeeting::Within(r) = straight_edge_meets_plane(p, off, tilted, 1e-3) else {
            panic!("no meeting");
        };
        assert!(r >= 5.0 * s / c + 1e-6 / c, "{r}");
        let along = Tangent {
            point: Vec3::new(20.0, 0.0, 0.0),
            normal: Vec3::X,
            raw: Vec3::X,
        };
        assert_eq!(
            straight_edge_meets_plane(p, edge(10.0), along, 1e-3),
            CornerMeeting::Nowhere
        );
        let nearly = Vec3::new(1.0, 0.0, 1e-4).unitize().unwrap();
        let grazing = Tangent {
            point: Vec3::new(20.0, 0.0, 0.0),
            normal: nearly,
            raw: nearly,
        };
        assert_eq!(
            straight_edge_meets_plane(p, edge(10.0), grazing, 1e-3),
            CornerMeeting::Nowhere
        );
    }

    /// A 60 x 40 x 20 block whose top is imprinted along x = 30, the piece x < 30 raised
    /// to z = 21: the two pieces' planes are parallel and 1 apart. Their edge adds nothing
    /// and is listed apart, for either piece; the piece that stays moved nothing itself,
    /// and the raised one is 1 from its old corners.
    #[test]
    fn parallel_planes_apart_are_listed_and_add_nothing() {
        use crate::boolean::api_brep::boolean_with_options;
        use crate::boolean::merge::MergeOptions;
        use crate::geom::a_object::BooleanOperation;
        let mut k = Kernel::default();
        let block =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 60.0, 40.0, 20.0)
                .unwrap();
        let cutter = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(30.0, -1.0, 10.0),
            60.0,
            42.0,
            20.0,
        )
        .unwrap();
        let mut b = boolean_with_options(
            &mut k,
            block,
            cutter,
            BooleanOperation::Imprint,
            MergeOptions::default(),
        )
        .unwrap()
        .result;
        b.refresh_cached_topology();
        let top_piece = |low: bool| {
            bp1::faces(&b, None)
                .unwrap()
                .into_iter()
                .find(|&f| {
                    let face = b.face(f).unwrap();
                    let s = face.surface.as_ref().unwrap();
                    let p = s
                        .evaluate_point(&k, face.uv_domain.evaluate(0.5, 0.5))
                        .unwrap();
                    matches!(s.kind(), SurfaceKind::Plane(_))
                        && (p.z - 20.0).abs() < 1e-9
                        && (p.x < 30.0) == low
                })
                .unwrap()
        };
        let (piece, twin) = (top_piece(true), top_piece(false));
        let raised = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(0.0, 0.0, 21.0),
            Vec3::Z,
        ));
        let moved = [(piece, &raised)];
        let at = |f: FaceId| {
            local_extension_reach(
                &k,
                &b,
                faceuse_of(&b, f),
                &moved,
                &[],
                1e-3,
                &mut EdgeBounds::default(),
            )
            .unwrap()
            .unwrap()
        };
        let stays = at(twin);
        assert_eq!(stays.apart.len(), 1, "{stays:?}");
        assert!(stays.reach < 1e-9, "{stays:?}");
        assert!((stays.shift - 1.0).abs() < 1e-9, "{stays:?}");
        let rises = at(piece);
        assert_eq!(rises.apart, stays.apart);
        assert!((rises.shift - 1.0).abs() < 1e-9, "{rises:?}");
    }

    /// Nothing moved on the rounded cube: every face meets its neighbours at its edges,
    /// tangent ones too.
    #[test]
    fn a_rounded_body_nothing_moves_in_needs_no_extension() {
        let mut k = Kernel::default();
        let (b, _, _, _) = rounded_cube(&mut k);
        for f in bp1::faces(&b, None).unwrap() {
            let fu = faceuse_of(&b, f);
            let found =
                local_extension_reach(&k, &b, fu, &[], &[], 1e-3, &mut EdgeBounds::default())
                    .unwrap();
            assert_eq!(found, Some(LocalReach::default()));
        }
    }

    /// The round's exact rational form with no analytic label: its bare net.
    fn bare_net(k: &Kernel, b: &Brep, round: FaceId) -> Surface {
        Surface::from(
            as_b_spline(k, b.face(round).unwrap().surface.as_ref().unwrap())
                .unwrap()
                .unwrap()
                .into_owned(),
        )
    }

    /// The round kept as its bare net beside the side moved in by 0.1: as on its cylinder
    /// (`a_plane_moved_into_a_round_is_reached_where_it_meets_it`), the side's trace meets
    /// the net `√(2 r δ) = 1` from the old tangent edge's points, the bottom as far at its
    /// corner there (the bottom's and the moved side's line meets the net), and each moved
    /// 0.1. A plane beside a net, bounded on the net.
    #[test]
    fn a_round_kept_as_its_net_is_reached_where_the_moved_side_meets_it() {
        let mut k = Kernel::default();
        let (b, round, side, bottom) = rounded_cube(&mut k);
        let net = bare_net(&k, &b, round);
        let into = plane_at_x(19.9);
        let moved = [(side, &into)];
        let kept = [(round, &net)];
        for f in [side, round, bottom] {
            let found = local_extension_reach(
                &k,
                &b,
                faceuse_of(&b, f),
                &moved,
                &kept,
                1e-3,
                &mut EdgeBounds::default(),
            )
            .unwrap()
            .unwrap();
            assert!(bounds(&b, found.reach, 1.0), "{f:?}: {found:?}");
            assert!(bounds(&b, found.shift, 0.1), "{f:?}: {found:?}");
            assert!(found.apart.is_empty(), "{f:?}: {found:?}");
        }
    }

    /// Along the tangent edge itself, each normal section's meeting of the side moved in by
    /// 0.1 with the round's bare net is `√0.99` along the side's trace from the foot `0.1`
    /// off the edge point: `√(0.1² + 0.99) = 1` from every point of the edge, which is the
    /// edge's bound ([`plane_net_piece`] over its pieces, without the corners).
    #[test]
    fn a_tangent_edge_is_bounded_on_the_net_by_the_foot_and_the_arc() {
        let mut k = Kernel::default();
        let (b, round, side, _) = rounded_cube(&mut k);
        let net = bare_net(&k, &b, round);
        let Some(Exact::Net(net)) = exact_class(&k, &net, 0.0).unwrap() else {
            panic!("a bare net");
        };
        let tangent = crate::topology::face::p4::edges(&b, side, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                edge::edgeuses(&b, e, None, None)
                    .unwrap()
                    .into_iter()
                    .any(|u| eu::face(&b, u).unwrap() == Some(round))
            })
            .unwrap();
        let into = Tangent {
            point: Vec3::new(19.9, 0.0, 0.0),
            normal: Vec3::X,
            raw: Vec3::X,
        };
        let guess = std::cell::Cell::new(None);
        let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
            Ok(plane_net_piece(over, mid, dt, into, &net, &guess))
        };
        let (reach, apart, _) = edge_interval_maximum(
            &Kernel::default(),
            &b,
            tangent,
            &piece,
            b.tolerance(),
            &mut EdgeBounds::default(),
            EdgeQuantity::Shift(None),
            None,
        )
        .unwrap()
        .unwrap();
        assert!(bounds(&b, reach, 1.0) && !apart, "{reach}");
    }

    /// The round (r 5, axis vertical through (15, 15)) kept as its bare net, and the bottom,
    /// an end face of the round, given the tilted plane `z = −0.2 − 0.05 (x − 15)`. The
    /// round's rulings are vertical, so each point `(x, y, 0)` of the round's bottom edge
    /// meets the plane straight below it, at `|z*| = 0.2 + 0.05 (x − 15)`, most 0.45 at
    /// `(20, 15, 0)`. There the side x = 20, a kept plane holding the net's boundary row,
    /// meets the moved plane in a line that runs along the net's extension past that row
    /// (the side's own plane): their corner is where the row's ruling crosses the moved
    /// plane, 0.45 below. The round reaches that far, at its edge and at that corner; the
    /// bottom reaches as far as its edge with x = 0, where the plane meets x = 0 at z = 0.55.
    #[test]
    fn a_tilted_end_face_beside_a_bare_net_round_is_reached_in_closed_form() {
        let mut k = Kernel::default();
        let (b, round, _, bottom) = rounded_cube(&mut k);
        let net = bare_net(&k, &b, round);
        let tilted = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(15.0, 15.0, -0.2),
            Vec3::new(0.05, 0.0, 1.0),
        ));
        let moved = [(bottom, &tilted)];
        let kept = [(round, &net)];
        let reach = |f: FaceId| {
            local_extension_reach(
                &k,
                &b,
                faceuse_of(&b, f),
                &moved,
                &kept,
                1e-3,
                &mut EdgeBounds::default(),
            )
            .unwrap()
            .unwrap()
            .reach
        };
        let at_round = reach(round);
        assert!(bounds(&b, at_round, 0.45), "{at_round}");
        let at_bottom = reach(bottom);
        assert!(bounds(&b, at_bottom, 0.55), "{at_bottom}");
    }

    /// Along the round's bottom arc alone, each normal section's meeting of the tilted plane
    /// above with the net is on the ruling below the edge point, `0.2 + 0.05 (x − 15)` below
    /// it: the edge's bound is the largest, 0.45 at `x = 20`, within the B-rep's tolerance
    /// ([`plane_net_piece`] over its pieces).
    #[test]
    fn a_net_is_bounded_along_its_rulings_below_a_tilted_plane() {
        let mut k = Kernel::default();
        let (b, round, _, bottom) = rounded_cube(&mut k);
        let net = bare_net(&k, &b, round);
        let Some(Exact::Net(net)) = exact_class(&k, &net, 0.0).unwrap() else {
            panic!("a bare net");
        };
        let arc = crate::topology::face::p4::edges(&b, bottom, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                edge::edgeuses(&b, e, None, None)
                    .unwrap()
                    .into_iter()
                    .any(|u| eu::face(&b, u).unwrap() == Some(round))
            })
            .unwrap();
        let n = Vec3::new(0.05, 0.0, 1.0);
        let tilted = Tangent {
            point: Vec3::new(15.0, 15.0, -0.2),
            normal: n.unitize().unwrap(),
            raw: n,
        };
        let guess = std::cell::Cell::new(None);
        let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
            Ok(plane_net_piece(over, mid, dt, tilted, &net, &guess))
        };
        let (reach, apart, _) = edge_interval_maximum(
            &Kernel::default(),
            &b,
            arc,
            &piece,
            b.tolerance(),
            &mut EdgeBounds::default(),
            EdgeQuantity::Shift(None),
            None,
        )
        .unwrap()
        .unwrap();
        assert!(bounds(&b, reach, 0.45) && !apart, "{reach}");
    }

    /// The same net beside the side moved out by 0.1, off the round: the side's trace passes
    /// the net and meets it nowhere near, which no box proves (on the cylinder the plan
    /// decides it apart, `a_plane_moved_off_a_round_is_apart`): refused as uncertified.
    #[test]
    fn a_plane_moved_off_a_round_kept_as_its_net_is_uncertified() {
        let mut k = Kernel::default();
        let (b, round, side, _) = rounded_cube(&mut k);
        let net = bare_net(&k, &b, round);
        let off = plane_at_x(20.1);
        assert_eq!(
            refusal(&k, &b, side, &[(side, &off)], &[(round, &net)]),
            Some(OffsetFailure::ReachUncertified { face: side })
        );
    }

    /// The de Casteljau split at a half: the quadratic `(0, 1, 4)` splits into
    /// `(0, ½, 1½)` and `(1½, 2½, 4)`, and both halves' ends are points of it.
    #[test]
    fn a_split_keeps_the_curve() {
        let c = [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [4.0, 0.0, 0.0, 1.0],
        ];
        let (left, right) = split_at(&c, 0.5);
        let xs = |v: &[[f64; 4]]| v.iter().map(|p| p[0]).collect::<Vec<_>>();
        assert_eq!(xs(&left), vec![0.0, 0.5, 1.5]);
        assert_eq!(xs(&right), vec![1.5, 2.5, 4.0]);
    }

    /// A meeting's distance takes the trace direction's length: the unit sphere and the line
    /// `x0 + τ u` through its centre with `u = (2, 0, 0)` (far from unit, to show the
    /// factor; a trace's own `u` is unit within rounding), its edge point `f` off the centre.
    /// The roots `τ = ±½` are the points `(±1, 0, 0)`, `√(f² + 1)` from the edge point; as
    /// if `|u| = 1` the bound would be `√(f² + ¼)`, below it.
    #[test]
    fn a_meeting_is_as_far_as_its_point_whatever_the_direction_length() {
        let sphere = Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, 0.0),
            radius: 1.0,
        };
        for f in [0.0, 0.5, 3.0] {
            let line = Trace {
                x0: Dv::constant(Vec3::new(0.0, 0.0, 0.0)),
                foot2: Di::constant(f * f),
                u: Dv::constant(Vec3::new(2.0, 0.0, 0.0)),
                rises: None,
            };
            let q = along_line(&sphere, &line).unwrap();
            let plan = plan_of(&line, &q, &sphere, 1e-5);
            assert!(matches!(plan, Plan::Roots { .. }), "{plan:?}");
            let found = planned(&plan, &line, &q).unwrap();
            assert_eq!(found.len(), 2, "{found:?}");
            let exact = f * f + 1.0;
            for g in found {
                assert!(g.v.lo <= exact && exact <= g.v.hi, "{f}: {g:?} {exact}");
            }
        }
    }

    /// A line's meeting with a plane is as far as its point, whatever the direction's
    /// length: the line through the origin along `u = (2, 0, 0)` (far from unit, to show
    /// it; an edge's own `u` is unit within rounding) meets the plane `x = 3` at `(3, 0, 0)`,
    /// `√5` from `p = (1, 1, 0)`; `x0 = (4, 0, 0)` is a point of the line but not `p`'s foot.
    /// A curve `dev` off the line, which is square to the plane, adds `dev` (the sine is
    /// `|u·ν| / (|u| |ν|)` = 1), not `dev / 2`.
    #[test]
    fn a_line_meets_a_plane_as_far_as_its_point_whatever_the_direction_length() {
        let plane = Tangent {
            point: Vec3::new(3.0, 0.0, 0.0),
            normal: Vec3::new(1.0, 0.0, 0.0),
            raw: Vec3::new(1.0, 0.0, 0.0),
        };
        for dev in [0.0, 0.1] {
            let met = line_meets_plane(
                Dv::constant(Vec3::new(1.0, 1.0, 0.0)),
                Dv::constant(Vec3::new(0.0, 0.0, 0.0)),
                Dv::constant(Vec3::new(2.0, 0.0, 0.0)),
                dev,
                plane,
                1e-3,
            );
            let exact = 5.0_f64.sqrt() + dev;
            let CornerMeeting::Within(reach) = met else {
                panic!("{dev}: {met:?}");
            };
            assert!(
                reach >= exact && reach <= exact * (1.0 + 1e-12),
                "{dev}: {reach} {exact}"
            );
        }
    }

    /// A synthetic slab cut to a sphere of radius 3, then bored along z with radius 1.
    /// With `half`, the y = 0 side cuts the circular bore/sphere meetings at corners.
    /// Without it the bore's circular edges have only two incident surfaces, so its
    /// reach exercises the curved-edge bound independently of the corner bound.
    fn spherical_bored_slab(k: &mut Kernel, half: bool) -> (Brep, FaceId) {
        use crate::boolean::api_brep::boolean_with_options;
        use crate::boolean::merge::MergeOptions;
        use crate::curve::curve::Curve;
        use crate::geom::a_object::BooleanOperation;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::primitive::api_primitives as ap;
        // Revolve the two cap endpoints and the bore seam together. The later slab
        // cut cannot touch the full bore, whose radius is strictly less than 2.
        let angle = det::acos(1.0_f64 / 3.0).to_degrees();
        let arc = Curve::from(
            BSplineCurve::create_circle_segment(
                3,
                &crate::geom::axis2_placement::Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Z),
                3.0,
                -angle,
                angle,
                crate::nurbs::b_spline_curve::NurbCircleParam::Quadratic,
            )
            .unwrap(),
        );
        let span = arc.natural_interval();
        let bottom = arc.evaluate_point(k, span.min()).unwrap();
        let top = arc.evaluate_point(k, span.max()).unwrap();
        let side = Curve::from(BSplineCurve::create_line_segment(3, top, bottom).unwrap());
        let ring = crate::sweep::api_brep::create_rotational_sweep(
            k,
            &[Some(&side), Some(&arc)],
            Point3::ZERO,
            Vec3::Z,
            360.0,
            true,
        )
        .unwrap();
        let slab = ap::create_box(
            k,
            Point3::new(-2.0, if half { 0.0 } else { -2.0 }, -4.0),
            4.0,
            if half { 2.0 } else { 4.0 },
            8.0,
        )
        .unwrap();
        let b = boolean_with_options(
            k,
            ring,
            slab,
            BooleanOperation::Intersection,
            MergeOptions::default(),
        )
        .unwrap()
        .result;
        assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
        let bore = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(exact_class(k, b.face(f).unwrap().surface.as_ref().unwrap(), 0.0).unwrap(),
                Some(Exact::Quadric(Implicit::Cone { radius, tan_angle, .. }))
                    if (radius - 1.0).abs() < 1e-10 && tan_angle.abs() < 1e-10)
            })
            .unwrap();
        (b, bore)
    }

    /// On the sphere, the new bore r(z) = 1 + t z meets z² + r(z)² = 9.
    /// The two meridian displacements from the old circles z = ±√8 are closed form.
    fn spherical_bore_reach(slope: f64) -> f64 {
        [-1.0, 1.0]
            .into_iter()
            .map(|sign| {
                let z = (-slope + sign * sqrt(8.0 + 9.0 * slope * slope)) / (1.0 + slope * slope);
                let dr = slope * z;
                let dz = z - sign * sqrt(8.0);
                sqrt(dr * dr + dz * dz)
            })
            .fold(0.0, f64::max)
    }

    fn drafted_bore(k: &Kernel) -> Surface {
        Surface::from(
            crate::primitive::api_primitives::create_cone_surface(
                k,
                Point3::new(0.0, 0.0, -4.0),
                0.8,
                1.2,
                8.0,
            )
            .unwrap(),
        )
    }

    /// Let B = 1 + t² and a = 1, R = 3. The cap intersections solve
    /// Bz² + 2at z + a² - R² = 0, with roots (-at ± √(R²B-a²))/B.
    /// Integrating the annular area π[R²-z²-(a+tz)²] between those roots gives
    /// V(t) = (4π/3)(R²B-a²)^(3/2)/B². Hence ΔV = V(t)-V(0).
    /// The cone stays inside x,y = ±2 at both cap intersections for these angles,
    /// so the slab clips the same exterior volume before and after; it cancels.
    /// The half slab has exactly half the change by reflection in y = 0.
    fn spherical_bored_slab_draft_volume(half: bool, degrees: f64) {
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::offset::draft::{draft_surface, Draft};
        use crate::topology::brep::{local_operation::local_operation_simple, p2};
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let (mut b, bore) = spherical_bored_slab(&mut k, half);
        let before = brep_volume_default(&k, &mut b, 1e-7).unwrap();
        let angle = degrees.to_radians();
        let draft = Draft::new(Point3::ZERO, Vec3::Z, Vec3::Z, angle).unwrap();
        let cone = draft_surface(&k, &b, bore, &draft).unwrap().unwrap();
        local_operation_simple(&mut k, &mut b, &[bore], vec![cone]).unwrap();
        assert!(p2::is_closed_manifold(&b).unwrap());
        assert!(p2::is_manifold_solid(&b).unwrap());
        let after = brep_volume_default(&k, &mut b, 1e-7).unwrap();
        let t = det::tan(angle);
        let big_b = 1.0 + t * t;
        let delta = 4.0 * core::f64::consts::PI / 3.0
            * (det::powf(9.0 * big_b - 1.0, 1.5) / (big_b * big_b) - det::powf(8.0_f64, 1.5));
        let expected = before + delta * if half { 0.5 } else { 1.0 };
        println!("spherical bore half={half}, angle={degrees}: before={before:.12}, after={after:.12}, expected={expected:.12}");
        // Absolute integration error is far below the smallest (1 degree) change.
        assert!(
            (after - expected).abs() < 1e-5,
            "half={half}, angle={degrees}: before={before}, after={after}, expected={expected}"
        );
    }

    #[test]
    fn a_full_spherical_bored_slab_drafts_one_degree_to_its_closed_form_volume() {
        spherical_bored_slab_draft_volume(false, 1.0);
    }

    #[test]
    fn a_full_spherical_bored_slab_drafts_five_degrees_to_its_closed_form_volume() {
        spherical_bored_slab_draft_volume(false, 5.0);
    }

    #[test]
    fn a_half_spherical_bored_slab_drafts_one_degree_to_its_closed_form_volume() {
        spherical_bored_slab_draft_volume(true, 1.0);
    }

    #[test]
    fn a_half_spherical_bored_slab_drafts_five_degrees_to_its_closed_form_volume() {
        spherical_bored_slab_draft_volume(true, 5.0);
    }

    /// A 1000 x 200 x 1 plate about the origin less a blind hole r 0.2, 0.4 deep, at
    /// (`x`, 0), its top face offset 0.4 (the stress corpus's S0475): the plate grows to
    /// 1.4 and the hole to 0.8 deep, `V = 1000 · 200 · 1.4 − π 0.2² 0.8`, with the faces,
    /// edges and vertices it had (the box's 6, 12 and 8, the hole's wall and floor, its
    /// two rims and seam and their two vertices). The reach of the top's rim is bounded
    /// from the rim's enclosures over pieces of it, a rational circle 0.2 across hundreds
    /// from the origin.
    fn plate_with_hole_offset(x: f64) {
        use crate::boolean::api_brep::boolean_difference;
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::offset::offset_faces::OffsetFacesExecutive;
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        use crate::surface::plane::Plane;
        let mut k = Kernel::default();
        let plate =
            create_box(&mut k, Point3::new(-500.0, -100.0, 0.0), 1000.0, 200.0, 1.0).unwrap();
        let hole = create_cylinder(&mut k, Point3::new(x, 0.0, 0.6), 0.2, 1.4).unwrap();
        let mut b = boolean_difference(&mut k, plate, hole).unwrap();
        let top: Vec<FaceId> = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| {
                let face = b.face(f).unwrap();
                let s = face.surface.as_ref().unwrap();
                s.is_kind_of(Plane::TYPE).unwrap()
                    && (s.evaluate_point(&k, face.uv_domain.mid()).unwrap().z - 1.0).abs() < 1e-9
            })
            .collect();
        assert_eq!(top.len(), 1);
        let mut ex = OffsetFacesExecutive::new();
        let made = ex.offset_faces(&mut k, &mut b, &top, 0.4);
        assert!(made.is_ok(), "x {x}: {made:?}");
        assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
        assert_eq!(bp1::faces(&b, None).unwrap().len(), 8, "x {x}");
        assert_eq!(b.edges().ids().count(), 15, "x {x}");
        assert_eq!(bp1::vertices(&b, None).unwrap().len(), 10, "x {x}");
        let volume = brep_volume_default(&k, &mut b, 1e-7).unwrap();
        let expected = 1000.0 * 200.0 * 1.4 - core::f64::consts::PI * 0.04 * 0.8;
        assert!(
            (volume - expected).abs() < 1e-6,
            "x {x}: {volume} against {expected}"
        );
    }

    #[test]
    fn a_plate_top_offset_beside_a_small_hole_far_from_the_origin_moves() {
        for x in [-200.0, -300.0, -490.0] {
            plate_with_hole_offset(x);
        }
    }

    /// A half torus, R 30 and r 8 about z less everything below z = 0 (the stress corpus's
    /// S1499, #21474), its flat face and its torus face.
    fn half_torus(k: &mut Kernel) -> (Brep, FaceId, FaceId) {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::{create_box, create_torus};
        use crate::surface::plane::Plane;
        let torus = create_torus(k, Point3::ZERO, 30.0, 8.0).unwrap();
        let below = create_box(k, Point3::new(-40.0, -40.0, -9.0), 80.0, 80.0, 9.0).unwrap();
        let b = boolean_difference(k, torus, below).unwrap();
        let faces = bp1::faces(&b, None).unwrap();
        assert_eq!(faces.len(), 2);
        let is_flat = |f: FaceId| {
            let s = b.face(f).unwrap().surface.as_ref().unwrap();
            s.is_kind_of(Plane::TYPE).unwrap()
        };
        let flat = faces.iter().copied().find(|&f| is_flat(f)).unwrap();
        let ring = faces.iter().copied().find(|&f| !is_flat(f)).unwrap();
        (b, flat, ring)
    }

    /// [`half_torus`]'s flat face moved `d` along its outward normal (down) by the offset.
    fn half_torus_flat_face_offset(k: &mut Kernel, d: f64) -> Result<Brep> {
        use crate::offset::offset_faces::OffsetFacesExecutive;
        let (mut b, flat, _) = half_torus(k);
        OffsetFacesExecutive::new().offset_faces(k, &mut b, &[flat], d)?;
        Ok(b)
    }

    /// [`half_torus`]'s flat face moved to z = −d: the torus goes on past the cut, and the
    /// moved plane meets it in each meridian where the tube's circle about ρ = 30 does,
    /// ρ = 30 ± √(64 − d²), on the side of the tube each rim is on. Both faces' reach is the
    /// chord from the rim, `√((8 − √(64 − d²))² + d²)`, the same at the inner and outer rim
    /// and all round them. Each moved d (the rims' distance from the moved plane).
    #[test]
    fn a_half_toruss_flat_face_moved_is_reached_where_the_torus_meets_it() {
        use crate::surface::plane::Plane;
        let mut k = Kernel::default();
        let (b, flat, ring) = half_torus(&mut k);
        for d in [0.2, 3.2, 7.5] {
            let down = Surface::from(Plane::from_normal(Point3::new(0.0, 0.0, -d), Vec3::Z));
            let moved = [(flat, &down)];
            let chord = (det::powi(8.0 - (64.0 - d * d).sqrt(), 2) + d * d).sqrt();
            for f in [flat, ring] {
                let found = reach_of(&k, &b, f, &moved);
                // certified by a sign change a little past the meeting: above the chord, and
                // within 10⁻³ of it (the piece caps stop the halving there)
                let near = found.reach >= chord - 1e-9 && found.reach <= chord * (1.0 + 1e-3);
                assert!(near, "d {d}, {f:?}: {found:?}, chord {chord}");
                assert!(bounds(&b, found.shift, d), "d {d}, {f:?}: {found:?}");
            }
        }
    }

    /// Moved 9 down, past the tube's bottom at z = −8, the flat face meets the torus nowhere:
    /// refused, naming the 8 it could move.
    #[test]
    fn a_half_toruss_flat_face_moved_past_the_tube_names_its_room() {
        let mut k = Kernel::default();
        let e = half_torus_flat_face_offset(&mut k, 9.0).unwrap_err();
        match e.failure().map(|f| &f.reason) {
            Some(crate::error::Reason::Offset(OffsetFailure::PastSide { largest, .. })) => {
                assert!((largest - 8.0).abs() < 1e-9, "{largest}");
            }
            other => panic!("{other:?}: {e:?}"),
        }
    }

    /// #22804: moving [`half_torus`]'s flat face outward (up to nearly the tube's full
    /// radius) or inward builds a 2-face manifold solid at the exact Pappus volume.
    #[test]
    fn a_half_toruss_flat_face_moves_outward_and_inward_to_the_cut_volume() {
        use crate::mass::integrator::properties::brep_volume_default;
        let (major, minor) = (30.0_f64, 8.0_f64);
        let pi = core::f64::consts::PI;
        for d in [0.2, 3.2, 7.5, -2.0] {
            let mut k = Kernel::default();
            let mut b =
                half_torus_flat_face_offset(&mut k, d).unwrap_or_else(|e| panic!("d {d}: {e:?}"));
            assert!(
                crate::topology::brep::p2::is_manifold_solid(&b).unwrap(),
                "d {d}"
            );
            assert_eq!(bp1::faces(&b, None).unwrap().len(), 2, "d {d}");
            let volume = brep_volume_default(&k, &mut b, 1e-7).unwrap();
            let expected = pi * pi * major * minor * minor
                + 2.0
                    * pi
                    * major
                    * (d * (minor * minor - d * d).sqrt() + minor * minor * det::asin(d / minor));
            assert!(
                (volume - expected).abs() < 1e-4,
                "d {d}: {volume} against {expected}"
            );
        }
    }

    /// [`half_torus`]'s torus face given the coaxial torus of minor radius `8 + d` (its
    /// offset by `d`) beside the flat face, which stays at z = 0 and cuts the tube square:
    /// the new tube meets the plane `|d|` from each rim, in the plane, and each rim is `|d|`
    /// from the new torus (it read "no certified bound": a moved torus had none).
    #[test]
    fn a_half_toruss_ring_face_moved_is_reached_where_its_tube_meets_the_flat_face() {
        use crate::primitive::api_primitives::create_torus_surface;
        let mut k = Kernel::default();
        let (b, flat, ring) = half_torus(&mut k);
        for d in [0.5_f64, 2.0, -0.5, -3.0] {
            let tube = create_torus_surface(&k, Point3::ZERO, 30.0, 8.0 + d).unwrap();
            let tube = Surface::from(tube);
            let moved = [(ring, &tube)];
            let by = d.abs();
            for f in [flat, ring] {
                let found = reach_of(&k, &b, f, &moved);
                // certified, so above; within the part the halving stops at
                assert!(within(found.reach, by), "d {d}, {f:?}: {found:?}");
                assert!(within(found.shift, by), "d {d}, {f:?}: {found:?}");
            }
        }
    }

    /// `x` is an upper bound of `want` within a sixteenth of it ([`Slack::Part`]).
    fn within(x: f64, want: f64) -> bool {
        x >= want - 1e-9 && x <= want * 1.0625
    }

    /// A torus that is not a ring (its tube passes its axis) has no distance bound here:
    /// moved, it stays refused.
    #[test]
    fn a_moved_torus_that_is_no_ring_stays_uncertified() {
        let ring = |major: f64, minor: f64| Implicit::Torus {
            centre: Point3::ZERO,
            axis: Vec3::Z,
            major,
            minor,
        };
        let at = Dv::constant(Vec3::new(38.5, 0.0, 0.0));
        let gap = torus_distance(&ring(30.0, 8.0), at).unwrap();
        assert!(gap.v.lo <= 0.5 && 0.5 <= gap.v.hi && gap.v.hi - gap.v.lo < 1e-12);
        let inside = torus_distance(&ring(30.0, 8.0), Dv::constant(Vec3::new(0.0, 25.0, 3.0)));
        let depth = 8.0 - 34.0_f64.sqrt();
        let inside = inside.unwrap().v;
        assert!(inside.lo <= -depth && -depth <= inside.hi && inside.hi - inside.lo < 1e-12);
        assert!(torus_distance(&ring(8.0, 8.0), at).is_none());
        assert!(torus_distance(&ring(8.0, 30.0), at).is_none());
        assert!(torus_distance(&ring(30.0, 0.0), at).is_none());
        assert!(torus_distance(&ring(f64::NAN, 8.0), at).is_none());
        // an axis whose stored length is a rounding off 1: the ring about its direction, and
        // the equation's surface within a rounding of it
        let third = 1.0 / 3.0_f64.sqrt();
        let tipped = Implicit::Torus {
            centre: Point3::ZERO,
            axis: Vec3::new(third, third, third),
            major: 30.0,
            minor: 8.0,
        };
        let slack = torus_axis_slack(Vec3::new(third, third, third), 30.0, 8.0).unwrap();
        assert!((0.0..1e-13).contains(&slack), "{slack}");
        assert!(torus_axis_slack(Vec3::Z, 30.0, 8.0).is_some_and(|s| s <= 0.0));
        // a point 39 from the centre square to the axis is 1 outside the tube
        let out = Vec3::new(1.0, -1.0, 0.0) * (39.0 / 2.0_f64.sqrt());
        let gap = torus_distance(&tipped, Dv::constant(out)).unwrap().v;
        assert!(
            gap.lo <= 1.0 && 1.0 <= gap.hi && gap.hi - gap.lo < 1e-11,
            "{gap:?}"
        );
        // an axis far from unit length, or a tube nearly closing the hole, has no slack bound
        assert!(torus_axis_slack(Vec3::new(0.0, 0.0, 2.0), 30.0, 8.0).is_none());
        assert!(torus_axis_slack(Vec3::new(third, third, third), 8.0, 8.0 - 1e-12).is_none());
        // on the axis nothing is known: no finite bound
        let on_axis = quadric_gap(&ring(30.0, 8.0), Dv::constant(Vec3::new(0.0, 0.0, 1.0)));
        assert!(!on_axis.hi.is_finite());
        assert!(point_distance(Vec3::new(0.0, 0.0, 1.0), &Exact::Torus(ring(30.0, 8.0))).is_none());
    }

    /// The distance from a cylinder is bounded on its equation with the axis as stored. On an
    /// axis 1e-6 too long the surface is √(25 + δ h²) from the axis at the height h, 0.196
    /// outside its radius 5 at h = 1000; on a unit axis the bound is the plain distance.
    #[test]
    fn a_cylinders_distance_is_bounded_on_its_axis_as_stored() {
        let still = V3 {
            x: Ivl::from(0.0),
            y: Ivl::from(0.0),
            z: Ivl::from(0.0),
        };
        let at = Dv::of(
            V3 {
                x: Ivl::from(10.0),
                y: Ivl::from(0.0),
                z: Ivl::from(1000.0),
            },
            still,
        );
        let gap = |length: f64| {
            let axis = Vec3::new(0.0, 0.0, length);
            let pin = Implicit::Cone {
                origin: Point3::ZERO,
                axis,
                radius: 5.0,
                tan_angle: 0.0,
            };
            surface_gap(&Exact::Quadric(pin), at)
        };
        assert!(within(gap(1.0), 5.0));
        let length = 1.0 + 1e-6;
        let delta = length * length - 1.0;
        let nearest = 10.0 - f64::sqrt(25.0 + delta * 1e6);
        assert!(nearest < 4.81);
        let found = gap(length);
        assert!(found < nearest && found > nearest - 0.3, "{found}");
    }

    /// (solidcraft#32412) A ring `(8, 2.5)` flat about the origin is proved clear of a wall 6
    /// from its centre circle, of a pin and a ball 7 and 9.8 from it, and of a second ring's
    /// tube 3.1 from it; not of any of them 2.4 from the circle (inside the tube), nor of a
    /// cone, whose distance is not bounded here, nor where it is no ring.
    #[test]
    fn a_moved_ring_is_proved_clear_of_the_faces_that_are_not_its_neighbours() {
        let k = Kernel::default();
        let ring = Implicit::Torus {
            centre: Point3::ZERO,
            axis: Vec3::Z,
            major: 8.0,
            minor: 2.5,
        };
        let wall = |y: f64| {
            Exact::Plane(Tangent {
                point: Vec3::new(0.0, y, 0.0),
                normal: Vec3::Y,
                raw: Vec3::new(0.0, 3.0, 0.0),
            })
        };
        let pin = |radius: f64, tan_angle: f64| {
            Exact::Quadric(Implicit::Cone {
                origin: Point3::new(20.0, 0.0, -5.0),
                axis: Vec3::Z,
                radius,
                tan_angle,
            })
        };
        let ball = |radius: f64| {
            Exact::Quadric(Implicit::Sphere {
                centre: Point3::new(0.0, 0.0, 10.0),
                radius,
            })
        };
        let other = |minor: f64| {
            Exact::Torus(Implicit::Torus {
                centre: Point3::new(22.0, 0.0, 1.0),
                axis: Vec3::Z,
                major: 10.0,
                minor,
            })
        };
        let clear = |c: &[Exact]| ring_clear_of(&k, &ring, c, 1e-6).unwrap();
        assert!(clear(&[]));
        assert!(clear(&[
            wall(14.0),
            wall(-14.0),
            pin(5.0, 0.0),
            ball(3.0),
            other(1.0)
        ]));
        // 2.4 from the centre circle: within the tube
        assert!(!clear(&[wall(14.0), wall(10.4)]));
        assert!(!clear(&[pin(9.6, 0.0)]));
        assert!(!clear(&[ball(164.0_f64.sqrt() - 2.4)]));
        // the second ring's centre circle passes (12, 0, 1), √17 from (8, 0, 0): its tube 2.4,
        // then 2.6 from the first's centre circle
        assert!(!clear(&[other(17.0_f64.sqrt() - 2.4)]));
        assert!(clear(&[other(17.0_f64.sqrt() - 2.6)]));
        // a plane through the ring, a cone, and a torus that is no ring
        let tilted = Exact::Plane(Tangent {
            point: Vec3::new(0.0, 0.0, 0.5),
            normal: Vec3::new(0.6, 0.0, 0.8),
            raw: Vec3::new(0.6, 0.0, 0.8),
        });
        assert!(!clear(&[tilted]));
        assert!(!clear(&[pin(5.0, 0.1)]));
        let lemon = Implicit::Torus {
            centre: Point3::ZERO,
            axis: Vec3::Z,
            major: 2.0,
            minor: 2.5,
        };
        assert!(!ring_clear_of(&k, &lemon, &[wall(14.0)], 1e-6).unwrap());
    }

    /// The half torus's ring face offset by `d` builds the half torus of tube radius `8 + d`,
    /// `π² R (8 + d)²` (Pappus), on its flat face as it stands.
    #[test]
    fn a_half_toruss_ring_face_offsets_to_the_half_torus_of_its_new_tube() {
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::offset::offset_faces::OffsetFacesExecutive;
        let pi = core::f64::consts::PI;
        for d in [0.5_f64, 2.0, -0.5, -3.0] {
            let mut k = Kernel::default();
            let (mut b, _, ring) = half_torus(&mut k);
            OffsetFacesExecutive::new()
                .offset_faces(&mut k, &mut b, &[ring], d)
                .unwrap_or_else(|e| panic!("d {d}: {e:?}"));
            assert!(
                crate::topology::brep::p2::is_manifold_solid(&b).unwrap(),
                "d {d}"
            );
            assert_eq!(bp1::faces(&b, None).unwrap().len(), 2, "d {d}");
            let volume = brep_volume_default(&k, &mut b, 1e-7).unwrap();
            let expected = pi * pi * 30.0 * (8.0 + d) * (8.0 + d);
            assert!(
                (volume - expected).abs() < 1e-4,
                "d {d}: {volume} against {expected}"
            );
        }
    }

    /// A cylinder r 10 from z = −10 to 10 with a ring R 10, r 3 about its middle: the tube's
    /// outer half stands out of the wall, which it meets square at z = ±3. Its torus faces
    /// (the tube's face in pieces along its seams) and the two wall faces beside them.
    fn ringed_cylinder(k: &mut Kernel) -> (Brep, Vec<FaceId>, Vec<FaceId>) {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_primitives::{create_cylinder, create_torus};
        use crate::surface::plane::Plane;
        use crate::surface::torus::Torus;
        let cylinder = create_cylinder(k, Point3::new(0.0, 0.0, -10.0), 10.0, 20.0).unwrap();
        let torus = create_torus(k, Point3::ZERO, 10.0, 3.0).unwrap();
        let b = boolean_union(k, cylinder, torus).unwrap();
        let faces = bp1::faces(&b, None).unwrap();
        let is = |f: FaceId, kind: i64| {
            let s = b.face(f).unwrap().surface.as_ref().unwrap();
            s.is_kind_of(kind).unwrap()
        };
        let ring: Vec<FaceId> = faces
            .iter()
            .copied()
            .filter(|&f| is(f, Torus::TYPE))
            .collect();
        let walls: Vec<FaceId> = faces
            .iter()
            .copied()
            .filter(|&f| !is(f, Torus::TYPE) && !is(f, Plane::TYPE))
            .collect();
        assert!(!ring.is_empty());
        assert_eq!(walls.len(), 2);
        (b, ring, walls)
    }

    /// [`ringed_cylinder`]'s ring given the coaxial torus of tube radius `3 + d`: in each
    /// meridian the new tube meets the wall at z = ±(3 + d), `|d|` along the wall from the
    /// old rim, and the rim is `|d|` from the new torus. Proved for the torus and the cylinder
    /// as for two quadrics (it read "no certified bound"); the ring's pieces, one torus in
    /// several faces, meet each other where they stand.
    #[test]
    fn a_ring_on_a_cylinder_moved_is_reached_where_its_tube_meets_the_wall() {
        use crate::primitive::api_primitives::create_torus_surface;
        let mut k = Kernel::default();
        let (b, ring, walls) = ringed_cylinder(&mut k);
        for d in [0.5_f64, 1.5, -0.5, -1.5] {
            let tube = create_torus_surface(&k, Point3::ZERO, 10.0, 3.0 + d).unwrap();
            let tube = Surface::from(tube);
            let moved: Vec<(FaceId, &Surface)> = ring.iter().map(|&f| (f, &tube)).collect();
            let by = d.abs();
            for &f in ring.iter().chain(&walls) {
                let found = reach_of(&k, &b, f, &moved);
                assert!(within(found.reach, by), "d {d}, {f:?}: {found:?}");
                assert!(within(found.shift, by), "d {d}, {f:?}: {found:?}");
            }
        }
    }

    /// [`ringed_cylinder`]'s ring offset by `d` builds the cylinder with the outer half of
    /// the tube of radius `t = 3 + d`: `π 10² 20 + π² 10 t² + 4π t³ / 3` (Pappus on the half
    /// disk, its centroid `4t / 3π` out from the wall).
    #[test]
    fn a_ring_on_a_cylinder_offsets_to_the_ring_of_its_new_tube() {
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::offset::offset_faces::OffsetFacesExecutive;
        let pi = core::f64::consts::PI;
        for d in [0.5_f64, 1.5, -0.5, -1.5] {
            let mut k = Kernel::default();
            let (mut b, ring, _) = ringed_cylinder(&mut k);
            let faces = bp1::faces(&b, None).unwrap().len();
            OffsetFacesExecutive::new()
                .offset_faces(&mut k, &mut b, &ring, d)
                .unwrap_or_else(|e| panic!("d {d}: {e:?}"));
            assert!(
                crate::topology::brep::p2::is_manifold_solid(&b).unwrap(),
                "d {d}"
            );
            assert_eq!(bp1::faces(&b, None).unwrap().len(), faces, "d {d}");
            let volume = brep_volume_default(&k, &mut b, 1e-7).unwrap();
            let t = 3.0 + d;
            let expected = pi * 100.0 * 20.0 + pi * pi * 10.0 * t * t + 4.0 * pi * t * t * t / 3.0;
            assert!(
                (volume - expected).abs() < 1e-4,
                "d {d}: {volume} against {expected}"
            );
        }
    }

    /// The torus's equation encloses the rounding of its radii's products. At the centre it is
    /// `(R² − r²)²`; with `R` the double above `r` = 0.3, `R² − r² = (R − r)(R + r)` and
    /// `R − r` is exact, while `R * R - r * r` in plain arithmetic is off by a sixth of it.
    #[test]
    fn a_toruss_equation_encloses_the_rounding_of_its_radii() {
        let (major, minor) = (0.1 + 0.2, 0.3);
        let torus = Implicit::Torus {
            centre: Vec3::ZERO,
            axis: Vec3::Z,
            major,
            minor,
        };
        let (f, _) = quadric::value_and_gradient(&torus, [Ivl::from(0.0); 3]).unwrap();
        let root = Ivl::from(major - minor) * (Ivl::from(major) + Ivl::from(minor));
        let want = root * root;
        assert!(f.lo <= want.lo && want.hi <= f.hi, "{f:?} against {want:?}");
    }

    /// A ring's rim on the wall beside it is as far from the moved tube all along it, so
    /// halving its bound on to the tolerance ran every piece down to [`MAX_INTERVALS`], each
    /// a certificate on the torus's quartic. To within a part of the reach
    /// ([`Slack::Part`]) it is bounded in far fewer pieces, still above the meeting (0.5
    /// along the wall for the tube grown by 0.5); and it is recorded, so the rim's other
    /// face evaluates no piece.
    #[test]
    fn a_rings_rim_on_a_wall_is_bounded_in_few_pieces_and_once() {
        use crate::primitive::api_primitives::create_torus_surface;
        let mut k = Kernel::default();
        let (b, ring, walls) = ringed_cylinder(&mut k);
        let tol = b.tolerance();
        let tube = Surface::from(create_torus_surface(&k, Point3::ZERO, 10.0, 3.5).unwrap());
        let Some(Exact::Torus(torus)) = exact_class(&k, &tube, tol).unwrap() else {
            panic!("a torus");
        };
        let wall = walls[0];
        let side = b.face(wall).unwrap().surface.as_ref().unwrap();
        let Some(Exact::Quadric(cylinder)) = exact_class(&k, side, tol).unwrap() else {
            panic!("a cylinder");
        };
        let rim = crate::topology::face::p4::edges(&b, wall, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                edge::edgeuses(&b, e, None, None)
                    .unwrap()
                    .into_iter()
                    .any(|u| eu::face(&b, u).unwrap().is_some_and(|f| ring.contains(&f)))
            })
            .unwrap();
        let calls = std::cell::Cell::new(0_usize);
        let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
            calls.set(calls.get() + 1);
            quadric_pair_piece(&k, over, mid, dt, &cylinder, &torus)
        };
        let pair = EdgeQuantity::Meeting(Some(wall), Some(wall));
        let mut surfaces = exact_bits(&Exact::Quadric(cylinder)).unwrap();
        surfaces.extend(exact_bits(&Exact::Torus(torus)).unwrap());
        let ask = |slack: Slack, held: &mut EdgeBounds| {
            let before = calls.get();
            let (reach, apart, _) = edge_interval_maximum_to(
                &Kernel::default(),
                &b,
                rim,
                &piece,
                tol,
                slack,
                held,
                pair,
                Some(&surfaces),
            )
            .unwrap()
            .unwrap();
            assert!(!apart);
            (reach, calls.get() - before)
        };
        let mut held = EdgeBounds::default();
        let (reach, pieces) = ask(Slack::Part, &mut held);
        assert!(within(reach, 0.5), "{reach}");
        assert!(pieces < 512, "{pieces} pieces");
        let (again, none) = ask(Slack::Part, &mut held);
        assert_eq!((again.to_bits(), none), (reach.to_bits(), 0));
        // on to the tolerance, the same rim takes many times the pieces for a bound no
        // extension needs
        let (tight, many) = ask(Slack::Tolerance, &mut EdgeBounds::default());
        assert!(tight <= reach && tight >= 0.5 - 1e-9, "{tight}");
        assert!(many > 8 * pieces, "{many} against {pieces}");
    }

    /// A wall moved beside a kept net, their edge as far from their meeting all along it (a
    /// spring's wall beside its flank; here a rim beside the ring's tube as its bare net),
    /// is bounded to within a part of the reach ([`Slack::Part`]), from either face, not
    /// halved on to the tolerance ([`MAX_INTERVALS`] pieces). The wall grown by 0.5 meets
    /// the tube of radius 3 at `√(3² - 0.5²)` over its middle, `3 - √8.75` along the axis and
    /// 0.5 across it from the rim.
    #[test]
    fn a_wall_moved_beside_a_net_is_bounded_to_a_part_of_the_reach() {
        let mut k = Kernel::default();
        let (b, ring, walls) = ringed_cylinder(&mut k);
        let nets: Vec<(FaceId, Surface)> = ring.iter().map(|&f| (f, bare_net(&k, &b, f))).collect();
        let kept: Vec<(FaceId, &Surface)> = nets.iter().map(|(f, s)| (*f, s)).collect();
        let grown = Surface::from(
            crate::primitive::api_primitives::create_cylinder_surface(
                &k,
                Point3::new(0.0, 0.0, -12.0),
                10.5,
                24.0,
            )
            .unwrap(),
        );
        let moved: Vec<(FaceId, &Surface)> = walls.iter().map(|&f| (f, &grown)).collect();
        let along = 3.0 - 8.75_f64.sqrt();
        let want = (0.25 + along * along).sqrt();
        for f in [walls[0], ring[0]] {
            let mut held = EdgeBounds::default();
            let fu = faceuse_of(&b, f);
            let found = local_extension_reach(&k, &b, fu, &moved, &kept, 1e-3, &mut held)
                .unwrap()
                .unwrap();
            assert!(found.reach >= want - 1e-9, "{found:?} against {want}");
            assert!(within(found.reach, want), "{found:?} against {want}");
            let slacks: Vec<_> = held
                .held
                .iter()
                .filter(|((_, of), _)| matches!(of, EdgeQuantity::Meeting(..)))
                .map(|(_, bound)| bound.on.last().copied())
                .collect();
            assert!(slacks.contains(&Some(2)), "{slacks:?}");
        }
    }

    /// A ball on a block with no ring beside it moves without a proof of any face it does not
    /// touch: of the block's six faces only the top, which its foot is on, is read.
    #[test]
    fn a_moved_ball_with_no_ring_beside_it_reads_no_face_but_its_neighbours() {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_primitives::{create_box, create_sphere};
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-20.0, -20.0, -10.0), 40.0, 40.0, 10.0).unwrap();
        let ball = create_sphere(&mut k, Point3::ZERO, 6.0).unwrap();
        let b = boolean_union(&mut k, block, ball).unwrap();
        let tol = b.tolerance();
        let surface = |f: FaceId| b.face(f).unwrap().surface.as_ref().unwrap();
        let is_ball = |f: &FaceId| {
            matches!(
                exact_class(&k, surface(*f), tol).unwrap(),
                Some(Exact::Quadric(Implicit::Sphere { .. }))
            )
        };
        let all = bp1::faces(&b, None).unwrap();
        let caps: Vec<FaceId> = all.iter().copied().filter(is_ball).collect();
        assert_eq!((all.len() - caps.len(), caps.is_empty()), (6, false));
        let new = Exact::Quadric(Implicit::Sphere {
            centre: Point3::ZERO,
            radius: 6.5,
        });
        for &own in &caps {
            let read = std::cell::RefCell::new(Vec::new());
            let class = |g: FaceId| {
                read.borrow_mut().push(g);
                if caps.contains(&g) {
                    return Ok(Some(new.clone()));
                }
                exact_class(&k, surface(g), tol)
            };
            assert!(moved_face_clear_by(&k, &b, own, &new, &class, tol).unwrap());
            let flat = |g: &&FaceId| !caps.contains(g);
            assert_eq!(read.borrow().iter().filter(flat).count(), 1);
        }
    }

    /// A ring R 30, r 8 about z through the origin joined to the block x ≤ 0, z ≤ 0, whose
    /// top and side hold the ring's centre: three quarters of the tube stand out, and the top,
    /// the side and the ring meet on the block's edge at (0, ±22, 0) and (0, ±38, 0). Its
    /// ring faces, its top faces (inside and outside the ring) and its side.
    fn ring_through_an_edge(k: &mut Kernel) -> (Brep, Vec<FaceId>, Vec<FaceId>, FaceId) {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_primitives::{create_box, create_torus};
        let block = create_box(k, Point3::new(-50.0, -50.0, -20.0), 50.0, 100.0, 20.0).unwrap();
        let torus = create_torus(k, Point3::ZERO, 30.0, 8.0).unwrap();
        let b = boolean_union(k, block, torus).unwrap();
        let (mut rings, mut tops, mut sides) = (Vec::new(), Vec::new(), Vec::new());
        for f in bp1::faces(&b, None).unwrap() {
            let s = b.face(f).unwrap().surface.as_ref().unwrap();
            match exact_class(k, s, b.tolerance()).unwrap() {
                Some(Exact::Torus(_)) => rings.push(f),
                Some(Exact::Plane(t)) if t.point.z.abs() < 1e-9 && t.normal.z.abs() > 0.9 => {
                    tops.push(f);
                }
                Some(Exact::Plane(t)) if t.point.x.abs() < 1e-9 && t.normal.x.abs() > 0.9 => {
                    sides.push(f);
                }
                _ => {}
            }
        }
        assert_eq!((tops.len(), sides.len()), (2, 1));
        assert!(!rings.is_empty());
        (b, rings, tops, sides[0])
    }

    /// [`ring_through_an_edge`]'s ring given the coaxial torus of tube radius `8 + d`: the
    /// new tube meets the top `|d|` from each rim, the side `|d|` from each of its circles,
    /// and both at once `|d|` along the block's edge from each corner. A corner of two
    /// planes and a torus is proved as one of a plane, a torus and a quadric, the second
    /// plane in the quadric's place (it read "no certified bound").
    #[test]
    fn a_ring_through_a_blocks_edge_moved_is_reached_at_its_corners_on_two_planes() {
        use crate::primitive::api_primitives::create_torus_surface;
        let mut k = Kernel::default();
        let (b, rings, tops, side) = ring_through_an_edge(&mut k);
        for d in [0.5_f64, -0.5, 2.0] {
            let tube = create_torus_surface(&k, Point3::ZERO, 30.0, 8.0 + d).unwrap();
            let tube = Surface::from(tube);
            let moved: Vec<(FaceId, &Surface)> = rings.iter().map(|&f| (f, &tube)).collect();
            let by = d.abs();
            for &f in rings.iter().chain(&tops).chain([&side]) {
                let found = reach_of(&k, &b, f, &moved);
                assert!(within(found.reach, by), "d {d}, {f:?}: {found:?}");
                assert!(within(found.shift, by), "d {d}, {f:?}: {found:?}");
            }
        }
    }

    /// Three balls that overlap, r 10 about the origin, r 9 about (12, 0, 0) and r 8 about
    /// (6, 10, 0): each two meet in a circle about their centres' line, and all three at two
    /// corners. The first ball given the radius `10 + d`: its circle with each neighbour moves
    /// in every section through their centres' line from `(x, h)` to `(x', h')`,
    /// `x = (c² + r² − s²) / 2c` along the line and `h = √(r² − x²)` off it, and the corners
    /// move to where the three new spheres meet. Three quadrics no two of which are parallel
    /// had no bound at a vertex: proved by the two quadrics' certificate with the third's
    /// equation in the plane's place.
    #[test]
    fn a_corner_of_three_balls_is_reached_where_the_three_spheres_meet() {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_primitives::create_sphere;
        let mut k = Kernel::default();
        let first = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let second = create_sphere(&mut k, Point3::new(12.0, 0.0, 0.0), 9.0).unwrap();
        let third = create_sphere(&mut k, Point3::new(6.0, 10.0, 0.0), 8.0).unwrap();
        let b = boolean_union(&mut k, first, second).unwrap();
        let b = boolean_union(&mut k, b, third).unwrap();
        let on_first = |f: FaceId| {
            let s = b.face(f).unwrap().surface.as_ref().unwrap();
            matches!(
                exact_class(&k, s, b.tolerance()).unwrap(),
                Some(Exact::Quadric(Implicit::Sphere { centre, .. })) if centre.length() < 1e-9
            )
        };
        let faces = bp1::faces(&b, None).unwrap();
        let balls: Vec<FaceId> = faces.iter().copied().filter(|&f| on_first(f)).collect();
        assert!(!balls.is_empty());
        // the circle of spheres r and s, their centres c apart: along the line and off it
        let circle = |r: f64, s: f64, c: f64| {
            let x = (c * c + r * r - s * s) / (2.0 * c);
            (x, (r * r - x * x).sqrt())
        };
        // the corner above z = 0 of the three spheres, the first of radius r
        let corner = |r: f64| {
            let x = (r * r - 81.0 + 144.0) / 24.0;
            let y = (r * r - 64.0 + 136.0 - 12.0 * x) / 20.0;
            Vec3::new(x, y, (r * r - x * x - y * y).sqrt())
        };
        for d in [0.5_f64, -0.5] {
            let ball = create_sphere(&mut k, Point3::ZERO, 10.0 + d).unwrap();
            let whole = bp1::faces(&ball, None).unwrap()[0];
            let grown = ball.face(whole).unwrap().surface.clone().unwrap();
            let moved: Vec<(FaceId, &Surface)> = balls.iter().map(|&f| (f, &grown)).collect();
            let along = |s: f64, c: f64| {
                let ((x, h), (y, g)) = (circle(10.0, s, c), circle(10.0 + d, s, c));
                ((x - y) * (x - y) + (h - g) * (h - g)).sqrt()
            };
            let want = along(9.0, 12.0)
                .max(along(8.0, 136.0_f64.sqrt()))
                .max((corner(10.0 + d) - corner(10.0)).length());
            for &f in &balls {
                let found = reach_of(&k, &b, f, &moved);
                assert!(
                    within(found.reach, want),
                    "d {d}, {f:?}: {found:?} against {want}"
                );
                assert!(within(found.shift, d.abs()), "d {d}, {f:?}: {found:?}");
            }
        }
    }

    #[test]
    fn cancelling_a_quadric_solve_does_not_cache_an_uncertified_edge() {
        use crate::kernel::CancelToken;
        let mut k = Kernel::default();
        let (b, bore) = spherical_bored_slab(&mut k, false);
        let sphere = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    exact_class(&k, b.face(f).unwrap().surface.as_ref().unwrap(), 0.0).unwrap(),
                    Some(Exact::Quadric(Implicit::Sphere { .. }))
                )
            })
            .unwrap();
        let e = edge_between(&b, bore, sphere);
        let cone = exact_class(&k, &drafted_bore(&k), 0.0).unwrap().unwrap();
        let ball = exact_class(&k, b.face(sphere).unwrap().surface.as_ref().unwrap(), 0.0)
            .unwrap()
            .unwrap();
        let (Exact::Quadric(a), Exact::Quadric(c)) = (&cone, &ball) else {
            panic!("quadrics")
        };
        let mut surfaces = exact_bits(&cone).unwrap();
        surfaces.extend(exact_bits(&ball).unwrap());
        let of = EdgeQuantity::Meeting(Some(bore.min(sphere)), Some(bore.max(sphere)));
        let mut held = EdgeBounds::default();
        let calls = std::cell::Cell::new(0);
        let token = CancelToken::after_polls(2);
        k.set_cancel_token(token.clone());
        {
            let piece = |over, mid, dt| {
                calls.set(calls.get() + 1);
                quadric_pair_piece(&k, over, mid, dt, a, c)
            };
            let err = edge_interval_maximum(
                &Kernel::default(),
                &b,
                e,
                &piece,
                b.tolerance(),
                &mut held,
                of,
                Some(&surfaces),
            )
            .unwrap_err();
            assert!(matches!(err, SolidError::Cancelled { .. }), "{err:?}");
        }
        assert_eq!(token.polls(), Some(2)); // Newton entered, then cancelled mid-solve.
        assert_eq!(calls.get(), 1);
        assert_eq!(held.held(), 0);
        k.clear_cancel_token();
        let piece = |over, mid, dt| {
            calls.set(calls.get() + 1);
            quadric_pair_piece(&k, over, mid, dt, a, c)
        };
        let first = edge_interval_maximum(
            &Kernel::default(),
            &b,
            e,
            &piece,
            b.tolerance(),
            &mut held,
            of,
            Some(&surfaces),
        )
        .unwrap();
        assert!(first.is_some());
        assert!(calls.get() > 1, "cleared cancellation must solve afresh");
        let solved = calls.get();
        assert_eq!(
            edge_interval_maximum(
                &Kernel::default(),
                &b,
                e,
                &piece,
                b.tolerance(),
                &mut held,
                of,
                Some(&surfaces)
            )
            .unwrap(),
            first
        );
        assert_eq!(calls.get(), solved, "the successful solve is cached");
    }

    /// At the tangent equator of the old sphere/cylinder, replacing r = 3 by
    /// r(z) = 2.99 - 0.05z gives z = (0.299 ± √0.3296)/2.005.
    /// The negative root (~-0.137) is nearer the old edge than the positive (~0.435)
    /// but is on the sphere's continuation, outside its retained upper hemisphere.
    #[test]
    fn a_curved_tangent_crossing_refuses_an_uncertified_branch() {
        use crate::primitive::api_primitives as ap;
        use crate::topology::brep::local_operation::local_operation_simple;
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let sphere = ap::create_sphere(&mut k, Point3::ZERO, 3.0).unwrap();
        let cylinder = ap::create_cylinder(&mut k, Point3::new(0.0, 0.0, -3.0), 3.0, 3.0).unwrap();
        let mut b = crate::boolean::api_brep::boolean_union(&mut k, sphere, cylinder).unwrap();
        assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
        let side = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    exact_class(&k, b.face(f).unwrap().surface.as_ref().unwrap(), 0.0).unwrap(),
                    Some(Exact::Quadric(Implicit::Cone { .. }))
                )
            })
            .unwrap();
        // Draft the original cylinder so the replacement keeps its seam frame and UV
        // period. At z = -0.2 its radius stays 3, hence r(z) = 2.99 - 0.05z.
        let draft = crate::offset::draft::Draft::new(
            Point3::new(0.0, 0.0, -0.2),
            Vec3::Z,
            Vec3::Z,
            det::atan(0.05_f64),
        )
        .unwrap();
        let cone = crate::offset::draft::draft_surface(&k, &b, side, &draft)
            .unwrap()
            .unwrap();
        let err = local_operation_simple(&mut k, &mut b, &[side], vec![cone]).unwrap_err();
        assert_eq!(
            err.offset_failure(),
            Some(&OffsetFailure::TangentBranchUncertified),
            "{err:?}"
        );
    }

    #[test]
    fn a_drafted_bore_meets_spherical_ends_along_certified_curved_edges() {
        let mut k = Kernel::default();
        let (b, bore) = spherical_bored_slab(&mut k, false);
        let cone = drafted_bore(&k);
        let found = reach_of(&k, &b, bore, &[(bore, &cone)]);
        let expected = spherical_bore_reach(0.05);
        // The capped interval refinement may leave a conservative excess; the reach
        // must enclose the exact meeting, and remain below twice that displacement.
        assert!(found.reach >= expected - 1e-10, "{found:?}, {expected}");
        assert!(found.reach < 2.0 * expected, "{found:?}, {expected}");
        assert!(found.apart.is_empty());
        let spherical_edges: Vec<_> = crate::topology::face::p4::edges(&b, bore, None, false, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                edge::edgeuses(&b, e, None, None)
                    .unwrap()
                    .into_iter()
                    .any(|u| {
                        eu::face(&b, u).unwrap().is_some_and(|f| {
                            matches!(
                                exact_class(&k, b.face(f).unwrap().surface.as_ref().unwrap(), 0.0)
                                    .unwrap(),
                                Some(Exact::Quadric(Implicit::Sphere { .. }))
                            )
                        })
                    })
            })
            .collect();
        assert!(spherical_edges.len() >= 2);
        assert!(
            spherical_edges.iter().all(|e| found.crossing.contains(e)),
            "{found:?}"
        );
    }

    #[test]
    fn a_drafted_bore_meets_a_plane_and_sphere_at_certified_curved_corners() {
        let mut k = Kernel::default();
        let (b, bore) = spherical_bored_slab(&mut k, true);
        let cone = drafted_bore(&k);
        let expected = spherical_bore_reach(0.05);
        let mut saw_corner = false;
        for f in bp1::faces(&b, None).unwrap() {
            if let Some(Exact::Plane(plane)) =
                exact_class(&k, b.face(f).unwrap().surface.as_ref().unwrap(), 0.0).unwrap()
            {
                if plane.normal.y.abs() > 0.99 && plane.point.y.abs() < 1e-10 {
                    let found = reach_of(&k, &b, f, &[(bore, &cone)]);
                    assert!(bounds(&b, found.reach, expected), "{found:?}, {expected}");
                    saw_corner = true;
                }
            }
        }
        assert!(saw_corner);
    }

    #[test]
    fn a_bore_tangent_to_or_past_its_spherical_end_remains_uncertified() {
        let mut k = Kernel::default();
        for half in [false, true] {
            let (b, bore) = spherical_bored_slab(&mut k, half);
            for radius in [3.0, 3.1] {
                let tangent = Surface::from(
                    crate::primitive::api_primitives::create_cylinder_surface(
                        &k,
                        Point3::new(0.0, 0.0, -4.0),
                        radius,
                        8.0,
                    )
                    .unwrap(),
                );
                assert_eq!(
                    refusal(&k, &b, bore, &[(bore, &tangent)], &[]),
                    Some(OffsetFailure::ReachUncertified { face: bore })
                );
                if half {
                    let side = bp1::faces(&b, None).unwrap().into_iter().find(|&f| {
                        matches!(exact_class(&k, b.face(f).unwrap().surface.as_ref().unwrap(), 0.0).unwrap(),
                            Some(Exact::Plane(plane)) if plane.normal.y.abs() > 0.99 && plane.point.y.abs() < 1e-10)
                    }).unwrap();
                    assert_eq!(
                        refusal(&k, &b, side, &[(bore, &tangent)], &[]),
                        Some(OffsetFailure::ReachUncertified { face: side })
                    );
                }
            }
        }
    }

    #[test]
    fn a_quadric_meeting_on_the_wrong_cone_nappe_is_not_certified() {
        let k = Kernel::default();
        let cone = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: -1.0,
            tan_angle: 0.0,
        };
        let sphere = Implicit::Sphere {
            centre: Vec3::ZERO,
            radius: 3.0,
        };
        let section = quadric::Section::corner(Vec3::new(1.0, 0.0, sqrt(8.0)), Vec3::ZERO, Vec3::Y);
        assert!(
            quadric::meet(&k, &cone, &sphere, section, section, Ivl::from(0.0))
                .unwrap()
                .is_none()
        );
    }

    /// Two rounds of radius 5 touching along x = 5, y = 0, the second moved 1 nearer: they cross
    /// on y = ±√(25 − 4.5²), one ruling on each side of the old edge. With the moved one's axis a
    /// rounding off the other's their radical plane is skewed
    /// ([`quadric::Radical::is_skewed`]): it holds the meeting only with an allowance, and the
    /// section at one point does not decide for the whole edge, so nothing is claimed.
    #[test]
    fn rounds_on_axes_a_rounding_apart_are_not_proved_to_cross_apart() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let round = |x: f64, tilt: f64| {
            let frame = Axis2Placement::from_stored(
                Vec3::new(x, 0.0, 0.0),
                Vec3::X,
                Vec3::new(0.0, 1.0, tilt),
            );
            Surface::from(Cone::create_canonical_cylinder(&k, &frame, 5.0).unwrap())
        };
        let (kept, old) = (round(0.0, 0.0), round(10.0, 0.0));
        let apart = |moved: &Surface| {
            let at = Vec3::new(5.0, 0.0, 1.0);
            cylinders_cross_apart(&k, [&kept, &old], [&kept, moved], at, Vec3::Y, 1e-5).unwrap()
        };
        assert!(apart(&round(9.0, 0.0)));
        let skewed = round(9.0, 4.4e-16);
        let class = |s: &Surface| match exact_class(&k, s, 1e-5).unwrap() {
            Some(Exact::Quadric(q)) => q,
            _ => panic!("no cylinder"),
        };
        let radical = quadric::Radical::of(&class(&kept), &class(&skewed)).unwrap();
        assert!(radical.is_skewed());
        assert!(!apart(&skewed));
    }

    /// Two cylinders of radius 2 on Z about (∓1, 0, 0), the second's axis a rounding off Z
    /// (radical plane x = 0, skewed: [`quadric::Radical::is_skewed`]), and a plane x + z = z0
    /// at 45° to it: they meet on x = 0, z = z0, y = ±√3, the corner's own point. Near the
    /// cylinders' origins (z0 = 0) the allowance is of the size of the rounding and the meeting
    /// is kept. 1e7 along the axes the same corner's allowance spreads the plane by about 0.01,
    /// past the reach (twice the bare bound and the tolerance), and the meeting is declined, as
    /// [`corner_with_cylinders`] keeps a bound only within it. An allowance of zero would keep
    /// both.
    #[test]
    fn a_skewed_radical_plane_is_kept_near_and_declined_where_its_allowance_passes_the_reach() {
        let cylinder = |x: f64, axis: Vec3| Implicit::Cone {
            origin: Vec3::new(x, 0.0, 0.0),
            axis,
            radius: 2.0,
            tan_angle: 0.0,
        };
        let left = cylinder(-1.0, Vec3::Z);
        let right = cylinder(1.0, Vec3::new(0.0, 4.4e-16, 1.0));
        let radical = quadric::Radical::of(&left, &right).unwrap();
        assert!(radical.is_skewed());
        let tolerance = 1e-6;
        let corner = |z0: f64| {
            let raw = Vec3::new(1.0, 0.0, 1.0);
            let plane = Tangent {
                point: Vec3::new(0.0, 0.0, z0),
                normal: raw.unitize().unwrap(),
                raw,
            };
            let p = Vec3::new(0.0, sqrt(3.0), z0);
            let half = radical.allowance(Dv::constant(p), tolerance).unwrap();
            (
                corner_with_cylinders(p, plane, &radical, &left, tolerance),
                half,
            )
        };
        let (near, half) = corner(0.0);
        assert!(half < 1e-12, "near: allowance {half}");
        match near {
            CornerMeeting::Within(r) => assert!(r < tolerance, "near: {r}"),
            other => panic!("near: {other:?}"),
        }
        let (far, half) = corner(1e7);
        assert!(half > 1e-3, "far: allowance {half}");
        assert_eq!(far, CornerMeeting::Uncertified, "far");
    }

    /// (solidcraft#29697) A hole r 2.4 whose wall stops 1e-5 short of a part's side r 20, about
    /// axes a rounding apart, and the raised top z = 76, from the rims' shared vertex: the
    /// top's line on the radical plane, at `(x² + 20² − 2.4²) / 2x` from the part's axis,
    /// passes the hole's wall by 1.14e-5, so within a ball about the vertex that holds the
    /// part many times over (it is 78 across) the three share no point. Not where the walls
    /// touch, nor 1e7 along the axes, where the rounding is worth more than the gap; and a
    /// plane on one axis exactly has its answer from [`corner_with_cylinders`]. The same for a
    /// cone and a cylinder about lines a rounding apart, met on z = 0, and a plane 2 clear of
    /// the cylinder.
    #[test]
    fn walls_a_rounding_off_parallel_that_miss_a_corner_miss_it_within_a_ball() {
        let quadric = |x: f64, axis: Vec3, radius: f64, tan_angle: f64| Implicit::Cone {
            origin: Vec3::new(x, 0.0, 0.0),
            axis,
            radius,
            tan_angle,
        };
        let flat = |point: Vec3, raw: Vec3| Tangent {
            point,
            normal: raw,
            raw,
        };
        let tolerance = 1e-5;
        let below_one = Vec3::new(0.0, 0.0, 1.0 - 0.5 * f64::EPSILON);
        let tilted = Vec3::new(4.4e-16, 0.0, 1.0);
        let missed = |x: f64, axis: Vec3, z: f64| {
            let hole = quadric(x, Vec3::Z, 2.4, 0.0);
            let radical = quadric::Radical::of(&hole, &quadric(0.0, axis, 20.0, 0.0)).unwrap();
            let p = Vec3::new(19.9999975, 0.0, z);
            let top = flat(Vec3::new(0.0, 0.0, z + 16.0), Vec3::Z);
            (
                corner_with_cylinders(p, top, &radical, &hole, tolerance),
                corner_missed_near(p, top, &radical, &hole, tolerance),
            )
        };
        for axis in [below_one, -below_one, tilted] {
            let (met, ball) = missed(17.59999, axis, 60.0);
            assert_eq!(met, CornerMeeting::Uncertified, "{axis:?}");
            let ball = ball.unwrap();
            assert_eq!(ball.pivot, Vec3::new(19.9999975, 0.0, 60.0));
            assert!((1e3..1e6).contains(&ball.radius), "{axis:?}: {ball:?}");
            assert_eq!(missed(17.6, axis, 60.0).1, None, "touching, {axis:?}");
            assert_eq!(missed(17.59999, axis, 1e7).1, None, "far, {axis:?}");
        }
        assert_eq!(
            missed(17.59999, Vec3::Z, 60.0),
            (CornerMeeting::Nowhere, None)
        );

        let bore = quadric(0.0, tilted, 3.0, 0.0);
        let radical = quadric::Radical::of(&quadric(0.0, Vec3::Z, 3.0, 1.0), &bore).unwrap();
        assert!(radical.is_skewed());
        let near = |x: f64| {
            let side = flat(Vec3::new(x, 0.0, 0.0), Vec3::X);
            corner_missed_near(Vec3::new(3.0, 0.0, 0.0), side, &radical, &bore, tolerance)
        };
        assert!(near(5.0).unwrap().radius > 1e3);
        assert_eq!(near(2.0), None, "it meets the bore at y = ±√5");
    }

    /// A round tangent to a bore, both moved out along their normals (a shell's outside
    /// wall, #17158), stays tangent to it along a line, where the three-equation
    /// certificate proves nothing (the two gradients are parallel). Their radical plane
    /// holds the meeting: at a corner with a raised floor it is where the floor's line on
    /// that plane touches the bore, and in the edge's normal section the tangent line's
    /// point, each within the rounding of a double root.
    #[test]
    fn a_round_tangent_to_a_bore_meets_it_and_a_plane_where_they_touch() {
        let k = Kernel::default();
        let cylinder = |x: f64, axis: Vec3, radius: f64| Implicit::Cone {
            origin: Vec3::new(x, 0.0, 0.0),
            axis,
            radius,
            tan_angle: 0.0,
        };
        // a bore of radius 12 and a round of radius 3.5 outside it: they touch on x = 12, y = 0
        let bore = cylinder(0.0, Vec3::Z, 12.0);
        let round = cylinder(15.5, -Vec3::Z, 3.5);
        let floor = Tangent {
            point: Vec3::new(0.0, 0.0, 2.0),
            normal: Vec3::Z,
            raw: Vec3::Z,
        };
        let p = Vec3::new(12.5, 0.25, 0.0);
        let section = quadric::Section::corner(p, floor.point, floor.raw);
        assert!(
            quadric::meet(&k, &bore, &round, section, section, Ivl::from(0.0))
                .unwrap()
                .is_none()
        );
        let radical = quadric::Radical::of(&bore, &round).unwrap();
        // the corner meets at (12, 0, 2)
        let corner = sqrt(0.5 * 0.5 + 0.25 * 0.25 + 2.0 * 2.0);
        match corner_with_cylinders(p, floor, &radical, &bore, 1e-6) {
            CornerMeeting::Within(r) => assert!(corner <= r && r < corner + 1e-6, "{r}"),
            other => panic!("{other:?}"),
        }
        // A plane within the tangency tolerance of their radical plane still meets it on a
        // line: cylinders on Z about (∓1, 0, 0) widened from 1.9 to 2 (radical plane
        // x = 0), and the plane x + 0.0001 z = 0 moved to 0.0001, meet at (0, √3, 1),
        // over 1 from the old vertex (0, √2.61, 0).
        let left = cylinder(-1.0, Vec3::Z, 2.0);
        let right = cylinder(1.0, Vec3::Z, 2.0);
        let raw = Vec3::new(1.0, 0.0, 1e-4);
        let leaning = Tangent {
            point: Vec3::new(1e-4, 0.0, 0.0),
            normal: raw.unitize().unwrap(),
            raw,
        };
        let apart = quadric::Radical::of(&left, &right).unwrap();
        let old = Vec3::new(0.0, sqrt(1.9 * 1.9 - 1.0), 0.0);
        let far = (Vec3::new(0.0, sqrt(3.0), 1.0) - old).length();
        match corner_with_cylinders(old, leaning, &apart, &left, 1e-6) {
            CornerMeeting::Within(r) => assert!(far - 1e-9 <= r && r < far + 1e-6, "{r}"),
            other => panic!("{other:?}"),
        }
        // the edge's normal section at (12.5, 0.25, 1) across the axis meets at (12, 0, 1)
        let edge = (
            Dv::constant(Vec3::new(12.5, 0.25, 1.0)),
            Dv::constant(Vec3::Z),
        );
        let trace = |p: Dv, t: Dv| {
            let (nu, h) = radical.over(p);
            section_trace(p, t, nu, h)
        };
        let along = sqrt(0.5 * 0.5 + 0.25 * 0.25);
        match trace_quadric_piece(edge, edge, Ivl::from(0.0), &trace, &bore, 1e-6) {
            PieceBound::Value { upper, .. } => {
                assert!(along <= upper && upper < along + 1e-6, "{upper}");
            }
            other => panic!("{other:?}"),
        }
        // a cone, or an axis tilted past the rounding of a unit vector (1.44e-13, 1e-9), is
        // left to the certificate
        for tilt in [1.44e-13, 1e-9] {
            let tilted = cylinder(15.5, Vec3::new(tilt, 0.0, 1.0), 3.5);
            assert!(quadric::Radical::of(&bore, &tilted).is_none(), "{tilt}");
        }
        // (solidcraft#29695) the round's axis a rounding off the bore's, as an
        // offset's stored axis is (an ulp along, or a few in the 16th digit across), or 15 ulps
        // as two walls of a groove cut with a joined body were: one direction, the plane built on the bore's with the difference allowed for, and the
        // same meetings as on one axis exactly, within the rounding of a double root
        for axis in [
            Vec3::new(0.0, 0.0, 1.0 + f64::EPSILON),
            Vec3::new(4.4e-16, -3.3e-16, -1.0),
            Vec3::new(3.3e-15, 6.0e-16, 1.0),
        ] {
            let skewed = cylinder(15.5, axis, 3.5);
            let radical = quadric::Radical::of(&bore, &skewed).unwrap();
            assert!(radical.is_skewed(), "{axis:?}");
            match corner_with_cylinders(p, floor, &radical, &bore, 1e-6) {
                CornerMeeting::Within(r) => assert!(corner <= r && r < corner + 1e-6, "{r}"),
                other => panic!("{axis:?}: {other:?}"),
            }
            match radical_plane_piece(edge, edge, Ivl::from(0.0), (&radical, None), 1e-6) {
                PieceBound::Value { upper, .. } => {
                    assert!(along <= upper && upper < along + 1e-6, "{axis:?}: {upper}");
                }
                other => panic!("{axis:?}: {other:?}"),
            }
        }
        let cone = Implicit::Cone {
            origin: Vec3::new(15.5, 0.0, 0.0),
            axis: Vec3::Z,
            radius: 3.5,
            tan_angle: 0.1,
        };
        assert!(quadric::Radical::of(&bore, &cone).is_none());
    }

    /// Subtract the cone polynomials with dyadic inputs. Deliberately use a
    /// non-unit axis to distinguish v.v - (a.v)² from |v - a(a.v)|²:
    /// for a=(1/2,1/2,1/2), w=(2,0,0), r₁=3, r₂=4 and t=-s=1/4,
    /// Q_b(v)-Q_a(v) = -19x/16 + 45y/16 + 45z/16 - 97/16.
    #[test]
    fn opposite_slope_radical_plane_matches_cone_polynomial() {
        let axis = Vec3::new(0.5, 0.5, 0.5);
        let a = Implicit::Cone {
            origin: Vec3::ZERO,
            axis,
            radius: 3.0,
            tan_angle: 0.25,
        };
        let b = Implicit::Cone {
            origin: Vec3::new(2.0, 0.0, 0.0),
            axis,
            radius: 4.0,
            tan_angle: -0.25,
        };
        // On x(s)=(1+s, 2+2s, 3-s), z_a=3+s and z_b=2+s.
        // Substitution into v.v-z²-(r+t*z)² gives the dyadic coefficients
        // below, independently of the projected form used by along_line.
        let line = Trace {
            x0: Dv::constant(Vec3::new(1.0, 2.0, 3.0)),
            u: Dv::constant(Vec3::new(1.0, 2.0, -1.0)),
            foot2: Di::constant(0.0),
            rises: None,
        };
        for (cone, expected_b, expected_c) in [(&a, -3.875, -9.0625), (&b, -2.25, -2.25)] {
            let polynomial = along_line(cone, &line).unwrap();
            for (actual, expected) in [
                (polynomial.a.v, 4.9375),
                (polynomial.b.v, expected_b),
                (polynomial.c.v, expected_c),
            ] {
                assert!(actual.lo <= expected && expected <= actual.hi, "{actual:?}");
                assert!(actual.hi - actual.lo < 1e-12, "{actual:?}");
            }
            for s in [-2.0, -0.5, 0.0, 1.0, 3.0] {
                let parameter = Di::constant(s);
                let actual =
                    ((polynomial.a * parameter + polynomial.b) * parameter + polynomial.c).v;
                let point = [1.0 + s, 2.0 + 2.0 * s, 3.0 - s].map(Ivl::from);
                let (evaluated, _) = quadric::value_and_gradient(cone, point).unwrap();
                let expected = (4.9375 * s + expected_b) * s + expected_c;
                for enclosure in [actual, evaluated] {
                    assert!(
                        enclosure.lo <= expected && expected <= enclosure.hi,
                        "s={s}: {enclosure:?} versus {expected}"
                    );
                    assert!(enclosure.hi - enclosure.lo < 1e-10, "{enclosure:?}");
                }
            }
        }
        let radical = quadric::Radical::of(&a, &b).unwrap();
        let (normal, height) = radical.over(Dv::constant(Vec3::ZERO));
        for (actual, expected) in [
            (normal.x.v, 19.0 / 32.0),
            (normal.y.v, -45.0 / 32.0),
            (normal.z.v, -45.0 / 32.0),
            (height.v, -97.0 / 32.0),
        ] {
            assert!(actual.lo <= expected && expected <= actual.hi, "{actual:?}");
            assert!(actual.hi - actual.lo < 1e-12, "{actual:?}");
        }
    }

    /// The R5 rounds of a 10 mm S-bend draft to opposite slopes. At height
    /// z their radii are 5 + t*z and 5 - t*z, so they remain externally
    /// tangent at (5 + t*z, 0, z). The singular quadric system must instead
    /// use its radical plane, for both the edge and its cap corners.
    #[test]
    fn opposite_slope_tangent_rounds_have_certified_draft_reach() {
        for t in [0.125, det::tan(crate::math::PI / 180.0)] {
            let a = Implicit::Cone {
                origin: Vec3::ZERO,
                axis: Vec3::Z,
                radius: 5.0,
                tan_angle: t,
            };
            for axis in [Vec3::Z, -Vec3::Z] {
                let b = Implicit::Cone {
                    origin: Vec3::new(10.0, 0.0, 0.0),
                    axis,
                    radius: 5.0,
                    tan_angle: if axis == Vec3::Z { -t } else { t },
                };
                for (a, b) in [(&a, &b), (&b, &a)] {
                    let radical = quadric::Radical::of(a, b).unwrap();
                    let trace = |p: Dv, tangent: Dv| {
                        let (normal, height) = radical.over(p);
                        section_trace(p, tangent, normal, height)
                    };
                    for z in [0.0, 2.0, 10.0] {
                        let edge = (Dv::constant(Vec3::new(5.0, 0.0, z)), Dv::constant(Vec3::Z));
                        let expected = t * z;
                        match trace_quadric_piece(
                            edge,
                            edge,
                            Ivl::from(0.0),
                            &trace,
                            radical.quadric(),
                            1e-6,
                        ) {
                            PieceBound::Value { upper, .. } => assert!(
                                expected <= upper && upper < expected + 1e-6,
                                "{upper} versus {expected}"
                            ),
                            other => panic!("{other:?}"),
                        }
                    }
                    let cap = Tangent {
                        point: Vec3::new(0.0, 0.0, 10.0),
                        normal: Vec3::Z,
                        raw: Vec3::Z,
                    };
                    let expected = sqrt(100.0 + 100.0 * t * t);
                    match corner_with_cylinders(
                        Vec3::new(5.0, 0.0, 0.0),
                        cap,
                        &radical,
                        radical.quadric(),
                        1e-6,
                    ) {
                        CornerMeeting::Within(r) => {
                            assert!(expected <= r && r < expected + 1e-6, "{r}");
                        }
                        other => panic!("{other:?}"),
                    }
                }
            }
        }
    }

    /// A pin of radius 5 on Z with a ball end of radius 5 at z = 10 (solidcore#3480): the ball
    /// is tangent to the pin's side along the circle r 5, z = 10. Moved out to 5.5 it meets the
    /// side on the two circles z = 10 ± h, h = √(5.5² − 25) = √5.25, which the three-equation
    /// certificate cannot reach from the tangent edge; their planes hold them. In the edge's
    /// normal section at (5, 0, 10) either meeting is (5, 0, 10 ± h), h away, and so is the
    /// corner with the plane y = 0 there. Kept and tangent, the ball and the side meet on
    /// z = 10, where the plane y = 0.5 crosses the side at x = √24.75. A ball moved to touch
    /// or miss the side, or off its axis line, is left to the certificate.
    #[test]
    fn a_ball_end_moved_off_its_pin_meets_it_on_two_circles() {
        let k = Kernel::default();
        let side = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 5.0,
            tan_angle: 0.0,
        };
        let ball = |centre: Vec3, radius: f64| Implicit::Sphere { centre, radius };
        let moved = ball(Vec3::new(0.0, 0.0, 10.0), 5.5);
        let h = sqrt(5.25);
        let p = Vec3::new(5.0, 0.0, 10.0);
        let section = quadric::Section::corner(p, Vec3::ZERO, Vec3::Y);
        assert!(
            quadric::meet(&k, &side, &moved, section, section, Ivl::from(0.0))
                .unwrap()
                .is_none()
        );
        for (a, b) in [(&side, &moved), (&moved, &side)] {
            let planes = quadric::Radical::planes(a, b, false).unwrap();
            assert_eq!(planes.len(), 2);
            assert!(planes.iter().all(quadric::Radical::crosses));
            let edge = (Dv::constant(p), Dv::constant(Vec3::Y));
            match radical_piece(edge, edge, Ivl::from(0.0), &planes, 1e-6) {
                PieceBound::Value { upper, .. } => {
                    assert!(h <= upper && upper < h + 1e-6, "{upper}");
                }
                other => panic!("{other:?}"),
            }
            let cut = Tangent {
                point: Vec3::ZERO,
                normal: Vec3::Y,
                raw: Vec3::Y,
            };
            let corner = planes
                .iter()
                .map(|r| corner_with_cylinders(p, cut, r, r.quadric(), 1e-6))
                .fold(CornerMeeting::Nowhere, CornerMeeting::either);
            match corner {
                CornerMeeting::Within(r) => assert!(h <= r && r < h + 1e-6, "{r}"),
                other => panic!("{other:?}"),
            }
        }
        // kept and tangent: their edge, the circle z = 10
        let tangent = ball(Vec3::new(0.0, 0.0, 10.0), 5.0);
        assert!(quadric::Radical::planes(&side, &tangent, false).is_none());
        let planes = quadric::Radical::planes(&side, &tangent, true).unwrap();
        assert_eq!(planes.len(), 1);
        assert!(!planes[0].crosses());
        let leaning = Tangent {
            point: Vec3::new(0.0, 0.5, 0.0),
            normal: Vec3::Y,
            raw: Vec3::Y,
        };
        let short = 5.0 - sqrt(24.75);
        let far = sqrt(short * short + 0.25);
        match corner_with_cylinders(p, leaning, &planes[0], planes[0].quadric(), 1e-6) {
            CornerMeeting::Within(r) => assert!(far - 1e-9 <= r && r < far + 1e-6, "{r}"),
            other => panic!("{other:?}"),
        }
        // a ball that misses the side, or off its axis line
        assert!(
            quadric::Radical::planes(&side, &ball(Vec3::new(0.0, 0.0, 10.0), 4.5), true).is_none()
        );
        let off = ball(Vec3::new(0.0, 1e-3, 10.0), 5.5);
        assert!(quadric::Radical::planes(&side, &off, false).is_none());
    }

    /// A countersink's 45° cone (r 4 at z = 1.5 to r 2 at z = 3.5, `r = 5.5 − z`) moved 2
    /// off the material is `r = 5.5 − 2√2 − z`, its apex at z = 2.67, below the hole's edge
    /// (r 2, z 3.5). In the edge's normal section it meets the hole r 2 at z = 3.5 − 2√2,
    /// 2√2 below the edge. Newton from the edge converges on the other nappe (r = −2 at
    /// z = 7.5 − 2√2) and is refused; the cone and the cylinder on one axis line meet on the
    /// plane z = 3.5 − 2√2, where the cone's radius is the hole's, either way round. A
    /// cylinder a little off the cone's axis line, or a cylinder of radius zero, is left to the
    /// certificate.
    #[test]
    fn a_countersinks_cone_meets_its_hole_past_its_apex_in_closed_form() {
        let k = Kernel::default();
        let root = sqrt(2.0);
        let cylinder = |origin: Vec3, axis: Vec3, radius: f64| Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle: 0.0,
        };
        let hole = cylinder(Vec3::new(0.0, 0.0, -5.0), Vec3::Z, 2.0);
        let cone = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::Z,
            radius: 5.5 - 2.0 * root,
            tan_angle: -1.0,
        };
        let edge = (
            Dv::constant(Vec3::new(2.0, 0.0, 3.5)),
            Dv::constant(Vec3::Y),
        );
        let section = quadric::Section::edge(edge);
        assert!(
            quadric::meet(&k, &cone, &hole, section, section, Ivl::from(0.0))
                .unwrap()
                .is_none()
        );
        let far = 2.0 * root;
        // the hole's axis stored either way along the line, in either argument order: the
        // plane follows the cone's own axis
        let reversed = cylinder(Vec3::new(0.0, 0.0, -5.0), -Vec3::Z, 2.0);
        for (a, c, on) in [
            (&cone, &hole, &hole),
            (&hole, &cone, &hole),
            (&cone, &reversed, &reversed),
            (&reversed, &cone, &reversed),
        ] {
            let radical = quadric::Radical::of(a, c).unwrap();
            assert_eq!(radical.quadric(), on);
            let trace = |p: Dv, t: Dv| {
                let (nu, h) = radical.over(p);
                section_trace(p, t, nu, h)
            };
            match trace_quadric_piece(edge, edge, Ivl::from(0.0), &trace, on, 1e-6) {
                PieceBound::Value { upper, .. } => {
                    assert!(far <= upper && upper < far + 1e-9, "{upper}");
                }
                other => panic!("{other:?}"),
            }
        }
        // the axis lines one only within rounding, as a boolean leaves them: the plane holds
        // the meeting with an allowance far below any tolerance
        let tilted = Vec3::new(0.0, 2.0 * f64::EPSILON, 1.0);
        for (origin, axis) in [
            (Vec3::new(1e-15, -2e-15, -5.0), Vec3::Z),
            (Vec3::new(1e-15, -2e-15, -5.0), tilted),
            (Vec3::new(0.0, 0.0, -5.0), -tilted),
        ] {
            let near = cylinder(origin, axis, 2.0);
            for (a, c) in [(&cone, &near), (&near, &cone)] {
                let radical = quadric::Radical::of(a, c).unwrap();
                assert!(radical.is_skewed());
                let half = radical.allowance(edge.0, 2.0 * far).unwrap();
                assert!(0.0 < half && half < 1e-12, "{half}");
                match radical_plane_piece(edge, edge, Ivl::from(0.0), (&radical, None), 1e-6) {
                    PieceBound::Value { upper, .. } => {
                        assert!(far - 1e-12 <= upper && upper < far + 1e-6, "{upper}");
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        // the allowance covers a point of both surfaces: the hole's axis line 1e-10 off along
        // x, at the point of the hole farthest along x the cone's height is off by as much
        let near = cylinder(Vec3::new(1e-10, 0.0, -5.0), Vec3::Z, 2.0);
        let radical = quadric::Radical::of(&cone, &near).unwrap();
        let met = Vec3::new(2.0 + 1e-10, 0.0, 5.5 - 2.0 * root - (2.0 + 1e-10));
        let (_, height) = radical.over(Dv::constant(met));
        let half = radical.allowance(Dv::constant(met), 0.0).unwrap();
        assert!(height.v.mag() > 9e-11 && height.v.mag() <= half + 1e-15);
        // the same for a tilt, 1e-10 about the cone's origin, more than a unit vector's rounding
        let lean = Vec3::new(1e-10, 0.0, 1.0);
        let near = cylinder(Vec3::ZERO, lean, 2.0);
        let radical = quadric::Radical::of(&cone, &near).unwrap();
        let z = 3.5 - 2.0 * root;
        let met = Vec3::new(2.0 + 1e-10 * z, 0.0, z - 1e-10 * z);
        let (_, height) = radical.over(Dv::constant(met));
        let half = radical.allowance(Dv::constant(met), 0.0).unwrap();
        assert!(height.v.mag() > 6e-11 && height.v.mag() <= half + 1e-15);
        for off in [
            cylinder(Vec3::new(1e-3, 0.0, -5.0), Vec3::Z, 2.0),
            cylinder(Vec3::ZERO, Vec3::new(1e-6, 0.0, 1.0), 2.0),
        ] {
            assert!(quadric::Radical::of(&cone, &off).is_none());
        }
        let line = cylinder(Vec3::new(0.0, 0.0, -5.0), Vec3::Z, 0.0);
        assert!(quadric::Radical::of(&cone, &line).is_none());
    }

    #[test]
    fn a_rotated_quadric_corner_far_from_the_origin_keeps_its_distance_enclosure() {
        let k = Kernel::default();
        let axis = Vec3::new(1.0, 2.0, 3.0).unitize().unwrap();
        let radial = axis.cross(Vec3::X).unitize().unwrap();
        let normal = axis.cross(radial);
        let centre = Vec3::new(10000.0, -20000.0, 30000.0);
        let p = centre + radial + axis * sqrt(8.0);
        let cone = Implicit::Cone {
            origin: centre,
            axis,
            radius: 1.0,
            tan_angle: 0.05,
        };
        let sphere = Implicit::Sphere {
            centre,
            radius: 3.0,
        };
        let section = quadric::Section::corner(p, centre, normal);
        let meeting = quadric::meet(&k, &cone, &sphere, section, section, Ivl::from(0.0))
            .unwrap()
            .unwrap();
        let z = (-0.05 + sqrt(8.0 + 9.0 * 0.05 * 0.05)) / (1.0 + 0.05 * 0.05);
        let dr = 0.05 * z;
        let dz = z - sqrt(8.0);
        let expected = sqrt(dr * dr + dz * dz);
        // The translated input point and rotated frame carry rounding at 30,000 units.
        assert!(meeting.distance.lo <= expected + 1e-8);
        assert!(meeting.distance.hi >= expected - 1e-8);
        assert!(meeting.distance.hi - meeting.distance.lo < 1e-8);
        assert!(meeting.transverse);
    }

    /// Two quadrics that are parallel surfaces are decided from the quadrics, as two planes
    /// are: spheres about one centre, and cones or cylinders about one axis at one angle
    /// (either axis sense, the origin anywhere along it), are one
    /// surface within the tolerance of each other, apart beyond it, with the axis's or
    /// centre's offset counted on either side. A cone beside a cylinder on its
    /// axis (3 degrees, or 0.3, within the tangency tolerance), a tilted or shifted axis, or
    /// spheres about two centres are left to [`quadric::meet`].
    #[test]
    fn parallel_quadrics_are_one_or_apart() {
        let tol = 1e-3;
        let cone = |origin: Vec3, axis: Vec3, radius: f64, tan_angle: f64| Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        };
        let ball = |centre: Vec3, radius: f64| Implicit::Sphere { centre, radius };
        let on_z = |z: f64| Vec3::new(0.0, 0.0, z);
        let pair = |a: &Implicit, b: &Implicit| (quadric_pair(a, b, tol), quadric_pair(b, a, tol));
        let both = |p: Option<PlanePair>| (p, p);
        let r50 = cone(Vec3::ZERO, Vec3::Z, 50.0, 0.0);
        // a split cylinder's half moved out 4, and the moved half against itself
        assert_eq!(
            pair(&r50, &cone(Vec3::ZERO, Vec3::Z, 54.0, 0.0)),
            both(Some(PlanePair::Apart))
        );
        assert_eq!(
            pair(&r50, &cone(on_z(100.0), -Vec3::Z, 54.0, 0.0)),
            both(Some(PlanePair::Apart))
        );
        assert_eq!(
            pair(&r50, &cone(on_z(7.0), Vec3::Z, 50.0 + 1e-4, 0.0)),
            both(Some(PlanePair::One))
        );
        // an axis e off within the tolerance: one where |gap| + e is within it, apart where
        // |gap| exceeds it by more than e, else left to the proof
        let off = |e: f64, r: f64| cone(Vec3::new(e, 0.0, 0.0), Vec3::Z, r, 0.0);
        assert_eq!(pair(&r50, &off(0.0, 50.0015)), both(Some(PlanePair::Apart)));
        assert_eq!(pair(&r50, &off(8e-4, 50.0015)), both(None));
        assert_eq!(pair(&r50, &off(8e-4, 50.0005)), both(None));
        assert_eq!(pair(&r50, &off(1e-4, 50.0001)), both(Some(PlanePair::One)));
        assert_eq!(pair(&r50, &off(8e-4, 54.0)), both(Some(PlanePair::Apart)));
        // an axis a rounding off (1.44e-13 rad), or a slope: no longer one axis or one slope
        let rounded = Vec3::new(1.44e-13, 0.0, 1.0);
        assert_eq!(
            pair(&r50, &cone(Vec3::ZERO, rounded, 54.0, 0.0)),
            both(None)
        );
        assert_eq!(
            pair(&r50, &cone(Vec3::ZERO, Vec3::Z, 54.0, 1e-15)),
            both(None)
        );
        // far along the axis the radial gap's rounding is enclosed: radii 2^40 apart at
        // heights 2^40 apart, a slope just over 1, leave a gap below a rounding of either
        let (t, z) = (
            1.0 + det::powi(2.0_f64, -27),
            det::powi(2.0_f64, 40) + det::powi(2.0_f64, 13),
        );
        let near = cone(
            on_z(z),
            Vec3::Z,
            det::powi(2.0_f64, 40) + det::powi(2.0_f64, 14) + 1.0,
            t,
        );
        assert_ne!(
            quadric_pair(&cone(Vec3::ZERO, Vec3::Z, 1.0, t), &near, 1e-6),
            Some(PlanePair::One)
        );
        // a cone offset 4 along its normals, and the cone itself from another origin and sense
        let t = 0.1;
        let slope = sqrt(1.0 + t * t);
        let c10 = cone(Vec3::ZERO, Vec3::Z, 10.0, t);
        assert_eq!(
            pair(&c10, &cone(Vec3::ZERO, Vec3::Z, 10.0 + 4.0 * slope, t)),
            both(Some(PlanePair::Apart))
        );
        assert_eq!(
            pair(&c10, &cone(on_z(5.0), Vec3::Z, 10.5, t)),
            both(Some(PlanePair::One))
        );
        assert_eq!(
            pair(&c10, &cone(on_z(5.0), -Vec3::Z, 10.5, -t)),
            both(Some(PlanePair::One))
        );
        assert_eq!(pair(&c10, &cone(on_z(5.0), -Vec3::Z, 10.5, t)), both(None));
        // a drafted half beside the half not drafted, a tilted and a shifted axis
        let r10 = cone(Vec3::ZERO, Vec3::Z, 10.0, 0.0);
        for degrees in [3.0_f64, 0.3] {
            let drafted = cone(on_z(10.0), Vec3::Z, 10.0, -det::tan(degrees.to_radians()));
            assert_eq!(pair(&r10, &drafted), both(None), "{degrees}");
        }
        let tilted = Vec3::new(
            det::sin((0.3_f64).to_radians()),
            0.0,
            det::cos((0.3_f64).to_radians()),
        );
        assert_eq!(pair(&r50, &cone(Vec3::ZERO, tilted, 54.0, 0.0)), both(None));
        assert_eq!(
            pair(&r50, &cone(Vec3::new(0.01, 0.0, 0.0), Vec3::Z, 54.0, 0.0)),
            both(None)
        );
        // a sphere's cap moved out 4, the cap against itself, and two centres
        let b50 = ball(Vec3::ZERO, 50.0);
        assert_eq!(
            pair(&b50, &ball(Vec3::ZERO, 54.0)),
            both(Some(PlanePair::Apart))
        );
        assert_eq!(
            pair(&b50, &ball(Vec3::new(0.0, 1e-4, 0.0), 50.0)),
            both(Some(PlanePair::One))
        );
        assert_eq!(
            pair(&b50, &ball(on_z(8e-4), 54.0)),
            both(Some(PlanePair::Apart))
        );
        assert_eq!(pair(&b50, &ball(on_z(8e-4), 50.0015)), both(None));
        assert_eq!(pair(&b50, &ball(on_z(0.01), 54.0)), both(None));
        assert_eq!(pair(&b50, &r50), both(None));
    }

    /// Cones a few roundings off one axis or one slope (#13722: SolidCraft's offset of a split
    /// cylinder's band, axis `(2.3245e-16, 1.6354e-16, 1)`, and of a cone isogrid's, slope
    /// −0.22499999999999998 against −0.22499999999999995) are one surface or apart within a
    /// ball reaching the face and running far past any body. Cones a real angle off (an axis
    /// turned 0.3 degrees, a half drafted 0.3 degrees, moved or not) are left to the proof,
    /// and so is a pair whose ball does not reach the face. An axis a rounding short of unit
    /// length is one surface only clear of its cone's apex. Exactly parallel cones keep
    /// [`quadric_pair`]'s decision, which holds everywhere.
    #[test]
    #[allow(clippy::too_many_lines)] // one case per line
    fn near_parallel_cones_are_one_or_apart_within_a_ball() {
        let tol = 1e-6;
        let cone = |origin: Vec3, axis: Vec3, radius: f64, tan_angle: f64| Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        };
        let at = Vec3::new(50.0, 0.0, 50.0);
        let both = |a: &Implicit, b: &Implicit| {
            [
                parallel_quadrics(a, b, tol, Some(at)),
                parallel_quadrics(b, a, tol, Some(at)),
            ]
        };
        // decided `want` both ways round, within a ball of at least `radius`
        let decided = |found: [Option<(PlanePair, Option<Horizon>)>; 2], want, radius: f64| {
            for f in found {
                let (pair, horizon) = f.unwrap();
                assert_eq!(pair, want);
                let horizon = horizon.unwrap();
                assert!(horizon.radius >= radius, "{horizon:?}");
            }
        };
        let sam = Vec3::new(2.3245e-16, 1.6354e-16, 1.0);
        let r50 = cone(Vec3::ZERO, Vec3::Z, 50.0, 0.0);
        let r54 = cone(Vec3::ZERO, Vec3::Z, 54.0, 0.0);
        // the moved band beside the kept one, and two moved pieces made apart
        decided(
            both(&r50, &cone(Vec3::ZERO, sam, 54.0, 0.0)),
            PlanePair::Apart,
            1e7,
        );
        decided(
            both(&r54, &cone(Vec3::ZERO, sam, 54.0, 0.0)),
            PlanePair::One,
            1e7,
        );
        // the isogrid's slopes: the cone 4 out along its normals beside the kept one
        let (kept, moved) = (-0.224_999_999_999_999_95, -0.224_999_999_999_999_98);
        let grid = cone(Vec3::ZERO, Vec3::Z, 30.0, kept);
        let out = cone(
            Vec3::ZERO,
            Vec3::Z,
            30.0 + 4.0 * sqrt(1.0 + moved * moved),
            moved,
        );
        decided(both(&grid, &out), PlanePair::Apart, 1e7);
        decided(
            both(&grid, &cone(Vec3::ZERO, Vec3::Z, 30.0, moved)),
            PlanePair::One,
            1e7,
        );
        // an axis a rounding short: apart over a wide ball; one surface beside a cylinder
        // widely, beside a cone (apex 30 / 0.225 = 133 below its origin) only clear of the apex
        let short = Vec3::new(0.0, 0.0, 1.0 - f64::EPSILON / 2.0);
        decided(
            both(&r50, &cone(Vec3::ZERO, short, 54.0, 0.0)),
            PlanePair::Apart,
            1e5,
        );
        decided(
            both(&r50, &cone(Vec3::ZERO, short, 50.0, 0.0)),
            PlanePair::One,
            1e4,
        );
        let near_apex = both(&grid, &cone(Vec3::ZERO, short, 30.0, kept));
        decided(near_apex, PlanePair::One, 50.0);
        for f in near_apex {
            assert!(f.unwrap().1.unwrap().radius < 134.0, "{f:?}");
        }
        // real angles: an axis turned 0.3 degrees, a half drafted 0.3 degrees, moved 4 or not
        let turned = Vec3::new(
            det::sin(0.3_f64.to_radians()),
            0.0,
            det::cos(0.3_f64.to_radians()),
        );
        assert_eq!(
            both(&r50, &cone(Vec3::ZERO, turned, 54.0, 0.0)),
            [None, None]
        );
        let draft = -(det::tan(0.3_f64.to_radians()));
        for radius in [50.0, 54.0] {
            let drafted = cone(Vec3::new(0.0, 0.0, 50.0), Vec3::Z, radius, draft);
            assert_eq!(both(&r50, &drafted), [None, None], "{radius}");
        }
        // an axis turned 1e-9: apart within a ball some hundreds across, which reaches the
        // face at `at` but not a face 1e4 along the axis
        let small = cone(Vec3::ZERO, Vec3::new(1e-9, 0.0, 1.0), 54.0, 0.0);
        let (pair, horizon) = parallel_quadrics(&r50, &small, tol, Some(at)).unwrap();
        assert_eq!(pair, PlanePair::Apart);
        assert!(
            (100.0..1e3).contains(&horizon.unwrap().radius),
            "{horizon:?}"
        );
        let far = Some(Vec3::new(50.0, 0.0, 1e4));
        assert_eq!(parallel_quadrics(&r50, &small, tol, far), None);
        assert_eq!(parallel_quadrics(&r50, &small, tol, None), None);
        // exactly parallel: `quadric_pair`'s decision, everywhere
        assert_eq!(
            parallel_quadrics(&r50, &r54, tol, Some(at)),
            Some((PlanePair::Apart, None))
        );
        // three quadrics, every two parallel: the kept band and two moved pieces
        let three = [r50, r54, cone(Vec3::ZERO, sam, 54.0, 0.0)];
        let near = every_two_parallel(&three, tol, at).unwrap();
        assert_eq!(near.len(), 4, "{near:?}");
        let crossing = [r50, r54, cone(Vec3::ZERO, turned, 54.0, 0.0)];
        assert_eq!(every_two_parallel(&crossing, tol, at), None);
    }

    /// The offset test's real angle (`solidcore-ops`, the upper band of a cylinder r 50 given
    /// its offset r 54 turned 0.3 degrees about the axis along (1, 2, 0) through the origin):
    /// the near-parallel path declines it both ways round, at the band's vertex on the split
    /// circle and anywhere along its height. What becomes of the pair after that is
    /// [`quadric::meet`]'s; this checks only the near-parallel path's boundary.
    #[test]
    fn a_band_turned_a_third_of_a_degree_is_not_near_parallel() {
        let tol = 1e-6;
        let (s, c) = det::sin_cos(0.3_f64.to_radians());
        let root5 = sqrt(5.0);
        // Z turned about (1, 2, 0) / √5: (k × Z) sin θ + Z cos θ, k × Z = (2, −1, 0) / √5
        let turned = Vec3::new(2.0 * s / root5, -s / root5, c);
        let cylinder = |axis: Vec3, radius: f64| Implicit::Cone {
            origin: Vec3::ZERO,
            axis,
            radius,
            tan_angle: 0.0,
        };
        let (kept, moved) = (cylinder(Vec3::Z, 50.0), cylinder(turned, 54.0));
        for z in [0.0, 50.0, 100.0] {
            let at = Vec3::new(50.0, 0.0, z);
            assert_eq!(near_parallel_cones(&kept, &moved, tol, at), None, "{z}");
            assert_eq!(near_parallel_cones(&moved, &kept, tol, at), None, "{z}");
        }
    }

    /// [`form_gap`] of a cylinder r 50 from z 0 to 100 as the kernel stores it (a rational
    /// form): positive and finite, the amount [`extension_within`] adds to the margin; far
    /// below a near-parallel ball's radius. The figure (MEASURED) is quoted there.
    #[test]
    fn a_cylinders_stored_form_lies_within_its_gap_of_its_implicit_surface() {
        use crate::primitive::api_primitives as ap;
        let k = Kernel::default();
        let cylinder =
            Surface::from(ap::create_cylinder_surface(&k, Point3::ZERO, 50.0, 100.0).unwrap());
        let gap = form_gap(&k, &cylinder).unwrap().unwrap();
        eprintln!("form_gap(cylinder r50 h100) = {gap:e}");
        assert!(gap > 0.0 && gap < 1e-4, "{gap}");
    }

    /// [`implicit::distance_bound`] near a cone's apex: with `|a|² = 1 + δ`, `δ < 0`, the
    /// cone has no point at heights where `|R| < √|δ| |s|`, so a form reaching that band about
    /// the apex (a pointed cone, r 30 at z 0 to its apex at z 100) has no bound (`None`),
    /// while with `δ` exactly 0 it has one, and a frustum clear of the apex (r 50 to r 30) has
    /// one with `δ < 0` too.
    #[test]
    fn a_cone_short_of_a_unit_axis_has_no_gap_bound_at_its_apex() {
        use crate::primitive::api_primitives as ap;
        let k = Kernel::default();
        let bound = |base: f64, top: f64, delta: [f64; 2]| {
            let cone =
                Surface::from(ap::create_cone_surface(&k, Point3::ZERO, base, top, 100.0).unwrap());
            let form = as_b_spline(&k, &cone).unwrap().unwrap();
            let equation = AnalyticSupport::of(&cone).unwrap().implicit();
            implicit::distance_bound(&form, &equation, delta).unwrap()
        };
        let short = -f64::EPSILON;
        assert!(bound(30.0, 0.0, [0.0, 0.0]).is_some());
        assert_eq!(bound(30.0, 0.0, [short, short]), None);
        assert_eq!(bound(30.0, 0.0, [short, 0.0]), None);
        assert!(bound(50.0, 30.0, [short, short]).is_some());
        // `δ > 0`: every height has a point
        assert!(bound(30.0, 0.0, [f64::EPSILON, f64::EPSILON]).is_some());
    }

    /// [`implicit::distance_bound`] with homogeneous points of tiny weight: a bilinear patch
    /// at x = 2 (a unit away from the unit cylinder about Z), every weight 1e-200. Its
    /// equation's coefficients, their rounding and the weight's square underflow to 0, so
    /// [`implicit::lies_on`]'s test passes on zeros; the bound refuses (`None`) instead of
    /// giving 0, and the same patch at weight 1 is refused as off the cylinder.
    #[test]
    fn tiny_weights_give_no_gap_bound() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        // the patch made at weight 1 (the constructor refuses tiny weights), then every
        // homogeneous point `(P w, w)` scaled to weight `w`
        let patch = |w: f64| {
            let made = BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 1,
                v_degree: 1,
                control_points: &[
                    Point3::new(2.0, 0.0, 0.0),
                    Point3::new(2.0, 1.0, 0.0),
                    Point3::new(2.0, 0.0, 1.0),
                    Point3::new(2.0, 1.0, 1.0),
                ],
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[2, 2],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&[1.0; 4]),
                uv_domain: None,
            })
            .unwrap();
            let mut nurb = made.gw_nurb().unwrap().clone();
            let net: Vec<Vec<CPoint>> = nurb
                .cpts()
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|c| {
                            let weight = if c.w == NOW { 1.0 } else { c.w };
                            let scale = w / weight;
                            CPoint {
                                x: c.x * scale,
                                y: c.y * scale,
                                z: c.z * scale,
                                w,
                            }
                        })
                        .collect()
                })
                .collect();
            let (u, v) = (nurb.u_knots().to_vec(), nurb.v_knots().to_vec());
            nurb.set_cpts_and_knots(net, u, v).unwrap();
            let scaled = BSplineSurface::from_nurb(nurb, false);
            // the premise: the stored weights are `w`
            for c in scaled.gw_nurb().unwrap().rows().flatten() {
                assert_eq!(c.w.to_bits(), w.to_bits(), "{c:?}");
            }
            scaled
        };
        let cylinder = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 1.0,
            tan_angle: 0.0,
        };
        assert_eq!(
            implicit::distance_bound(&patch(1e-200), &cylinder, [0.0, 0.0]).unwrap(),
            None
        );
        assert_eq!(
            implicit::distance_bound(&patch(1.0), &cylinder, [0.0, 0.0]).unwrap(),
            None
        );
    }

    /// [`extension_within`] holds the face's surface as the executive extends it, corners
    /// included: the box's top (z = 3, x 0 to 1, y 0 to 2) with a margin of 1 is extended on
    /// every side, so its corners move 1 along both sides at once, to (2, 3, 3) and the
    /// like, √1.5² + 2² = 2.5 from the face's centre, past the face's box's farthest corner
    /// plus the margin (√1.25 + 1 ≈ 2.118). The bound covers every corner of the extension,
    /// evaluated on the surface.
    #[test]
    fn a_faces_extension_is_held_at_its_corners() {
        let mut k = Kernel::default();
        let (b, _) = box_faceuses(&mut k, false);
        let (top, _) = box_face(&b, Vec3::Z);
        let found = LocalReach {
            reach: 1.0,
            ..LocalReach::default()
        };
        let within = extension_within(&k, &b, top, &[], &found, b.tolerance(), &Rounds::ALL)
            .unwrap()
            .unwrap();
        let centre = Vec3::new(0.5, 1.0, 3.0);
        let surface = b.face(top).unwrap().surface.as_ref().unwrap();
        let extension = extended_by_margin(&k, surface, 1.0, &[]).unwrap();
        let d = extension.natural_uv_domain_with_nurb(&k).unwrap();
        let mut farthest = 0.0_f64;
        for u in [d.min.x, d.max.x] {
            for v in [d.min.y, d.max.y] {
                let p = extension.evaluate_point(&k, Point2::new(u, v)).unwrap();
                farthest = farthest.max((p - centre).length());
            }
        }
        // the extension reaches a corner 2.5 away, past a scalar margin's 2.118: the face's
        // net box's farthest corner plus the margin
        assert!(farthest >= 2.5 - 1e-9, "{farthest}");
        let domain = crate::topology::face::p2::uv_domain(&b, top).unwrap();
        let bx = surface
            .calculate_bounding_box(&k, &domain, [true, false, false], false)
            .unwrap()
            .normal_box
            .unwrap();
        let reach = |lo: f64, hi: f64, c: f64| (lo - c).abs().max((hi - c).abs());
        let scalar = Vec3::new(
            reach(bx.min.x, bx.max.x, centre.x),
            reach(bx.min.y, bx.max.y, centre.y),
            reach(bx.min.z, bx.max.z, centre.z),
        )
        .length()
            + 1.0;
        assert!(scalar < farthest, "{scalar} vs {farthest}");
        assert!(
            within(centre) >= farthest,
            "{} < {farthest}",
            within(centre)
        );
    }

    /// #22808: `(Exact::Plane, Exact::Net)` edge bounds are cached in [`EdgeBounds`] across
    /// both faces of a shared edge and converge in far fewer pieces via linear-predictor
    /// Krawczyk (no `MAX_INTERVALS` explosion on a vertically moved plane meeting a curved
    /// bare net).
    #[test]
    fn plane_net_edge_bound_caches_and_converges_without_box_wrapping_explosion() {
        let mut k = Kernel::default();
        let (b, round, _, bottom) = rounded_cube(&mut k);
        let net_surf = bare_net(&k, &b, round);
        let moved_bottom = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(0.0, 0.0, -2.0),
            Vec3::Z,
        ));
        let moved = [(bottom, &moved_bottom)];
        let kept = [(round, &net_surf)];
        let mut held = EdgeBounds::default();
        let r_round = local_extension_reach(
            &k,
            &b,
            faceuse_of(&b, round),
            &moved,
            &kept,
            1e-3,
            &mut held,
        )
        .unwrap()
        .unwrap();
        let cached_after_round = held.held();
        assert!(
            cached_after_round > 0,
            "plane-net edge bound must be cached"
        );
        assert!(bounds(&b, r_round.reach, 2.0), "{}", r_round.reach);
        let r_bottom = local_extension_reach(
            &k,
            &b,
            faceuse_of(&b, bottom),
            &moved,
            &kept,
            1e-3,
            &mut held,
        )
        .unwrap()
        .unwrap();
        assert!(bounds(&b, r_bottom.reach, 2.0), "{}", r_bottom.reach);

        // Verify direct piece count on a closed curved bare net (a seamed cylinder's side
        // meeting its vertically moved bottom cap) stays tiny (well below MAX_INTERVALS =
        // 16,384) via linear-predictor Krawczyk and the second call with the same `EdgeBounds`
        // evaluates zero pieces.
        let (cb, side, caps, _, _) = seamed_cylinder(&mut k, 2.0);
        let cbottom = caps
            .into_iter()
            .find(|&f| {
                let Some(SurfaceKind::Plane(p)) =
                    cb.face(f).unwrap().surface.as_ref().map(Surface::kind)
                else {
                    return false;
                };
                p.position().origin().z.abs() < 1e-6
            })
            .unwrap();
        let closed_net_surf = bare_net(&k, &cb, side);
        let Some(Exact::Net(net)) = exact_class(&k, &closed_net_surf, cb.tolerance()).unwrap()
        else {
            panic!("a closed bare net");
        };
        assert!(net.is_closed(), "seamed cylinder bare net must be closed");
        let arc = edge_between(&cb, cbottom, side);
        let plane = Tangent {
            point: Vec3::new(0.0, 0.0, -2.0),
            normal: Vec3::Z,
            raw: Vec3::Z,
        };
        let mut surfaces = exact_bits(&Exact::Plane(plane)).unwrap();
        surfaces.extend(exact_bits(&Exact::Net(net.clone())).unwrap());
        let calls = std::cell::Cell::new(0_usize);
        let guess = std::cell::Cell::new(None);
        let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
            calls.set(calls.get() + 1);
            Ok(plane_net_piece(over, mid, dt, plane, &net, &guess))
        };
        let pair = EdgeQuantity::Meeting(Some(cbottom.min(side)), Some(cbottom.max(side)));
        let mut cache = EdgeBounds::default();
        let (reach, apart, _) = edge_interval_maximum(
            &Kernel::default(),
            &cb,
            arc,
            &piece,
            1e-3,
            &mut cache,
            pair,
            Some(&surfaces),
        )
        .unwrap()
        .unwrap();
        let first_calls = calls.get();
        assert!(
            reach >= 2.0 - cb.tolerance() && reach <= 2.0 + 1e-3 && !apart,
            "{reach}"
        );
        // Full 360° closed cylinder edge (4× a quarter-turn fillet): linear predictor keeps
        // piece count bounded well below 2048 (vs >60k under box-wrapping explosion).
        assert!(
            first_calls < 2048,
            "linear-predictor plane_net_piece should converge in < 2048 pieces on a full 360° edge at 1e-3 tol, took {first_calls}"
        );
        let (cached_reach, _, _) = edge_interval_maximum(
            &Kernel::default(),
            &cb,
            arc,
            &piece,
            1e-3,
            &mut cache,
            pair,
            Some(&surfaces),
        )
        .unwrap()
        .unwrap();
        assert_eq!(cached_reach.to_bits(), reach.to_bits());
        assert_eq!(
            calls.get(),
            first_calls,
            "second plane-net lookup must hit EdgeBounds with 0 piece evaluations"
        );
    }

    /// #36371: a revolved top moved `d`, beside the end plane of its part turn. The plane holds
    /// the axis, so it holds the meridian edge and the edge's normals: in every normal section
    /// the moved net meets it `|d|` from the edge point, along the whole edge. The root moves
    /// along the edge as fast as the edge point, so a box about the still root was as wide as
    /// that motion; on these doubly curved nets it certified only pieces so short that the edge
    /// ran past [`MAX_INTERVALS`] and had no bound. With the motion taken out, and each
    /// piece's meeting looked for from its own edge point where the start carried from a distant
    /// piece leads nowhere, it is bounded in a small part of them. The tops: the arc of radius 25 about (25, 0) from (40, 20) to
    /// (10, 20), whose turn is the horn torus with no label, and a wavy cubic of two spans.
    #[test]
    #[allow(clippy::many_single_char_names)] // coordinates and weights
    fn a_revolved_tops_meridian_on_its_end_plane_is_bounded_in_few_pieces() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as Patch;
        use crate::surface::offset_surface::OffsetSurface;
        // the arc's middle control point is on both end tangents, 25 / cos from its centre
        let cos = 0.8;
        let arc = (
            2,
            vec![
                [10.0, 20.0, 1.0],
                [25.0, 25.0 / cos, cos],
                [40.0, 20.0, 1.0],
            ],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        );
        let wave = (
            3,
            [
                [10.0, 20.0],
                [17.0, 26.0],
                [25.0, 20.0],
                [33.0, 25.0],
                [40.0, 20.0],
            ]
            .map(|[r, z]| [r, z, 1.0])
            .to_vec(),
            vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        );
        let half = core::f64::consts::FRAC_1_SQRT_2;
        let turn = [[1.0, 0.0, 1.0], [1.0, 1.0, half], [0.0, 1.0, 1.0]];
        let k = Kernel::default();
        let tolerance = 1e-5;
        for (name, (degree, profile, knots)) in [("arc", arc), ("wave", wave)] {
            let rows = profile
                .iter()
                .map(|&[r, z, w]| {
                    turn.iter()
                        .map(|&[x, y, t]| {
                            CPoint::new(r * x * w * t, r * y * w * t, z * w * t, w * t)
                        })
                        .collect()
                })
                .collect();
            let round = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            let patch = Patch::new(rows, degree, 2, knots.clone(), round).unwrap();
            let top = Surface::from(BSplineSurface::from_gw_nurb(&patch));
            let edge = NurbsCurve {
                p: degree,
                n: profile.len(),
                u: knots,
                pw: profile
                    .iter()
                    .flat_map(|&[r, z, w]| [r * w, 0.0, z * w, w])
                    .collect(),
            };
            let end = Tangent {
                point: Vec3::ZERO,
                normal: Vec3::Y,
                raw: Vec3::Y,
            };
            for d in [1.0_f64, -1.0, 0.01] {
                let moved = OffsetSurface::new(&k, d, top.clone(), true, 0).unwrap();
                let Some(Exact::Net(net)) =
                    exact_class(&k, &Surface::from(moved), tolerance).unwrap()
                else {
                    panic!("{name} {d}: a moved net");
                };
                let pieces = std::cell::Cell::new(0_usize);
                let guess = std::cell::Cell::new(None);
                let piece = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
                    pieces.set(pieces.get() + 1);
                    Ok(plane_net_piece(over, mid, dt, end, &net, &guess))
                };
                let whole = crate::geom::extent1d::Extent1d::from_raw(0.0, 1.0);
                let found =
                    interval_maximum(&k, &edge, whole, &piece, tolerance, Slack::Attained).unwrap();
                let pieces = pieces.get();
                let Some((reach, apart, _)) = found else {
                    panic!("{name} {d}: no certified bound after {pieces} pieces");
                };
                assert!(!apart, "{name} {d}");
                // at least the meeting's distance, and at most as much again
                let by = d.abs();
                let within = reach >= by - 1e-12 && reach <= 2.0 * by + tolerance;
                assert!(within, "{name} {d}: {reach}");
                assert!(pieces < MAX_INTERVALS / 16, "{name} {d}: {pieces} pieces");
            }
        }
    }

    fn cone_of(origin: Vec3, axis: Vec3, radius: f64, tan_angle: f64) -> Implicit {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        }
    }

    fn flat(point: Vec3, raw: Vec3) -> Tangent {
        Tangent {
            point,
            normal: raw.unitize().unwrap(),
            raw,
        }
    }

    /// No corner of `plane`, `a` and `c` is proved from `p` by the three-equation certificate.
    fn uncertified(plane: Tangent, a: &Implicit, c: &Implicit, p: Vec3) -> bool {
        let section = quadric::Section::corner(p, plane.point, plane.raw);
        quadric::meet(&Kernel::default(), a, c, section, section, Ivl::from(0.0))
            .unwrap()
            .is_none()
    }

    /// A round r 5 about the vertical through (15, 15) and the wall x = 20 it rounds touch along
    /// the ruling x = 20, y = 15, where the round's gradient is the wall's normal: the three
    /// gradients are dependent at any corner on it, and the certificate proves none. The corner is
    /// where the ruling meets the third face. From the vertex (20, 15, 0):
    ///
    /// - a ball r 5 about (17, 15, −3) is crossed at z = −3 ± 4 (3² + 4² = 5²): 1 away;
    /// - a cylinder r 5 along x through (y 15, z −3) is crossed at z = −3 ± 5: 2 away;
    /// - drafted 1 in 8 about z = 0, the wall is x = 20 − z/8 and the round the cone
    ///   r = 5 − z/8, tangent along x = 20 − z/8, y = 15. On it the ball is
    ///   (3 − z/8)² + (z + 3)² = 25, (65/64) z² + 5.25 z − 7 = 0, z = (√56 − 5.25) / 2.03125,
    ///   at z √65 / 8 along the ruling.
    ///
    /// The same far from the origin. Each bound holds the corner and is within the B-rep's
    /// tolerance of it.
    #[test]
    fn a_plane_tangent_to_a_round_along_a_ruling_meets_a_third_face_on_the_ruling() {
        let tolerance = 1e-5;
        let held = |reach: Option<f64>, want: f64| {
            reach.is_some_and(|r| (want - 1e-12..=want + tolerance).contains(&r))
        };
        for shift in [Vec3::ZERO, Vec3::new(300.0, -120.0, 45.0)] {
            let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z) + shift;
            let p = at(20.0, 15.0, 0.0);
            let wall = flat(at(20.0, 0.0, 0.0), Vec3::X);
            let round = cone_of(at(15.0, 15.0, 0.0), Vec3::Z, 5.0, 0.0);
            let ball = Implicit::Sphere {
                centre: at(17.0, 15.0, -3.0),
                radius: 5.0,
            };
            let across = cone_of(at(0.0, 15.0, -3.0), Vec3::X, 5.0, 0.0);
            for (third, want) in [(&ball, 1.0), (&across, 2.0)] {
                assert!(uncertified(wall, &round, third, p), "{shift:?} {want}");
                for (a, c) in [(&round, third), (third, &round)] {
                    let reach = tangent_ruling_meet(wall, a, c, p, tolerance);
                    assert!(held(reach, want), "{shift:?} {want}: {reach:?}");
                }
            }
            let leaning = flat(at(20.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.125));
            let drafted = cone_of(at(15.0, 15.0, 0.0), Vec3::Z, 5.0, -0.125);
            let want = (sqrt(56.0) - 5.25) / 2.03125 * sqrt(65.0) / 8.0;
            assert!(uncertified(leaning, &drafted, &ball, p), "{shift:?}");
            let reach = tangent_ruling_meet(leaning, &drafted, &ball, p, tolerance);
            assert!(held(reach, want), "{shift:?} drafted: {reach:?}");
        }
    }

    /// What [`tangent_ruling_meet`] takes and leaves, on the round r 5 about (15, 15), the ball r 5
    /// about (17, 15, −3) and the vertex (20, 15, 0) of the test above, at a tolerance of 1e-5:
    ///
    /// - a wall 0.1 into the round (x = 19.9) crosses it at an angle: not taken;
    /// - a wall half the tolerance into it (x = 20 − δ, δ = 5e-6) is within the tolerance of
    ///   the ruling: its section is the two lines y = 15 ± w, w² = 25 − (5 − δ)², which the
    ///   ball crosses at z = −3 + √(25 − (3 − δ)² − w²); the bound holds that corner, the
    ///   strip's width past it (far below the other root, 7 away);
    /// - a wall half the tolerance off the round misses it: the bound is the ruling's, 1;
    /// - a wall twice the tolerance into or off the round: not taken;
    /// - a plane square to two vertical cylinders (a notch in a rim, solidcraft#29693) has
    ///   no ruling to touch: not taken;
    /// - a ball r 2.9 is 0.1 short of the ruling, which runs 3 from its centre: no meeting;
    ///   one half the tolerance short touches it at (20, 15, −3), 3 away, and one r 3 has a
    ///   double root there, bounded with the square root of its enclosure;
    /// - a cone whose apex (r 5 at z 0, 10 in 1: z = 0.5) lies between the vertex and the
    ///   ball has no one nappe over the band: not taken.
    #[test]
    fn a_ruling_is_taken_only_where_the_plane_touches_it_within_the_tolerance() {
        let tolerance = 1e-5;
        let p = Vec3::new(20.0, 15.0, 0.0);
        let round = cone_of(Vec3::new(15.0, 15.0, 0.0), Vec3::Z, 5.0, 0.0);
        let ball = |radius: f64| Implicit::Sphere {
            centre: Vec3::new(17.0, 15.0, -3.0),
            radius,
        };
        let wall = |x: f64| flat(Vec3::new(x, 0.0, 0.0), Vec3::X);
        let reach = |plane: Tangent, a: &Implicit, c: &Implicit| {
            tangent_ruling_meet(plane, a, c, p, tolerance)
        };
        assert_eq!(reach(wall(19.9), &round, &ball(5.0)), None);
        let delta = 5e-6;
        let w2 = 25.0 - (5.0 - delta) * (5.0 - delta);
        let z = -3.0 + sqrt(25.0 - (3.0 - delta) * (3.0 - delta) - w2);
        let corner = sqrt(delta * delta + w2 + z * z);
        let inside = reach(wall(20.0 - delta), &round, &ball(5.0)).unwrap();
        assert!((corner - 1e-12..1.05).contains(&inside), "{inside}");
        let outside = reach(wall(20.0 + delta), &round, &ball(5.0)).unwrap();
        assert!(
            (1.0 - 1e-12..=1.0 + tolerance).contains(&outside),
            "{outside}"
        );
        for x in [20.0 - 2e-5, 20.0 + 2e-5] {
            assert_eq!(reach(wall(x), &round, &ball(5.0)), None, "{x}");
        }
        let notch = cone_of(Vec3::new(15.0, 21.0, 0.0), Vec3::Z, 1.2, 0.0);
        let top = flat(Vec3::ZERO, Vec3::Z);
        let on_both = Vec3::new(15.0, 20.0, 0.0);
        assert_eq!(
            tangent_ruling_meet(top, &round, &notch, on_both, tolerance),
            None
        );
        assert_eq!(reach(wall(20.0), &round, &ball(2.9)), None);
        let short = reach(wall(20.0), &round, &ball(3.0 - delta)).unwrap();
        assert!((3.0 - 1e-12..=3.0 + tolerance).contains(&short), "{short}");
        let touching = reach(wall(20.0), &round, &ball(3.0)).unwrap();
        assert!((3.0 - 1e-12..3.01).contains(&touching), "{touching}");
        let steep = cone_of(Vec3::new(15.0, 15.0, 0.0), Vec3::Z, 5.0, -10.0);
        let beside = flat(Vec3::new(20.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 10.0));
        assert_eq!(reach(beside, &steep, &ball(5.0)), None);
    }

    /// A cone's stored axis far from unit length is no cone: about the axis (0, 0, 1.5) the round
    /// of the tests above is x² + y² − 1.25 z² = 25 (about its own origin), which the wall x = 20
    /// cuts in the two lines y − 15 = ±√1.25 z through the vertex, not along a ruling; they cross
    /// the ball where 2.25 z² + 6 z − 7 = 0, at 1.5 z = 1.3166 from the vertex, and the straight
    /// ruling's 1 would be short of it. The bound on the section's bend holds only for |1 − a·a|
    /// below 1 (past it its divisor is negative), so an axis with a·a at 2 or more is not taken.
    #[test]
    fn a_ruling_is_not_taken_on_a_cone_whose_axis_is_far_from_unit_length() {
        let tolerance = 1e-5;
        let p = Vec3::new(20.0, 15.0, 0.0);
        let wall = flat(Vec3::new(20.0, 0.0, 0.0), Vec3::X);
        let ball = Implicit::Sphere {
            centre: Vec3::new(17.0, 15.0, -3.0),
            radius: 5.0,
        };
        for long in [1.5, 2.0, -1.5] {
            let round = cone_of(
                Vec3::new(15.0, 15.0, 0.0),
                Vec3::new(0.0, 0.0, long),
                5.0,
                0.0,
            );
            for (a, c) in [(&round, &ball), (&ball, &round)] {
                assert_eq!(
                    tangent_ruling_meet(wall, a, c, p, tolerance),
                    None,
                    "axis length {long}"
                );
            }
        }
    }

    /// The pedestal corners of a pillow block drafted 1° about z = 62 (its housing's top), with the
    /// surfaces as the drafted body holds them (to the last digit: the round's two readings differ
    /// by how it was built). `t = tan 1°`.
    ///
    /// - The housing: a cylinder along y, radius `R = 22 / (√(1 + t²) − t)` about z = 62 − R,
    ///   so that it stays tangent to the drafted walls x = ±(22 + (62 − z) t).
    /// - The pedestal's corner rounds: cones about the verticals through (±21, ±19),
    ///   r = 1 + (62 − z) t.
    /// - At (−21, 20, 40 + √43) the end wall y = 20 + (62 − z) t touches the round along
    ///   x = −21, which crosses the housing where (z − 62 + R)² = R² − 21²: the corner is at
    ///   (−21, 20 + (62 − z) t, z).
    /// - At (22, −19, 40) the wall x = 22 + (62 − z) t touches the round along y = −19 and
    ///   the housing along the line through (R cos 1°, ·, 62 − R + R sin 1°): the corner is
    ///   where the two rulings cross. A double root: bounded with the square root of the
    ///   strip's width along the ruling (√(2 R W), under 1e-2 for a width W of 1e-6),
    ///   which is square to the corner's 0.384 from the vertex, so within 1e-4 of it.
    ///
    /// The certificate proves neither.
    #[test]
    fn a_drafted_pillows_pedestal_corners_meet_on_the_rounds_rulings() {
        let tolerance = 1e-5;
        let t = det::tan(1.0_f64.to_radians());
        let big = 22.0 / (sqrt(1.0 + t * t) - t);
        let low = 62.0 - big;
        let housing = |x: f64| {
            cone_of(
                Vec3::new(x, -20.0, 39.61263735461325),
                Vec3::new(0.0, 0.9999999999999999, -0.0),
                22.38736264538675,
                0.0,
            )
        };
        // the end wall's corner
        let end = flat(
            Vec3::new(22.0, 20.872620321864176, 12.007615242180433),
            Vec3::new(0.0, 0.9998476951563914, 0.01745240643728352),
        );
        let z = low + sqrt(big * big - 441.0);
        let old = Vec3::new(-21.0, 20.0, 40.0 + sqrt(43.0));
        let want = (Vec3::new(-21.0, 20.0 + (62.0 - z) * t, z) - old).length();
        let exact = cone_of(
            Vec3::new(-21.0, 19.0, 62.0),
            Vec3::Z,
            1.0,
            -0.017455064928217585,
        );
        let noisy = cone_of(
            Vec3::new(-20.999999999999993, 18.999999999999368, 62.0),
            Vec3::new(
                -4.0194249192976084e-19,
                -2.8421709427561622e-14,
                1.0000000000000002,
            ),
            1.00000000000001,
            -0.017455064928217585,
        );
        let barrel = housing(1.68087355480506e-15);
        for round in [&exact, &noisy] {
            assert!(uncertified(end, &barrel, round, old), "{round:?}");
            let reach = tangent_ruling_meet(end, &barrel, round, old, tolerance);
            assert!(
                reach.is_some_and(|r| (want - 1e-9..=want + tolerance).contains(&r)),
                "{round:?}: {reach:?} against {want}"
            );
        }
        // the side wall's corner, on the seam
        let side = flat(
            Vec3::new(22.872620321864176, -20.0, 12.007615242180435),
            Vec3::new(0.9998476951563913, -0.0, 0.017452406437283522),
        );
        let round = cone_of(
            Vec3::new(21.0, -19.0, 62.000000000000014),
            Vec3::new(0.0, -0.0, -1.0),
            1.0,
            0.017455064928217585,
        );
        let barrel = housing(-1.9354956470589017e-15);
        let seam = Vec3::new(22.0, -19.0, 40.0);
        let (sine, cosine) = (t / sqrt(1.0 + t * t), 1.0 / sqrt(1.0 + t * t));
        let want = (Vec3::new(big * cosine, -19.0, low + big * sine) - seam).length();
        assert!(uncertified(side, &barrel, &round, seam));
        let reach = tangent_ruling_meet(side, &barrel, &round, seam, tolerance);
        assert!(
            reach.is_some_and(|r| (want - 1e-9..want + 1e-4).contains(&r)),
            "{reach:?} against {want}"
        );
    }

    /// The bound [`corner`] finds at `vertex` for the face `own`, the faces of `moved` taking
    /// the surfaces given with them.
    fn corner_at(
        k: &Kernel,
        b: &Brep,
        own: FaceId,
        vertex: crate::topology::VertexId,
        moved: &[(FaceId, &Surface)],
    ) -> Result<LocalReach> {
        let tolerance = b.tolerance();
        let is_moved = |f: Option<FaceId>| f.is_some_and(|f| moved.iter().any(|(m, _)| *m == f));
        let refuse =
            || Failure::new(LOCAL_OP, OffsetFailure::ReachUncertified { face: own }).into_error();
        let mut class_of = |b: &Brep, face: Option<FaceId>| -> Result<Exact> {
            let face = face.ok_or_else(refuse)?;
            let surface = match moved.iter().find(|(f, _)| *f == face) {
                Some((_, s)) => *s,
                None => b.face(face)?.surface.as_ref().ok_or_else(refuse)?,
            };
            exact_class(k, surface, tolerance)?.ok_or_else(refuse)
        };
        let at = Corner {
            vertex,
            own: Some(own),
            tangent_sine: det::sin(1e-3),
            tolerance,
        };
        let mut found = LocalReach::default();
        corner(
            k,
            b,
            &at,
            &is_moved,
            &mut class_of,
            &mut |_: &Brep, _: Option<FaceId>| -> Result<Option<Implicit>> { Ok(None) },
            &refuse,
            &mut found,
            &mut Vec::new(),
        )?;
        Ok(found)
    }

    /// The rounded cube's bottom given a dome, the ball r 50 about (10, 10, −48): at the vertex
    /// (20, 15, 0), where the side x = 20 is tangent to the round along x = 20, y = 15, the three
    /// surfaces meet where that ruling crosses the ball, 10² + 5² + (z + 48)² = 50², z = √2375 − 48
    /// above the vertex. That corner had no certified bound (the round's gradient is the side's
    /// normal there). It is the round's whole reach: along its arc on the bottom the dome is lower
    /// (√(2500 − 2 (5 + 5/√2)²) − 48 at the middle). The side's is where its edge on the bottom is
    /// highest under the dome, at y = 10: √2400 − 48.
    ///
    /// Drafted 1 in 8 about z = 0 (the side x = 20 − z/8, the round the cone r = 5 − z/8 about
    /// the same axis, all three faces moved), the ruling x = 20 − z/8, y = 15 crosses the dome
    /// where (10 − z/8)² + 25 + (z + 48)² = 2500, (65/64) z² + 93.5 z − 71 = 0, at z √65 / 8
    /// along it.
    #[test]
    fn a_corner_on_a_rounds_tangent_ruling_under_a_dome_is_reached_on_the_ruling() {
        use crate::primitive::api_primitives::{create_cone_surface, create_sphere};
        let mut k = Kernel::default();
        let (b, round, side, bottom) = rounded_cube(&mut k);
        let ball = create_sphere(&mut k, Point3::new(10.0, 10.0, -48.0), 50.0).unwrap();
        let whole = bp1::faces(&ball, None).unwrap()[0];
        let dome = ball.face(whole).unwrap().surface.clone().unwrap();
        let (s, e) = edge::start_end_vertices(&b, edge_between(&b, side, round)).unwrap();
        let vertex = [s, e]
            .into_iter()
            .flatten()
            .find(|&v| crate::topology::vertex::point(&b, v).unwrap().z == 0.0)
            .unwrap();
        let want = sqrt(2375.0) - 48.0;
        let moved = [(bottom, &dome)];
        for own in [side, round, bottom] {
            let found = corner_at(&k, &b, own, vertex, &moved).unwrap();
            assert!(bounds(&b, found.reach, want), "{own:?}: {found:?}");
        }
        // (solidcraft#39008) The reach takes the meeting that crosses as the faces did before
        // the move. The box's bottom looks down and the top of the ball looks up: as the bottom's
        // new surface the dome is the bottom turned over, and the meeting that crosses as before
        // is the ball's far side, √2375 + 48 along the ruling. The motion of a face that turns it
        // by a right angle or more says so (`MovedSupport::turned_over`), and the reach is then
        // told nothing of before, as here.
        let found = reach_of_turned_over(&k, &b, round, &moved);
        assert!(bounds(&b, found.reach, want), "{found:?}");
        let found = reach_of_turned_over(&k, &b, side, &moved);
        assert!(bounds(&b, found.reach, sqrt(2400.0) - 48.0), "{found:?}");
        // drafted: every face at the vertex moves
        let leaning = Surface::from(crate::surface::plane::Plane::from_normal(
            Point3::new(20.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.125).unitize().unwrap(),
        ));
        let cone = Surface::from(
            create_cone_surface(&k, Point3::new(15.0, 15.0, -1.0), 5.125, 2.25, 23.0).unwrap(),
        );
        let moved = [(bottom, &dome), (side, &leaning), (round, &cone)];
        let z = (sqrt(93.5 * 93.5 + 4.0 * (65.0 / 64.0) * 71.0) - 93.5) / (2.0 * 65.0 / 64.0);
        let want = z * sqrt(65.0) / 8.0;
        for own in [side, round, bottom] {
            let found = corner_at(&k, &b, own, vertex, &moved).unwrap();
            assert!(bounds(&b, found.reach, want), "{own:?}: {found:?}");
        }
    }

    /// The drafted pillow's housing and the round beside it, as the refused run's trace has them
    /// (the housing R 22.387 about y, the round the cone r = 1 + (62 − z) tan 1° about the vertical
    /// through (21, 19)), with a straight edge: from the old seam corner (22, 19, 40) along the old
    /// edge's tangent there, (0, 1, √22) / √23, for 0.008, by its length. Both surfaces are tangent
    /// to the drafted wall where it meets them, at (R cos 1°, 19, 62 − R + R sin 1°), so they touch
    /// there and cross along two branches through it; the edge's section through that point is
    /// 0.003277 along it.
    ///
    /// Returns the two surfaces, the edge, that section's parameter and the point's distance
    /// from the edge in it, 0.383954.
    fn pillow_seam_edge() -> (Implicit, Implicit, NurbsCurve, f64, f64) {
        let housing = cone_of(
            Vec3::new(-1.9354956470589017e-15, -20.0, 39.61263735461325),
            Vec3::new(0.0, 0.9999999999999999, -0.0),
            22.38736264538675,
            0.0,
        );
        let round = cone_of(
            Vec3::new(21.0, 19.0, 62.000000000000014),
            Vec3::new(0.0, 0.0, -1.0),
            1.0,
            0.017455064928217585,
        );
        let t = det::tan(1.0_f64.to_radians());
        let big = 22.0 / (sqrt(1.0 + t * t) - t);
        let (sine, cosine) = (t / sqrt(1.0 + t * t), 1.0 / sqrt(1.0 + t * t));
        let touch = Vec3::new(big * cosine, 19.0, 62.0 - big + big * sine);
        let length = 0.008;
        let from = Vec3::new(22.0, 19.0, 40.0);
        let along = Vec3::new(0.0, 1.0, sqrt(22.0)).unitize().unwrap();
        let to = from + along * length;
        let edge = NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, length, length],
            pw: vec![from.x, from.y, from.z, 1.0, to.x, to.y, to.z, 1.0],
        };
        let at = (touch - from).dot(along);
        let near = (touch - (from + along * at)).length();
        (housing, round, edge, at, near)
    }

    /// The point and tangent of `edge` over the piece from `t0` to `t1` and at its middle,
    /// and the piece about its middle, as [`interval_maximum`] gives them to a piece's bound.
    fn piece_of(edge: &NurbsCurve, t0: f64, t1: f64) -> ((Dv, Dv), (Dv, Dv), Ivl) {
        let tm = 0.5 * (t0 + t1);
        let over = point_and_tangent(edge, Ivl::new(t0, t1)).unwrap().unwrap();
        let mid = point_and_tangent(edge, Ivl::from(tm)).unwrap().unwrap();
        (over, mid, Ivl::checked(t0 - tm, t1 - tm))
    }

    /// On [`pillow_seam_edge`], the certificate proves no piece that holds the section through the
    /// point where the housing and the round touch (the two meetings are one double root there). A
    /// piece no longer than the tolerance is bounded from an end whose section is proved, by the
    /// meeting's distance there and its own length:
    ///
    /// - 0.9 of the tolerance long about that section: both its ends are proved;
    /// - one that ends on that section, or a tenth of the tolerance from it: bounded too (the
    ///   value is checked, not which end was proved);
    /// - 1.1 of the tolerance long: not bounded, and nor is one a thousandth of the
    ///   tolerance long about that section, in which no section is proved.
    #[test]
    fn a_piece_no_longer_than_the_tolerance_is_bounded_by_a_proved_end() {
        let k = Kernel::default();
        let tolerance = 1e-5;
        let (housing, round, edge, at, near) = pillow_seam_edge();
        let certificate = |t0: f64, t1: f64| {
            let (over, mid, dt) = piece_of(&edge, t0, t1);
            quadric_pair_piece(&k, over, mid, dt, &housing, &round).unwrap()
        };
        let short = |t0: f64, t1: f64| {
            let (over, mid, dt) = piece_of(&edge, t0, t1);
            quadric_pair_short_piece(&k, over, mid, dt, &housing, &round, tolerance).unwrap()
        };
        let pieces = [
            (at - 4.5e-6, at + 4.5e-6),
            (at, at + 8e-6),
            (at - 8e-6, at),
            (at - 1e-6, at + 4e-6),
        ];
        for (t0, t1) in pieces {
            assert_eq!(certificate(t0, t1), PieceBound::Unknown, "{t0} {t1}");
            match short(t0, t1) {
                PieceBound::Value {
                    upper,
                    lower,
                    crosses: false,
                } => {
                    assert!(near <= upper && upper < near + 1.5e-5, "{t0} {t1}: {upper}");
                    assert!(near - 1e-6 < lower && lower <= upper, "{t0} {t1}: {lower}");
                }
                other => panic!("{t0} {t1}: {other:?}"),
            }
        }
        assert_eq!(short(at - 5.5e-6, at + 5.5e-6), PieceBound::Unknown);
        assert_eq!(short(at - 5e-9, at + 5e-9), PieceBound::Unknown);
    }

    /// [`pillow_seam_edge`]'s edge had no bound: the pieces beside the section where the two
    /// surfaces touch are proved ever smaller, and the count runs out. Taken again it is bounded,
    /// within 1e-4 of the touching point's distance 0.383954: the reach falls along the edge, from
    /// 0.384009 at its start (MEASURED in floating point), and the bound is within the tolerance of
    /// that. Not marked as crossing.
    #[test]
    fn two_quadrics_that_touch_in_one_section_of_their_edge_are_bounded_across_it() {
        let k = Kernel::default();
        let tolerance = 1e-5;
        let (housing, round, edge, _, near) = pillow_seam_edge();
        let interval = crate::geom::extent1d::Extent1d::from_raw(0.0, 0.008);
        let certificate = |over, mid, dt| quadric_pair_piece(&k, over, mid, dt, &housing, &round);
        assert_eq!(
            interval_maximum(
                &k,
                &edge,
                interval,
                &certificate,
                tolerance,
                Slack::Tolerance
            )
            .unwrap(),
            None
        );
        let again = quadric_pair_edge_again(&k, &housing, &round, tolerance, &|piece| {
            interval_maximum(&k, &edge, interval, piece, tolerance, Slack::Tolerance)
        })
        .unwrap();
        let Some((reach, false, false)) = again else {
            panic!("{again:?}")
        };
        assert!(
            near <= reach && reach < near + 1e-4,
            "{reach} against {near}"
        );
    }

    /// What stays without a bound when an edge is taken again:
    ///
    /// - a round r 3.5 tangent to a bore r 12 along x = 12, y = 0 (their meeting in every
    ///   section is a double root: no section is proved), on an axis a rounding off the
    ///   bore's so that no radical plane takes them, and the same round 1e-3 away;
    /// - an edge no piece of which the certificate proves on its own, though the sections
    ///   of a short piece of it are proved ([`pillow_seam_edge`]'s edge, cut down to the
    ///   0.9 of a tolerance about the section where its surfaces touch).
    #[test]
    fn two_quadrics_tangent_along_their_edge_stay_without_a_bound() {
        let k = Kernel::default();
        let tolerance = 1e-5;
        let bore = cone_of(Vec3::ZERO, Vec3::Z, 12.0, 0.0);
        let line = NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![12.0, 0.0, 0.0, 1.0, 12.0, 0.0, 1.0, 1.0],
        };
        let whole = crate::geom::extent1d::Extent1d::from_raw(0.0, 1.0);
        for x in [15.5, 15.501] {
            for axis in [Vec3::Z, Vec3::new(1.44e-13, 0.0, 1.0)] {
                let round = cone_of(Vec3::new(x, 0.0, 0.0), axis, 3.5, 0.0);
                let (over, mid, dt) = piece_of(&line, 0.5, 0.5 + 8e-6);
                assert_eq!(
                    quadric_pair_short_piece(&k, over, mid, dt, &bore, &round, tolerance).unwrap(),
                    PieceBound::Unknown,
                    "{x} {axis:?}"
                );
                let again = quadric_pair_edge_again(&k, &bore, &round, tolerance, &|piece| {
                    interval_maximum(&k, &line, whole, piece, tolerance, Slack::Tolerance)
                })
                .unwrap();
                assert_eq!(again, None, "{x} {axis:?}");
            }
        }
        let (housing, round, edge, at, _) = pillow_seam_edge();
        let (over, mid, dt) = piece_of(&edge, at - 4.5e-6, at + 4.5e-6);
        let only = |piece: &PieceFn<'_>| -> Result<Option<(f64, bool, bool)>> {
            Ok(match piece(over, mid, dt)? {
                PieceBound::Value { upper, .. } => Some((upper, false, false)),
                _ => None,
            })
        };
        assert!(only(&|over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
            quadric_pair_short_piece(&k, over, mid, dt, &housing, &round, tolerance)
        })
        .unwrap()
        .is_some());
        assert_eq!(
            quadric_pair_edge_again(&k, &housing, &round, tolerance, &only).unwrap(),
            None
        );
    }

    /// The bored slab's cap given the ball r 1 + 1/64 about (0, −1/64, z + 0.6) or (−1/64, 0, z +
    /// 0.6), `z` the height of the cap's circle on the bore (r 1 about the z axis): the ball
    /// touches the bore from inside at one point, 0.6 above the circle, and crosses it on the two
    /// curves 0.6 ± sin(α / 2) / 4 above the circle, α the angle round the axis from that point. In
    /// the circle's section through the point the two meetings are one double root, and the edge
    /// had no certified bound. Taken again it is bounded by the nearer meeting's largest distance,
    /// 0.6 at the touching point (the nearer is the one proved in each section; the farther is up
    /// to 0.85 away). Not marked as crossing. The bore's face is reached with no refusal.
    ///
    /// A ball much wider than the bore is not bounded so: r 1.25 crosses the bore too fast
    /// along the circle, and the certificate's pieces beside the touching section run past
    /// the count before they are short (MEASURED: 16,376 pieces).
    #[test]
    fn a_ball_that_touches_a_bore_at_one_point_of_their_edge_is_reached_across_it() {
        use crate::primitive::api_primitives::{create_cylinder_surface, create_sphere};
        let mut k = Kernel::default();
        let (b, bore) = spherical_bored_slab(&mut k, false);
        let (cap, rim) = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| {
                matches!(
                    exact_class(&k, b.face(f).unwrap().surface.as_ref().unwrap(), 0.0).unwrap(),
                    Some(Exact::Quadric(Implicit::Sphere { .. }))
                )
            })
            .find_map(|f| {
                crate::topology::face::p4::edges(&b, bore, None, false, None)
                    .unwrap()
                    .into_iter()
                    .find(|&e| {
                        edge::edgeuses(&b, e, None, None)
                            .unwrap()
                            .into_iter()
                            .any(|u| eu::face(&b, u).unwrap() == Some(f))
                    })
                    .map(|e| (f, e))
            })
            .unwrap();
        let (start, _) = edge::start_end_vertices(&b, rim).unwrap();
        let vertex = crate::topology::vertex::point(&b, start.unwrap()).unwrap();
        // the touching point a quarter turn or so from the circle's vertex
        let (off, height) = (1.0 / 64.0, vertex.z + 0.6);
        let centre = if vertex.x.abs() < vertex.y.abs() {
            Point3::new(-off, 0.0, height)
        } else {
            Point3::new(0.0, -off, height)
        };
        let ball = create_sphere(&mut k, centre, 1.0 + off).unwrap();
        let whole = bp1::faces(&ball, None).unwrap()[0];
        let touching = ball.face(whole).unwrap().surface.clone().unwrap();
        let same = Surface::from(
            create_cylinder_surface(&k, Point3::new(0.0, 0.0, -4.0), 1.0, 8.0).unwrap(),
        );
        let found = reach_of(&k, &b, bore, &[(cap, &touching), (bore, &same)]);
        // the bore's own reach is its other circle's: the bore given a surface again and
        // the cap kept there are met on the farther of their two circles, 2 √8 away, as
        // before
        assert!(bounds(&b, found.reach, 2.0 * sqrt(8.0)), "{found:?}");
        assert!(!found.crossing.contains(&rim), "{found:?}");
        assert!(!found.apart.contains(&rim), "{found:?}");
        // the circle itself
        let form = |surface: &Surface| match exact_class(&k, surface, 0.0).unwrap() {
            Some(Exact::Quadric(q)) => q,
            _ => panic!("a quadric"),
        };
        let (side, ball) = (form(&same), form(&touching));
        let of = EdgeQuantity::Meeting(Some(bore.min(cap)), Some(bore.max(cap)));
        let tolerance = b.tolerance();
        let again = quadric_pair_edge_again(&k, &side, &ball, tolerance, &|piece| {
            let unrecorded = &mut EdgeBounds::default();
            edge_interval_maximum(&k, &b, rim, piece, tolerance, unrecorded, of, None)
        })
        .unwrap();
        let Some((reach, false, false)) = again else {
            panic!("{again:?}")
        };
        assert!((0.6 - 1e-9..=0.6 + 1e-4).contains(&reach), "{reach}");
    }

    /// (solidcraft#35366: crossing ribs) The round tops of two ribs 8 wide and 30 high that cross
    /// at right angles, as Parting Draft's Shrink at 3° moves them (the kernel's own values, from
    /// the refused run's trace): r 2.3374 about the line along y through (0, ·, 31.6626) and about
    /// the line along x through (·, 22, 31.6626). Their radii are a rounding apart, and the
    /// second's axis is not of unit length. With them, the edge the tops met in before the draft (r
    /// 4 about the same lines at z 30) beside the first rib's wall: the arc of their ellipse in the
    /// plane x + y = 22 from (−4, 26, 30) up to the first top's seam at (−3.2715, 25.2715,
    /// 32.3016), a rational quadratic over 0 to 1.
    fn crossing_tops() -> (Implicit, Implicit, NurbsCurve) {
        let own = cone_of(
            Vec3::new(-5.033698948833091e-17, 0.0, 31.662572890307878),
            Vec3::new(0.0, 1.0, -0.0),
            2.3374271096921224,
            0.0,
        );
        let other = cone_of(
            Vec3::new(-22.0, 22.0, 31.662572890307878),
            Vec3::new(0.9999999999999999, 0.0, -0.0),
            2.337427109692122,
            0.0,
        );
        // (−4 X, 22 + 4 X, 30 + 4 Y) of the unit circle's arc from (1, 0) to the seam's
        // (cos, sin): its middle control point (1, tan of the half angle), weight cos of it
        let (cosine, sine) = (3.2714727726319097 / 4.0, 2.30162244904069 / 4.0);
        let on = |x: f64, y: f64| Vec3::new(-4.0 * x, 22.0 + 4.0 * x, 30.0 + 4.0 * y);
        let (from, to) = (on(1.0, 0.0), on(cosine, sine));
        let (middle, weight) = (on(1.0, sine / (1.0 + cosine)), sqrt(0.5 * (1.0 + cosine)));
        let edge = NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: vec![
                from.x,
                from.y,
                from.z,
                1.0,
                middle.x * weight,
                middle.y * weight,
                middle.z * weight,
                weight,
                to.x,
                to.y,
                to.z,
                1.0,
            ],
        };
        (own, other, edge)
    }

    /// (solidcraft#35366: crossing ribs) [`crossing_tops`]' two cylinders are on no radical plane
    /// (their axes are not one direction), and no exact test finds them equal: they meet within two
    /// slabs, about the planes through (0, 22, 31.6626) across x − y and x + y, each less than 1e-6
    /// thick. The thickness is `s = √E⁺`, `E⁺ = 2 L |e₁ − e₂| + |g₁ − g₂ − (r₁² − r₂²)|`:
    /// - `L`, how far a common point can be from the middle point, is `r √2` = 3.31 for axes at
    ///   right angles;
    /// - `e₁ − e₂` is how far the middle point is off the two axes: it is a floating-point point
    ///   among coordinates of 22 to 32, whose last place is 3.6e-15, and is enclosed no more
    ///   than 8 of those off an axis (MEASURED: 2.1e-14 and 2.8e-14), 4.9e-14 together at most;
    /// - `g₂ = δ₂ · 22²` = 1.07e-13: the second axis is one last place short of unit length
    ///   (`δ₂ = 1 − a₂·a₂` = 2.2e-16) and its origin is 22 from the middle point; `g₁` is 0;
    /// - the radii's term is 2.1e-15.
    ///
    /// So `s ≤ √(2 · 3.31 · 4.9e-14 + 1.07e-13 + 2.1e-15)` = 6.6e-7, on normals of length √2:
    /// 4.7e-7 either side of the plane, a twentieth of the 1e-5 a slab is kept within
    /// (`s ≤ tolerance |n|` = 1.4e-5). Every common point (taken on the first cylinder round its
    /// axis, at the two places the second holds it, in floating point: within 1e-13 of where the
    /// second's own polynomial holds it) is in one of them, and a point 1e-6 aside is in neither.
    ///
    /// Not for radii 0.003 apart, axes that pass 1e-6 from each other, parallel or nearly
    /// parallel axes, a cone, a radius or a tolerance that is no size; two unit cylinders on
    /// the x and y axes exactly are two slabs of no thickness to speak of.
    #[test]
    fn two_cylinders_of_one_radius_whose_axes_meet_to_rounding_meet_within_two_slabs() {
        let tolerance = 1e-5;
        let (own, other, _) = crossing_tops();
        let planes = quadric::Radical::crossing_cylinders(&own, &other, tolerance).unwrap();
        assert_eq!(planes.len(), 2);
        let (z0, r, r2) = (
            31.662572890307878,
            2.3374271096921224,
            2.337427109692122_f64,
        );
        let inside = |x: Vec3| -> Vec<bool> {
            planes
                .iter()
                .map(|plane| {
                    let (_, h) = plane.over(Dv::constant(x));
                    h.v.lo <= 0.0 && 0.0 <= h.v.hi
                })
                .collect()
        };
        for plane in &planes {
            let (_, h) = plane.over(Dv::constant(Vec3::new(0.0, 22.0, z0)));
            assert!(-1e-6 < h.v.lo && h.v.hi < 1e-6, "{h:?}");
            assert_eq!(plane.quadric(), &own);
            assert!(!plane.crosses());
        }
        let mut seen = [0, 0];
        for i in 0..400 {
            let theta = crate::math::PI * f64::from(i) / 200.0;
            let (x, z) = (r * det::cos(theta), z0 + r * det::sin(theta));
            let aside = r2 * r2 - (z - z0) * (z - z0);
            if aside < 0.0 {
                continue;
            }
            for sign in [-1.0, 1.0] {
                let common = Vec3::new(x, 22.0 + sign * sqrt(aside), z);
                let held = inside(common);
                assert!(held.iter().any(|&h| h), "{common:?}: {held:?}");
                if x.abs() > 0.5 {
                    assert_eq!(held.iter().filter(|&&h| h).count(), 1, "{common:?}");
                    for (count, &h) in seen.iter_mut().zip(&held) {
                        *count += usize::from(h);
                    }
                    let off = inside(common + Vec3::new(1e-6, 0.0, 0.0));
                    assert!(!off.iter().any(|&h| h), "{common:?}: {off:?}");
                }
            }
        }
        // both ellipses were met
        assert!(seen[0] > 100 && seen[1] > 100, "{seen:?}");

        let crossing =
            |a: &Implicit, b: &Implicit| quadric::Radical::crossing_cylinders(a, b, tolerance);
        let (origin, axis) = (
            Vec3::new(-22.0, 22.0, z0),
            Vec3::new(0.9999999999999999, 0.0, -0.0),
        );
        // radii 0.003 apart
        assert!(crossing(&own, &cone_of(origin, axis, 2.34, 0.0)).is_none());
        // axes that pass 1e-6 from each other
        let lifted = Vec3::new(-22.0, 22.0, z0 + 1e-6);
        assert!(crossing(&own, &cone_of(lifted, axis, r2, 0.0)).is_none());
        // parallel, and a billionth of a radian from it
        let beside = Vec3::new(3.0, 0.0, z0);
        assert!(crossing(&own, &cone_of(beside, Vec3::new(0.0, 1.0, 0.0), r, 0.0)).is_none());
        assert!(crossing(&own, &cone_of(origin, Vec3::new(1e-9, 1.0, 0.0), r, 0.0)).is_none());
        // a cone, and sizes that are none
        assert!(crossing(&own, &cone_of(origin, axis, r2, 0.01)).is_none());
        assert!(crossing(&own, &cone_of(origin, axis, 0.0, 0.0)).is_none());
        assert!(crossing(&own, &cone_of(origin, axis, f64::NAN, 0.0)).is_none());
        assert!(crossing(&own, &cone_of(origin, axis, f64::INFINITY, 0.0)).is_none());
        for none in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(quadric::Radical::crossing_cylinders(&own, &other, none).is_none());
        }
        assert!(crossing(
            &own,
            &Implicit::Sphere {
                centre: origin,
                radius: r
            }
        )
        .is_none());

        // two unit cylinders on the x and y axes: the planes x = ±y
        let (along_x, along_y) = (
            cone_of(Vec3::ZERO, Vec3::X, 1.0, 0.0),
            cone_of(Vec3::ZERO, Vec3::Y, 1.0, 0.0),
        );
        let exact = crossing(&along_x, &along_y).unwrap();
        // no thickness: the middle point is on both axes and the radii are one number, so
        // `E⁺` is what rounding outwards leaves of zero
        for plane in &exact {
            let h = plane.over(Dv::constant(Vec3::ZERO)).1.v;
            assert!(h.lo <= 0.0 && 0.0 <= h.hi && h.hi - h.lo < 1e-30, "{h:?}");
        }
        // a common point is on the plane across x − y and 1 off the other (`n = (1, 1, 0)`),
        // each to the enclosure of the normal and of the height's sum: a part of `a ∓ a` is
        // one operation, widened by 2.3e-16 of its result (`round_up`), and the height sums
        // two parts halved, each a product and a difference: under 1e-14 wide
        let on_both = Vec3::new(0.5, 0.5, sqrt(0.75));
        let heights: Vec<Ivl> = exact
            .iter()
            .map(|plane| plane.over(Dv::constant(on_both)).1.v)
            .collect();
        assert!(
            heights
                .iter()
                .any(|h| h.lo <= 0.0 && 0.0 <= h.hi && h.hi - h.lo < 1e-14),
            "{heights:?}"
        );
        assert!(
            heights
                .iter()
                .any(|h| (h.lo + 1.0).abs() < 1e-14 || (h.lo - 1.0).abs() < 1e-14),
            "{heights:?}"
        );
    }

    /// (solidcraft#35366: crossing ribs) The slabs hold the common points of the polynomials the
    /// traces solve (`u·u − (a·u)² − r²`, [`quadric::value_and_gradient`]) where a stored axis is
    /// off unit length and its origin far from the crossing: that polynomial's radius changes by
    /// `δ z² / 2r` at `z` along the axis from the origin (`δ = 1 − a·a`), which no reading of the
    /// two as cylinders sees.
    ///
    /// Two cylinders r 1 on the y and the x axis with their origins 500 away, the second's axis
    /// one last place short of 1 (`α = 1 − 2⁻⁵³`, `δ = 2⁻⁵² − 2⁻¹⁰⁶`). Their polynomials are
    /// `x² + z² − 1` and `δ (x + 500)² + y² + z² − 1`, which are both zero where
    /// `y² = x² − δ (x + 500)²`: not on the planes y = ±x, but on a curve that passes their
    /// crossing by, through `(x₀, 0, √(1 − x₀²))` with `x₀ = 500 √δ / (1 − √δ)` = 7.45e-6. That
    /// point is `α x₀` off both planes (`n∓ = (∓α, 1, 0)`) and has to be in a slab: `s ≥ α x₀`,
    /// and `s² = E⁺` is `g₂ = δ α² 500²` = 5.55e-11 and the middle point's rounding
    /// (`2 L |e₁ − e₂|` with `L` = √2, `e₂` the `500 δ` = 1.1e-13 along its axis and a few last
    /// places of 500, 5.7e-14 each: some 3e-12): `s` under 8e-6, within the 1.41e-5 a slab is
    /// kept within.
    ///
    /// With the origins 2000 away `s ≥ √δ α 2000` = 2.98e-5 is thicker than that: no slabs.
    #[test]
    fn two_crossing_cylinders_slabs_hold_the_meeting_of_an_axis_off_unit_length() {
        let tolerance = 1e-5;
        let alpha = 0.9999999999999999_f64;
        let pair = |away: f64| {
            (
                cone_of(
                    Vec3::new(0.0, -away, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                    1.0,
                    0.0,
                ),
                cone_of(
                    Vec3::new(-away, 0.0, 0.0),
                    Vec3::new(alpha, 0.0, 0.0),
                    1.0,
                    0.0,
                ),
            )
        };
        let (own, other) = pair(500.0);
        let planes = quadric::Radical::crossing_cylinders(&own, &other, tolerance).unwrap();
        assert_eq!(planes.len(), 2);
        // `√δ` is 2⁻²⁶ to its last place
        let root = sqrt(f64::EPSILON);
        let x0 = 500.0 * root / (1.0 - root);
        let common = Vec3::new(x0, 0.0, sqrt(1.0 - x0 * x0));
        assert!((x0 - 7.45e-6).abs() < 1e-8, "{x0}");
        // on both polynomials, as the traces take them
        for q in [&own, &other] {
            let at = [common.x, common.y, common.z].map(Ivl::from);
            let (f, _) = quadric::value_and_gradient(q, at).unwrap();
            assert!(f.mag() < 1e-12, "{f:?}");
        }
        let mut held = 0;
        for plane in &planes {
            // the slab's thickness, read at the origin (the middle point, to rounding)
            let h = plane.over(Dv::constant(Vec3::ZERO)).1.v;
            let s = 0.5 * (h.hi - h.lo);
            assert!(alpha * x0 <= s && s < 8e-6, "{s}");
            let h = plane.over(Dv::constant(common)).1.v;
            held += usize::from(h.lo <= 0.0 && 0.0 <= h.hi);
            // and the point is that far off the middle plane
            let off = 0.5 * (h.lo + h.hi);
            assert!((off.abs() - alpha * x0).abs() < 1e-9, "{off}");
        }
        assert!(held >= 1, "{held}");

        let (own, other) = pair(2000.0);
        assert!(quadric::Radical::crossing_cylinders(&own, &other, tolerance).is_none());
    }

    /// (solidcraft#35366: crossing ribs) [`crossing_tops`]' edge had no certified bound: the two
    /// rounds have shrunk, and the sections of the middle of their old edge pass the new, smaller
    /// meeting by. The certificate proves a meeting, never that there is none, so it left those
    /// pieces undecided however far they were halved, and so did the second pass (MEASURED on the
    /// draft's run: the piece left was 9.1e-13 wide, 40 halvings deep).
    ///
    /// On their two planes a piece of that stretch is apart, and the edge is bounded. At
    /// its start the section is the level z = 30, which cuts the first cylinder on the lines
    /// x = ±h, h² = r² − 1.6626², and so each plane at two points: the nearer on the edge's
    /// own plane is √2 (4 − h) = 3.333 from the start (−4, 26, 30), and both on the other
    /// plane √(2 h² + 32) = 6.115. Either plane's may be the edge built, so the bound is the
    /// larger, and it falls along the edge from there. Not marked as crossing.
    ///
    /// The edge has a piece apart (the one above), but its bound marks that only where the
    /// halving makes such a piece ([`interval_maximum`]: whether some piece it made is
    /// apart). A piece that holds sections with a meeting beside sections with none is
    /// bounded, not apart, and after every piece is decided only the one of the largest
    /// bound is halved, here at the start, away from that stretch (MEASURED: 78 pieces
    /// bounded, none apart). So the mark is not asked for here: unmarked says less, and the
    /// bound is the same either way.
    #[test]
    fn two_round_tops_that_cross_and_shrink_are_bounded_on_their_two_planes() {
        let k = Kernel::default();
        let tolerance = 1e-5;
        let (own, other, edge) = crossing_tops();
        let interval = crate::geom::extent1d::Extent1d::from_raw(0.0, 1.0);
        let certificate = |over, mid, dt| quadric_pair_piece(&k, over, mid, dt, &own, &other);
        assert_eq!(
            interval_maximum(
                &k,
                &edge,
                interval,
                &certificate,
                tolerance,
                Slack::Tolerance
            )
            .unwrap(),
            None
        );
        let again = quadric_pair_edge_again(&k, &own, &other, tolerance, &|piece| {
            interval_maximum(&k, &edge, interval, piece, tolerance, Slack::Tolerance)
        })
        .unwrap();
        assert_eq!(again, None);

        // a piece of the stretch whose sections hold no meeting
        let planes = quadric::Radical::crossing_cylinders(&own, &other, tolerance).unwrap();
        let (over, mid, dt) = piece_of(&edge, 0.5, 0.5078125);
        assert_eq!(
            quadric_pair_piece(&k, over, mid, dt, &own, &other).unwrap(),
            PieceBound::Unknown
        );
        assert_eq!(
            radical_piece(over, mid, dt, &planes, tolerance),
            PieceBound::Apart
        );

        let found = crossing_cylinders_edge(&k, &own, &other, tolerance, &|piece| {
            interval_maximum(&k, &edge, interval, piece, tolerance, Slack::Tolerance)
        })
        .unwrap();
        let Some((reach, _, false)) = found else {
            panic!("{found:?}")
        };
        let (r, down) = (2.3374271096921224_f64, 31.662572890307878 - 30.0);
        let want = sqrt(2.0 * (r * r - down * down) + 32.0);
        assert!(
            want - 1e-9 <= reach && reach < want + 1e-4,
            "{reach} against {want}"
        );
    }

    /// (solidcraft#35366: crossing ribs) The whole quarter of [`crossing_tops`]' old ellipse in the
    /// plane x + y = 22 on the other side of the crossing, from (4, 18, 30) up to the crest (0, 22,
    /// 34), where the two old ellipses cross: a rational quadratic over 0 to 1. On the drafted part
    /// it is one edge (MEASURED on the draft's run), where the other three quarters are each two,
    /// split at a top's seam.
    fn crossing_tops_quarter() -> NurbsCurve {
        // (4 X, 22 − 4 X, 30 + 4 Y) of the unit circle's quarter from (1, 0) to (0, 1): its
        // middle control point (1, 1), weight cos 45°
        let on = |x: f64, y: f64| Vec3::new(4.0 * x, 22.0 - 4.0 * x, 30.0 + 4.0 * y);
        let (from, middle, to) = (on(1.0, 0.0), on(1.0, 1.0), on(0.0, 1.0));
        let weight = sqrt(0.5);
        NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: vec![
                from.x,
                from.y,
                from.z,
                1.0,
                middle.x * weight,
                middle.y * weight,
                middle.z * weight,
                weight,
                to.x,
                to.y,
                to.z,
                1.0,
            ],
        }
    }

    /// (solidcraft#35366: crossing ribs) An edge that runs through the stretch apart and on to the
    /// crest ([`crossing_tops_quarter`]) had no bound from either proof alone. At the crest the
    /// edge runs along (1, −1, 0), square to the plane across x − y, so its normal section there is
    /// that plane: no trace line, and the piece that holds the crest is undecided on the planes
    /// however short. The certificate's second pass bounds that piece from its proved end, but
    /// leaves the stretch apart, as on the other quarter's lower edge.
    ///
    /// With a piece the planes leave given to the certificate and the short piece, the edge
    /// is bounded. Its lower part is the other quarter's lower edge turned half round about
    /// the upright line through the axes' meeting point, which keeps both cylinders, so the
    /// start's section gives √(2 h² + 32) = 6.115 again. From there the larger of the two
    /// planes' nearest meetings falls (5.92 a twentieth of the way round), the stretch apart
    /// follows (from about a sixth to a third of the way), and past it only the edge's own
    /// plane holds a meeting, 2.3 away falling to none at the crest (worked from the two
    /// ellipses): the start's bound is the edge's.
    #[test]
    fn a_crossing_edge_through_a_stretch_apart_to_the_crest_is_bounded_by_both_proofs() {
        let k = Kernel::default();
        let tolerance = 1e-5;
        let (own, other, _) = crossing_tops();
        let edge = crossing_tops_quarter();
        let interval = crate::geom::extent1d::Extent1d::from_raw(0.0, 1.0);
        let bound = |piece: &PieceFn<'_>| -> Result<Option<(f64, bool, bool)>> {
            interval_maximum(&k, &edge, interval, piece, tolerance, Slack::Tolerance)
        };

        // the planes alone: the piece that holds the crest has no trace of the plane across
        // x − y
        let planes = quadric::Radical::crossing_cylinders(&own, &other, tolerance).unwrap();
        let on_planes = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| -> Result<PieceBound> {
            Ok(radical_piece(over, mid, dt, &planes, tolerance))
        };
        assert_eq!(bound(&on_planes).unwrap(), None);
        let (over, mid, dt) = piece_of(&edge, 1.0 - 1e-9, 1.0);
        assert_eq!(
            radical_piece(over, mid, dt, &planes, tolerance),
            PieceBound::Unknown
        );

        // the certificate's second pass alone: the stretch apart
        assert_eq!(
            quadric_pair_edge_again(&k, &own, &other, tolerance, &bound).unwrap(),
            None
        );

        // both, piece by piece
        let found = crossing_cylinders_edge(&k, &own, &other, tolerance, &bound).unwrap();
        let Some((reach, _, false)) = found else {
            panic!("{found:?}")
        };
        let (r, down) = (2.3374271096921224_f64, 31.662572890307878 - 30.0);
        let want = sqrt(2.0 * (r * r - down * down) + 32.0);
        assert!(
            want - 1e-9 <= reach && reach < want + 1e-4,
            "{reach} against {want}"
        );
    }

    /// (solidcraft#35366: crossing ribs) Any other pair is left as it was: the drafted pillow's
    /// housing and the cone beside it ([`pillow_seam_edge`]) are no two cylinders, and two
    /// cylinders 0.003 apart in radius are on no two planes; the edge's pieces are not asked for.
    #[test]
    fn only_two_cylinders_of_one_radius_whose_axes_meet_are_bounded_on_two_planes() {
        let k = Kernel::default();
        let tolerance = 1e-5;
        let asked = std::cell::Cell::new(false);
        let edge = |_: &PieceFn<'_>| -> Result<Option<(f64, bool, bool)>> {
            asked.set(true);
            Ok(Some((1.0, false, true)))
        };
        let (housing, round, ..) = pillow_seam_edge();
        assert_eq!(
            crossing_cylinders_edge(&k, &housing, &round, tolerance, &edge).unwrap(),
            None
        );
        let (own, other, _) = crossing_tops();
        let Implicit::Cone { origin, axis, .. } = other else {
            panic!("a cylinder")
        };
        let wider = cone_of(origin, axis, 2.34, 0.0);
        assert_eq!(
            crossing_cylinders_edge(&k, &own, &wider, tolerance, &edge).unwrap(),
            None
        );
        assert!(!asked.get());
        // where it is taken, the edge's bound is not marked as crossing
        assert_eq!(
            crossing_cylinders_edge(&k, &own, &other, tolerance, &edge).unwrap(),
            Some((1.0, false, false))
        );
        assert!(asked.get());
    }
}
