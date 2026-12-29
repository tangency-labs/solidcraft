//! Not upstream: the corner of a boss's foot round under a wall thicker than the round of the
//! boss's upright edge (solidcraft#33240).
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`foot_arcs`] | none |
//! | [`mitred`] | none |
//! | [`mitre_margin`] | none |
//! | [`restored`] | none |
//!
//! **The event.** Two plane walls `W0`, `W1` of a boss meet in an upright round `U`, a convex
//! cylinder of radius `r` about the line `A` along the unit `n`. The boss stands on the plane
//! `F` of outward normal `n`, its foot rounded by `f`: a concave cylinder `C0`, `C1` of radius
//! `f` along each wall and between them the patch `P`, a piece of the torus about `A` of major
//! radius `R = r + f` and minor radius `f`. The body is inset by `t >= r`.
//!
//! **The geometry.** Heights are measured down from the centre circle of the torus, whose
//! centre `c` lies on `A`, `f` above `F`; `u0`, `u1` are the unit directions from `A` square to
//! the walls, and `T = f + t`. The inset is the set of the points of the body at least `t` from
//! the air. Its bounds are `W0'`, `W1'` (moved in by `t`), `C0'`, `C1'` (radius `T`, the same
//! axes), `F'` at depth `T`, and `P'`, the tube of radius `T` about the arc. `U` has no inset:
//! `r - t <= 0`.
//!
//! At depth `T sin a` a cylinder `Ci'` stands `s = R - T cos a` from `A` along `ui`. So the two
//! meet over the line through `A` in the halving plane of the walls, at the distance
//! `s / cos(h)` from `A` (`h` half the turn from `u0` to `u1`): in that plane both cylinders have
//! the one distance `s` from `A`, so the curve is on both, an arc of an ellipse. At `a = 0` it
//! starts on the line of `W0'` and `W1'`, as `Ci'` is tangent to `Wi'` there.
//!
//! *Above the apex*, where `T cos a > R`, `s` is negative: the curve lies on the boss's side of
//! `A`. A point of the air over the patch lies at an angle of at most `h` from the halving
//! plane, seen from `A`, and its distance from the curve's point grows towards that plane, so
//! the nearest is at the sector's ends, which are air beside `C0` and `C1` too: at `t` or more.
//! The mitre is the inset's edge there.
//!
//! *Below it*, `s > 0`: the nearest air over the patch is in the halving plane. The mitre's point
//! is `|R - s / cos(h)|` from the torus's centre circle across and `T sin a` down, and that
//! is less than `T` from it where `|R - s / cos(h)| < T cos a = R - s`, which holds just below the
//! apex: the wall under a mitre run on to `F'` would be thinner than `t` (for `r = 3`, `f = 2`,
//! `t = 3.5` at a right corner, 3.10 at the thinnest). The inset's bound is the tube `P'`
//! instead, from its *apex* on `A`, at the depth `sqrt(T^2 - R^2)`, down to its arc of radius `R`
//! on `F'`. It is tangent to `C0'` and `C1'` along its end meridians (each the cylinder's own
//! section there). What is left of the patch is the three-sided piece short of the axis.
//!
//! At `t = r` the apex is at `c`, the foot of the sharp upright edge, and there is no mitre: the
//! piece is the whole patch, as it is for every `t < r`. So the inset changes continuously there,
//! and the executive's own offset of the patch is the one kept up to the tolerance past it.
//!
//! This is the corner of a pinched outset rim ([`tube_pinch::corners`](super::tube_pinch)) with
//! the round `f` added: an arc of radius `R`, a tube of radius `T`, and the axis pointing into
//! the body.
//!
//! **How it is built.** The inset is made with `P` taken out ([`mitred`]) and `C0'`, `C1'` mated
//! across it, the mitre running on to `F'`. `F'` only touches the two cylinders, along lines that
//! end where they cross, `T` under `K`: no offset cuts the mitre or the lines there, so that point is
//! given to the trims. So is the mitre's upper end, where `W0'` and `W1'` meet at the height of `c`:
//! they only touch the mitre there. The end of the patch's edge dropped onto the mitre is that point
//! only for walls not too thick, at a right corner up to `r + f`: near it the drop's squared
//! distance grows with `a^2` by `T (r + f - t)` there. With no face left open the executive takes off faces nearer the body than
//! the wall; it leaves the mitre's, which is nearer only until its lower part is cut off here.
//! [`restored`] then puts the piece of the tube below the apex back into the result
//! ([`corners::cornered`]), in a closed shell into the cavity's own region. Only a caller that does
//! so may take the patch out ([`solidcore_kernel::kernel::FootCorners`]). The result is measured
//! before it is given ([`crate::offset::wall_room::wall_kept`]): no point tested nearer than `t` to
//! the body's outside.
//!
//! **When.** Decided from the input's exact surfaces ([`foot_corner`]), and only where nothing
//! else of the body can have an inset in the region between the mitre and the tube ([`clear`]):
//! that region is under the quadrilateral `c`, `c + R u0`, `K`, `c + R u1` (`K` where the
//! cylinders' axes cross), between the depths of the apex and of `F'`. The faces of another such
//! corner along the same foot cylinder are clear of it: on their side of that cylinder's end the
//! insets they bound contain the region's points, their half-planes `(x - c') . u' <= s'`
//! holding everywhere in it. Any other shape is left to the executive, which refuses it as before.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::consumed;
use super::covered_recess::{edges_across, outward_normal};
use super::eliminated_strip::neighbour;
use super::tube_pinch::corners::{self, apart, apex_height, radial, sharp_corner, PinchedArc};
use super::tube_pinch::or_none;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::face_bounding_box;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::exact::circle_round_torus;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The corner of a foot round whose tube passes its axis (the module notes).
#[derive(Debug, Clone)]
struct FootCorner {
    /// The patch `P`.
    patch: FaceId,
    /// The upright round `U`.
    round: FaceId,
    /// The plane `F`.
    floor: FaceId,
    /// The foot's cylinders `C0` and `C1`.
    feet: [FaceId; 2],
    /// The walls `W0` and `W1`.
    walls: [FaceId; 2],
    /// The patch's edges with `C0` and `C1`.
    rails: [EdgeId; 2],
    /// The centre circle's arc, `R` and `T`.
    arc: PinchedArc,
}

impl FootCorner {
    /// Where the axes of the foot's cylinders cross, `K`.
    fn mitre_foot(&self) -> Option<Point3> {
        self.crossing(self.arc.rho)
    }

    /// Where the insets of the walls meet at the height of the torus's centre, the mitre's upper
    /// end: they stand `r - t = R - T` from the axis, on its far side.
    fn mitre_top(&self) -> Option<Point3> {
        self.crossing(self.arc.rho - self.arc.d)
    }

    /// The point of the centre circle's plane at the distance `s` from the axis along both
    /// `u0` and `u1`.
    fn crossing(&self, s: f64) -> Option<Point3> {
        let PinchedArc {
            centre, out, ends, ..
        } = self.arc;
        let (u0, u1) = (radial(ends[0], centre, out)?, radial(ends[1], centre, out)?);
        Some(sharp_corner(centre, s, u0, u1))
    }
}

/// The analytic surface `surface` is within `tol`: by its label, or read off its net (the rounds
/// of a fillet are nets, and a net turned off the axes holds its cylinder only to rounding).
/// `None` for any other surface.
fn implicit(k: &Kernel, surface: &Surface, tol: f64) -> Result<Option<Implicit>> {
    if let Some(labelled) = AnalyticSupport::of(surface) {
        return Ok(Some(labelled.implicit()));
    }
    if !matches!(
        surface.kind(),
        SurfaceKind::BSpline(_) | SurfaceKind::SurfOfRevolution(_)
    ) {
        return Ok(None);
    }
    match analytic_of(k, surface, tol) {
        Ok(found) => Ok(found.map(|f| f.implicit)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// A cylinder face: a point of its axis, the axis, the radius, and whether the material is inside.
fn cylinder(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3, f64, bool)>> {
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let Some(Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle: 0.0,
    }) = implicit(k, surface, b.tolerance())?
    else {
        return Ok(None);
    };
    let Some((at, n)) = outward_normal(k, b, f)? else {
        return Ok(None);
    };
    Ok(radial(at, origin, axis).map(|away| (origin, axis, radius, n.dot(away) > 0.0)))
}

/// The torus `surface` is, as its centre, axis, major and minor radius: by the definition of a
/// round about a circle, or as [`implicit`] finds it within `tol`. `None` for any other surface.
fn torus(k: &Kernel, surface: &Surface, tol: f64) -> Result<Option<(Point3, Vec3, f64, f64)>> {
    if let Some(found) = circle_round_torus(surface)? {
        return Ok(Some(found));
    }
    Ok(match implicit(k, surface, tol)? {
        Some(Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        }) => Some((centre, axis, major, minor)),
        _ => None,
    })
}

/// Whether edge `e` runs between the points `ends`, either way round.
fn runs_between(b: &Brep, e: EdgeId, ends: [Point3; 2], tol: f64) -> Result<bool> {
    let (Some(x), Some(y)) = edge::start_end_vertices(b, e)? else {
        return Ok(false);
    };
    let (x, y) = (vertex::point(b, x)?, vertex::point(b, y)?);
    let near = |p: Point3, q: Point3| p.distance(q) <= 10.0 * tol;
    Ok(near(x, ends[0]) && near(y, ends[1]) || near(x, ends[1]) && near(y, ends[0]))
}

/// The foot corner whose patch is face `p` of `b`, where the inset by `t` takes its upright round
/// away (the module notes), with none of its faces among `unmoved`; `None` for any other face.
///
/// # Errors
///
/// Those of the topology queries and of the surface evaluations.
#[allow(clippy::too_many_lines)] // one decision, read in order
fn foot_corner(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    t: f64,
    unmoved: &[FaceId],
) -> Result<Option<FootCorner>> {
    let Some(surface) = face2::surface(b, p)? else {
        return Ok(None);
    };
    // (a cheap answer for most faces)
    if matches!(surface.kind(), SurfaceKind::Plane(_) | SurfaceKind::Cone(_)) {
        return Ok(None);
    }
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(None);
    };
    let outside = match (b.faceuse(fu)?.shell, b.infinite_region()) {
        (Some(shell), Some(infinite)) => b.shell(shell)?.region == Some(infinite),
        _ => false,
    };
    let loopuses = b.faceuse(fu)?.loopuses.clone();
    let ([lu], true) = (loopuses.as_slice(), outside) else {
        return Ok(None);
    };
    let mut sides = Vec::new();
    for u in eu::loopuse_edgeuses(b, *lu)? {
        let Some(side) = neighbour(b, p, u)? else {
            return Ok(None);
        };
        sides.push(side);
    }
    let Ok(mut sides) = <[(EdgeId, FaceId); 4]>::try_from(sides) else {
        return Ok(None);
    };
    let tol = b.tolerance();
    let Some((middle, major, minor)) =
        torus(k, surface, tol)?.map(|(centre, _, major, minor)| (centre, major, minor))
    else {
        return Ok(None);
    };
    for _ in 0..4 {
        let [first, second, third, fourth] = sides;
        sides = [second, third, fourth, first];
        let [(_, round), (rail0, foot0), (_, floor), (rail1, foot1)] = sides;
        let (feet, rails) = ([foot0, foot1], [rail0, rail1]);
        let (Some((on_axis, axis, r, true)), Some(ground)) =
            (cylinder(k, b, round)?, consumed::plane(b, floor)?)
        else {
            continue;
        };
        let (Some((at0, dir0, f, false)), Some((at1, dir1, f1, false))) =
            (cylinder(k, b, foot0)?, cylinder(k, b, foot1)?)
        else {
            continue;
        };
        let n = ground.normal;
        let (rho, d) = (r + f, f + t);
        // over the corner's own size two directions drift apart by the tolerance at most
        let slack = tol / (rho + d);
        if foot0 == foot1 || !slack.is_finite() || n.cross(axis).length() > slack {
            return Ok(None);
        }
        let up = n.dot(axis);
        let centre = on_axis + axis * ((f - (on_axis - ground.origin).dot(n)) / up);
        let is_ours = (f1 - f).abs() <= tol
            && middle.distance(centre) <= tol
            && (major - rho).abs() <= tol
            && (minor - f).abs() <= tol;
        if !is_ours {
            return Ok(None);
        }
        // each foot's axis at the height of the centre, square to the upright's, `R` from it
        let mut ends = [centre; 2];
        let mut out = [Vec3::ZERO; 2];
        for ((end, u), (at, dir)) in ends
            .iter_mut()
            .zip(&mut out)
            .zip([(at0, dir0), (at1, dir1)])
        {
            *end = at + dir * (centre - at).dot(dir);
            let off = *end - centre;
            if dir.dot(n).abs() > slack
                || off.dot(n).abs() > tol
                || (off.length() - rho).abs() > tol
            {
                return Ok(None);
            }
            *u = off.unitize()?;
        }
        // the short way round from the one to the other, which is the patch's
        let Some((mid, _)) = outward_normal(k, b, p)? else {
            return Ok(None);
        };
        if out[0].cross(out[1]).length() <= slack || (mid - centre).dot(out[0] + out[1]) <= 0.0 {
            return Ok(None);
        }
        for ((rail, end), u) in rails.iter().zip(ends).zip(out) {
            if !runs_between(b, *rail, [centre + u * r, end - n * f], tol)? {
                return Ok(None);
            }
        }
        // the walls: planes that touch the upright round and a foot each
        let beside: Vec<FaceId> = edges_across(b, round)?
            .into_iter()
            .flat_map(|(_, across)| across)
            .collect();
        let mut walls = Vec::new();
        for (foot, u) in feet.iter().zip(out) {
            for g in edges_across(b, *foot)?.into_iter().flat_map(|(_, a)| a) {
                let Some(wall) = consumed::plane(b, g)? else {
                    continue;
                };
                if beside.contains(&g)
                    && !walls.contains(&g)
                    && (wall.normal - u).length() <= slack
                    && ((wall.origin - centre).dot(u) - r).abs() <= tol
                {
                    walls.push(g);
                    break;
                }
            }
        }
        let [wall0, wall1] = walls.as_slice() else {
            return Ok(None);
        };
        let walls = [*wall0, *wall1];
        let [wall0, wall1] = walls;
        let own = [p, round, floor, foot0, foot1, wall0, wall1];
        // (up to where the tube reaches the axis its whole patch is left, and offset as any other)
        if d - rho <= tol
            || own.iter().any(|f| unmoved.contains(f))
            || !super::p2::inset_face_collapses(k, b, round, t)?
        {
            return Ok(None);
        }
        return Ok(Some(FootCorner {
            patch: p,
            round,
            floor,
            feet,
            walls,
            rails,
            arc: PinchedArc {
                centre,
                out: n * -1.0,
                ends,
                rho,
                d,
                patch: Some(p),
            },
        }));
    }
    Ok(None)
}

/// Whether no other face of `b` can have an inset by `t` in the region between `corner`'s mitre
/// and its tube, shown by boxes along the axes, or along the corner's own directions: a face
/// slanted to the axes has a box far wider than itself, so on a turned body the first alone
/// says nothing.
///
/// # Errors
///
/// Those of the copy's move and of [`clear_along_axes`].
fn clear(
    k: &mut Kernel,
    b: &Brep,
    corner: &FootCorner,
    all: &[FootCorner],
    t: f64,
    unmoved: &[FaceId],
) -> Result<bool> {
    if clear_along_axes(k, b, corner, all, t, unmoved)? {
        return Ok(true);
    }
    let PinchedArc {
        centre, out, ends, ..
    } = corner.arc;
    let across = (ends[0] - centre).unitize()?;
    let own = Axis2Placement::new(centre, across, across.cross(out)).invert();
    let mut turned = b.clone_standing_for_self()?;
    crate::topology::brep::p5::transform(k, &mut turned, &own, None, false)?;
    let corner = FootCorner {
        arc: PinchedArc {
            centre: own.transform_point(centre),
            out: own.transform_vector(out),
            ends: ends.map(|end| own.transform_point(end)),
            ..corner.arc
        },
        ..corner.clone()
    };
    clear_along_axes(k, &turned, &corner, all, t, unmoved)
}

/// Whether no other face of `b` can have an inset by `t` in the region between `corner`'s mitre
/// and its tube (the module notes): each is further from the box of that region than the wall,
/// a face the inset leaves in place (`unmoved`) outside the box itself.
fn clear_along_axes(
    k: &Kernel,
    b: &Brep,
    corner: &FootCorner,
    all: &[FootCorner],
    t: f64,
    unmoved: &[FaceId],
) -> Result<bool> {
    let PinchedArc {
        centre,
        out,
        ends,
        rho,
        d,
        ..
    } = corner.arc;
    let Some(foot) = corner.mitre_foot() else {
        return Ok(false);
    };
    let (high, low) = (out * apex_height(rho, d), out * d);
    let mut region = Extent3d::from_points(centre + high, foot + low);
    for x in [centre, ends[0], ends[1], foot] {
        region.add_point(x + high);
        region.add_point(x + low);
    }
    let tol = b.tolerance();
    let (mut reached, mut kept) = (region, region);
    reached.expand_absolute(t + tol);
    kept.expand_absolute(tol);
    // its own faces, and those of the corners at the other ends of its foot cylinders
    let mut known: Vec<FaceId> = vec![corner.floor];
    for c in all {
        if c.feet.iter().any(|f| corner.feet.contains(f)) {
            known.extend([c.patch, c.round]);
            known.extend(c.feet);
            known.extend(c.walls);
        }
    }
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if known.contains(&f) {
            continue;
        }
        let near = if unmoved.contains(&f) {
            &kept
        } else {
            &reached
        };
        if !apart(&face_bounding_box(k, b, f, true)?, near) {
            return Ok(false);
        }
    }
    Ok(true)
}

const OP: &str = "offset::offset_executive::foot_corner";

/// The arcs of the foot corners of the solid `b` whose tubes pass their axes in the inset by `t`,
/// the faces `unmoved` left in place; none where one of them is not clear of the rest of the
/// body (the module notes): the inset then has a shape this event does not make.
///
/// # Errors
///
/// A cancellation or spent fuel; any other failure finds no corner.
pub(super) fn foot_arcs(
    k: &mut Kernel,
    b: &Brep,
    t: f64,
    unmoved: &[FaceId],
) -> Result<Vec<PinchedArc>> {
    let mut found = || -> Result<Option<Vec<PinchedArc>>> {
        let mut all = Vec::new();
        for f in bp1::faces(b, None)? {
            k.check_cancelled(OP)?;
            all.extend(foot_corner(k, b, f, t, unmoved)?);
        }
        for corner in &all {
            if !clear(k, b, corner, &all, t, unmoved)? {
                return Ok(None);
            }
        }
        Ok(Some(all.iter().map(|c| c.arc).collect()))
    };
    Ok(or_none(found())?.unwrap_or_default())
}

/// How the inset is made without the patch of a foot corner.
#[derive(Debug)]
pub(super) struct Mitred {
    /// The patch's edges across which its foot cylinders' insets are mated.
    pub(super) rails: [EdgeId; 2],
    /// The ends of those edges: the patch's vertex on the floor, then the one on the upright.
    pub(super) ends: [(VertexId, VertexId); 2],
    /// Where the offsets of the edges at the floor's vertices end: `T` under `K`.
    pub(super) foot: Point3,
    /// Where the offsets of the edges at the upright's vertices end: where the walls' insets meet.
    pub(super) top: Point3,
}

/// How the inset by `t` is made without face `p` where `p` is the patch of a foot corner whose
/// tube passes its axis; `None` for any other face.
///
/// # Errors
///
/// Those of the topology queries and of the surface evaluations.
pub(super) fn mitred(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    t: f64,
    unmoved: &[FaceId],
) -> Result<Option<Mitred>> {
    let Some(corner) = foot_corner(k, b, p, t, unmoved)? else {
        return Ok(None);
    };
    let (out, d) = (corner.arc.out, corner.arc.d);
    let (Some(foot), Some(top)) = (corner.mitre_foot(), corner.mitre_top()) else {
        return Ok(None);
    };
    // each rail's end farther down, then the other
    let mut ends = Vec::new();
    for rail in corner.rails {
        let (Some(x), Some(y)) = edge::start_end_vertices(b, rail)? else {
            return Ok(None);
        };
        let down = (vertex::point(b, y)? - vertex::point(b, x)?).dot(out);
        ends.push(if down > 0.0 { (y, x) } else { (x, y) });
    }
    let Ok(ends) = <[(VertexId, VertexId); 2]>::try_from(ends) else {
        return Ok(None);
    };
    Ok(Some(Mitred {
        rails: corner.rails,
        ends,
        foot: foot + out * d,
        top,
    }))
}

/// How far the inset by `t` of the foot cylinder `f` must run on past the face to hold the mitres
/// at its ends: to `K`, and by the inset's own distance past it. Zero for any other face.
///
/// # Errors
///
/// Those of the topology queries and of the surface evaluations.
pub(super) fn mitre_margin(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    t: f64,
    unmoved: &[FaceId],
) -> Result<f64> {
    let mut margin = 0.0_f64;
    if consumed::plane(b, f)?.is_some() {
        return Ok(margin);
    }
    for p in edges_across(b, f)?
        .into_iter()
        .flat_map(|(_, across)| across)
    {
        let Some(corner) = foot_corner(k, b, p, t, unmoved)? else {
            continue;
        };
        if let (true, Some(foot)) = (corner.feet.contains(&f), corner.mitre_foot()) {
            margin = margin.max(foot.distance(corner.arc.ends[0]) + t);
        }
    }
    Ok(margin)
}

/// `made`, the inset or shell of `b` by `t` with its foot corners mitred, with the piece of each
/// tube of `arcs` put back; `None` where that does not close, or the wall comes out thinner than
/// `t` somewhere it is measured. `unmoved` are the faces of `b` left in place.
///
/// # Errors
///
/// A cancellation or spent fuel, from any step.
pub(super) fn restored(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    arcs: &[PinchedArc],
    t: f64,
    unmoved: &[FaceId],
) -> Result<Option<Brep>> {
    let Some(whole) = or_none(corners::cornered(k, made, arcs, Some(b)))? else {
        return Ok(None);
    };
    let kept = or_none(crate::offset::wall_room::wall_kept(k, b, &whole, unmoved, t).map(Some))?;
    Ok((kept == Some(true)).then_some(whole))
}
