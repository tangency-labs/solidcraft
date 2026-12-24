//! Operands read at tolerances far apart, made to agree before a boolean where the coarser one
//! allows it (not upstream, tangency-labs/solidcore#3292).
//!
//! A boolean's result takes its operands' larger tolerance: entities the finer operand keeps
//! apart that lie closer than that are one in the result (the two vertices of a short edge
//! merge, its faces' edges run together), and the check refuses the body (`SmFace` test #34,
//! partially coincident edges). A part read from a file at the file's round tolerance
//! (0.01 mm) joined by one with edges of a few microns, such as a letter read finer for its
//! own short edges (`solidcore-step`'s feature tolerance), is the case.
//!
//! The same holds at one vertex: a vertex with a tolerance larger than its body's (an imported
//! corner whose tolerance covers its gap) may hold a whole edge of the other operand, which is
//! then one point in the result, and is squeezed before the boolean (`squeezed_into_balls`).

use std::collections::BTreeMap;

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::RadialSupport;
use crate::curve::from_parameters::zone_tolerance;
use crate::error::Result;
use crate::geom::certified::{distance, next_up, UNDERFLOW_ROOT};
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{
    coincidence_reach_3d, coincidence_tol_3d, size_estimate_to_zone_tol_3d, zone_reach_3d,
    zone_tol3d, GAP_REMEASURE_ULPS, LARGE_SMALL_SIZE_RATIO, UNINIT_TOL, USE_DEFAULT, ZONE_TOL_3D,
};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::math::gamma;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p2::{cover_widest_tolerance, widest_tolerance};
use crate::topology::brep::p3::brep_copy;
use crate::topology::brep::p5::combine_coincident_vertices;
use crate::topology::brep::validation::spatial::SpatialIndex;
use crate::topology::brep::validation::{check_brep, update_tolerances_after_boolean, CheckLevel};
use crate::topology::face::p3::set_tolerance as face_set_tolerance;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// How far the rounding of the stored coordinates of `p` and `q` can move `(p - q)` along
/// `direction`, times the length of `direction`. A body moved or turned into place stores each
/// coordinate to an ulp of its own size, so each axis counts by its share of `direction`: a
/// large coordinate square to `direction` moves nothing along it.
fn stored_rounding_along(direction: Point3, p: Point3, q: Point3) -> f64 {
    gamma(12)
        * (direction.x.abs() * (p.x.abs() + q.x.abs())
            + direction.y.abs() * (p.y.abs() + q.y.abs())
            + direction.z.abs() * (p.z.abs() + q.z.abs()))
}

/// Two different drops of a corner on the two straight edges of a planar corner are
/// two places. If both lie in the intersection search bands but past the edges' own
/// coincidence reach, imprinting the corner on either edge can also join it to the
/// other drop. Resolve their separation before any face pair is classified.
fn distinct_corner_feet(k: &Kernel, body: &Brep, other: &Balls, zone: f64) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    // A longer separation already fits the operands' feature resolution.
    let window = zone / FEATURE_MARGIN;
    let index = SpatialIndex::new(
        other
            .by_x
            .iter()
            .map(|(p, _)| Some(Extent3d::from_point(*p))),
    );
    for id in body.vertices().ids() {
        let v = body.vertex(id)?;
        k.check_cancelled("boolean::operand_tolerances::distinct_corner_feet")?;
        for candidate in index.near_point(v.point, window) {
            let Some(&(q, q_zone)) = other.by_x.get(candidate) else {
                continue;
            };
            let apart = distance(v.point, q);
            let separation = apart.value - apart.bound;
            // These are two different native corners even at the intersection search width.
            if !(separation > v.tolerance + q_zone && separation <= window) {
                continue;
            }
            for f in vertex::faces(body, id)? {
                let Some(SurfaceKind::Plane(plane)) =
                    body.face(f)?.surface.as_ref().map(Surface::kind)
                else {
                    continue;
                };
                let position = plane.position();
                let normal = position.z_axis();
                let len = normal.length();
                if !(len.is_finite() && len > 0.0) {
                    continue;
                }
                // A stored vertex can sit off its own face within its tolerance.
                // Both corners must lie on the actual plane to coordinate rounding.
                if ![v.point, q].into_iter().all(|p| {
                    let delta = p - position.origin();
                    let round = gamma(12) * delta.length() + UNDERFLOW_ROOT;
                    // The local offset does not show what a coordinate far from the
                    // origin was rounded by when it was stored.
                    let stored = stored_rounding_along(normal, p, position.origin());
                    delta.dot(normal).abs() <= round * len + stored
                }) {
                    continue;
                }
                let mut feet: Vec<(Point3, f64, f64, f64)> = Vec::new();
                for e in vertex::edges(body, id, Some(f))? {
                    let ed = body.edge(e)?;
                    let Some(CurveKind::Line(support)) = ed.curve.as_ref().map(Curve::kind) else {
                        continue;
                    };
                    // Evaluate both ends about q, retaining the line's native parameterisation.
                    // Subtraction rounds relative to the local offset; constructing a world
                    // foot and then subtracting q would introduce a second, world-sized rounding.
                    let origin = support.line_point() - q;
                    let direction = support.line_vector();
                    let scale = support.line_scale();
                    let endpoint = |t| {
                        let (step, size) = if let Some(step) = support.exact_step_parameter_at(t) {
                            (step, step.abs())
                        } else {
                            let step = support.convert_t_from_nurbs_to_step(t);
                            // The interpolated parameter is lo + offset. |lo| + |offset|
                            // is bounded by 2 |lo| + |step| even if those terms cancel.
                            (step, 2.0 * support.step_interval().min().abs() + step.abs())
                        };
                        (origin + (step * scale) * direction, size)
                    };
                    let (start, start_size) = endpoint(ed.interval.min());
                    let (end, end_size) = endpoint(ed.interval.max());
                    let line = end - start;
                    let len = line.length();
                    let coordinate_error = gamma(32)
                        * (origin.length()
                            + scale.abs() * direction.length() * (start_size + end_size))
                        + UNDERFLOW_ROOT;
                    if len.partial_cmp(&coordinate_error) != Some(core::cmp::Ordering::Greater) {
                        continue;
                    }
                    let from_start = -start;
                    let fraction = from_start.dot(line) / line.dot(line);
                    let rounding =
                        coordinate_error * (1.0 + from_start.length() / (len - coordinate_error));
                    if !(fraction * len > rounding && (1.0 - fraction) * len > rounding) {
                        continue;
                    }
                    let foot = start + fraction * line;
                    let gap = foot.length();
                    let contact = coincidence_tol_3d(k, q_zone, ed.tolerance);
                    // The foot is distinctly off this edge, but the wider intersection
                    // search still includes it (including rounding at the band's end, that
                    // of the stored coordinates too).
                    let stored = stored_rounding_along(foot, support.line_point(), q) / gap;
                    if !(gap - rounding > contact
                        && gap - rounding - stored <= q_zone + ed.tolerance)
                    {
                        continue;
                    }
                    for &(other_foot, other_zone, other_gap, other_error) in &feet {
                        let span = foot.distance(other_foot) - rounding - other_error;
                        if span > coincidence_tol_3d(k, ed.tolerance, other_zone) {
                            smallest = smallest.min(span).min(gap - rounding).min(other_gap);
                        }
                    }
                    feet.push((foot, ed.tolerance, gap - rounding, rounding));
                }
            }
        }
    }
    Ok(smallest)
}

/// Distinct parallel analytic supports introduce a feature even when neither
/// operand has a short edge (a plane just inside a block is the simplest case).
/// Use a lower bound on their separation, excluding supports already coincident
/// at their declared tolerances. Resolving rounding alone would turn tolerated
/// offsets at a curved seam into artificial sliver features.
fn distinct_parallel_planes(k: &Kernel, a: &Brep, b: &Brep) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    for fa in a.faces().ids() {
        k.check_cancelled("boolean::operand_tolerances::distinct_parallel_planes")?;
        let Some(SurfaceKind::Plane(pa)) = a.face(fa)?.surface.as_ref().map(Surface::kind) else {
            continue;
        };
        let ap = pa.position();
        let n = ap.z_axis();
        let len = n.length();
        if !(len.is_finite() && len > 0.0) {
            continue;
        }
        for fb in b.faces().ids() {
            let Some(SurfaceKind::Plane(pb)) = b.face(fb)?.surface.as_ref().map(Surface::kind)
            else {
                continue;
            };
            let bp = pb.position();
            // Only exactly parallel stored normals: near-parallel planes can
            // intersect, so their origin offset is not a separation bound.
            if n.cross(bp.z_axis()).length() != 0.0 {
                continue;
            }
            let delta = bp.origin() - ap.origin();
            let gap = delta.dot(n).abs() / len;
            // Three subtractions, three products, two additions and division;
            // gamma(12) also covers normal length and the final subtraction.
            let round = gamma(12) * (ap.origin().length() + bp.origin().length()) + UNDERFLOW_ROOT;
            let separation = gap - round;
            // An offset inside either face's declared coincidence reach is
            // already one place, not a feature to resolve more finely. In
            // particular, tightening to a fraction of such an offset would
            // invalidate the absorbed vertex balls used at curved seams.
            let size = ap.origin().length().max(bp.origin().length());
            let coincidence =
                coincidence_reach_3d(k, a.face(fa)?.tolerance, b.face(fb)?.tolerance, size);
            if separation > coincidence {
                smallest = smallest.min(separation);
            }
        }
    }
    Ok(smallest)
}

type CircularRims = BTreeMap<[u64; 3], Vec<(RadialSupport, Point3, f64)>>;
const OP_DISTINCT_RIMS: &str = "boolean::operand_tolerances::distinct_circular_rims";

/// A cap on a cylindrical wall. The wall continues at the rim's radius. On a sphere or
/// another varying-radius support, a radial gap at the cap can close immediately beside it.
fn is_cylindrical_cap_rim(body: &Brep, id: EdgeId, axis: Point3) -> Result<bool> {
    let faces = edge::faces(body, id, None)?;
    let [first, second] = faces.as_slice() else {
        return Ok(false);
    };
    let kind = |face| -> Result<_> { Ok(body.face(face)?.surface.as_ref().map(Surface::kind)) };
    let ((Some(SurfaceKind::Plane(_)), Some(SurfaceKind::Cone(cylinder)))
    | (Some(SurfaceKind::Cone(cylinder)), Some(SurfaceKind::Plane(_)))) =
        (kind(*first)?, kind(*second)?)
    else {
        return Ok(false);
    };
    // The closed circle already supplies the rim plane. A fitted cap plane need not
    // reproduce its normal bit for bit. The finer-zone check validates both face trims.
    let wall_axis = cylinder.rev().position().z_axis();
    Ok(cylinder.is_cylinder_class() && (wall_axis == axis || wall_axis == -axis))
}

/// Closed circular ends of cylindrical walls grouped by their exact centre.
fn circular_rims(k: &Kernel, body: &Brep) -> Result<CircularRims> {
    let mut rims = CircularRims::new();
    for id in body.edges().ids() {
        k.check_cancelled(OP_DISTINCT_RIMS)?;
        let edge = body.edge(id)?;
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        let CurveKind::Ellipse(circle) = curve.kind() else {
            continue;
        };
        let radius = circle.radius();
        if !(circle.is_circle_class() && circle.radius_y == radius && radius > 0.0) {
            continue;
        }
        let (start, end) = edge::start_end_vertices(body, id)?;
        if start.is_none() || start != end {
            continue;
        }
        let axis = circle.position.z_axis();
        if !is_cylindrical_cap_rim(body, id, axis)? {
            continue;
        }
        let Some(radial) = RadialSupport::curve(curve) else {
            continue;
        };
        let center = circle.position.origin();
        let coords = [center.x, center.y, center.z];
        if !coords.into_iter().all(f64::is_finite) {
            continue;
        }
        let key = coords.map(|x| (x + 0.0).to_bits());
        rims.entry(key)
            .or_default()
            .push((radial, axis, edge.tolerance));
    }
    Ok(rims)
}

/// Two concentric rims in one plane are separated everywhere by their radius difference.
/// Where that gap fits inside the imprint's search band, the imprint can put the outer rim on
/// the inner rim's disc and discard the material between them. Lower the working zone only
/// for a positive gap proved after rounding, keeping exact coincidences as contacts.
///
/// A gap within the rounding of the rims' coordinates is a contact too: two evaluations of one
/// point of a rim can differ by [`GAP_REMEASURE_ULPS`] units in the last place of its largest
/// coordinate, so a narrower gap does not tell two places apart, and the operands need not be
/// provable at a zone finer than it. For a pin of radius 2.5 filling a hole 1.07e-12 wider, 3 m
/// from the origin, the attempt halved the trims until its budget was spent, and the operands
/// then kept their zones all the same (#36208).
fn distinct_circular_rims(k: &Kernel, a: &Brep, b: &Brep) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    let b_rims = circular_rims(k, b)?;
    if b_rims.is_empty() {
        return Ok(smallest);
    }
    for (center, rims) in circular_rims(k, a)? {
        k.check_cancelled(OP_DISTINCT_RIMS)?;
        let Some(other_rims) = b_rims.get(&center) else {
            continue;
        };
        let far = center
            .into_iter()
            .fold(0.0f64, |far, x| far.max(f64::from_bits(x).abs()));
        for (rim, normal, tol) in rims {
            for &(other, other_normal, other_tol) in other_rims {
                k.check_cancelled(OP_DISTINCT_RIMS)?;
                if normal != other_normal && normal != -other_normal {
                    continue;
                }
                let Some((separation, size)) = rim.concentric_separation(other) else {
                    continue;
                };
                // The imprint can find an end vertex within the sum of its tolerance and
                // the source zone, even when the rims themselves are already distinct.
                let reach = coincidence_reach_3d(k, tol, other_tol, size)
                    .max(zone_reach_3d(tol + other_tol, size));
                let largest = far + size;
                let one_place = GAP_REMEASURE_ULPS * (next_up(largest) - largest);
                if separation > one_place && separation <= reach {
                    smallest = smallest.min(separation);
                }
            }
        }
    }
    Ok(smallest)
}

const OP_DISTINCT_VERTEX_PLANES: &str = "boolean::operand_tolerances::distinct_vertex_planes";

/// A planar face of one operand used to detect vertices of the other operand sitting strictly
/// past coincidence reach yet inside the intersection search band (`v.tol + f.tol`).
struct PlanarFaceBox {
    face: FaceId,
    origin: Point3,
    normal: Point3,
    tol: f64,
    origin_scale: f64,
    bbox: Extent3d,
}

/// True when the orthogonal foot of `p` on the plane of `pf` lies on the trimmed planar face
/// `pf.face` of `body` (interior, boundary edge, or vertex) within `v_tol` combined with the
/// matched entity's own tolerance. Keeps a vertex sitting inside the face's bounding box but
/// over an inner hole or outer notch from triggering operand tightening.
fn point_on_planar_face(
    k: &Kernel,
    body: &mut Brep,
    pf: &PlanarFaceBox,
    p: Point3,
    signed_dist: f64,
    v_tol: f64,
) -> Result<bool> {
    let foot = p - signed_dist * pf.normal;
    let mut pc = PointClassification::new(zone_tol3d(k, v_tol));
    let Some(_uv) = point_3d_classify_at(
        k,
        body,
        pf.face,
        foot,
        v_tol,
        true,
        &mut pc,
        Point3dClassifyOptions::default(),
    )?
    else {
        return Ok(false);
    };
    Ok(matches!(
        pc.point_class(),
        PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
    ))
}

/// True when `vid` of `other` bounds a non-parallel planar face that actually crosses `pf`'s
/// plane (has another vertex strictly on the opposite side of `pf` past rounding) along a line
/// whose distance from `vid` (`separation / sin(theta)`) lies strictly past `reach`.
fn has_shallow_crossing_face(
    k: &Kernel,
    other: &Brep,
    vid: VertexId,
    pf: &PlanarFaceBox,
    signed_dist: f64,
    separation: f64,
    reach: f64,
) -> Result<bool> {
    for vf in vertex::faces(other, vid)? {
        k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
        let Some(SurfaceKind::Plane(vplane)) = other.face(vf)?.surface.as_ref().map(Surface::kind)
        else {
            continue;
        };
        let raw_vn = vplane.position().z_axis();
        let vlen = raw_vn.length();
        if !(vlen.is_finite() && vlen > 0.0) {
            continue;
        }
        let vnormal = raw_vn * (1.0 / vlen);
        let sin_theta = vnormal.cross(pf.normal).length();
        let sin_hi = sin_theta + gamma(12);
        if !(sin_theta.is_finite() && sin_theta > 0.0 && separation > reach * sin_hi) {
            continue;
        }
        for other_vid in crate::topology::face::p4::vertices(other, vf, None, false, None)? {
            k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
            if other_vid == vid {
                continue;
            }
            let q = other.vertex(other_vid)?.point;
            if !(q.x.is_finite() && q.y.is_finite() && q.z.is_finite()) {
                continue;
            }
            let q_delta = q - pf.origin;
            let q_signed = q_delta.dot(pf.normal);
            let q_round = gamma(16) * q_delta.length() + UNDERFLOW_ROOT;
            if (signed_dist > 0.0 && q_signed < -q_round)
                || (signed_dist < 0.0 && q_signed > q_round)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Vertices of `other` sitting over a trimmed planar face of `body` with a plane separation
/// strictly past coincidence reach (`coincidence_reach_3d`) and within the intersection search
/// band (`zone_reach_3d(v.tol + f.tol)`), where an incident planar face crosses the plane at a
/// shallow enough angle that the face-face intersection line passes strictly outside `reach`
/// (`separation / sin(theta) > reach`). In that band (`docs/booleans.md` §5/§10, "The
/// coincidence rule in migration"), `split_edges_at_vertices`, `coincident_line_edges`,
/// `crossing_inside_coincident_pair`, `ProtoTopologyManager::find_or_create_proto_vertex_crossing`,
/// and `intersect/curve_class`'s summed-tolerance sites can pair the edges across the gap and
/// drop the transverse chamfer/wall intersection endpoints, leaving an open loop or a missing
/// radial sector in `make_faceuse` (#35092).
///
/// Used as a failure-path retry in [`crate::boolean::api_brep`] so every boolean that already
/// succeeds at default tolerance keeps faces resting within the normal coincidence limit joined
/// (PR #35114 review, `bracket.json`), while booleans refused in the summed search band retry at
/// the resolved clearance.
fn distinct_vertex_planes(k: &Kernel, body: &mut Brep, other: &Brep) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    let mut faces: Vec<PlanarFaceBox> = Vec::new();
    let mut max_face_tol = 0.0_f64;
    let mut max_origin_scale = 0.0_f64;
    for f in body.faces().ids() {
        k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
        let face = body.face(f)?;
        let Some(SurfaceKind::Plane(plane)) = face.surface.as_ref().map(Surface::kind) else {
            continue;
        };
        let pos = plane.position();
        let raw_n = pos.z_axis();
        let len = raw_n.length();
        if !(len.is_finite() && len > 0.0) {
            continue;
        }
        let normal = raw_n * (1.0 / len);
        let origin = pos.origin();
        let bbox = crate::query::api_queries::face_bounding_box(k, body, f, false)?;
        if !bbox.is_defined() {
            continue;
        }
        let tol = face.tolerance.max(body.tolerance());
        if !(tol.is_finite() && tol > 0.0) {
            continue;
        }
        let origin_scale = origin.x.abs().max(origin.y.abs()).max(origin.z.abs());
        max_face_tol = max_face_tol.max(tol);
        if origin_scale.is_finite() {
            max_origin_scale = max_origin_scale.max(origin_scale);
        }
        faces.push(PlanarFaceBox {
            face: f,
            origin,
            normal,
            tol,
            origin_scale,
            bbox,
        });
    }
    if faces.is_empty() {
        return Ok(smallest);
    }
    let index = SpatialIndex::new(faces.iter().map(|pf| Some(pf.bbox)));
    for vid in other.vertices().ids() {
        k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
        let v = other.vertex(vid)?;
        let p = v.point;
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            continue;
        }
        let v_tol = v.tolerance.max(other.tolerance());
        if !(v_tol.is_finite() && v_tol > 0.0) {
            continue;
        }
        let p_scale = p.x.abs().max(p.y.abs()).max(p.z.abs());
        let search = zone_reach_3d(v_tol + max_face_tol, p_scale.max(max_origin_scale));
        let p_box = Extent3d::from_point(p);
        for candidate in index.near_point(p, search) {
            k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
            let Some(pf) = faces.get(candidate) else {
                continue;
            };
            let size = p_scale.max(pf.origin_scale);
            let reach = zone_reach_3d(v_tol + pf.tol, size);
            if pf.bbox.min_distance_squared(&p_box) > reach * reach {
                continue;
            }
            let delta = p - pf.origin;
            let signed_dist = delta.dot(pf.normal);
            let raw = signed_dist.abs();
            let round = gamma(16) * delta.length() + UNDERFLOW_ROOT;
            let separation = raw - round;
            let contact = coincidence_reach_3d(k, v_tol, pf.tol, size);
            if separation > contact
                && separation <= reach
                && has_shallow_crossing_face(k, other, vid, pf, signed_dist, separation, reach)?
                && point_on_planar_face(k, body, pf, p, signed_dist, v_tol)?
            {
                smallest = smallest.min(separation);
            }
        }
    }
    Ok(smallest)
}

/// Smallest certified shallow-crossing vertex-to-plane separation in
/// `(coincidence_reach_3d, zone_reach_3d(v.tol + f.tol)]` across both operand directions,
/// or `f64::INFINITY` when none exists.
pub fn distinct_vertex_planes_clearance(k: &Kernel, a: &mut Brep, b: &mut Brep) -> Result<f64> {
    let vp_a = distinct_vertex_planes(k, a, b)?;
    let vp_b = distinct_vertex_planes(k, b, a)?;
    Ok(vp_a.min(vp_b))
}

/// Collects planar faces of `body` with valid unit normals, bounding boxes, and tolerances.
fn collect_planar_face_boxes(k: &Kernel, body: &mut Brep) -> Result<Vec<PlanarFaceBox>> {
    let mut faces: Vec<PlanarFaceBox> = Vec::new();
    for f in body.faces().ids() {
        k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
        let face = body.face(f)?;
        let Some(SurfaceKind::Plane(plane)) = face.surface.as_ref().map(Surface::kind) else {
            continue;
        };
        let pos = plane.position();
        let raw_n = pos.z_axis();
        let len = raw_n.length();
        if !(len.is_finite() && len > 0.0) {
            continue;
        }
        let normal = raw_n * (1.0 / len);
        let origin = pos.origin();
        let bbox = crate::query::api_queries::face_bounding_box(k, body, f, false)?;
        if !bbox.is_defined() {
            continue;
        }
        let tol = face.tolerance.max(body.tolerance());
        if !(tol.is_finite() && tol > 0.0) {
            continue;
        }
        let origin_scale = origin.x.abs().max(origin.y.abs()).max(origin.z.abs());
        faces.push(PlanarFaceBox {
            face: f,
            origin,
            normal,
            tol,
            origin_scale,
            bbox,
        });
    }
    Ok(faces)
}

/// True when two 2D segments `(a0, a1)` and `(b0, b1)` intersect (including touching ends).
fn segments_2d_intersect(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> bool {
    let cross = |o: [f64; 2], p: [f64; 2], q: [f64; 2]| {
        (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0])
    };
    let on_seg = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        r[0] >= p[0].min(q[0])
            && r[0] <= p[0].max(q[0])
            && r[1] >= p[1].min(q[1])
            && r[1] <= p[1].max(q[1])
    };
    let d1 = cross(b0, b1, a0);
    let d2 = cross(b0, b1, a1);
    let d3 = cross(a0, a1, b0);
    let d4 = cross(a0, a1, b1);
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    (d1 == 0.0 && on_seg(b0, b1, a0))
        || (d2 == 0.0 && on_seg(b0, b1, a1))
        || (d3 == 0.0 && on_seg(a0, a1, b0))
        || (d4 == 0.0 && on_seg(a0, a1, b1))
}

/// Collects endpoints of straight boundary edges of `face` in `body`.
fn planar_face_edge_segments(
    k: &Kernel,
    body: &Brep,
    face: FaceId,
) -> Result<Vec<(Point3, Point3)>> {
    let mut segs: Vec<(Point3, Point3)> = Vec::new();
    for e in crate::topology::face::p4::edges(body, face, None, false, None)? {
        k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
        let (Some(v0), Some(v1)) = (edge::start_vertex(body, e)?, edge::end_vertex(body, e)?)
        else {
            continue;
        };
        let (p0, p1) = (body.vertex(v0)?.point, body.vertex(v1)?.point);
        if p0.x.is_finite()
            && p0.y.is_finite()
            && p0.z.is_finite()
            && p1.x.is_finite()
            && p1.y.is_finite()
            && p1.z.is_finite()
        {
            segs.push((p0, p1));
        }
    }
    Ok(segs)
}

/// True when trimmed planar faces `fa` (in `a`) and `fb` (in `b`) on parallel planes overlap
/// when projected onto their shared plane (one rests on the other).
fn planar_faces_overlap_in_plane(
    k: &Kernel,
    a: &mut Brep,
    fa: &PlanarFaceBox,
    b: &mut Brep,
    fb: &PlanarFaceBox,
) -> Result<bool> {
    let segs_b = planar_face_edge_segments(k, b, fb.face)?;
    for &(p0, p1) in &segs_b {
        for p in [p0, (p0 + p1) * 0.5] {
            let sd = (p - fa.origin).dot(fa.normal);
            if point_on_planar_face(k, a, fa, p, sd, fb.tol)? {
                return Ok(true);
            }
        }
    }
    let segs_a = planar_face_edge_segments(k, a, fa.face)?;
    for &(p0, p1) in &segs_a {
        for p in [p0, (p0 + p1) * 0.5] {
            let sd = (p - fb.origin).dot(fb.normal);
            if point_on_planar_face(k, b, fb, p, sd, fa.tol)? {
                return Ok(true);
            }
        }
    }
    // Crossed footprints (no vertex or midpoint inside the other face): check 2D edge crossings.
    let ref_axis = if fa.normal.x.abs() < 0.9 {
        Point3::new(1.0, 0.0, 0.0)
    } else {
        Point3::new(0.0, 1.0, 0.0)
    };
    let u = fa.normal.cross(ref_axis);
    let u_len = u.length();
    if !(u_len.is_finite() && u_len > 0.0) {
        return Ok(false);
    }
    let u = u * (1.0 / u_len);
    let v = fa.normal.cross(u);
    let proj = |p: Point3| {
        let d = p - fa.origin;
        [d.dot(u), d.dot(v)]
    };
    for &(a0, a1) in &segs_a {
        let (pa0, pa1) = (proj(a0), proj(a1));
        for &(b0, b1) in &segs_b {
            k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
            if segments_2d_intersect(pa0, pa1, proj(b0), proj(b1)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// True when any planar face of one operand rests on a parallel planar face of the other with
/// a plane separation strictly between the tightened coincidence reach at `need` and the normal
/// coincidence reach (PR #35114 review, `foot.json`). Tightening both operands to `need` would
/// open that resting contact into an unjoined gap instead of keeping main's refusal.
fn has_resting_planar_face_in_band(
    k: &Kernel,
    a: &mut Brep,
    b: &mut Brep,
    need: f64,
) -> Result<bool> {
    let faces_a = collect_planar_face_boxes(k, a)?;
    if faces_a.is_empty() {
        return Ok(false);
    }
    let faces_b = collect_planar_face_boxes(k, b)?;
    if faces_b.is_empty() {
        return Ok(false);
    }
    let max_tol_a = faces_a.iter().fold(0.0_f64, |m, f| m.max(f.tol));
    let max_scale_a = faces_a.iter().fold(0.0_f64, |m, f| m.max(f.origin_scale));
    let index_a = SpatialIndex::new(faces_a.iter().map(|pf| Some(pf.bbox)));
    for fb in &faces_b {
        k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
        let fb_center = (fb.bbox.min() + fb.bbox.max()) * 0.5;
        let fb_scale = fb_center
            .x
            .abs()
            .max(fb_center.y.abs())
            .max(fb_center.z.abs())
            .max(fb.origin_scale);
        let search = coincidence_reach_3d(k, max_tol_a, fb.tol, max_scale_a.max(fb_scale)) * 2.0;
        for candidate in index_a.boxes_in_box(&fb.bbox, search) {
            k.check_cancelled(OP_DISTINCT_VERTEX_PLANES)?;
            let Some(fa) = faces_a.get(candidate) else {
                continue;
            };
            if fa.normal.cross(fb.normal).length() > 1e-5 {
                continue;
            }
            let size = fa.origin_scale.max(fb_scale);
            let normal_reach = coincidence_reach_3d(k, fa.tol, fb.tol, size);
            let tight_reach = zone_reach_3d(need.min(fa.tol).max(need.min(fb.tol)), size);
            if !(tight_reach.is_finite() && normal_reach.is_finite()) || tight_reach >= normal_reach
            {
                continue;
            }
            let delta = fb_center - fa.origin;
            let raw = delta.dot(fa.normal).abs();
            let round = gamma(16) * delta.length() + UNDERFLOW_ROOT;
            if !(raw + round > tight_reach && raw - round <= normal_reach) {
                continue;
            }
            let box_reach = normal_reach + round;
            if fa.bbox.min_distance_squared(&fb.bbox) > box_reach * box_reach {
                continue;
            }
            if planar_faces_overlap_in_plane(k, a, fa, b, fb)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Last-resort failure-path retry helper for `solidcore-ops::boolean`: tightens operands to
/// resolve a shallow-crossing vertex-to-plane clearance reported by
/// [`distinct_vertex_planes_clearance`] when no resting parallel planar face pair lies between
/// the tightened coincidence limit and the normal one, returning `true` when at least one
/// operand's tolerance was strictly lowered.
pub fn resolve_distinct_vertex_planes(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<bool> {
    let clearance = distinct_vertex_planes_clearance(k, a, b)?;
    if !clearance.is_finite() {
        return Ok(false);
    }
    let need = zone_tolerance(FEATURE_MARGIN * clearance);
    if !(need > 0.0 && (need < a.tolerance() || need < b.tolerance())) {
        return Ok(false);
    }
    if has_resting_planar_face_in_band(k, a, b, need)? {
        return Ok(false);
    }
    let before_a = a.tolerance();
    let before_b = b.tolerance();
    tighten_for_clearance(k, a, b, clearance)?;
    Ok(a.tolerance() < before_a || b.tolerance() < before_b)
}

fn resolve_distinct_corner_feet(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<()> {
    let zone = a.tolerance().min(b.tolerance());
    let first = distinct_corner_feet(k, a, &Balls::of(b)?, zone)?;
    let second = distinct_corner_feet(k, b, &Balls::of(a)?, zone)?;
    let planes = distinct_parallel_planes(k, a, b)?;
    tighten_for_clearance(k, a, b, first.min(second).min(planes))
}

/// Both operands must validate at their resulting zones before either is changed.
/// An operand already within the clearance budget keeps its tolerances.
fn tighten_for_clearance(k: &mut Kernel, a: &mut Brep, b: &mut Brep, clearance: f64) -> Result<()> {
    let need = zone_tolerance(FEATURE_MARGIN * clearance);
    let refine_a = need < a.tolerance();
    let refine_b = need < b.tolerance();
    if need > 0.0
        && (refine_a || refine_b)
        && valid_at_zone(k, a, need)?
        && valid_at_zone(k, b, need)?
    {
        if refine_a {
            tightened(k, a, need)?;
        }
        if refine_b {
            tightened(k, b, need)?;
        }
    }
    Ok(())
}

fn valid_at_zone(k: &mut Kernel, body: &Brep, zone: f64) -> Result<bool> {
    let mut trial = brep_copy(k, body)?;
    if zone < trial.tolerance() {
        tightened(k, &mut trial, zone)?;
    }
    match check_brep(k, &mut trial, CheckLevel::Level2) {
        Ok(c) => Ok(c.is_valid()),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// The share of a body's shortest edge its tolerance may reach: solidcore-step reads a part
/// at this share of its shortest edge where the file's stated tolerance cannot tell its
/// features apart (`FEATURE_MARGIN` there), and the same holds for a boolean's result.
const FEATURE_MARGIN: f64 = 0.25;

/// The shortest distance between the two vertices of an edge of `b` (a closed edge aside);
/// infinite for a body with none.
fn shortest_edge(b: &Brep) -> Result<f64> {
    let mut shortest = f64::INFINITY;
    for e in b.edges().ids().collect::<Vec<_>>() {
        let (Some(p), Some(q)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            continue;
        };
        if p == q {
            continue;
        }
        let d = b.vertex(p)?.point.distance(b.vertex(q)?.point);
        if d > 0.0 && d < shortest {
            shortest = d;
        }
    }
    Ok(shortest)
}

/// `a` and `b`, the operands of a boolean, made to agree on what each one's tolerance resolves:
/// on the whole body's tolerance where the two are far apart ([`tightened_to_finer`]), where
/// distinct boundaries require a finer imprint ([`tighten_for_clearance`]), then at a vertex
/// whose tolerance holds a whole edge of the other body ([`squeezed_into_balls`]).
///
/// # Errors
/// Those of the topology walks, tolerance checks and squeezes.
pub fn matched_tolerances(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<()> {
    tightened_to_finer(k, a, b)?;
    resolve_distinct_corner_feet(k, a, b)?;
    let rim_clearance = distinct_circular_rims(k, a, b)?;
    tighten_for_clearance(k, a, b, rim_clearance)?;
    squeezed_into_balls(k, b, a)?;
    squeezed_into_balls(k, a, b)
}

/// `a` and `b`, the operands of a boolean, made to agree on a tolerance that resolves the finer
/// one's features, where the coarser one allows it. When the coarser operand's tolerance is
/// over [`FEATURE_MARGIN`] of the finer operand's shortest edge (or the finer one's own
/// tolerance, if larger), every tolerance of the coarser one over that is set to it and then
/// each edge and vertex is grown back to what its own gaps need
/// ([`update_tolerances_after_boolean`]); a copy so set must pass the full check first. A
/// coarse operand whose geometry meets the finer tolerance (most of it does: a file states one
/// round number for everything) keeps its gaps covered where it has them and resolves the
/// finer operand's features everywhere else, so nothing of either is lost. Otherwise both stay
/// as they came, as before.
///
/// # Errors
/// Those of the edge walk, the copy and the tolerance updates; a cancellation or an unported
/// test in the check. A check that fails otherwise leaves the operands as they came.
fn tightened_to_finer(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<()> {
    let (coarse, fine) = match a.tolerance().partial_cmp(&b.tolerance()) {
        Some(core::cmp::Ordering::Greater) => (a, b),
        Some(core::cmp::Ordering::Less) => (b, a),
        _ => return Ok(()),
    };
    // (the kernel holds a zone tolerance, half the intersection tolerance a record and a file
    // state)
    let need = zone_tolerance(FEATURE_MARGIN * shortest_edge(fine)?).max(fine.tolerance());
    if need.partial_cmp(&coarse.tolerance()) != Some(core::cmp::Ordering::Less) {
        return Ok(());
    }
    if valid_at_zone(k, coarse, need)? {
        tightened(k, coarse, need)?;
    }
    Ok(())
}

/// Whether one of `a` and `b` carries a valid sub-default zone tolerance strictly finer than the
/// other's, so a boolean refused with [`crate::error::boolean::BooleanFailure::FaceLoopsTouch`]
/// may be retried after tightening the coarser operand to that finer tolerance
/// ([`tighten_coarse_to_sub_default_finer`]).
pub(super) fn has_sub_default_finer(a: &Brep, b: &Brep) -> bool {
    let (ta, tb) = (a.tolerance(), b.tolerance());
    let (fine, coarse) = match ta.partial_cmp(&tb) {
        Some(core::cmp::Ordering::Less) => (ta, tb),
        Some(core::cmp::Ordering::Greater) => (tb, ta),
        _ => return false,
    };
    fine.is_finite()
        && fine > 0.0
        && fine != UNINIT_TOL
        && fine != USE_DEFAULT
        && fine < ZONE_TOL_3D
        && fine < coarse
}

/// Retry helper for [`crate::boolean::api_brep`]: after a boolean is refused with
/// [`crate::error::boolean::BooleanFailure::FaceLoopsTouch`], tighten the coarser operand to
/// the finer operand's sub-default zone tolerance when the coarser operand validates at that
/// zone. Returns `true` when the coarser operand's tolerance was strictly lowered.
///
/// Keeping [`tightened_to_finer`] at `main`'s `FEATURE_MARGIN * shortest_edge` on the first try
/// leaves ordinary joins of fine-tolerance STEP parts across nanometre/micron gaps untouched,
/// while letting sub-default operands whose loops touch at the default zone succeed on retry
/// regardless of operand order.
///
/// # Errors
/// Those of [`valid_at_zone`] and [`tightened`].
pub(super) fn tighten_coarse_to_sub_default_finer(
    k: &mut Kernel,
    a: &mut Brep,
    b: &mut Brep,
) -> Result<bool> {
    if !has_sub_default_finer(a, b) {
        return Ok(false);
    }
    let (coarse, fine) = match a.tolerance().partial_cmp(&b.tolerance()) {
        Some(core::cmp::Ordering::Greater) => (a, b),
        Some(core::cmp::Ordering::Less) => (b, a),
        _ => return Ok(false),
    };
    let before = coarse.tolerance();
    let need = fine.tolerance();
    if valid_at_zone(k, coarse, need)? {
        tightened(k, coarse, need)?;
        return Ok(coarse.tolerance() < before);
    }
    Ok(false)
}

/// The edges of `into` that lie wholly within the tolerance of a vertex of `other`, each
/// squeezed into one vertex (`CombineCoincidentVertices`, as the healer squeezes a short edge),
/// and then every edge and vertex of `into` grown to what its own gaps need
/// ([`update_tolerances_after_boolean`]); the squeezed operand is kept only when every squeeze
/// was made and it passes the full check, else `into` stays as it came
/// ([`Brep::with_rollback_untouched`]). A vertex's tolerance says its exact point lies anywhere
/// in its ball, so an edge whose ends and curve all lie in that ball is one point at the
/// result's tolerance. Left in, the boolean pairs the vertex with both of the edge's ends, and
/// the grown tolerance of either pair reaches the edge's other end, a vertex it does not bound,
/// so the imprint refuses. A part read from a file whose corner carries a tolerance that covers
/// its gap (an imported chamfer corner 0.11 um off its edges, re-centred and covered by
/// repair), cut with a body whose own corner there has an edge 0.16 um long, is the case.
///
/// # Errors
/// Those of the entity walks and the snapshot; a cancellation or an unported step in the curve
/// boxes, the squeeze, the tolerance update or the check. Any other failure of those leaves
/// `into` as it came.
fn squeezed_into_balls(k: &mut Kernel, into: &mut Brep, other: &Brep) -> Result<()> {
    let balls = Balls::of(other)?;
    if edge_in_a_ball(k, into, &balls)?.is_none() {
        return Ok(());
    }
    let outcome = into.with_rollback_untouched(
        |b| {
            if !squeeze_edges_in_balls(k, b, &balls)? {
                return Ok(false);
            }
            match check_brep(k, b, CheckLevel::Level2) {
                Ok(c) => Ok(c.is_valid()),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(_) => Ok(false),
            }
        },
        |kept| matches!(kept, Ok(true)),
    );
    match outcome {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(_) | Err(_) => Ok(()),
    }
}

/// Squeezes each edge of `b` lying in one of `balls` ([`edge_in_a_ball`]), one at a time, since
/// a squeeze deletes the edge and one of its vertices, and then grows every edge and vertex of
/// `b` to what its own gaps need. False, with the squeezes made so far, when a squeeze leaves
/// its edge in place (the edge is then no piece of one point, and `b` is not taken).
///
/// # Errors
/// Those of [`edge_in_a_ball`], the squeeze and the tolerance update.
fn squeeze_edges_in_balls(k: &mut Kernel, b: &mut Brep, balls: &Balls) -> Result<bool> {
    // each squeeze deletes an edge, so there are at most as many as edges
    let most = b.edges().ids().count();
    let mut squeezed = 0usize;
    while let Some(e) = edge_in_a_ball(k, b, balls)? {
        let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            return Ok(false);
        };
        let mut deleted = None;
        combine_coincident_vertices(k, b, s, t, &mut deleted)?;
        squeezed += 1;
        if deleted != Some(e) || squeezed > most {
            return Ok(false);
        }
    }
    if squeezed > 0 {
        update_tolerances_after_boolean(k, b)?;
    }
    Ok(true)
}

/// The vertex balls of an operand, each a vertex's point and tolerance, in the order of their
/// points' x (ties in the vertices' order), with the widest tolerance: an edge's ends are
/// looked for only among the balls whose x lies within that of an end.
struct Balls {
    by_x: Vec<(Point3, f64)>,
    widest: f64,
}

impl Balls {
    /// The balls of every vertex of `b`.
    ///
    /// # Errors
    /// Those of the vertex walk.
    fn of(b: &Brep) -> Result<Self> {
        let mut by_x = Vec::new();
        for v in b.vertices().ids().collect::<Vec<_>>() {
            let x = b.vertex(v)?;
            by_x.push((x.point, x.tolerance));
        }
        // (a stable sort, so equal x keep the vertices' order; NaN last)
        by_x.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        let widest = by_x.iter().fold(0.0f64, |w, &(_, tol)| w.max(tol));
        Ok(Self { by_x, widest })
    }

    /// The balls whose point's x lies within twice the widest tolerance of `x`: every ball
    /// that can hold a point at `x`, the window's own rounding far inside the doubling.
    fn near(&self, x: f64) -> &[(Point3, f64)] {
        let reach = 2.0 * self.widest;
        let lo = self.by_x.partition_point(|b| b.0.x < x - reach);
        let hi = self.by_x.partition_point(|b| b.0.x <= x + reach);
        self.by_x.get(lo..hi).unwrap_or_default()
    }
}

/// Whether `p` lies within `tol` of `at`, the distance enclosed: its computed value plus the
/// bound on its rounding (three differences, their squares, two sums and a square root).
fn within(p: Point3, at: Point3, tol: f64) -> bool {
    p.distance(at) + gamma(8) * (p.length() + at.length()) <= tol
}

/// The first edge of `b` (an open one, between two vertices) whose two vertices and whose curve
/// over its interval all lie within the tolerance of one of `balls`; `None` when there is
/// none. The curve is held by its certified box (`Curve::certified_bounding_box`), whose
/// farthest point from the ball's centre is one of its corners; an edge whose curve has no
/// certified box (a curve on a surface, a tangent-field curve) is not proved to lie in a ball.
/// Every distance is enclosed ([`within`]).
///
/// # Errors
/// Those of the entity walks; a cancellation or an unported step in a curve's box.
fn edge_in_a_ball(k: &Kernel, b: &Brep, balls: &Balls) -> Result<Option<EdgeId>> {
    for e in b.edges().ids().collect::<Vec<_>>() {
        let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            continue;
        };
        if s == t {
            continue;
        }
        let (p, q) = (b.vertex(s)?.point, b.vertex(t)?.point);
        // (no ball holds two points farther apart than its diameter, nor a NaN distance)
        let short = p.distance(q) <= 2.0 * balls.widest;
        if !short {
            continue;
        }
        let ends_held = |at: Point3, tol: f64| within(p, at, tol) && within(q, at, tol);
        if !balls.near(p.x).iter().any(|&(at, tol)| ends_held(at, tol)) {
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let interval = edge::interval(b, e)?;
        let curve_box = match curve.certified_bounding_box(k, &interval) {
            Ok(c) => c,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // (an edge whose curve has no certified box is not proved to lie in a ball)
            Err(_) => None,
        };
        let Some(curve_box) = curve_box else {
            continue;
        };
        let held = balls.near(p.x).iter().any(|&(at, tol)| {
            ends_held(at, tol) && curve_box.corners().into_iter().all(|c| within(c, at, tol))
        });
        if held {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// The smallest model size (the diagonal of the operands' joint box) the kernel's default
/// zone tolerance is meant for: SMLib's size bands (`SmTol::SizeEstimateToZoneTol3d`,
/// [`size_estimate_to_zone_tol_3d`]) give 1e-5 from 0.5 to 500, a tenth of that from 0.005
/// to 0.5 and a hundredth from 0.00005 to 0.005.
const NORMAL_SIZE: f64 = 0.5;

/// The diagonal of the joint box of `a` and `b` when every vertex of both lies within
/// [`NORMAL_SIZE`] of the others (the box is only computed then: a part of normal size is
/// told by its vertices alone); `None` for a part of normal size or larger.
fn small_joint_size(k: &Kernel, a: &Brep, b: &Brep) -> Result<Option<f64>> {
    let mut corners = Extent3d::new();
    for body in [a, b] {
        for v in body.vertices().ids().collect::<Vec<_>>() {
            corners = corners.union(&Extent3d::from_point(body.vertex(v)?.point));
        }
    }
    if !corners.is_init() && corners.size().length() >= NORMAL_SIZE {
        return Ok(None);
    }
    let opts = BoundingBoxOptions {
        expand_by_zone_tol_3d: false,
        ..BoundingBoxOptions::default()
    };
    let joint = calculate_bounding_box(k, a, opts)?.union(&calculate_bounding_box(k, b, opts)?);
    // (`is_init` answers whether the box is still the empty one it starts as)
    if joint.is_init() {
        return Ok(None);
    }
    let size = joint.size().length();
    Ok((size.is_finite() && size > 0.0 && size < NORMAL_SIZE).then_some(size))
}

/// `a` and `b`, the operands of a boolean of a part smaller than [`NORMAL_SIZE`] across, read
/// at the zone tolerance SMLib gives a model of that size (tangency-labs/solidcore#3528). A
/// fixed 1e-5 would make one of faces a hundredth of a 0.0015 part apart, and lose the slivers
/// between them. An operand coarser than that is tightened to it as [`matched_tolerances`]
/// tightens one, its copy checked first, and keeps the size as its model size estimate. Parts
/// of normal size or larger are untouched. It is for the operands a caller hands a boolean (the
/// bodies of a model), not for the pieces an operation booleans together inside itself, which
/// keep the tolerance of the body they are pieces of; [`matched_tolerances`] follows it.
///
/// # Errors
/// Those of the boxes, the entity walks, the copy and the tolerance updates; a cancellation or
/// an unported test in the check.
pub fn sized_tolerances(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<()> {
    let Some(size) = small_joint_size(k, a, b)? else {
        return Ok(());
    };
    for body in [a, b] {
        sized_operand(k, body, size)?;
    }
    Ok(())
}

/// Size a default operand to the joint model when its peer already carries a
/// finer model-size tolerance. The peer keeps its own estimate and tolerances.
pub(super) fn size_default_peer(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<()> {
    let defaults = |body: &Brep| {
        body.tolerance() == ZONE_TOL_3D && body.this_model_size_estimate(k, false) == USE_DEFAULT
    };
    let (sized, peer) = match (defaults(a), defaults(b)) {
        (true, false) => (b, a),
        (false, true) => (a, b),
        _ => return Ok(()),
    };
    let estimate = sized.this_model_size_estimate(k, false);
    if !(estimate > 0.0
        && estimate < NORMAL_SIZE
        && sized.tolerance() == size_estimate_to_zone_tol_3d(estimate))
    {
        return Ok(());
    }
    if let Some(joint) = small_joint_size(k, sized, peer)? {
        sized_operand(k, peer, joint.max(estimate))?;
    }
    Ok(())
}

fn sized_operand(k: &mut Kernel, body: &mut Brep, size: f64) -> Result<()> {
    let need = size_estimate_to_zone_tol_3d(size);
    if need.partial_cmp(&body.tolerance()) != Some(core::cmp::Ordering::Less) {
        return Ok(());
    }
    let mut trial = brep_copy(k, body)?;
    trial.set_this_model_size_estimate(size);
    tightened(k, &mut trial, need)?;
    let valid = match check_brep(k, &mut trial, CheckLevel::Level2) {
        Ok(c) => c.is_valid(),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => false,
    };
    if valid {
        body.set_this_model_size_estimate(size);
        tightened(k, body, need)?;
    }
    Ok(())
}

/// `b` with its tolerance and every face's, edge's and vertex's larger than `zone` set to
/// `zone` (a kernel zone tolerance), smaller ones as they are, and then every edge and vertex
/// grown to cover its own gaps.
///
/// # Errors
/// Those of the entity walks and the tolerance update.
fn tightened(k: &mut Kernel, b: &mut Brep, zone: f64) -> Result<()> {
    for f in b.faces().ids().collect::<Vec<_>>() {
        if b.face(f)?.tolerance > zone {
            face_set_tolerance(b, f, zone, false, false)?;
        }
    }
    for e in b.edges().ids().collect::<Vec<_>>() {
        if b.edge(e)?.tolerance > zone {
            edge::set_tolerance(b, e, zone, false, false)?;
        }
    }
    for v in b.vertices().ids().collect::<Vec<_>>() {
        if b.vertex(v)?.tolerance > zone {
            vertex::set_tolerance(b, v, zone, false, false)?;
        }
    }
    if b.tolerance() > zone {
        b.set_tolerance(zone);
    }
    // what the body's own gaps need, edge by edge and vertex by vertex
    update_tolerances_after_boolean(k, b)?;
    Ok(())
}

/// The widest face, edge or vertex tolerance the operands of a boolean bring to it, each within
/// what its own body's tolerance allows ([`LARGE_SMALL_SIZE_RATIO`] times it).
///
/// The kernel's result has its first operand's tolerance, and keeps each entity's. An imported
/// part read at 0.003 mm can have an edge 0.08 mm off its face, which its tolerance allows; cut
/// from a box at the default 0.00002 mm, that edge is past what the box's tolerance allows, and
/// the check refused a sound result (`SmBrep` tests #59 and #82). The part cut by the box, with
/// the part's tolerance, was made (tangency-labs/solidcraft#32173).
#[derive(Debug, Clone, Copy)]
pub struct CarriedTolerance(f64);

impl CarriedTolerance {
    /// What `operands` bring, as they go into the boolean.
    ///
    /// # Errors
    /// Those of the entity walks.
    pub fn of(operands: [&Brep; 2]) -> Result<Self> {
        let mut most = 0.0_f64;
        for b in operands {
            let widest = widest_tolerance(b)?;
            if widest < LARGE_SMALL_SIZE_RATIO * b.tolerance() {
                most = most.max(widest);
            }
        }
        Ok(Self(most))
    }

    /// Raises the tolerance of the result `r` to cover its widest entity's
    /// ([`cover_widest_tolerance`]) where an operand brought one that wide. A wider one the
    /// boolean itself made is left for the check to refuse.
    ///
    /// # Errors
    /// Those of [`cover_widest_tolerance`].
    pub fn cover(self, k: &Kernel, r: &mut Brep) -> Result<()> {
        if self.0 >= LARGE_SMALL_SIZE_RATIO * r.tolerance() && widest_tolerance(r)? <= self.0 {
            cover_widest_tolerance(k, r)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A result keeps a tolerance wider than any an operand brought, for the check to refuse; one
    /// an operand brought is covered, by a thousandth of it. An operand whose own tolerance does
    /// not allow its widest entity brings only what it does allow of the other.
    #[test]
    fn only_a_tolerance_an_operand_brought_is_covered() {
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let plain = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let mut wide = brep_copy(&mut k, &plain).unwrap();
        let e = wide.edges().ids().next().unwrap();
        edge::set_tolerance(&mut wide, e, 0.04, true, true).unwrap();
        let before = wide.tolerance();
        let brought = CarriedTolerance::of([&wide, &plain]).unwrap();
        assert_eq!(brought.0.to_bits(), plain.tolerance().to_bits());
        CarriedTolerance(0.039).cover(&k, &mut wide).unwrap();
        assert_eq!(wide.tolerance().to_bits(), before.to_bits());
        CarriedTolerance(0.04).cover(&k, &mut wide).unwrap();
        assert!(
            wide.tolerance() > 4e-5 && wide.tolerance() < 5e-5,
            "{}",
            wide.tolerance()
        );
        let brought = CarriedTolerance::of([&plain, &wide]).unwrap();
        assert_eq!(brought.0.to_bits(), 0.04_f64.to_bits());
    }

    /// Parallel supports inside the native coincidence reach must not shrink
    /// an operand's tolerance. A gap past that reach still resolves a thin cut.
    #[test]
    fn parallel_support_features_respect_native_coincidence() {
        let mut k = Kernel::default();
        for gap in [-1.5e-9, -5e-10, 0.0, 5e-10, 1.5e-9, 5e-9, 2e-5] {
            let mut a =
                crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 0.6, 0.4, 0.25)
                    .unwrap();
            let mut b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(0.0, gap, 0.0),
                0.6,
                0.4,
                0.25,
            )
            .unwrap();
            let separation = distinct_parallel_planes(&k, &a, &b).unwrap();
            if gap == 2e-5 {
                assert!((separation - gap).abs() < gamma(64));
            } else {
                // Remaining distinct support pairs are separated by at least
                // the box height, not the tolerated displacement of its sides.
                assert!(separation > 0.2);
                let before = (a.tolerance(), b.tolerance());
                matched_tolerances(&mut k, &mut a, &mut b).unwrap();
                assert_eq!((a.tolerance(), b.tolerance()), before);
            }
        }
    }

    #[test]
    fn a_fine_tool_does_not_prevent_refining_the_stock_rim() {
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let at = Point3::new(100_000.0, -200_000.0, 50_000.0);
        let gap = 1.0 / 131_072.0;
        let fine_zone = 1e-7;
        let mut stock = create_cylinder(&mut k, at, 10_000.0, 30_000.0).unwrap();
        let mut tool =
            create_cylinder(&mut k, at + 15_000.0 * Point3::Z, 10_000.0 - gap, 15_000.0).unwrap();
        tightened(&mut k, &mut tool, fine_zone).unwrap();
        assert!(shortest_edge(&tool).unwrap() * FEATURE_MARGIN > stock.tolerance());

        matched_tolerances(&mut k, &mut stock, &mut tool).unwrap();
        // The rim rule budgets one quarter of the radial gap for the
        // intersection tolerance. The body zone is half of that.
        assert!(
            stock.tolerance() <= gap / 8.0,
            "stock zone {}, radial gap {gap}",
            stock.tolerance()
        );
        assert_eq!(tool.tolerance(), fine_zone);
    }

    /// #36208: 3 m from the origin two evaluations of a point can differ by 2^11 units in the
    /// last place of its largest coordinate, 2^11 * 2^-41 = 9.3e-10. Rims 1.07e-12 apart are one
    /// contact there, so no finer zone is tried: the match costs the polls of equal rims. Rims
    /// 1e-8 apart are two, as are rims 1.07e-12 apart about the origin, where the bound is
    /// 2^11 * 2^-51 = 9.1e-13.
    #[test]
    fn rims_closer_than_their_coordinates_resolve_are_one_contact() {
        use crate::kernel::CancelToken;
        use crate::primitive::api_primitives::create_cylinder;

        let filled = 2.500_000_000_001_071_6;
        let far = Point3::new(3028.95, 3251.2, 2392.875);
        let clearance = |at, radius| {
            let mut k = Kernel::default();
            let a = create_cylinder(&mut k, at, radius, 12.7).unwrap();
            let b = create_cylinder(&mut k, at, 2.5, 12.7).unwrap();
            distinct_circular_rims(&k, &a, &b).unwrap()
        };
        assert!(clearance(far, filled).is_infinite());
        assert!(clearance(far, 2.5).is_infinite());
        let wide = clearance(far, 2.5 + 1e-8);
        assert!((wide - 1e-8).abs() < 1e-11, "{wide:e}");
        let near = clearance(Point3::ZERO, filled);
        assert!((near - (filled - 2.5)).abs() < 1e-13, "{near:e}");

        let polls = |radius| {
            let mut k = Kernel::default();
            let mut a = create_cylinder(&mut k, far, radius, 12.7).unwrap();
            let mut b = create_cylinder(&mut k, far, 2.5, 12.7).unwrap();
            let zones = (a.tolerance(), b.tolerance());
            let counted = CancelToken::after_polls(u64::MAX);
            k.set_cancel_token(counted.clone());
            matched_tolerances(&mut k, &mut a, &mut b).unwrap();
            assert_eq!((a.tolerance(), b.tolerance()), zones);
            counted.polls().unwrap()
        };
        assert_eq!(polls(filled), polls(2.5));
    }

    #[test]
    fn the_rim_search_polls_even_when_the_centres_are_all_distinct() {
        use crate::error::SolidError;
        use crate::kernel::CancelToken;
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let a = create_cylinder(&mut k, Point3::ZERO, 2.0, 3.0).unwrap();
        let b = create_cylinder(&mut k, Point3::new(1.0, 0.0, 0.0), 2.0, 3.0).unwrap();
        // The build of the two lookups consumes one poll per edge. The next poll
        // must come from the search, even though no centre has a partner.
        let edges = a.edges().ids().count() + b.edges().ids().count();
        k.set_cancel_token(CancelToken::with_fuel(u64::try_from(edges).unwrap()));
        assert!(matches!(
            distinct_circular_rims(&k, &a, &b),
            Err(SolidError::OutOfFuel {
                operation: OP_DISTINCT_RIMS,
                ..
            })
        ));
    }

    /// Only the displaced diagonal corner has two distinct interior feet within
    /// the wide search band. A point on a single edge or its end keeps that contact.
    #[test]
    fn separate_drops_at_a_planar_corner_set_its_resolution() {
        let mut k = Kernel::default();
        let body =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 70.0, 35.0, 0.3)
                .unwrap();
        let zone = 1e-5;
        let feature = |q| {
            let other = Balls {
                by_x: vec![(q, zone)],
                widest: zone,
            };
            distinct_corner_feet(&k, &body, &other, zone).unwrap()
        };
        let d = 2e-5;
        let diagonal = feature(Point3::new(d, d, 0.0));
        assert!((diagonal - d).abs() < 1e-10);
        assert!(feature(Point3::new(d, 0.0, 0.0)).is_infinite());
        assert!(feature(Point3::ZERO).is_infinite());
    }

    #[test]
    fn translating_a_planar_corner_keeps_its_distinct_drops() {
        let mut k = Kernel::default();
        let zone = 1e-5;
        // The spacing at 1e9 is 2^-23. This shift is represented exactly both
        // there and at zero and lies strictly inside the 2e-5 intersection band.
        let d = 167.0 / 8_388_608.0;
        for x in [0.0, 1e9] {
            let corner = Point3::new(x, 0.0, 0.0);
            let body =
                crate::primitive::api_primitives::create_box(&mut k, corner, 70.0, 35.0, 0.3)
                    .unwrap();
            let feature = |q| {
                let other = Balls {
                    by_x: vec![(q, zone)],
                    widest: zone,
                };
                distinct_corner_feet(&k, &body, &other, zone).unwrap()
            };
            assert!((feature(corner + Point3::new(d, d, 0.0)) - d).abs() < 1e-10);
            assert!(feature(corner + Point3::new(d, 0.0, 0.0)).is_infinite());
            // A corner actually off the plane must stay off it after translation.
            assert!(feature(corner + Point3::new(d, d, 1e-7)).is_infinite());
        }
    }

    #[test]
    fn displaced_plate_union_has_the_nine_analytic_boundary_faces() {
        use crate::boolean::api_brep::boolean_union_constrained;
        use crate::geom::tol::USE_DEFAULT;
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::primitive_creation::p1::PrimitiveCreation;
        use crate::topology::brep::{p1, p2::is_manifold_solid, p3::new_brep};
        use crate::topology::face::p4::vertices;
        use std::collections::BTreeSet;

        let mut k = Kernel::default();
        let d = 2e-5;
        let ring = |shift, z| {
            [
                Point3::new(shift, shift, z),
                Point3::new(70.0, 0.0, z),
                Point3::new(70.0, 35.0, z),
                Point3::new(0.0, 35.0, z),
            ]
        };
        let mut plate = |corners: [Point3; 4], height| {
            let curves = (0..4)
                .map(|i| {
                    Curve::from(create_line_segment(corners[i], corners[(i + 1) % 4]).unwrap())
                })
                .collect();
            let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
            PrimitiveCreation::new(b.infinite_region(), 0, true)
                .create_linear_sweep(&mut k, &mut b, curves, Point3::Z, height, true)
                .unwrap();
            b.refresh_cached_topology();
            b
        };
        let mut upper = plate(ring(0.0, 0.0), 0.3);
        let mut lower = plate(ring(d, -0.6), 0.6);
        sized_tolerances(&mut k, &mut upper, &mut lower).unwrap();
        matched_tolerances(&mut k, &mut upper, &mut lower).unwrap();
        let mut joined = boolean_union_constrained(&mut k, upper, lower).unwrap();
        update_tolerances_after_boolean(&mut k, &mut joined).unwrap();
        assert!(is_manifold_solid(&joined).unwrap());
        assert!(check_brep(&mut k, &mut joined, CheckLevel::Level2)
            .unwrap()
            .is_valid());

        // Top and bottom rings supply eight corners. The interface supplies the
        // two displaced corners and both ends of the exposed ledge. The far back
        // corner continues straight through the interface and has no vertex there.
        let upper = ring(0.0, 0.3);
        let lower = ring(d, -0.6);
        let ledge = [
            Point3::ZERO,
            Point3::new(70.0, 0.0, 0.0),
            Point3::new(d, d, 0.0),
            Point3::new(0.0, 35.0, 0.0),
        ];
        let points = [upper, lower, ledge].concat();
        // Faces are top, bottom, ledge, two upper walls, two lower walls,
        // and the unbroken right and back walls. Euler then gives 19 edges.
        let borders: [&[usize]; 9] = [
            &[0, 1, 2, 3],
            &[4, 5, 6, 7],
            &[8, 9, 10, 11],
            &[0, 1, 8, 9],
            &[0, 3, 8, 11],
            &[4, 5, 9, 10],
            &[4, 7, 10, 11],
            &[1, 2, 5, 6, 9],
            &[2, 3, 6, 7, 11],
        ];
        let mut expected: BTreeSet<Vec<usize>> =
            borders.into_iter().map(<[usize]>::to_vec).collect();
        let faces = p1::faces(&joined, None).unwrap();
        assert_eq!(
            (
                faces.len(),
                p1::edges(&joined, None).unwrap().len(),
                p1::vertices(&joined, None).unwrap().len()
            ),
            (9, 19, 12)
        );
        let accuracy = gamma(128) * 70.0;
        for f in faces {
            let Some(SurfaceKind::Plane(plane)) =
                joined.face(f).unwrap().surface.as_ref().map(Surface::kind)
            else {
                panic!("each boundary patch has an analytic plane");
            };
            let pos = plane.position();
            let normal = pos.z_axis();
            let mut boundary = BTreeSet::new();
            for id in vertices(&joined, f, None, false, None).unwrap() {
                let p = joined.vertex(id).unwrap().point;
                let i = points
                    .iter()
                    .position(|q| p.distance(*q) <= accuracy)
                    .expect("vertex on the designed boundary");
                // The designed vertices enclose the entire trimmed planar patch:
                // their signed distances test the surface as well as its polygon.
                assert!((points[i] - pos.origin()).dot(normal).abs() <= accuracy * normal.length());
                boundary.insert(i);
            }
            assert!(expected.remove(&boundary.into_iter().collect::<Vec<_>>()));
        }
        assert!(expected.is_empty());
        let volume = brep_volume_default(&k, &mut joined, 1e-8).unwrap();
        let want = 70.0 * 35.0 * 0.3 + (70.0 * 35.0 - (70.0 + 35.0) * d / 2.0) * 0.6;
        assert!((volume - want).abs() < 1e-8);
    }

    /// The unit ball about the origin does not hold (1, 2^-27, 0) (2^27 = 134 217 728): the point lies
    /// sqrt(1 + 2^-54) from the centre, but that rounds to 1, so a plain comparison of the
    /// computed distance takes it in. The enclosed distance keeps it out, and a point a
    /// rounding's width inside still counts.
    #[test]
    fn a_point_a_rounding_past_the_ball_is_not_in_it() {
        let at = Point3::new(0.0, 0.0, 0.0);
        let past = Point3::new(1.0, 1.0 / 134_217_728.0, 0.0);
        assert!(
            past.distance(at) <= 1.0,
            "the plain distance rounds into the ball"
        );
        assert!(!within(past, at, 1.0));
        assert!(within(Point3::new(1.0 - 1e-12, 0.0, 0.0), at, 1.0));
    }

    /// The window of balls near an x holds every ball whose point is within the widest
    /// tolerance of it, in the order of x, and leaves out the balls farther than twice it.
    #[test]
    fn the_balls_near_an_x_hold_every_ball_that_can_reach_it() {
        let ball = |x: f64, tol: f64| (Point3::new(x, 1.0, 2.0), tol);
        let balls = Balls {
            by_x: vec![
                ball(-1.0, 1e-5),
                ball(9.9998, 1e-5),
                ball(10.0, 1e-4),
                ball(10.0001, 1e-5),
                ball(10.5, 1e-5),
            ],
            widest: 1e-4,
        };
        let near: Vec<f64> = balls.near(10.00005).iter().map(|b| b.0.x).collect();
        assert_eq!(near, vec![10.0, 10.0001]);
        let near: Vec<f64> = balls.near(9.9999).iter().map(|b| b.0.x).collect();
        assert_eq!(near, vec![9.9998, 10.0, 10.0001]);
        assert!(balls.near(5.0).is_empty());
    }

    #[test]
    fn distinct_vertex_planes_resolves_sum_band_only_past_coincidence_reach() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::{det, Vec3};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p5::transform;

        let mut k = Kernel::default();
        let mut base = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 1.0).unwrap();

        let make_tilted = |k: &mut Kernel, x: f64, y: f64, gap: f64| {
            let mut b = create_box(k, Point3::ZERO, 4.0, 4.0, 1.0).unwrap();
            let theta = 3.0_f64.to_radians();
            let frame = Axis2Placement::new(
                Point3::new(x, y, 1.0 + gap),
                Vec3::new(det::cos(theta), 0.0, -det::sin(theta)),
                Vec3::new(0.0, 1.0, 0.0),
            );
            transform(k, &mut b, &frame, None, false).unwrap();
            b
        };

        // A vertex of a shallowly crossing planar face sitting strictly past coincidence reach
        // (1e-5) and inside the sum-tolerance band (<= 2e-5) leaves the first-attempt tolerances
        // untouched in `matched_tolerances` (so faces resting within the normal coincidence limit
        // stay joined on the first try), and reports the clearance for the failure-path retry
        // helper `tighten_for_vertex_plane_clearance`.
        let in_band = make_tilted(&mut k, 2.0, 2.0, 1.1e-5);
        let sep = distinct_vertex_planes(&k, &mut base, &in_band).unwrap();
        assert!((sep - 1.1e-5).abs() < 1e-10, "sep={sep}");

        let mut a = brep_copy(&mut k, &base).unwrap();
        let mut b = brep_copy(&mut k, &in_band).unwrap();
        let before = a.tolerance();
        matched_tolerances(&mut k, &mut a, &mut b).unwrap();
        assert_eq!(a.tolerance(), before);
        assert_eq!(b.tolerance(), before);
        let clearance = distinct_vertex_planes_clearance(&k, &mut a, &mut b).unwrap();
        assert!((clearance - 1.1e-5).abs() < 1e-10, "clearance={clearance}");
        assert!(resolve_distinct_vertex_planes(&mut k, &mut a, &mut b).unwrap());
        let expected = zone_tolerance(FEATURE_MARGIN * 1.1e-5);
        assert!(a.tolerance() <= expected + 1e-12 && a.tolerance() < before);
        assert!(b.tolerance() <= expected + 1e-12 && b.tolerance() < before);

        // Coincidence (<= 1e-5) is left untouched.
        let at_contact = make_tilted(&mut k, 2.0, 2.0, 1.0e-5);
        assert!(distinct_vertex_planes(&k, &mut base, &at_contact)
            .unwrap()
            .is_infinite());
        let mut a_c = brep_copy(&mut k, &base).unwrap();
        let mut b_c = brep_copy(&mut k, &at_contact).unwrap();
        matched_tolerances(&mut k, &mut a_c, &mut b_c).unwrap();
        assert_eq!(a_c.tolerance(), before);
        assert_eq!(b_c.tolerance(), before);

        // Beyond the sum-tolerance band (> 2e-5) is left untouched.
        let past_band = make_tilted(&mut k, 2.0, 2.0, 3.0e-5);
        assert!(distinct_vertex_planes(&k, &mut base, &past_band)
            .unwrap()
            .is_infinite());

        // Non-crossing faces (wholly on one side of the plane) are left untouched.
        let non_crossing =
            create_box(&mut k, Point3::new(2.0, 2.0, 1.0 + 1.5e-5), 4.0, 4.0, 1.0).unwrap();
        assert!(distinct_vertex_planes(&k, &mut base, &non_crossing)
            .unwrap()
            .is_infinite());

        // Perpendicular pockets sunk into a face (1.5e-5 and 5e-6) cross at 90 degrees, not
        // shallowly, so neither triggers tightening or couples neighbouring features.
        let mut block = create_box(&mut k, Point3::ZERO, 50.0, 50.0, 50.0).unwrap();
        let pocket_a = create_box(
            &mut k,
            Point3::new(5.0, 5.0, 50.0 - 1.5e-5),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let pocket_b = create_box(
            &mut k,
            Point3::new(25.0, 5.0, 50.0 - 5.0e-6),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let mut pockets =
            crate::boolean::api_brep::boolean_union(&mut k, pocket_a, pocket_b).unwrap();
        assert!(distinct_vertex_planes(&k, &mut block, &pockets)
            .unwrap()
            .is_infinite());
        assert!(distinct_vertex_planes(&k, &mut pockets, &block)
            .unwrap()
            .is_infinite());
        assert!(
            distinct_vertex_planes_clearance(&k, &mut block, &mut pockets)
                .unwrap()
                .is_infinite()
        );

        // Mix: an in-band shallowly crossing vertex together with a closer (<= contact) vertex
        // reports the in-band separation while leaving first-attempt `matched_tolerances`
        // untouched so the closer face still joins on the first attempt.
        let mut closer = create_box(&mut k, Point3::ZERO, 2.0, 2.0, 1.0).unwrap();
        let theta = 3.0_f64.to_radians();
        let closer_frame = Axis2Placement::new(
            Point3::new(7.0, 7.0, 1.0 + 5.0e-6),
            Vec3::new(det::cos(theta), 0.0, -det::sin(theta)),
            Vec3::new(0.0, 1.0, 0.0),
        );
        transform(&mut k, &mut closer, &closer_frame, None, false).unwrap();
        let in_band_copy = brep_copy(&mut k, &in_band).unwrap();
        let mixed = crate::boolean::api_brep::boolean_union(&mut k, in_band_copy, closer).unwrap();
        let mixed_sep = distinct_vertex_planes(&k, &mut base, &mixed).unwrap();
        assert!((mixed_sep - 1.1e-5).abs() < 1e-10, "mixed_sep={mixed_sep}");

        // An in-band shallowly crossing vertex sitting inside the face's bounding box but over
        // an inner hole in the face does not trigger tightening.
        let hole = create_box(&mut k, Point3::new(1.0, 1.0, -0.5), 8.0, 8.0, 2.0).unwrap();
        let base_copy = brep_copy(&mut k, &base).unwrap();
        let mut holed =
            crate::boolean::api_brep::boolean_difference(&mut k, base_copy, hole).unwrap();
        let over_hole = make_tilted(&mut k, 3.0, 3.0, 1.1e-5);
        assert!(distinct_vertex_planes(&k, &mut holed, &over_hole)
            .unwrap()
            .is_infinite());
        let mut h_copy = brep_copy(&mut k, &holed).unwrap();
        let mut o_copy = brep_copy(&mut k, &over_hole).unwrap();
        matched_tolerances(&mut k, &mut h_copy, &mut o_copy).unwrap();
        // Resting-face guard (`foot.json`, PR #35114 review): when a flat foot rests 5e-6 mm
        // above a plate (within normal coincidence reach 1e-5 mm) alongside a shallowly crossing
        // rib at 1.1e-5 mm, `resolve_distinct_vertex_planes` refuses to tighten so the foot is
        // not split open by a tightened limit.
        let mut plate = create_box(&mut k, Point3::ZERO, 40.0, 20.0, 5.0).unwrap();
        let foot = create_box(&mut k, Point3::new(4.0, 0.0, 5.0 + 5.0e-6), 6.0, 12.0, 2.0).unwrap();
        let rib = make_tilted(&mut k, 15.0, 2.0, 1.1e-5);
        // Move `rib` onto z = 5 + 1.1e-5 over `plate`.
        let mut rib = rib;
        let shift = Axis2Placement::new(
            Point3::new(0.0, 0.0, 4.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        transform(&mut k, &mut rib, &shift, None, false).unwrap();
        let mut bracket = crate::boolean::api_brep::boolean_union(&mut k, foot, rib).unwrap();
        assert!(
            distinct_vertex_planes_clearance(&k, &mut plate, &mut bracket)
                .unwrap()
                .is_finite()
        );
        assert!(
            !resolve_distinct_vertex_planes(&mut k, &mut plate, &mut bracket).unwrap(),
            "resting foot in (tight_reach, normal_reach] must block tightening"
        );
        assert_eq!(plate.tolerance(), before);
        assert_eq!(bracket.tolerance(), before);

        // Without the resting foot, `resolve_distinct_vertex_planes` tightens cleanly.
        let mut base_r = brep_copy(&mut k, &base).unwrap();
        let mut tilted_r = brep_copy(&mut k, &in_band).unwrap();
        assert!(resolve_distinct_vertex_planes(&mut k, &mut base_r, &mut tilted_r).unwrap());
        assert!(base_r.tolerance() < before);
        assert!(tilted_r.tolerance() < before);
    }

    #[test]
    fn distinct_vertex_planes_polls_cancellation() {
        use crate::error::SolidError;
        use crate::kernel::CancelToken;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let mut a = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 1.0).unwrap();
        let b = create_box(&mut k, Point3::new(2.0, 2.0, 1.0 + 1.1e-5), 4.0, 4.0, 1.0).unwrap();
        k.set_cancel_token(CancelToken::with_fuel(2));
        assert!(matches!(
            distinct_vertex_planes(&k, &mut a, &b),
            Err(SolidError::OutOfFuel {
                operation: OP_DISTINCT_VERTEX_PLANES,
                ..
            })
        ));
    }

    /// On the first try, `matched_tolerances` keeps `main`'s edge-length budget and leaves a
    /// default peer untouched when the sub-default operand has long edges; the `FaceLoopsTouch`
    /// retry helper `tighten_coarse_to_sub_default_finer` tightens the default peer to the
    /// finer operand's zone tolerance in both operand orders.
    #[test]
    fn matched_tolerances_keeps_default_peer_until_finer_retry_both_orders() {
        let mut k = Kernel::default();
        let make_pair = |k: &mut Kernel| {
            let mut fine = crate::primitive::api_primitives::create_box(
                k,
                Point3::new(0.0, 0.0, 0.0),
                0.1,
                0.1,
                0.3,
            )
            .unwrap();
            tightened(k, &mut fine, 1e-6).unwrap();
            let coarse = crate::primitive::api_primitives::create_box(
                k,
                Point3::new(-2.0, -2.0, 0.0),
                4.0,
                4.0,
                1.0,
            )
            .unwrap();
            (fine, coarse)
        };
        let (mut fine, mut coarse) = make_pair(&mut k);
        matched_tolerances(&mut k, &mut fine, &mut coarse).unwrap();
        assert_eq!(fine.tolerance(), 1e-6);
        assert_eq!(coarse.tolerance(), ZONE_TOL_3D);
        assert!(tighten_coarse_to_sub_default_finer(&mut k, &mut fine, &mut coarse).unwrap());
        assert_eq!(fine.tolerance(), 1e-6);
        assert_eq!(coarse.tolerance(), 1e-6);

        let (mut fine, mut coarse) = make_pair(&mut k);
        matched_tolerances(&mut k, &mut coarse, &mut fine).unwrap();
        assert_eq!(fine.tolerance(), 1e-6);
        assert_eq!(coarse.tolerance(), ZONE_TOL_3D);
        assert!(tighten_coarse_to_sub_default_finer(&mut k, &mut coarse, &mut fine).unwrap());
        assert_eq!(fine.tolerance(), 1e-6);
        assert_eq!(coarse.tolerance(), 1e-6);
    }
}
