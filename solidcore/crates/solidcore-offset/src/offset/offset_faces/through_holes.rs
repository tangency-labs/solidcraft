//! (not in the fork) Holes through a round, filled before the move and drilled again after it.
//!
//! A hole through the bend of a flanged sheet opens on the bend's rounds, or cuts the lines where
//! they meet the flat faces. A round cut so cannot be taken off and put back, so the move of the
//! flat face was refused. The part as modelled, the move made before the hole was drilled, is the
//! body with the hole filled, moved with its rounds following, and drilled again.
//!
//! Only after the move refuses, and only for a wall on one cylinder, at any angle, that meets the
//! faces around it across no tangent edge and one of them curved. Each face it opens on is run on
//! across the opening, on its own surface: the patch is bounded by the wall's edges there and,
//! where the wall cut an edge between two of the faces in two, by the straight line or the arc that
//! joins the pieces. Where the hole took the whole line on which a round touches a flat face, that
//! line is laid again, and the edges beside it run on to its ends (tangency-labs/solidcraft#41611).
//! The filled body drilled again where it stands must be the body as it was, in volume and number of
//! faces, or the move stays refused.
//!
//! So is the move of a flat face whose edge a hole cuts in two, once that edge has passed the hole: the
//! hole opened on the face and on the one beside it, and opens on one of them after the move
//! ([`super::cut_edges`], tangency-labs/solidcraft#43401). There the faces it opens on are all flat. A
//! blind hole is drilled again from its flat floor, and a boss across the edge is taken off and
//! put back the same way.
//!
//! [`close_openings`] closes the openings of picked faces the same way, for good, by straight lines
//! only.

use super::cut_edges::cut_corners;
use super::cut_rounds::{facing, touches};
use super::holes::{cylinder_of, same_cylinder, Cylinder};
use super::{
    edge, face_across, face_edges, keep, marked_moved, on_target, outward_normal, put,
    FollowedBlendMark, Move, OffsetFacesExecutive, OffsetFacesRefusal, MARK_MOVED,
    TANGENCY_TOL_DEG,
};
use crate::blend::feature_executive::remove_patch_rims;
use crate::boolean::api_brep::{boolean_difference, boolean_union};
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::{EntityRef, Result};
use crate::geom::attribute::Attribute;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::USE_DEFAULT;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume_default;
use crate::math::{det, Point2, Point3};
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side as Limit;
use crate::offset::offset_executive::consumed;
use crate::primitive::api_primitives::create_cylinder_on;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

use crate::topology::brep::p1::faces as all_faces;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::brep::p5::remove_topological_joins_between_curves;
use crate::topology::brep::validation::assert_valid;
use crate::topology::trimming_tools::{trim_surface_with_model_space_curves, TrimInput};
use crate::topology::{Brep, EdgeId, FaceId, VertexId};

/// How many equal steps an edge is read in, for the hole's reach and a patch's sense.
const STEPS: u32 = 16;

/// The most a drilled body's volume may differ from the body's as it was, as a share of the
/// drill's.
const SAME_VOLUME: f64 = 1e-4;

/// The accuracy the two volumes are measured with.
const VOLUME_ACCURACY: f64 = 1e-9;

/// What the holes to fill for a move cut.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Across {
    /// A round, or its lines with the flat faces beside it.
    Round,
    /// An edge of a moved flat face with another flat face ([`cut_corners`]).
    Edge,
}

/// Where a piece of a patch's boundary ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Corner {
    /// At a vertex of the hole's wall.
    Wall(VertexId),
    /// At a corner of the body that the hole took off, the n-th found.
    Lost(usize),
}

/// A piece of a patch's boundary, from one corner to the other.
struct Side {
    curve: Curve,
    from: Corner,
    to: Corner,
}

/// The drill of a filled hole.
struct Drill {
    cylinder: Cylinder,
    /// The wall's extent along the axis, from its origin.
    reach: [f64; 2],
    /// What the wall's face carries, for the face the drill leaves.
    attributes: Vec<Attribute>,
    /// The flat end of a blind hole or a boss.
    end: Option<FlatEnd>,
    /// The wall faces away from its axis: a boss, which is put back, not a hole.
    boss: bool,
}

/// The flat end of a blind hole or a boss, square to its axis and bounded by its wall alone.
struct FlatEnd {
    /// How far along the axis it is, from the cylinder's origin.
    at: f64,
    /// It is the lower end of the wall along the axis.
    low: bool,
    /// Its face is moved too.
    moved: bool,
    /// What its face carries.
    attributes: Vec<Attribute>,
}

/// A hole through a round.
struct ThroughHole {
    /// The faces that come off: its wall's pieces and its flat end.
    wall: Vec<FaceId>,
    drill: Drill,
    closing: Closing,
}

/// What closes the openings of faces taken off a body.
struct Closing {
    /// The faces they open on, those of one surface together.
    around: Vec<Vec<FaceId>>,
    /// The patches: a surface and its closed boundary, in the surface's sense.
    patches: Vec<(Surface, Vec<Curve>)>,
    /// One of the faces is curved.
    curved: bool,
    /// The ends on the wall of the edges that an arc or a contact line laid again runs on.
    run_on_at: Vec<Point3>,
}

/// The points of edge `e` at equal steps from its start to its end.
fn points(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Vec<Point3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(Vec::new());
    };
    let span = edge::interval(b, e)?;
    (0..=STEPS)
        .map(|i| curve.evaluate_point(k, span.evaluate(f64::from(i) / f64::from(STEPS))))
        .collect()
}

/// The points of a closed boundary in order, its last piece's end the first one's start.
fn boundary_points(k: &Kernel, sides: &[Curve]) -> Result<Vec<Point3>> {
    let mut out = Vec::new();
    for curve in sides {
        let span = curve.natural_interval();
        for i in 0..STEPS {
            out.push(curve.evaluate_point(k, span.evaluate(f64::from(i) / f64::from(STEPS)))?);
        }
    }
    Ok(out)
}

/// `Vec::swap_remove`, `None` past the end.
fn take_at<T>(list: &mut Vec<T>, i: usize) -> Option<T> {
    if i >= list.len() {
        return None;
    }
    let last = list.pop()?;
    Some(match list.get_mut(i) {
        Some(at) => std::mem::replace(at, last),
        None => last,
    })
}

/// `sides` in closed loops, each piece run from the one before it, or `None` where they do not
/// close, two at every vertex.
fn loops_of(k: &Kernel, mut sides: Vec<Side>) -> Result<Option<Vec<Vec<Curve>>>> {
    let mut loops = Vec::new();
    while let Some(first) = sides.pop() {
        let (start, mut at) = (first.from, first.to);
        let mut run = vec![first.curve];
        while at != start {
            let mut next = sides
                .iter()
                .enumerate()
                .filter(|(_, s)| s.from == at || s.to == at)
                .map(|(i, _)| i);
            let (Some(i), None) = (next.next(), next.next()) else {
                return Ok(None);
            };
            let Some(mut side) = take_at(&mut sides, i) else {
                return Ok(None);
            };
            if side.from == at {
                at = side.to;
            } else {
                let span = side.curve.natural_interval();
                side.curve.reverse_parameterization(k, &span)?;
                at = side.from;
            }
            run.push(side.curve);
        }
        if sides.iter().any(|s| s.from == start || s.to == start) {
            return Ok(None);
        }
        loops.push(run);
    }
    Ok(Some(loops))
}

/// `boundary` run so that it goes round its inside to the left on `surface`, seen from the end of
/// the surface's normal; `None` where that cannot be told.
fn in_the_surface_s_sense(
    k: &Kernel,
    surface: &Surface,
    mut boundary: Vec<Curve>,
) -> Result<Option<Vec<Curve>>> {
    let at = boundary_points(k, &boundary)?;
    let Some(&first) = at.first() else {
        return Ok(None);
    };
    let mut middle = Vec3::new(0.0, 0.0, 0.0);
    let mut area = Vec3::new(0.0, 0.0, 0.0);
    for (i, &p) in at.iter().enumerate() {
        let next = at.get(i + 1).copied().unwrap_or(first);
        middle += p - first;
        area += (p - first).cross(next - first);
    }
    let count = f64::from(u32::try_from(at.len()).unwrap_or(u32::MAX));
    let middle = first + middle * (1.0 / count);
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let foot = surface.drop_point::<NoObject>(k, middle, &domain, &DropPointOptions::default())?;
    if !foot.success {
        return Ok(None);
    }
    let normal = surface.evaluate_normal(k, foot.result_uv, Limit::Left, Limit::Left)?;
    let turn = area.dot(normal);
    if turn.is_nan() || turn == 0.0 {
        return Ok(None);
    }
    if turn < 0.0 {
        boundary.reverse();
        for curve in &mut boundary {
            let span = curve.natural_interval();
            curve.reverse_parameterization(k, &span)?;
        }
    }
    Ok(Some(boundary))
}

/// A copy of face `f`'s surface to lay a patch with the boundary `at` on: a plane is continued
/// over the boundary, any other surface is as it is.
fn support(k: &Kernel, b: &Brep, f: FaceId, at: &[Point3]) -> Result<Option<Surface>> {
    let Some(own) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    let mut surface = own.copy(k)?;
    let mut domain = surface.natural_uv_domain_with_nurb(k)?;
    if let SurfaceKind::Plane(plane) = surface.kind_mut() {
        let frame = *plane.position();
        for &p in at {
            let off = p - frame.origin();
            domain = domain.union(&Extent2d::from_points(
                Point2::new(off.dot(frame.x_axis()), off.dot(frame.y_axis())),
                Point2::new(off.dot(frame.x_axis()), off.dot(frame.y_axis())),
            ));
        }
        plane.update_analytical_domain(&domain);
    }
    Ok(Some(surface))
}

/// The part of `surface` inside `boundary`, trimmed to `tolerance`, the body's own: a looser patch
/// would loosen the whole body it is stitched to.
fn sheet(k: &mut Kernel, surface: Surface, boundary: Vec<Curve>, tolerance: f64) -> Result<Brep> {
    let mut b = crate::topology::brep::p3::new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    let region = b.infinite_region();
    let mut state = ArenaNotifyState::new(&b);
    let mut env = state.env(None);
    let input = TrimInput {
        loop_counts: vec![boundary.len()],
        orientations: vec![OrientType::Same; boundary.len()],
        curves: boundary,
        loop_points: Vec::new(),
        uv_domain: surface.natural_uv_domain_with_nurb(k)?,
        surface,
        surface_orientation: OrientType::Same,
    };
    trim_surface_with_model_space_curves(
        k, &mut b, region, tolerance, input, true, true, true, &mut env,
    )?;
    Ok(b)
}

/// The curved surfaces of the faces `around` a hole, each once; none for faces of one surface that
/// do not carry it over the same extent.
fn curved_surfaces(k: &Kernel, b: &Brep, around: &[Vec<FaceId>]) -> Result<Vec<Surface>> {
    let mut own = Vec::new();
    for same in around {
        let mut found: Option<Surface> = None;
        let mut alike = true;
        for &f in same {
            let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
                continue;
            };
            match &found {
                None => found = Some(surface.clone_for_evaluation()?),
                Some(first) => alike &= first.approx_eq(k, surface)?,
            }
        }
        own.extend(found.filter(|s| alike && !matches!(s.kind(), SurfaceKind::Plane(_))));
    }
    Ok(own)
}

/// Joins the pieces of each edge that was run on across the hole at the points `at`, where nothing
/// else ends there: a round whose contact edges or ends are in pieces does not come off.
fn join_run_on(k: &mut Kernel, b: &mut Brep, at: &[Point3]) -> Result<()> {
    if at.is_empty() {
        return Ok(());
    }
    let mut joins = Vec::new();
    for v in crate::topology::brep::p1::vertices(b, None)? {
        let (point, tol) = (
            b.vertex(v)?.point,
            crate::topology::vertex::tolerance(b, v)?,
        );
        if at.iter().any(|p| p.distance(point) <= tol)
            && crate::topology::vertex::edges(b, v, None)?.len() == 2
        {
            joins.push(v);
        }
    }
    remove_topological_joins_between_curves(k, b, &joins)?;
    b.refresh_cached_topology();
    Ok(())
}

/// Gives the filled face `f` the surface among `own` that it lies on, as it was before the hole was
/// filled, where another face of the body still has that surface. Running a patch into a face
/// lengthens the face's surface past it. The two halves of a round that the seam of its cylinder
/// splits are told by their one surface, so a half with a longer one was no part of the round, and
/// the round stayed behind. A face that took the patch's sense keeps its surface: its own one faces
/// the other way.
fn give_back(k: &mut Kernel, b: &mut Brep, f: FaceId, own: &[Surface], tol: f64) -> Result<()> {
    for surface in own {
        if !on_target(k, b, f, std::slice::from_ref(surface), tol)? {
            continue;
        }
        let same = match crate::topology::face::p2::surface(b, f)? {
            Some(now) => now.approx_eq(k, surface)?,
            None => true,
        };
        if same || !faces_as(k, b, f, surface)? {
            return Ok(());
        }
        let mut shared = false;
        for g in all_faces(b, None)? {
            if g != f {
                if let Some(other) = crate::topology::face::p2::surface(b, g)? {
                    shared |= other.approx_eq(k, surface)?;
                }
            }
        }
        if !shared {
            return Ok(());
        }
        let surface = surface.copy(k)?;
        return crate::topology::brep::p3::with_kernel_callbacks(k, b, |k, b, env| {
            let face_ref = (env.key_of)(EntityRef::Face(f));
            crate::topology::brep::p2::replace_surface(
                k,
                b,
                env,
                f,
                surface,
                face_ref,
                crate::topology::brep::p2::OldSurface::Delete,
                true,
            )
            .map(drop)
        });
    }
    Ok(())
}

/// Whether `surface` faces the same way as face `f`'s own in the middle of the face's domain.
fn faces_as(k: &Kernel, b: &Brep, f: FaceId, surface: &Surface) -> Result<bool> {
    let Some(own) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(false);
    };
    let domain = crate::topology::face::p2::uv_domain(b, f)?;
    let (from, to) = (domain.min(), domain.max());
    let at = Point2::new((from.x + to.x) * 0.5, (from.y + to.y) * 0.5);
    let on = own.evaluate_point(k, at)?;
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    let foot = surface.drop_point::<NoObject>(k, on, &natural, &DropPointOptions::default())?;
    if !foot.success {
        return Ok(false);
    }
    let one = own.evaluate_normal(k, at, Limit::Left, Limit::Left)?;
    let other = surface.evaluate_normal(k, foot.result_uv, Limit::Left, Limit::Left)?;
    Ok(one.dot(other) > 0.0)
}

/// An edge the wall cut in two, as it ends on the wall: the piece, its vertex on the wall, and
/// the faces beside it (their places in the hole's faces around).
struct Cut {
    piece: EdgeId,
    at: VertexId,
    beside: [usize; 2],
}

/// The straight line that joins the two pieces of a cut edge across the hole, or `None` where the
/// pieces are not of one straight edge that the hole cut.
fn bridge(
    k: &Kernel,
    b: &Brep,
    cylinder: Option<&Cylinder>,
    one: &Cut,
    other: &Cut,
    tol: f64,
) -> Result<Option<Curve>> {
    let far = |cut: &Cut| -> Result<Option<VertexId>> {
        Ok(match edge::start_end_vertices(b, cut.piece)? {
            (Some(s), Some(t)) if s == cut.at && t != cut.at => Some(t),
            (Some(s), Some(t)) if t == cut.at && s != cut.at => Some(s),
            _ => None,
        })
    };
    let (Some(p), Some(q)) = (far(one)?, far(other)?) else {
        return Ok(None);
    };
    let (p, q) = (b.vertex(p)?.point, b.vertex(q)?.point);
    let Ok(along) = (q - p).unitize() else {
        return Ok(None);
    };
    let place = |x: Point3| (x - p).dot(along);
    for cut in [one, other] {
        for x in points(k, b, cut.piece)? {
            let off = x - p;
            if (off - along * off.dot(along)).length() > tol {
                return Ok(None);
            }
        }
    }
    let (from, to) = (b.vertex(one.at)?.point, b.vertex(other.at)?.point);
    let middle = from + (to - from) * 0.5;
    if place(to) <= place(from) + tol || cylinder.is_some_and(|c| c.off_axis(middle) >= c.radius())
    {
        return Ok(None);
    }
    Ok(Some(Curve::from(Line::from_points(from, to, 3))))
}

/// The arc that joins the two pieces of a cut edge across the hole, or `None` where the pieces are
/// not of one circle that the hole cut.
fn arc_bridge(
    k: &Kernel,
    b: &Brep,
    cylinder: &Cylinder,
    one: &Cut,
    other: &Cut,
    tol: f64,
) -> Result<Option<Curve>> {
    let (from, to) = (b.vertex(one.at)?.point, b.vertex(other.at)?.point);
    if run_on(k, b, cylinder, other, from, tol)?.is_none() {
        return Ok(None);
    }
    run_on(k, b, cylinder, one, to, tol)
}

/// The cut edge `cut`, a line or a circle, run on from its end on the wall to the point `to`, inside
/// the hole all the way; `None` where it does not lead there.
fn run_on(
    k: &Kernel,
    b: &Brep,
    cylinder: &Cylinder,
    cut: &Cut,
    to: Point3,
    tol: f64,
) -> Result<Option<Curve>> {
    let mut before = points(k, b, cut.piece)?;
    let at = b.vertex(cut.at)?.point;
    if before.first().is_some_and(|p| p.distance(at) <= tol) {
        before.reverse();
    }
    let (Some(&far), Some(&near)) = (before.first(), before.last()) else {
        return Ok(None);
    };
    if near.distance(at) > tol || far.distance(at) <= tol || to.distance(at) <= tol {
        return Ok(None);
    }
    let along = (at - far).unitize()?;
    let off_line = |p: Point3| {
        let off = p - far;
        (off - along * off.dot(along)).length()
    };
    let on = if before.iter().all(|&p| off_line(p) <= tol) {
        if off_line(to) > tol || (to - at).dot(along) <= tol {
            return Ok(None);
        }
        Curve::from(Line::from_points(at, to, 3))
    } else {
        let Some(curve) = edge::curve(b, cut.piece)? else {
            return Ok(None);
        };
        let Some((circle, radius, _, _)) = curve.is_arc(k, 10, tol)? else {
            return Ok(None);
        };
        match arc_on(&circle, radius, &before, at, to, tol)? {
            Some(arc) => arc,
            None => return Ok(None),
        }
    };
    let span = on.natural_interval();
    for i in 1..STEPS {
        let p = on.evaluate_point(k, span.evaluate(f64::from(i) / f64::from(STEPS)))?;
        if cylinder.off_axis(p) >= cylinder.radius() {
            return Ok(None);
        }
    }
    Ok(Some(on))
}

/// The arc of the circle of `radius` in `circle` from `at` on to `to`, the way the points `before`
/// run up to `at`; `None` where they or `to` are off the circle, or the arc would meet them again.
fn arc_on(
    circle: &Axis2Placement,
    radius: f64,
    before: &[Point3],
    at: Point3,
    to: Point3,
    tol: f64,
) -> Result<Option<Curve>> {
    let centre = circle.origin();
    let up = circle.z_axis();
    let off = |p: Point3| {
        let from = p - centre;
        let high = from.dot(up);
        ((from - up * high).length() - radius).abs().max(high.abs())
    };
    if before.iter().any(|&p| off(p) > tol) || off(to) > tol {
        return Ok(None);
    }
    let Ok(x) = (at - centre - up * (at - centre).dot(up)).unitize() else {
        return Ok(None);
    };
    // the way round, and how far the points before have come
    let angle = |p: Point3, y: Vec3| det::atan2((p - centre).dot(y), (p - centre).dot(x));
    let mut turned = 0.0;
    for (&p, &q) in before.iter().zip(before.iter().skip(1)) {
        let (p, q) = (p - centre, q - centre);
        turned += det::atan2(p.cross(q).dot(up), p.dot(q));
    }
    let y = if turned < 0.0 {
        x.cross(up)
    } else {
        up.cross(x)
    };
    let mut on = angle(to, y);
    if on < 0.0 {
        on += 2.0 * crate::math::PI;
    }
    if on + turned.abs() > 2.0 * crate::math::PI {
        return Ok(None);
    }
    let mut frame = Axis2Placement::default();
    if frame.set_canonical(centre, x, y).is_err() {
        return Ok(None);
    }
    let arc = BSplineCurve::create_circle_segment(
        3,
        &frame,
        radius,
        0.0,
        on.to_degrees(),
        NurbCircleParam::Quadratic,
    )?;
    Ok(Some(Curve::from(arc)))
}

/// The point where the line through `on` along `axis` crosses the plane of face `f`.
fn crossing(b: &Brep, f: FaceId, on: Point3, axis: Vec3) -> Result<Option<Point3>> {
    let Some(plane) = consumed::plane(b, f)? else {
        return Ok(None);
    };
    let slope = plane.normal.dot(axis);
    if slope.abs() <= det::sin(TANGENCY_TOL_DEG * (crate::math::PI / 180.0)) {
        return Ok(None);
    }
    Ok(Some(
        on + axis * (plane.normal.dot(plane.origin - on) / slope),
    ))
}

/// (not in the fork, tangency-labs/solidcraft#41611) The sides that lay the contact lines of rounds
/// again that the hole took, each with the face around the hole (its place in `around`) whose patch
/// it bounds. A round beside a flat face touches it along a line of its cylinder. Where the hole
/// took that line's end, the edge of each of the two with the face across that end (`cuts`, those
/// that no other piece joins) stops at the wall, and runs on to where the line crosses that face.
/// `None` where that does not take every one of `cuts`.
fn lost_contacts(
    k: &Kernel,
    b: &Brep,
    cylinder: &Cylinder,
    around: &[Vec<FaceId>],
    cuts: Vec<Cut>,
    tol: f64,
) -> Result<Option<Vec<(usize, Side)>>> {
    let mut cuts: Vec<Option<Cut>> = cuts.into_iter().map(Some).collect();
    let mut sides = Vec::new();
    let mut lost = 0;
    for (flat, same) in around.iter().enumerate() {
        let Some(&face) = same.first() else {
            continue;
        };
        let Some(plane) = consumed::plane(b, face)? else {
            continue;
        };
        for (round, same) in around.iter().enumerate() {
            let Some(&face) = same.first() else {
                continue;
            };
            let Some((of_round, way)) = facing(k, b, face, tol)? else {
                continue;
            };
            let Some(to) = touches(&plane, &of_round, way, tol) else {
                continue;
            };
            let on = of_round.origin + to * of_round.radius();
            let mut ends: Vec<(Corner, Point3)> = Vec::new();
            for (end, same) in around.iter().enumerate() {
                if end == flat || end == round {
                    continue;
                }
                let cut_with = |g: usize| {
                    let beside = [g.min(end), g.max(end)];
                    cuts.iter()
                        .position(|c| c.as_ref().is_some_and(|c| c.beside == beside))
                };
                let (Some(i), Some(j)) = (cut_with(flat), cut_with(round)) else {
                    continue;
                };
                let at = match same.first() {
                    Some(&f) => crossing(b, f, on, of_round.axis)?,
                    None => None,
                };
                let Some(at) = at else {
                    return Ok(None);
                };
                let corner = Corner::Lost(lost);
                lost += 1;
                for (i, g) in [(i, flat), (j, round)] {
                    let Some(cut) = cuts.get_mut(i).and_then(Option::take) else {
                        return Ok(None);
                    };
                    let Some(curve) = run_on(k, b, cylinder, &cut, at, tol)? else {
                        return Ok(None);
                    };
                    let from = Corner::Wall(cut.at);
                    for g in [g, end] {
                        let curve = curve.copy(k)?;
                        sides.push((
                            g,
                            Side {
                                curve,
                                from,
                                to: corner,
                            },
                        ));
                    }
                }
                ends.push((corner, at));
            }
            // (a contact line that the hole took one end of stops at the wall too)
            let beside = [flat.min(round), flat.max(round)];
            if !ends.is_empty() {
                for cut in &mut cuts {
                    if let Some(cut) = cut.take_if(|c| c.beside == beside) {
                        ends.push((Corner::Wall(cut.at), b.vertex(cut.at)?.point));
                    }
                }
            }
            match ends.as_slice() {
                [] => {}
                [(from, p), (to, q)] if p.distance(*q) > tol => {
                    for g in [flat, round] {
                        sides.push((
                            g,
                            Side {
                                curve: Curve::from(Line::from_points(*p, *q, 3)),
                                from: *from,
                                to: *to,
                            },
                        ));
                    }
                }
                _ => return Ok(None),
            }
        }
    }
    Ok(cuts.iter().all(Option::is_none).then_some(sides))
}

/// The faces across the edges `mouth` of `wall` that `wall` alone bounds: the floor of a blind hole, or
/// the top of a boss.
fn closed_ends(b: &Brep, wall: &[FaceId], mouth: &[(EdgeId, FaceId)]) -> Result<Vec<FaceId>> {
    let mut ends = Vec::new();
    for &(_, g) in mouth {
        if ends.contains(&g) {
            continue;
        }
        let mut alone = true;
        for e in face_edges(b, g)? {
            alone &= face_across(b, e, g)?.is_some_and(|f| wall.contains(&f));
        }
        if alone {
            ends.push(g);
        }
    }
    Ok(ends)
}

/// The hole through a round whose wall holds `start`, or the hole or boss across an edge between two
/// flat faces, as `across` says; `None` for anything else.
fn through_hole(
    k: &Kernel,
    b: &mut Brep,
    start: FaceId,
    tol: f64,
    across: Across,
) -> Result<Option<ThroughHole>> {
    let Some(cylinder) = cylinder_of(k, b, start, tol)? else {
        return Ok(None);
    };
    // the wall, and the edges it opens at with the face across each
    let mut wall = vec![start];
    let mut mouth: Vec<(EdgeId, FaceId)> = Vec::new();
    let mut i = 0;
    while let Some(&f) = wall.get(i) {
        i += 1;
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                if edge::faces(b, e, None)?.iter().all(|&x| x == f) {
                    continue;
                }
                return Ok(None);
            };
            if wall.contains(&g) {
                continue;
            }
            if let Some(other) = cylinder_of(k, b, g, tol)? {
                if same_cylinder(&cylinder, &other, tol) {
                    wall.push(g);
                    continue;
                }
            }
            if edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
                return Ok(None);
            }
            mouth.push((e, g));
        }
    }
    let mut reach = [f64::INFINITY, f64::NEG_INFINITY];
    for &(e, _) in &mouth {
        for p in points(k, b, e)? {
            let at = cylinder.along(p);
            reach = [reach[0].min(at), reach[1].max(at)];
        }
    }
    if reach.iter().any(|x| !x.is_finite()) {
        return Ok(None);
    }
    let (mut end, mut boss) = (None, false);
    let marked =
        |b: &Brep, f: FaceId| FollowedBlendMark::has(b, Some(EntityRef::Face(f)), MARK_MOVED);
    if across == Across::Edge {
        // (a wall that moves too has another radius after the move)
        if wall.iter().any(|&f| marked(b, f)) {
            return Ok(None);
        }
        match closed_ends(b, &wall, &mouth)?.as_slice() {
            [] => {}
            &[face] => {
                // (put back square to the axis, it must be the same end all the way across)
                let square = |p: &consumed::Plane| {
                    let lean = p.normal.cross(cylinder.axis).length();
                    lean * (cylinder.radius() + cylinder.off_axis(p.origin)) <= tol
                };
                let Some(plane) = consumed::plane(b, face)?.filter(square) else {
                    return Ok(None);
                };
                let at = cylinder.along(plane.origin);
                end = Some(FlatEnd {
                    at,
                    low: (at - reach[0]).abs() <= (at - reach[1]).abs(),
                    moved: marked(b, face),
                    attributes: keep(b, EntityRef::Face(face)),
                });
                mouth.retain(|&(_, g)| g != face);
                wall.push(face);
            }
            _ => return Ok(None),
        }
        let Some((at, normal)) = outward_normal(k, b, start)? else {
            return Ok(None);
        };
        let off = at - cylinder.origin;
        boss = normal.dot(off - cylinder.axis * off.dot(cylinder.axis)) > 0.0;
        if boss && end.is_none() {
            return Ok(None);
        }
    }
    let Some(closing) = closing(k, b, &wall, &mouth, Some(&cylinder), tol)? else {
        return Ok(None);
    };
    if closing.curved != (across == Across::Round) {
        return Ok(None);
    }
    if closing
        .around
        .iter()
        .any(|same| same.iter().any(|&f| marked(b, f)) && !same.iter().all(|&f| marked(b, f)))
    {
        return Ok(None);
    }
    let attributes = keep(b, EntityRef::Face(start));
    Ok(Some(ThroughHole {
        wall,
        drill: Drill {
            cylinder,
            reach,
            attributes,
            end,
            boss,
        },
        closing,
    }))
}

/// The patches that close the openings of the faces `wall` on the faces across the edges `mouth`,
/// each on the surface of the face it lies in, or `None` where an edge that ends at an opening
/// does not go on in one straight line past it. A line lies inside `cylinder` where one is given;
/// there an edge may go on in an arc too, or to the end of a contact line that the hole took.
#[allow(clippy::too_many_lines)] // one walk: the wall's edges, the cut edges, the patches
fn closing(
    k: &Kernel,
    b: &Brep,
    wall: &[FaceId],
    mouth: &[(EdgeId, FaceId)],
    cylinder: Option<&Cylinder>,
    tol: f64,
) -> Result<Option<Closing>> {
    // the faces it opens on, the pieces the hole cut one face into together
    let mut around: Vec<Vec<FaceId>> = Vec::new();
    let mut curved = false;
    for &(_, g) in mouth {
        if around.iter().any(|same| same.contains(&g)) {
            continue;
        }
        let Some(own) = crate::topology::face::p2::surface(b, g)? else {
            return Ok(None);
        };
        curved |= !matches!(own.kind(), SurfaceKind::Plane(_));
        let own = [own.clone_for_evaluation()?];
        let mut place = None;
        for (i, same) in around.iter().enumerate() {
            if let Some(&f) = same.first() {
                if on_target(k, b, f, &own, tol)? {
                    place = Some(i);
                    break;
                }
            }
        }
        match place.and_then(|i| around.get_mut(i)) {
            Some(same) => same.push(g),
            None => around.push(vec![g]),
        }
    }
    let place_of = |f: FaceId| around.iter().position(|same| same.contains(&f));

    // the wall's edges as sides of the patches
    let mut sides: Vec<Vec<Side>> = around.iter().map(|_| Vec::new()).collect();
    let mut corners: Vec<VertexId> = Vec::new();
    for &(e, g) in mouth {
        let (Some(from), Some(to)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        corners.extend([from, to]);
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        let mut curve = curve.copy(k)?;
        let mut span = edge::interval(b, e)?;
        curve.trim(k, &mut span, TrimMode::Silent)?;
        let Some(patch) = place_of(g).and_then(|i| sides.get_mut(i)) else {
            return Ok(None);
        };
        patch.push(Side {
            curve,
            from: Corner::Wall(from),
            to: Corner::Wall(to),
        });
    }
    corners.sort_unstable();
    corners.dedup();

    // the edges the wall cut in two, and the lines and arcs across the hole that join them
    let mut cuts: Vec<Cut> = Vec::new();
    for &v in &corners {
        for piece in crate::topology::vertex::edges(b, v, None)? {
            let beside = edge::faces(b, piece, None)?;
            if beside.iter().any(|f| wall.contains(f)) {
                continue;
            }
            let [f, g] = beside.as_slice() else {
                return Ok(None);
            };
            let (Some(f), Some(g)) = (place_of(*f), place_of(*g)) else {
                return Ok(None);
            };
            if f == g {
                return Ok(None);
            }
            cuts.push(Cut {
                piece,
                at: v,
                beside: [f.min(g), f.max(g)],
            });
        }
    }
    let mut alone: Vec<Cut> = Vec::new();
    let mut run_on_at = Vec::new();
    while let Some(one) = cuts.pop() {
        let mut found = None;
        for (i, other) in cuts.iter().enumerate() {
            if other.beside == one.beside {
                let mut line = bridge(k, b, cylinder, &one, other, tol)?;
                if let (None, Some(cylinder)) = (&line, cylinder) {
                    line = arc_bridge(k, b, cylinder, &one, other, tol)?;
                    if line.is_some() {
                        for v in [one.at, other.at] {
                            run_on_at.push(b.vertex(v)?.point);
                        }
                    }
                }
                if let Some(line) = line {
                    if found.is_some() {
                        return Ok(None);
                    }
                    found = Some((i, line));
                }
            }
        }
        let Some((i, line)) = found else {
            alone.push(one);
            continue;
        };
        let Some(other) = take_at(&mut cuts, i) else {
            return Ok(None);
        };
        for g in one.beside {
            let Some(patch) = sides.get_mut(g) else {
                return Ok(None);
            };
            patch.push(Side {
                curve: line.copy(k)?,
                from: Corner::Wall(one.at),
                to: Corner::Wall(other.at),
            });
        }
    }
    for cut in &alone {
        run_on_at.push(b.vertex(cut.at)?.point);
    }
    let laid = match cylinder {
        Some(cylinder) => lost_contacts(k, b, cylinder, &around, alone, tol)?,
        None => alone.is_empty().then(Vec::new),
    };
    let Some(laid) = laid else {
        return Ok(None);
    };
    for (g, side) in laid {
        let Some(patch) = sides.get_mut(g) else {
            return Ok(None);
        };
        patch.push(side);
    }

    let mut patches = Vec::new();
    for (same, sides) in around.iter().zip(sides) {
        let Some(&face) = same.first() else {
            return Ok(None);
        };
        let Some(loops) = loops_of(k, sides)? else {
            return Ok(None);
        };
        for boundary in loops {
            let Some(surface) = support(k, b, face, &boundary_points(k, &boundary)?)? else {
                return Ok(None);
            };
            let Some(boundary) = in_the_surface_s_sense(k, &surface, boundary)? else {
                return Ok(None);
            };
            patches.push((surface, boundary));
        }
    }
    Ok(Some(Closing {
        around,
        patches,
        curved,
        run_on_at,
    }))
}

/// The first hole through a round, in the order of the body's faces.
fn first_through_hole(k: &Kernel, b: &mut Brep, tol: f64) -> Result<Option<ThroughHole>> {
    let faces = all_faces(b, None)?;
    first_hole_of(k, b, &faces, tol, Across::Round)
}

/// The first hole or boss across an edge of the faces marked moved.
fn first_hole_across_an_edge(k: &Kernel, b: &mut Brep, tol: f64) -> Result<Option<ThroughHole>> {
    let moved = marked_moved(b)?;
    let walls = cut_corners(k, b, &moved)?.walls;
    first_hole_of(k, b, &walls, tol, Across::Edge)
}

/// The first hole of `across` with one of `walls` as its wall.
fn first_hole_of(
    k: &Kernel,
    b: &mut Brep,
    walls: &[FaceId],
    tol: f64,
    across: Across,
) -> Result<Option<ThroughHole>> {
    for &f in walls {
        match through_hole(k, b, f, tol, across) {
            Ok(None) => {}
            Err(e) if !e.is_unported_or_cancelled() => {}
            r => return r,
        }
    }
    Ok(None)
}

/// Takes the faces `wall` off `b` and closes their openings with the patches of `closing`, each run
/// into the face it lies beside. Returns whether that gives a solid of the faces there were but
/// `wall`, the pieces of a face joined, no looser and in no more lumps than it was.
fn fill(k: &mut Kernel, b: &mut Brep, wall: &[FaceId], closing: Closing) -> Result<bool> {
    let supports: Vec<FaceId> = closing.around.iter().flatten().copied().collect();
    let left =
        (all_faces(b, None)?.len() + closing.around.len()).checked_sub(wall.len() + supports.len());
    let (tolerance, regions) = (b.tolerance(), b.regions().len());
    let own = curved_surfaces(k, b, &closing.around)?;
    let editing = b.editing_enabled();
    crate::topology::brep::p5::remove_faces(k, b, editing, wall)?;
    let mut laid = Vec::new();
    for (surface, boundary) in closing.patches {
        let mut patch = sheet(k, surface, boundary, tolerance)?;
        let faces = all_faces(&patch, None)?;
        let copies = crate::topology::brep::p7::copy_faces_carrying_checked(
            k,
            &mut patch,
            &faces,
            b,
            |_, cause| cause,
        )?;
        if copies.is_empty() {
            return Ok(false);
        }
        laid.extend(copies.into_iter().map(|(_, made)| made));
    }
    super::stitch_and_orient(k, b, &super::StitchAndOrientOptions::default())?;
    b.refresh_cached_topology();
    remove_patch_rims(k, b, &supports, &laid)?;
    b.refresh_cached_topology();
    join_run_on(k, b, &closing.run_on_at)?;
    for f in supports.into_iter().chain(laid) {
        if b.face(f).is_ok() {
            give_back(k, b, f, &own, tolerance)?;
        }
    }
    b.refresh_cached_topology();
    Ok(b.tolerance() <= tolerance
        && b.regions().len() <= regions
        && left == Some(all_faces(b, None)?.len())
        && crate::topology::brep::p2::is_manifold_solid(b)?)
}

/// (not in the fork) Takes the faces `picked` off the solid `b` and runs each face they open on
/// across its opening, on its own surface. A line between two of those faces that the picked ones
/// cut in two goes on through the gap, also one where they touch and no extension of the two
/// would find it: where a round meets the wall that a hole goes through beside it
/// (tangency-labs/solidcraft#41749). Returns whether that closes the solid; where it does not, and
/// with an error, `b` is left part way.
///
/// # Errors
///
/// Those of reading the faces and of closing the openings.
pub fn close_openings(k: &mut Kernel, b: &mut Brep, picked: &[FaceId]) -> Result<bool> {
    let tol = b.tolerance();
    let mut mouth: Vec<(EdgeId, FaceId)> = Vec::new();
    for &f in picked {
        for e in face_edges(b, f)? {
            let beside = edge::faces(b, e, None)?;
            let mut kept = beside.iter().filter(|g| !picked.contains(g));
            match (kept.next(), kept.next(), beside.len()) {
                (None, ..) => {}
                (Some(&g), None, 2) => mouth.push((e, g)),
                _ => return Ok(false),
            }
        }
    }
    match closing(k, b, picked, &mouth, None, tol)? {
        Some(closing) if !closing.patches.is_empty() => {
            let editing = b.editing_enabled();
            b.set_editing_enabled(true);
            let filled = fill(k, b, picked, closing);
            b.set_editing_enabled(editing);
            filled
        }
        _ => Ok(false),
    }
}

impl Drill {
    /// How far the drill of a move by `distance` runs past the open ends of the wall as it was. A
    /// boss's foot stays within the move of the faces it stands on, so that it comes out of no
    /// other side of a thin part.
    fn past(&self, distance: f64) -> f64 {
        if self.boss {
            1.5 * distance.abs()
        } else {
            distance.abs() + self.cylinder.radius()
        }
    }

    /// The flat end taken along by a move by `distance` where its own face is moved too: outwards is
    /// away from a boss's wall, and up into a hole.
    fn take_end_along(&mut self, distance: f64) {
        let boss = self.boss;
        if let Some(end) = self.end.as_mut().filter(|end| end.moved) {
            end.at += if end.low == boss { -distance } else { distance };
        }
    }

    /// Cuts the hole out of `b`, or puts the boss back on it, the drill `past` each end of the wall
    /// as it was but a flat one. Returns whether it went through: an end of the drill that is not
    /// the hole's or the boss's own is not left as a face.
    fn cut(&self, k: &mut Kernel, b: &mut Brep, past: f64, tol: f64) -> Result<bool> {
        let [mut from, mut to] = [self.reach[0] - past, self.reach[1] + past];
        let open = match &self.end {
            None => vec![from, to],
            Some(end) if end.low => vec![to],
            Some(_) => vec![from],
        };
        if let Some(end) = &self.end {
            if end.low {
                from = end.at;
            } else {
                to = end.at;
            }
        }
        let Some(frame) = self.cylinder.frame_at(from) else {
            return Ok(false);
        };
        let mut drill = self.solid(k, &frame, to - from)?;
        for f in all_faces(&drill, None)? {
            match consumed::plane(&drill, f)? {
                None => put(&mut drill, &self.attributes, Some(EntityRef::Face(f)))?,
                Some(p) => {
                    if let Some(end) = &self.end {
                        if (self.cylinder.along(p.origin) - end.at).abs() <= tol {
                            put(&mut drill, &end.attributes, Some(EntityRef::Face(f)))?;
                        }
                    }
                }
            }
        }
        let body = std::mem::take(b);
        *b = if self.boss {
            boolean_union(k, body, drill)?
        } else {
            boolean_difference(k, body, drill)?
        };
        b.refresh_cached_topology();
        if !crate::topology::brep::p2::is_manifold_solid(b)? {
            return Ok(false);
        }
        for f in all_faces(b, None)? {
            let Some(p) = consumed::plane(b, f)? else {
                continue;
            };
            if self.cylinder.is_square_to(p.normal)
                && open
                    .iter()
                    .any(|end| (self.cylinder.along(p.origin) - end).abs() <= tol)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// How many walls `b` has on the drill's cylinder, the pieces of one that meet counted once. The
    /// hole or the boss put back is one more. A second one is a hole in something that the move
    /// brought into the drill's way.
    fn walls(&self, k: &Kernel, b: &Brep, tol: f64) -> Result<usize> {
        let mut pieces = Vec::new();
        for f in all_faces(b, None)? {
            if cylinder_of(k, b, f, tol)?.is_some_and(|c| same_cylinder(&self.cylinder, &c, tol)) {
                pieces.push(f);
            }
        }
        let mut walls = 0;
        while let Some(first) = pieces.pop() {
            walls += 1;
            let mut wall = vec![first];
            while let Some(f) = wall.pop() {
                for e in face_edges(b, f)? {
                    if let Some(g) = face_across(b, e, f)? {
                        if let Some(i) = pieces.iter().position(|&p| p == g) {
                            wall.extend(take_at(&mut pieces, i));
                        }
                    }
                }
            }
        }
        Ok(walls)
    }

    fn solid(&self, k: &mut Kernel, frame: &Axis2Placement, height: f64) -> Result<Brep> {
        create_cylinder_on(k, frame, self.cylinder.radius(), height)
    }

    /// The drill's volume over the wall's extent.
    fn volume(&self) -> f64 {
        let r = self.cylinder.radius();
        crate::math::PI * r * r * (self.reach[1] - self.reach[0])
    }
}

impl OffsetFacesExecutive {
    /// (not in the fork) The move `how` of the faces marked moved, made with the holes of `across`
    /// filled and drilled again after it. `None` where there is no such hole, one does not
    /// fill, no round follows where the holes are through rounds, a corner of a cut edge stays
    /// where it was, or a drill does not go through, leaves nothing of the hole or makes two of it.
    ///
    /// # Errors
    ///
    /// Those of the move, of the filling and of the drilling.
    pub(super) fn move_without_through_holes(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        distance: f64,
        tol: f64,
        across: Across,
    ) -> Result<Option<()>> {
        let mut drills: Vec<Drill> = Vec::new();
        while let Some(hole) = match across {
            Across::Round => first_through_hole(k, b, tol)?,
            Across::Edge => first_hole_across_an_edge(k, b, tol)?,
        } {
            let past = hole.drill.past(distance);
            let mut before = b.clone_standing_for_self()?;
            let faces = all_faces(b, None)?;
            let drill = hole.drill;
            if !fill(k, b, &hole.wall, hole.closing)? {
                return Ok(None);
            }
            // drilled again where it stands, it is the body as it was
            let mut again = b.clone_standing_for_self()?;
            if !drill.cut(k, &mut again, past, tol)?
                || all_faces(&again, None)?.len() != faces.len()
            {
                return Ok(None);
            }
            let had = brep_volume_default(k, &mut before, VOLUME_ACCURACY)?;
            let has = brep_volume_default(k, &mut again, VOLUME_ACCURACY)?;
            let apart = (had - has).abs();
            if apart.is_nan() || apart > SAME_VOLUME * drill.volume() {
                return Ok(None);
            }
            drills.push(drill);
        }
        if drills.is_empty() {
            return Ok(None);
        }
        let moved = marked_moved(b)?;
        if moved.is_empty() {
            return Ok(None);
        }
        let corners = match across {
            Across::Round => None,
            Across::Edge => Some(cut_corners(k, b, &moved)?),
        };
        self.follow_with_picked(k, b, &moved, Vec::new(), Move::By { distance, tol }, tol)?;
        if let Some(corners) = corners {
            if corners.one_left(k, b, distance, self.followed > 0)? {
                return Ok(None);
            }
        }
        // the hole kept a round beside the moved faces from following, and with the hole filled
        // none follows: it would stay behind, beside a step
        if across == Across::Round && self.followed == 0 {
            return Ok(None);
        }
        for drill in drills.iter_mut().rev() {
            drill.take_end_along(distance);
            let (had, walls) = (all_faces(b, None)?.len(), drill.walls(k, b, tol)?);
            if !drill.cut(k, b, drill.past(distance), tol)? {
                return Ok(None);
            }
            // (a face moved past a hole's floor or a boss's top leaves nothing of it)
            let own = 1 + usize::from(drill.end.is_some());
            if across == Across::Edge
                && (all_faces(b, None)?.len() < had + own || drill.walls(k, b, tol)? != walls + 1)
            {
                return Ok(None);
            }
        }
        let naming = b.naming();
        let recorded = b.geometry_owner_keys().clone();
        let keys =
            |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
        Ok(assert_valid(k, b, None, 2, true, &keys)?.then_some(()))
    }

    /// (not in the fork) `first`, the refusal of the move of the faces marked moved, unless the
    /// move can be made with the holes of `across` filled ([`Self::move_without_through_holes`]).
    ///
    /// # Errors
    ///
    /// `first` where that fails too; a cancellation.
    pub(super) fn past_holes(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        distance: f64,
        tol: f64,
        across: Across,
        first: crate::error::SolidError,
    ) -> Result<()> {
        let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        match b.with_rollback(
            |b| self.move_without_through_holes(k, b, distance, tol, across),
            |r| matches!(r, Ok(Some(()))),
        ) {
            Ok(Some(())) => Ok(()),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Ok(None) | Err(_) => {
                self.refusal = refusal;
                self.reason = reason;
                self.followed = followed;
                Err(first)
            }
        }
    }
}
