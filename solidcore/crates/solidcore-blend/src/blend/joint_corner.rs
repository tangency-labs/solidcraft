//! (not upstream) The corner of two rounds whose ball rests on a face beyond a smooth joint,
//! planned so that each round's chain is built alone and the two results are intersected.
//!
//! Upstream: none. Two rounded edges of one radius meet at a vertex `V` with one sharp edge
//! between them that is not rounded: the edge of the plane faces `X_a` and `X_b`, one beside
//! each rounded edge. The rounded edges' other faces at `V`, the side, are one smooth skin:
//! one face, or several joined at `V` by smooth edges (a narrow round held as two faces).
//! The corner of the two rounds is where their spines cross, at the ball that touches `X_a`,
//! `X_b` and the side. While that ball rests on a face of the side at `V`, the corner's
//! pieces are the ones that meet at `V` and the corner is built as any other. Past a radius
//! the ball rests on a face of the skin beyond: its contact has crossed a smooth edge that
//! does not reach `V`. Each round has by then left the side's faces at `V` before its end
//! (the transfer of [docs/generic-blend.md](../../../../docs/generic-blend.md) §3), so the
//! round pieces that cross are not the two that meet at `V`.
//!
//! The rounds asked are the body less what each chain's ball cannot reach, with the edge
//! between `X_a` and `X_b` left sharp: where `B_a` is the body with the first chain rounded
//! alone and `B_b` the body with the second, the result is `B_a ∩ B_b`. The two rounds cross
//! in a sharp edge, their mitre, that runs out of the unrounded edge's end. Rounding is the
//! opening of Rossignac and Requicha ("Offsetting operations in solid modelling", Computer
//! Aided Geometric Design 3, 1986: the solid shrunk by the radius and grown back), which that
//! paper applies to sub-objects and combines by Boolean operations; here each chain alone
//! ends at `V` as an End past a smooth edge, which the support plan builds, and the
//! intersection cuts each round by the other.
//!
//! | Rust     | What                                                                    |
//! |----------|-------------------------------------------------------------------------|
//! | [`plan`] | each vertex of the picked edges where the corner ball rests beyond the vertex's own faces, with the ball |
//! | [`may_apply`] | whether [`plan`] can plan anything, from the topology and the faces' classes alone |
//! | [`meeting_elsewhere`] | the picked edges that meet at a vertex without a planned corner, whose rounds are built together |
//!
//! **What the intersection holds.** `B_a ∩ B_b` is the body less what either round takes off:
//! it keeps what a round removes and loses what a round adds. A round of a concave edge adds
//! material, which the body rounded on another chain alone does not have, so the intersection
//! would give the body without that round. Nothing is planned for a request with a picked
//! edge, at the corner or anywhere else on the body, that is not convex or bounds no
//! material: such a request is blended as before. Two picked edges that meet at a vertex
//! without a planned corner have a corner of their own there, which is the rounds built
//! together and not their intersection (three rounds at a convex vertex meet in a patch the
//! ball rests in, where the three bodies' intersection keeps a tip): [`meeting_elsewhere`]
//! names them, for the caller to build them on one copy.
//!
//! **What is planned.** A vertex with exactly two picked edges, of one radius, both convex
//! and neither closed; exactly one other edge at the vertex that is not smooth, convex,
//! between two plane faces of which one bounds each picked edge; every remaining edge at the
//! vertex smooth; every face of the side a plane or a circular cylinder. The ball is inside
//! the body, so the three edges bound material: a sheet's edges bound none, a sheet has no
//! such corner, and nothing of it is planned. The ball's centre is
//! on the line both planes' offsets share, and on a side face's offset: a root of a linear or
//! a quadratic equation. A centre whose foot lies in a side face at the vertex makes the
//! corner an ordinary one, which is not planned. Otherwise the skin is walked outward across
//! smooth edges, a ring of faces at a time, to the first ring with a face that holds a foot:
//! planned where it holds exactly one. Anything else is not planned and is blended as before.
//!
//! Deviations: not a port; no recursion (the walk visits each face of the body once at most).

use crate::blend::fillet_exact::QuadricKind;
use crate::blend::fillet_executive::session::support_plan::{
    edge_line, face_quadric, locus_roots, Locus, Support, DIR_TOL,
};
use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover;
use crate::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
use crate::error::Result;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::topology::edgeuse::p1::faceuse_orientation;
use crate::topology::face::p2 as face2;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::joint_corner::plan";

/// The fit margin of a refusal's size, in body tolerances (the executive's, `fit_margin`).
const FIT_MARGIN: f64 = 1000.0;

/// The corner of two rounds at a vertex whose ball rests on a face beyond the vertex's own.
#[derive(Debug, Clone, PartialEq)]
pub struct JointCorner {
    /// The vertex the two rounded edges meet at.
    pub vertex: VertexId,
    /// The vertex's point.
    pub at: Point3,
    /// The two picked edges at the vertex.
    pub edges: [EdgeId; 2],
    /// The rounds' radius.
    pub radius: f64,
    /// The centre of the ball that touches both plane faces and the side.
    pub centre: Point3,
    /// The ball's contact with the side.
    pub foot: Point3,
    /// The face of the side the contact lies in: none of the vertex's faces.
    pub face: FaceId,
    /// The radius at which the ball's contact reaches the first smooth edge of the side's
    /// faces at the vertex: below it the corner is the vertex's own. `None` where no such
    /// edge is a straight line the side's normal is constant along.
    pub own_below: Option<f64>,
    /// [`Self::own_below`] less the fit margin of a refusal's size (a thousand of the body's
    /// tolerances), where that leaves a size.
    pub own_fits: Option<f64>,
}

/// `face` as a support of a ball of `radius` inside the body: its plane or cylinder and the
/// offset of the centre along the surface's normal. `None` for any other surface.
fn support_of(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    radius: f64,
    tol: f64,
) -> Result<Option<Support>> {
    let Some(quadric) = face_quadric(k, b, face, tol)? else {
        return Ok(None);
    };
    let Some(outer) = face2::outer_faceuse(b, face)? else {
        return Ok(None);
    };
    // the centre is in the material: against the face's outward normal
    let offset = if faceuse_orientation(b, outer)? == OrientType::Same {
        -radius
    } else {
        radius
    };
    Ok(Some(Support {
        face,
        quadric,
        offset,
    }))
}

/// Whether `point`, on `face`'s surface, lies in the face (on its edges too).
fn in_face(k: &Kernel, b: &mut Brep, face: FaceId, point: Point3) -> Result<bool> {
    let zone = face2::tolerance(b, face)?;
    let mut class = PointClassification::new(zone);
    point_3d_classify(
        k,
        b,
        face,
        point,
        zone,
        true,
        &mut class,
        Point3dClassifyOptions::default(),
    )?;
    Ok(class.point_class() != PointClassType::Unknown)
}

/// The two faces of the manifold edge `e`, or `None` for an edge that is closed, not
/// manifold or between a face and itself.
fn two_faces(b: &Brep, e: EdgeId) -> Result<Option<[FaceId; 2]>> {
    if !edge::is_manifold(b, e)? {
        return Ok(None);
    }
    let (start, end) = edge::start_end_vertices(b, e)?;
    if start == end {
        return Ok(None);
    }
    let faces = edge::faces(b, e, None)?;
    let [f, g] = faces[..] else {
        return Ok(None);
    };
    Ok((f != g).then_some([f, g]))
}

/// The balls of `radius` centred on `line` that touch `face` inside it: each centre with its
/// foot. `None` where the face is of no class read here or a root is not certified.
fn balls_on(
    k: &Kernel,
    b: &mut Brep,
    line: &Locus,
    face: FaceId,
    radius: f64,
    tol: f64,
) -> Result<Option<Vec<(Point3, Point3)>>> {
    let Some(support) = support_of(k, b, face, radius, tol)? else {
        return Ok(None);
    };
    let Some(offset) = support.offset_quadric(tol) else {
        return Ok(None);
    };
    let Some(centres) = locus_roots(k, line, &offset, tol)? else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for centre in centres {
        let Some(foot) = support.foot_of(centre) else {
            return Ok(None);
        };
        // the root is on the sheet of the offset the material is on
        if support.centre_at(foot).distance(centre) > tol {
            continue;
        }
        if in_face(k, b, face, foot)? {
            out.push((centre, foot));
        }
    }
    Ok(Some(out))
}

/// The line two planes share, each given by a point and its unit normal: the point of it
/// nearest `near`, and its unit direction. With `c = n_a x n_b` and `p` the foot of `near` on
/// the first plane, that point is `p - (n_a x c) (n_b . (p_b - p)) / |c|^2`: `p` moved in the
/// first plane, square to the line, onto the second. It is worked out from `near` and not as
/// the line's point nearest the world's origin, which for a part far from that origin is as
/// far from the part: a root on the line from there loses the digits the distance takes, and
/// the root with a cylinder, the difference of two squares of it, loses them twice over (1e7
/// from the origin the centre came out 7e-4 off the cylinder it is a root of, which is not
/// taken for a ball on that face). `None` for planes parallel within [`DIR_TOL`].
fn line_of(pa: Point3, na: Vec3, pb: Point3, nb: Vec3, near: Point3) -> Option<Locus> {
    let cross = na.cross(nb);
    let square = cross.dot(cross);
    if square.sqrt() <= DIR_TOL {
        return None;
    }
    let p = near - na * na.dot(near - pa);
    let origin = p - na.cross(cross) * (nb.dot(pb - p) / square);
    let dir = cross.unitize().ok()?;
    Some(Locus::Line { origin, dir })
}

/// The least radius below `radius` at which the ball that touches the planes `fixed` and a
/// face of `ring` has its contact on a smooth edge of that face leading out of the ring
/// ([`JointCorner::own_below`]). On an edge that is a line `p + s a` with the face's normal
/// `n` constant along it, the centre is `p + s a + o n` (`o` the face's offset, plus or minus
/// the radius `r`), at its offset from both planes: two linear equations in `s` and `r`.
fn own_below(
    k: &Kernel,
    b: &mut Brep,
    fixed: [&Support; 2],
    ring: &[FaceId],
    radius: f64,
    tangent: f64,
) -> Result<Option<f64>> {
    let tol = b.tolerance();
    let mut least: Option<f64> = None;
    for &face in ring {
        let Some(side) = support_of(k, b, face, radius, tol)? else {
            continue;
        };
        for e in face4::edges(b, face, None, false, None)? {
            let Some(faces) = two_faces(b, e)? else {
                continue;
            };
            if faces
                .iter()
                .any(|f| *f != face && (ring.contains(f) || fixed.iter().any(|x| x.face == *f)))
            {
                continue;
            }
            let (smooth, opposite) = test_manifold_tangent_rollover(k, b, e, tangent)?;
            if !smooth || opposite {
                continue;
            }
            let Some((p, along)) = edge_line(k, b, e)? else {
                continue;
            };
            let n = side.quadric.normal(p);
            if (side.quadric.normal(p + along) - n).length() > DIR_TOL {
                continue;
            }
            // n_x . (p + s a + q r n - P_x) = q_x r for each plane x, q the offsets' signs
            let q = side.offset.signum();
            let [xa, xb] = fixed;
            let row = |x: &Support| {
                let nx = x.quadric.dir;
                (
                    nx.dot(along),
                    q * nx.dot(n) - x.offset.signum(),
                    nx.dot(x.quadric.point - p),
                )
            };
            let ((a0, a1, a2), (b0, b1, b2)) = (row(xa), row(xb));
            let det = a0 * b1 - a1 * b0;
            if det.abs() <= DIR_TOL {
                continue;
            }
            let (s, r) = ((a2 * b1 - a1 * b2) / det, (a0 * b2 - a2 * b0) / det);
            if !(s.is_finite() && r.is_finite() && r > 0.0 && r < radius) {
                continue;
            }
            // the contact is on the edge itself, not on its line run on
            let foot = p + along * s;
            let reach = tol.max(edge::tolerance(b, e)?);
            let on_edge = crate::query::edge::closest_point(k, b, e, foot)?
                .is_some_and(|drop| drop.distance <= reach);
            if on_edge && least.is_none_or(|l| r < l) {
                least = Some(r);
            }
        }
    }
    Ok(least)
}

/// The corner at `v`, or `None` where the vertex is not one the module plans (module docs,
/// "What is planned").
#[allow(clippy::too_many_lines)] // one walk, its conditions in the order of the module docs
fn corner_at(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    picked: &[EdgeId],
    size_of: &dyn Fn(EdgeId) -> Option<f64>,
    tangent: f64,
) -> Result<Option<JointCorner>> {
    let edges = vertex::edges(b, v, None)?;
    let mine: Vec<EdgeId> = edges
        .iter()
        .copied()
        .filter(|e| picked.contains(e))
        .collect();
    let [ea, eb] = mine[..] else {
        return Ok(None);
    };
    let (Some(radius), Some(other)) = (size_of(ea), size_of(eb)) else {
        return Ok(None);
    };
    if !(radius.is_finite() && radius > 0.0 && radius == other) {
        return Ok(None);
    }
    // of the vertex's other edges one is sharp, the rest smooth
    let mut sharp = Vec::new();
    for &e in &edges {
        if e == ea || e == eb {
            continue;
        }
        if two_faces(b, e)?.is_none() {
            return Ok(None);
        }
        if !test_manifold_tangent_rollover(k, b, e, tangent)?.0 {
            sharp.push(e);
        }
    }
    let [ex] = sharp[..] else {
        return Ok(None);
    };
    for e in [ea, eb, ex] {
        // the ball is inside the body's material: an edge that bounds none (a sheet's) has no
        // such corner, and no material side to be convex or concave on
        if !edge_bounds_material(b, e)? {
            return Ok(None);
        }
        if test_manifold_tangent_rollover(k, b, e, tangent)?.0 || is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    let (Some(fa), Some(fb), Some(fx)) = (two_faces(b, ea)?, two_faces(b, eb)?, two_faces(b, ex)?)
    else {
        return Ok(None);
    };
    // the plane face beside each picked edge, the two sharing the sharp edge
    let beside = |faces: [FaceId; 2]| -> Option<FaceId> {
        match faces.map(|f| fx.contains(&f)) {
            [true, false] => faces.first().copied(),
            [false, true] => faces.get(1).copied(),
            _ => None,
        }
    };
    let (Some(xa), Some(xb)) = (beside(fa), beside(fb)) else {
        return Ok(None);
    };
    if xa == xb {
        return Ok(None);
    }
    let tol = b.tolerance();
    let (Some(pa), Some(pb)) = (
        support_of(k, b, xa, radius, tol)?,
        support_of(k, b, xb, radius, tol)?,
    ) else {
        return Ok(None);
    };
    let (Some(qa), Some(qb)) = (pa.offset_quadric(tol), pb.offset_quadric(tol)) else {
        return Ok(None);
    };
    if qa.kind != QuadricKind::Plane || qb.kind != QuadricKind::Plane {
        return Ok(None);
    }
    // the line the two planes' offsets share: the centres at the radius from both, held by
    // its point nearest the vertex
    let at = vertex::point(b, v)?;
    let Some(line) = line_of(qa.point, qa.dir, qb.point, qb.dir, at) else {
        return Ok(None);
    };
    // the side at the vertex: where the ball rests on it, the corner is the vertex's own
    let ring: Vec<FaceId> = vertex::faces(b, v)?
        .into_iter()
        .filter(|&f| f != xa && f != xb)
        .collect();
    if ring.is_empty()
        || !fa
            .iter()
            .chain(&fb)
            .all(|f| *f == xa || *f == xb || ring.contains(f))
    {
        return Ok(None);
    }
    for &face in &ring {
        match balls_on(k, b, &line, face, radius, tol)? {
            Some(found) if found.is_empty() => {}
            _ => return Ok(None),
        }
    }
    let own_below = own_below(k, b, [&pa, &pb], &ring, radius, tangent)?;
    // outward across smooth edges, a ring of faces at a time
    let mut visited = ring.clone();
    visited.push(xa);
    visited.push(xb);
    let mut frontier = ring;
    loop {
        k.check_cancelled(OP)?;
        let mut next: Vec<FaceId> = Vec::new();
        for &face in &frontier {
            for e in face4::edges(b, face, None, false, None)? {
                let Some(faces) = two_faces(b, e)? else {
                    continue;
                };
                let Some(&beyond) = faces.iter().find(|f| **f != face) else {
                    continue;
                };
                if visited.contains(&beyond) || next.contains(&beyond) {
                    continue;
                }
                let (smooth, opposite) = test_manifold_tangent_rollover(k, b, e, tangent)?;
                if smooth && !opposite {
                    next.push(beyond);
                }
            }
        }
        if next.is_empty() {
            return Ok(None);
        }
        let mut held: Vec<(FaceId, Point3, Point3)> = Vec::new();
        for &face in &next {
            let Some(found) = balls_on(k, b, &line, face, radius, tol)? else {
                return Ok(None);
            };
            held.extend(found.into_iter().map(|(centre, foot)| (face, centre, foot)));
        }
        match held[..] {
            [] => {}
            [(face, centre, foot)] => {
                return Ok(Some(JointCorner {
                    vertex: v,
                    at,
                    edges: [ea, eb],
                    radius,
                    centre,
                    foot,
                    face,
                    own_below,
                    own_fits: own_below
                        .map(|bound| bound - FIT_MARGIN * tol)
                        .filter(|r| *r > 0.0),
                }));
            }
            _ => return Ok(None),
        }
        visited.extend(next.iter().copied());
        frontier = next;
    }
}

/// Whether [`plan`] can plan a corner of the edges `picked` at `sizes`, from the body's
/// topology and its faces' classes alone: some vertex has exactly two picked edges, of one
/// radius, that bound material, and an edge that is not picked between two plane faces, one
/// beside each. `false` says [`plan`] is empty; `true` says nothing of it.
///
/// # Errors
/// Failures reading the B-rep or a face's surface.
pub fn may_apply(k: &Kernel, b: &Brep, picked: &[EdgeId], sizes: &[f64]) -> Result<bool> {
    if picked.len() < 2 || (sizes.len() != 1 && sizes.len() != picked.len()) {
        return Ok(false);
    }
    let size_of = |e: EdgeId| -> Option<f64> {
        let i = picked.iter().position(|&p| p == e)?;
        sizes.get(i).or_else(|| sizes.first()).copied()
    };
    let tol = b.tolerance();
    let mut seen: Vec<VertexId> = Vec::new();
    for &e in picked {
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            if seen.contains(&v) {
                continue;
            }
            seen.push(v);
            let edges = vertex::edges(b, v, None)?;
            let mine: Vec<EdgeId> = edges
                .iter()
                .copied()
                .filter(|x| picked.contains(x))
                .collect();
            let [ea, eb] = mine[..] else {
                continue;
            };
            if size_of(ea).is_none() || size_of(ea) != size_of(eb) {
                continue;
            }
            if !(edge_bounds_material(b, ea)? && edge_bounds_material(b, eb)?) {
                continue;
            }
            let (Some(fa), Some(fb)) = (two_faces(b, ea)?, two_faces(b, eb)?) else {
                continue;
            };
            for &other in &edges {
                if other == ea || other == eb {
                    continue;
                }
                let Some([f, g]) = two_faces(b, other)? else {
                    continue;
                };
                let between =
                    (fa.contains(&f) && fb.contains(&g)) || (fa.contains(&g) && fb.contains(&f));
                if !between {
                    continue;
                }
                let plane =
                    |face: FaceId| -> Result<bool> {
                        Ok(face_quadric(k, b, face, tol)?
                            .is_some_and(|q| q.kind == QuadricKind::Plane))
                    };
                if plane(f)? && plane(g)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The corners of the edges `picked`, rounded at `sizes` (one for all, or one per edge),
/// whose ball rests on a face beyond their vertex's own: one per such vertex (module docs),
/// `tangent` the angle (radians) within which two faces are tangent along an edge. Empty
/// where there is none. The body's geometry is not changed (classifying a point in a face
/// builds what the face lacks of its trims).
///
/// Nothing is planned, whatever the corners, where a picked edge is not convex or bounds no
/// material (module docs, "What the intersection holds").
///
/// # Errors
/// Cancellation, and failures reading the B-rep, testing an edge's tangency or convexity or
/// classifying a point in a face.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    tangent: f64,
) -> Result<Vec<JointCorner>> {
    k.check_cancelled(OP)?;
    let mut corners = Vec::new();
    if picked.len() < 2
        || (sizes.len() != 1 && sizes.len() != picked.len())
        || !(tangent > 0.0 && tangent < std::f64::consts::FRAC_PI_2)
    {
        return Ok(corners);
    }
    let size_of = |e: EdgeId| -> Option<f64> {
        let i = picked.iter().position(|&p| p == e)?;
        sizes.get(i).or_else(|| sizes.first()).copied()
    };
    let mut seen: Vec<VertexId> = Vec::new();
    for &e in picked {
        k.check_cancelled(OP)?;
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            if seen.contains(&v) {
                continue;
            }
            seen.push(v);
            if let Some(corner) = corner_at(k, b, v, picked, &size_of, tangent)? {
                corners.push(corner);
            }
        }
    }
    if corners.is_empty() {
        return Ok(corners);
    }
    // the construction intersects the bodies of the chains rounded alone, which holds only
    // what the rounds take off: a round that adds material (a concave edge's) would be lost
    for &e in picked {
        if !edge_bounds_material(b, e)? || is_concave_edge(k, b, e)? {
            return Ok(Vec::new());
        }
    }
    Ok(corners)
}

/// The picked edges that meet at a vertex where no corner of `corners` is, two by two by
/// their places in `picked`: the first picked edge at the vertex with each other one there.
/// The rounds of two such edges are built together, with the corner they have at that vertex
/// (module docs, "What the intersection holds"); two edges of one chain meet so where one
/// runs on into the other.
///
/// # Errors
/// Failures reading the B-rep.
pub fn meeting_elsewhere(
    b: &Brep,
    picked: &[EdgeId],
    corners: &[JointCorner],
) -> Result<Vec<[usize; 2]>> {
    let mut first_at: Vec<(VertexId, usize)> = Vec::new();
    let mut pairs = Vec::new();
    for (i, &e) in picked.iter().enumerate() {
        let (start, end) = edge::start_end_vertices(b, e)?;
        let ends = if start == end {
            [start, None]
        } else {
            [start, end]
        };
        for v in ends.into_iter().flatten() {
            if corners.iter().any(|corner| corner.vertex == v) {
                continue;
            }
            match first_at.iter().find(|(seen, _)| *seen == v) {
                Some(&(_, first)) => pairs.push([first, i]),
                None => first_at.push((v, i)),
            }
        }
    }
    Ok(pairs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_exact::BlendQuadric;

    #[test]
    fn the_line_of_two_planes_lies_on_both() {
        let (na, nb) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
                std::f64::consts::FRAC_1_SQRT_2,
            ),
        );
        let (pa, pb) = (Vec3::new(14.0, 3.0, 2.0), Vec3::new(20.0, -1.0, 25.0));
        let near = Vec3::new(-4.0, 9.0, 40.0);
        let Some(Locus::Line { origin, dir }) = line_of(pa, na, pb, nb, near) else {
            panic!("two planes that cross have a line");
        };
        for t in [-3.0, 0.0, 7.5] {
            let x = origin + dir * t;
            assert!(na.dot(x - pa).abs() < 1.0e-12);
            assert!(nb.dot(x - pb).abs() < 1.0e-12);
        }
        // its point nearest `near`: on the line x = 14, x + z = 45, at y = 9
        assert!(dir.dot(near - origin).abs() < 1.0e-12);
        let foot = Vec3::new(14.0, 9.0, 31.0);
        assert!(origin.distance(foot) < 1.0e-12, "{origin:?}");
        assert!(line_of(pa, na, pb, na, near).is_none());
    }

    /// The centre line of a corner 1e8 from the world's origin along the line, and its root on
    /// the offset of a cylinder there. The planes are x = 15 and x + z = 46 moved in by 1, the
    /// cylinder's offset has its axis along x through (y, z) = (14, 32.5) and radius 5.5: the
    /// line is x = 14, z = 32 - 2^(1/2), and the ball rests at y = 14 + (5.5^2 - (z - 32.5)^2)^(1/2),
    /// all of it moved 1e8 along y. Held by its point nearest the origin the line starts 1e8
    /// from its root, the constant of the quadratic is the difference of 1e16 and 30, and the
    /// root comes out 6e-2 from the ball (7e-4 at 1e7, 3e-6 at 1e6).
    #[test]
    fn the_line_of_two_planes_far_from_the_origin_is_held_at_the_part() {
        const FAR: f64 = 1.0e8;
        let k = Kernel::default();
        let root2 = std::f64::consts::SQRT_2;
        let (na, nb) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0 / root2, 0.0, 1.0 / root2),
        );
        let pa = Vec3::new(14.0, FAR - 7.0, 3.0);
        let pb = Vec3::new(0.0, FAR + 3.0, 46.0 - root2);
        let vertex = Vec3::new(15.0, FAR + 20.324_555_320_336_76, 31.0);
        let Some(line) = line_of(pa, na, pb, nb, vertex) else {
            panic!("two planes that cross have a line");
        };
        let Locus::Line { origin, dir } = line else {
            panic!("a line");
        };
        let z = 32.0 - root2;
        assert!(
            origin.distance(Vec3::new(14.0, vertex.y, z)) < 1.0e-7,
            "{origin:?}"
        );
        assert!(dir.cross(Vec3::new(0.0, 1.0, 0.0)).length() < 1.0e-15);
        let offset = BlendQuadric {
            kind: QuadricKind::Cylinder,
            point: Vec3::new(-3.0, FAR + 14.0, 32.5),
            dir: Vec3::new(1.0, 0.0, 0.0),
            radius: 5.5,
            ..BlendQuadric::default()
        };
        let roots = locus_roots(&k, &line, &offset, 1.0e-6).unwrap().unwrap();
        let ball = Vec3::new(
            14.0,
            FAR + 14.0 + (5.5 * 5.5 - (z - 32.5) * (z - 32.5)).sqrt(),
            z,
        );
        assert_eq!(roots.len(), 2, "{roots:?}");
        let nearest = roots
            .iter()
            .map(|c| c.distance(ball))
            .fold(f64::INFINITY, f64::min);
        assert!(nearest < 1.0e-7, "{roots:?} for {ball:?}");
    }
}
