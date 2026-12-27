//! The plan of a round or chamfer of a whole circular rim wider than a short face beside it: a
//! boss's top rim rounded wider than the boss is high, a collar's rim wider than its top, a
//! counterbore's rim wider than it is deep. For an application that turns the blend's section
//! a whole turn about the rim's axis and cuts the part's material within the ring.
//!
//! Not upstream (solidcore's). The rim is a circle between a plane square to its axis and a
//! cylinder about it, convex; one of the two faces is narrower than the blend's band (its other
//! side a coaxial circle no farther than the band reaches: a boss's foot, a collar's or a
//! counterbore's floor), and that far side is concave. The executives refuse it ("the blend
//! runs off a face into the material") or fail to sew it. In the rim's half plane through its
//! axis the faces are lines and the blend's section is the straight edge's: the round past a
//! narrow side of [`crate::blend::run_out::plan_past_narrow_side`], keeping the far edge (the
//! ball touching the far edge, tangent to the other face) or rolled past it and trimmed by the
//! floor carried on; a chamfer keeping the far edge (its triangle to the far edge) or rolled
//! past it and trimmed by the floor. Every face is a turn of the section's pieces: a torus, a
//! cone, the floor's plane or cylinder, so the result is exact.
//!
//! A plan is made only for one picked edge that is a whole circle between such a plane and
//! cylinder, convex, whose narrow face's every other edge is one coaxial circle (its far side),
//! concave, whose other face (the floor) is a plane square to the axis or a cylinder about it,
//! whose kept face holds the blend's contact circle between the rim and its own nearest other
//! circle, and whose section stays clear of the axis.

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_executive::session::fit_size::{circle_of, support_of, Support};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::run_out::{
    chamfer_keeping_side, one, round_past_side, NarrowSide, RevolveAxis, RunOut, RunOutKind,
    RunOutSection,
};
use crate::blend::straight_wedge::StraightWedge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::edge_closest_point;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, EdgeId, FaceId};

/// The greatest sine between two axes, or a face's normal and the rim's axis, for them to be
/// taken as one direction.
const SAME_AXIS: f64 = 1e-9;

/// A circle about an axis: its centre, unit axis and radius.
#[derive(Debug, Clone, Copy)]
struct Circle {
    centre: Point3,
    axis: Vec3,
    radius: f64,
}

/// Edge `e`'s circle, where its curve is a whole circle (its two ends one vertex).
fn whole_circle(b: &Brep, e: EdgeId) -> Result<Option<Circle>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let Some((centre, axis, radius)) = circle_of(curve) else {
        return Ok(None);
    };
    if edge::start_vertex(b, e)? != edge::end_vertex(b, e)? {
        return Ok(None);
    }
    Ok(Some(Circle {
        centre,
        axis,
        radius,
    }))
}

/// The radius of the whole circular rim `e` with a plane or a cylinder on each side: `None` for any
/// other edge, which neither [`plan_past_narrow_side`] nor [`wider_than_its_end`] answers for.
///
/// # Errors
/// The kernel's errors from the topology reads.
pub fn flat_or_round_rim(b: &Brep, e: EdgeId) -> Result<Option<f64>> {
    let Some(rim) = whole_circle(b, e)? else {
        return Ok(None);
    };
    for f in edge::faces(b, e, None)? {
        if support_of(b, f)?.is_none() {
            return Ok(None);
        }
    }
    Ok(Some(rim.radius))
}

/// Whether `c` lies about the axis of `rim`: parallel axes, the centre on the axis.
fn coaxial(c: &Circle, rim: &Circle, zone: f64) -> bool {
    c.axis.cross(rim.axis).length() <= SAME_AXIS
        && (c.centre - rim.centre).cross(rim.axis).length() <= zone
}

/// The run-out of the blend `kind` of size `size` of the whole circular rim `edges` (one edge),
/// past a face beside it narrower than its band ([`self`]): keeping the far edge, or with
/// `keep_edges` false rolled past it and trimmed by the floor. `None` where that is not the
/// case.
///
/// # Errors
/// The kernel's errors from the topology walks, the faces' normals and the bounding box.
pub fn plan_past_narrow_side(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    size: f64,
    keep_edges: bool,
) -> Result<Option<RunOut>> {
    let [e] = edges else {
        return Ok(None);
    };
    let e = *e;
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let part = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(part > 0.0 && part.is_finite()) {
        return Ok(None);
    }
    let tolerance = (part * 1e-9).max(1e-9);
    let zone = (part * 1e-7).max(1e-7);
    let Some(rim) = whole_circle(b, e)? else {
        return Ok(None);
    };
    if is_concave_edge(k, b, e)? {
        return Ok(None);
    }
    let Some(vertex) = edge::start_vertex(b, e)? else {
        return Ok(None);
    };
    // the two faces, their outward normals at a point of the rim, and their kinds
    let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(None);
    };
    let mid = b.edge(e)?.interval.evaluate(0.5);
    let (f0, n0) = outward(k, b, u0, mid)?;
    let (f1, n1) = outward(k, b, u1, mid)?;
    if f0 == f1 {
        return Ok(None);
    }
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let at = curve.evaluate_point(k, mid)?;
    let Some((_, radial)) =
        (at - rim.centre - rim.axis * (at - rim.centre).dot(rim.axis)).length_and_unit()
    else {
        return Ok(None);
    };
    let along = rim.axis.cross(radial);
    // the faces' kinds: a plane square to the axis through the rim, and a cylinder about it
    // of its radius
    for f in [f0, f1] {
        match support_of(b, f)? {
            Some(Support::Plane(p, n)) => {
                if n.cross(rim.axis).length() > SAME_AXIS || (rim.centre - p).dot(n).abs() > zone {
                    return Ok(None);
                }
            }
            Some(Support::Cylinder(o, ax, r)) => {
                let c = Circle {
                    centre: o,
                    axis: ax,
                    radius: r,
                };
                if !coaxial(&c, &rim, zone) || (r - rim.radius).abs() > zone {
                    return Ok(None);
                }
            }
            None => return Ok(None),
        }
    }
    // the directions into each face from the rim, square to it, as a straight convex edge's:
    // each face lies against the other's outward normal
    let into_of = |n: Vec3, other: Vec3| -> Option<Vec3> {
        let (_, across) = n.cross(along).length_and_unit()?;
        let lean = across.dot(other);
        if lean.abs() < 1e-6 {
            return None;
        }
        Some(if lean < 0.0 { across } else { across * -1.0 })
    };
    let (Some(i0), Some(i1)) = (into_of(n0, n1), into_of(n1, n0)) else {
        return Ok(None);
    };
    let wedge = StraightWedge {
        edge: e,
        start: at,
        end: at,
        along,
        into: [i0, i1],
        normals: [n0, n1],
        faces: [f0, f1],
        vertices: [vertex, vertex],
        concave: false,
    };
    let Some(mut plain) = one(&wedge, kind, size, part, tolerance) else {
        return Ok(None);
    };
    plain.about = Some(RevolveAxis {
        origin: rim.centre,
        direction: rim.axis,
    });
    // the narrow face, its far circle's distance in from the rim and the floor beyond it
    let mut narrow = None;
    for (i, (&face, &into)) in wedge.faces.iter().zip(&wedge.into).enumerate() {
        let Some((width, far)) = far_circle(b, face, e, &rim, at, into, zone)? else {
            continue;
        };
        if width < plain.reach - tolerance {
            if narrow.is_some() {
                return Ok(None);
            }
            narrow = Some((i, width, far));
        }
    }
    let Some((n, width, far)) = narrow else {
        return Ok(None);
    };
    let narrow_face = if n == 0 { f0 } else { f1 };
    let kept_face = if n == 0 { f1 } else { f0 };
    let Some(floor_out) = floor_normal(k, b, far, narrow_face, &rim, radial)? else {
        return Ok(None);
    };
    let ns = NarrowSide {
        n,
        width,
        floor_out,
        kept_face,
    };
    let (mut planned, contact) = match kind {
        RunOutKind::Round => {
            match round_past_side(&wedge, &plain, size, keep_edges, &ns, tolerance) {
                Some(found) => found,
                None => return Ok(None),
            }
        }
        RunOutKind::Chamfer if keep_edges => {
            match chamfer_keeping_side(&wedge, &plain, size, &ns) {
                Some(p) => (p, size),
                None => return Ok(None),
            }
        }
        RunOutKind::Chamfer => match chamfer_rolled_past(&wedge, &plain, size, &ns) {
            Some(p) => (p, size),
            None => return Ok(None),
        },
    };
    // the kept face holds the contact circle: between the rim and its nearest other circle
    let kept_into = if n == 0 { i1 } else { i0 };
    let room = match far_circle(b, kept_face, e, &rim, at, kept_into, zone)? {
        Some((w, _)) => w,
        // a disc: no other circle, the contact circle's radius above zero
        None if plane_disc(b, kept_face, e)? => rim.radius,
        None => match room_outward(k, b, kept_face, e, &rim, radial, kept_into)? {
            Some(w) => w,
            None => return Ok(None),
        },
    };
    if contact >= room - tolerance {
        return Ok(None);
    }
    // the section clear of the axis: every point of it at a positive radius
    let clear = planned.section_pieces().iter().all(|p| match *p {
        crate::blend::run_out::SectionPiece::Line { start, end } => [start, end]
            .iter()
            .all(|q| (*q - rim.centre).cross(rim.axis).length() > zone),
        crate::blend::run_out::SectionPiece::Arc { centre, radius, .. } => {
            (centre - rim.centre).cross(rim.axis).length() > radius + zone
        }
    });
    if !clear {
        return Ok(None);
    }
    // the bands are read as planes along a straight edge; nothing stands within the contact
    // circle here (the room above is up to the kept face's nearest other edge)
    planned.bands = [None; 2];
    Ok(Some(planned))
}

/// Where the round of radius `size`, or the chamfer `size` along both faces, of the rod's end rim
/// `edge` does not fit the rod: the rim a whole convex circle of radius `R < size` between a flat
/// disc it bounds alone and the cylinder about it. The point at the rim's middle, and `R` less
/// the slack the executives' own bound has. `None` where that is not the case, or `size` is `R`
/// to a millionth.
///
/// No other construction makes one either. A ball touching the cylinder from inside has its centre
/// `R - size < 0` from the axis, and a chamfer would end on the disc past its centre. The
/// run-out past a narrow side ([`plan_past_narrow_side`]) wants a round's centre further from the
/// axis than the radius, and it lies nearer than `R`; a chamfer's contact it wants within the disc.
///
/// # Errors
/// The kernel's errors from the topology walks and the evaluation.
pub fn wider_than_its_end(
    k: &Kernel,
    b: &mut Brep,
    edge: EdgeId,
    size: f64,
) -> Result<Option<(Point3, f64)>> {
    let Some(rim) = whole_circle(b, edge)? else {
        return Ok(None);
    };
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(size > rim.radius * (1.0 + 1.0e-6)) || is_concave_edge(k, b, edge)? {
        return Ok(None);
    }
    let zone = (rim.radius * 1e-7).max(1e-7);
    let (mut disc, mut wall) = (false, false);
    for f in edge::faces(b, edge, None)? {
        match support_of(b, f)? {
            Some(Support::Plane(p, n)) => {
                disc = n.cross(rim.axis).length() <= SAME_AXIS
                    && (rim.centre - p).dot(n).abs() <= zone
                    && plane_disc(b, f, edge)?;
            }
            Some(Support::Cylinder(centre, axis, radius)) => {
                let c = Circle {
                    centre,
                    axis,
                    radius,
                };
                wall = coaxial(&c, &rim, zone) && (radius - rim.radius).abs() <= zone;
            }
            None => return Ok(None),
        }
    }
    if !(disc && wall) {
        return Ok(None);
    }
    let Some(curve) = edge::curve(b, edge)? else {
        return Ok(None);
    };
    let at = curve.evaluate_point(k, b.edge(edge)?.interval.evaluate(0.5))?;
    Ok(Some((at, rim.radius * (1.0 - 1.0e-13))))
}

/// How far out from the rim a plane `face` that runs outward from it (`into` along the
/// rim's `radial`) reaches before any other edge of it: the least distance from the rim's
/// centre of its other edges (a seam left out), less the rim's radius. `None` where the face
/// runs inward or an edge lies within the rim's circle.
fn room_outward(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    rim_edge: EdgeId,
    rim: &Circle,
    radial: Vec3,
    into: Vec3,
) -> Result<Option<f64>> {
    if into.dot(radial) <= 0.0 || !matches!(support_of(b, face)?, Some(Support::Plane(..))) {
        return Ok(None);
    }
    let mut least = f64::INFINITY;
    for o in face_edges(b, face)? {
        if o == rim_edge || edge::faces(b, o, None)? == vec![face] {
            continue;
        }
        let near = edge_closest_point(k, b, o, rim.centre)?.closest.point;
        least = least.min((near - rim.centre).length());
    }
    if least <= rim.radius || !least.is_finite() {
        return Ok(None);
    }
    Ok(Some(least - rim.radius))
}

/// Whether `face` is a plane disc bounded by `rim` alone.
fn plane_disc(b: &Brep, face: FaceId, rim: EdgeId) -> Result<bool> {
    let mut others = 0;
    for o in face_edges(b, face)? {
        if o != rim && edge::faces(b, o, None)? != vec![face] {
            others += 1;
        }
    }
    Ok(others == 0 && matches!(support_of(b, face)?, Some(Support::Plane(..))))
}

/// The far side of `face` from `rim_edge` (`rim` its circle, `at` a point of it, `into` the
/// direction into the face there): its other edges, all one coaxial whole circle, and how far
/// in from the rim it lies, along `into` (its radius's or its level's difference). `None` where
/// the face has no other edge or others than one such circle.
fn far_circle(
    b: &Brep,
    face: FaceId,
    rim_edge: EdgeId,
    rim: &Circle,
    at: Point3,
    into: Vec3,
    zone: f64,
) -> Result<Option<(f64, EdgeId)>> {
    // its edges but the rim and a seam (an edge both of whose uses are the face's)
    let mut others = Vec::new();
    for o in face_edges(b, face)? {
        if o != rim_edge && edge::faces(b, o, None)? != vec![face] {
            others.push(o);
        }
    }
    let [far] = others.as_slice() else {
        return Ok(None);
    };
    let Some(c) = whole_circle(b, *far)? else {
        return Ok(None);
    };
    if !coaxial(&c, rim, zone) {
        return Ok(None);
    }
    // the far circle's point in the rim's half plane through `at`, and its distance along
    // `into`
    let radial = at - rim.centre - rim.axis * (at - rim.centre).dot(rim.axis);
    let Some((_, radial)) = radial.length_and_unit() else {
        return Ok(None);
    };
    let level = (c.centre - rim.centre).dot(rim.axis);
    let q = rim.centre + rim.axis * level + radial * c.radius;
    let width = (q - at).dot(into);
    // the far point lies along `into` from the rim: nothing of it across
    if width <= zone || width.is_nan() || ((q - at) - into * width).length() > zone {
        return Ok(None);
    }
    Ok(Some((width, *far)))
}

/// The floor's outward normal across the concave far circle `far` of `narrow_face`, in the
/// rim's half plane at `radial`: the floor a plane square to the axis or a cylinder about it,
/// its normal's radial and axial parts the same at every point of the circle. `None` where the
/// far circle is convex or the floor is no such face.
fn floor_normal(
    k: &Kernel,
    b: &mut Brep,
    far: EdgeId,
    narrow_face: FaceId,
    rim: &Circle,
    radial: Vec3,
) -> Result<Option<Vec3>> {
    if !is_concave_edge(k, b, far)? {
        return Ok(None);
    }
    let Some(u0) = edge::blend_edgeuse(k, b, far)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(None);
    };
    let mid = b.edge(far)?.interval.evaluate(0.5);
    let mut floor = None;
    for u in [u0, u1] {
        let (f, n) = outward(k, b, u, mid)?;
        if f != narrow_face {
            floor = Some((f, n));
        }
    }
    let Some((f, n)) = floor else {
        return Ok(None);
    };
    match support_of(b, f)? {
        Some(Support::Plane(_, pn)) if pn.cross(rim.axis).length() <= SAME_AXIS => {}
        Some(Support::Cylinder(o, ax, r)) => {
            let c = Circle {
                centre: o,
                axis: ax,
                radius: r,
            };
            if !coaxial(&c, rim, (r * 1e-9).max(1e-9)) {
                return Ok(None);
            }
        }
        _ => return Ok(None),
    }
    let Some(curve) = edge::curve(b, far)? else {
        return Ok(None);
    };
    let p = curve.evaluate_point(k, mid)?;
    let Some((_, there)) =
        (p - rim.centre - rim.axis * (p - rim.centre).dot(rim.axis)).length_and_unit()
    else {
        return Ok(None);
    };
    Ok(Some(radial * n.dot(there) + rim.axis * n.dot(rim.axis)))
}

/// The section of `w`'s chamfer of `d` rolled past its narrow side `ns` (`plain` its plain
/// run-out) and trimmed by the floor's line through the far edge: the edge, the contact `d` in
/// along the kept face, where the chamfer's line meets the floor's line, and the far edge.
/// `None` where the chamfer's line does not cross the floor's line between its contacts.
fn chamfer_rolled_past(
    w: &StraightWedge,
    plain: &RunOut,
    d: f64,
    ns: &NarrowSide,
) -> Option<RunOut> {
    let [a_in3, f_in3] = if ns.n == 0 {
        [w.into[1], w.into[0]]
    } else {
        w.into
    };
    let dir = |v: Vec3| [v.dot(plain.x), v.dot(plain.y)];
    let (a_in, f_in, g_out) = (dir(a_in3), dir(f_in3), dir(ns.floor_out));
    let t0 = [a_in[0] * d, a_in[1] * d];
    let t1 = [f_in[0] * d, f_in[1] * d];
    let foot = [f_in[0] * ns.width, f_in[1] * ns.width];
    // the chamfer's line t0 + s (t1 - t0) meets the floor's line (p - foot) . g_out = 0
    let side = |p: [f64; 2]| (p[0] - foot[0]) * g_out[0] + (p[1] - foot[1]) * g_out[1];
    let (s0, s1) = (side(t0), side(t1));
    if !(s0 > 0.0 && s1 < 0.0) {
        return None;
    }
    let s = s0 / (s0 - s1);
    let q = [t0[0] + (t1[0] - t0[0]) * s, t0[1] + (t1[1] - t0[1]) * s];
    let turn = t0[0] * foot[1] - t0[1] * foot[0];
    let points = if turn > 0.0 {
        [[0.0, 0.0], t0, q, foot]
    } else if turn < 0.0 {
        [[0.0, 0.0], foot, q, t0]
    } else {
        return None;
    };
    let to3 = |p: [f64; 2]| plain.origin + plain.x * p[0] + plain.y * p[1];
    let inside = [
        (t0[0] + q[0] + foot[0]) / 3.0,
        (t0[1] + q[1] + foot[1]) / 3.0,
    ];
    let face_mid = [(t0[0] + q[0]) * 0.5, (t0[1] + q[1]) * 0.5];
    let mut p = *plain;
    p.section = RunOutSection::Quad(points);
    p.inside = to3(inside);
    p.face_point = to3(face_mid);
    p.reach = d.max(ns.width);
    Some(p)
}
