//! Where one body's straight edges meet another body, read-only: an edge lying on the other's
//! planar face in an open inside corner ([`edges_on_faces`]), and edges of the two lying side by
//! side with the faces beside them flush ([`flush_edges`]). For an application that offers the
//! places two parts could be joined (a weld's joint picking): it computes nothing itself
//! (solidcore/docs/layers.md §4). Nothing here is named after what the application joins.
//!
//! Each body is read on its own: [`side_edges`] reads one body's straight edges with the planes
//! and inward directions of their faces, and [`edges_on_faces`] tests them against the other
//! body's faces, so neither body is copied and every id stays the body's own.
//!
//! Each contact carries the direction off its run into the open space beside it (`air`), and
//! [`open_stretches`] tells where a third body takes that space, so the caller can cut a run
//! where another part stands on it.
//!
//! Planar faces and straight edges only. Any other face or edge, and a seam, is no candidate
//! and is passed over; a query that fails is the caller's error, never taken for no contact.

use crate::curve::curve::CurveKind;
use crate::error::EntityRef;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType, ANG_TOL_RAD};
use crate::intersect::api_intersectors::curve_plane_parameters;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::math::det;
use crate::query::api_queries::{edge_inward, face_normal_at_edge, get_edges, get_faces};
use crate::query::brep::{face_hits, BrepClassifier, Ray};
use crate::query::face::p1::point_on_face;
use crate::surface::implicit::AnalyticSupport;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2::outer_faceuse;
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId};
use crate::{Point3, Result, SolidError, Vec3};

const OP: &str = "query::edge_contacts";

/// A planar face's plane: a point of it and its outward unit normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacePlane {
    /// A point of the face (a vertex).
    pub point: Point3,
    /// The face's outward unit normal.
    pub normal: Vec3,
}

impl FacePlane {
    /// The signed distance of `p` from the plane along the normal.
    #[must_use]
    pub fn height(self, p: Point3) -> f64 {
        self.normal.dot(Vec3::between(self.point, p))
    }

    fn foot(self, p: Point3) -> Point3 {
        p - self.normal * self.height(p)
    }
}

/// A straight edge between two vertices with exactly two faces, both planar, neither on both
/// sides of it (not a seam), and the unit direction into each face from the edge's middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideEdge {
    /// The edge.
    pub edge: EdgeId,
    /// Its start and end points.
    pub ends: [Point3; 2],
    /// Its two faces with their planes.
    pub faces: [(FaceId, FacePlane); 2],
    /// The direction into each of `faces`.
    pub inward: [Vec3; 2],
}

/// A straight edge of one body lying on a planar face of the other in an open inside corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeOnFace {
    /// The edge (an id of the edges' body).
    pub edge: EdgeId,
    /// The face beside the edge that faces `face` (the edges' body).
    pub against: FaceId,
    /// The other face beside the edge, rising from `face` (the edges' body).
    pub rising: FaceId,
    /// The face the edge lies on (the faces' body).
    pub face: FaceId,
    /// The stretch of the edge over `face`, its two ends on the edge.
    pub run: [Point3; 2],
    /// The distance from `face`'s plane at the run's ends, along its outward normal; negative
    /// where the edge lies inside the faces' body.
    pub gap: [f64; 2],
    /// The unit direction off the run into the open corner between `face` and `rising`: halfway
    /// between the way along `face` away from the edge and the way up `rising`.
    pub air: Vec3,
}

/// An edge of each body side by side: a face beside each facing the other, the other faces
/// beside them flush (in one plane, within the tolerance).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlushEdges {
    /// The edge of the first body, then of the second.
    pub edges: [EdgeId; 2],
    /// The flush faces beside them, the first body's first.
    pub flush: [FaceId; 2],
    /// The stretch the two edges share, its ends on the first body's edge.
    pub run: [Point3; 2],
    /// The gap across the facing faces at the run's ends, from the first body's facing face;
    /// negative where the bodies overlap.
    pub gap: [f64; 2],
    /// The unit direction off the run into the open space over the joint: the first body's
    /// flush face's outward normal.
    pub air: Vec3,
}

/// A stretch of a run that a body leaves open ([`open_stretches`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenStretch {
    /// Where it starts and ends along the run, from 0 at `run[0]` to 1 at `run[1]`.
    pub t: [f64; 2],
    /// Its two ends on the run.
    pub run: [Point3; 2],
    /// The gap at its two ends, taken along the run from the run's own.
    pub gap: [f64; 2],
}

/// The straight edges of `b` longer than `tol` between two vertices, with exactly two faces, both
/// planar, neither on both sides of the edge. Any other edge (curved, open-ended, a seam, a
/// sheet's border, an edge of three faces) is no candidate and is passed over.
///
/// # Errors
/// Those of reading the body's topology, and of the line, planarity, normal and inward-direction
/// queries: a failure there is returned, not taken for a noncandidate.
pub fn side_edges(k: &Kernel, b: &mut Brep, tol: f64) -> Result<Vec<SideEdge>> {
    let mut out = Vec::new();
    if !(tol.is_finite() && tol > 0.0) {
        return Ok(out);
    }
    for e in get_edges(b)? {
        // the evaluation copy carries the edge's tolerance: a borrowed curve with an owner (a
        // coped tube's end) cannot reach it, and its line test then fails
        let Some(curve) = edge::evaluation_curve(b, e)? else {
            continue;
        };
        if curve.is_line(k, 9, tol)?.is_none() {
            continue;
        }
        let vertices = edge::vertices(b, e, None)?;
        let &[Some(v0), Some(v1)] = vertices.as_slice() else {
            continue;
        };
        let ends = [vertex::point(b, v0)?, vertex::point(b, v1)?];
        if Vec3::between(ends[0], ends[1]).length() <= tol {
            continue;
        }
        // Two faces, neither on both sides of the edge: a seam is no candidate.
        let mut faces = Vec::new();
        let mut uses = Vec::new();
        let mut seam = false;
        for u in edge::edgeuses(b, e, None, None)? {
            let Some(f) = eu::face(b, u)? else {
                continue;
            };
            let fu = eu::faceuse(b, u)?;
            seam |= uses.contains(&(f, fu));
            uses.push((f, fu));
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
        let &[f0, f1] = faces.as_slice() else {
            continue;
        };
        if seam {
            continue;
        }
        let (Some(p0), Some(p1)) = (plane_of(k, b, f0)?, plane_of(k, b, f1)?) else {
            continue;
        };
        let inward = [edge_inward(k, b, e, f0)?, edge_inward(k, b, e, f1)?];
        out.push(SideEdge {
            edge: e,
            ends,
            faces: [(f0, p0), (f1, p1)],
            inward,
        });
    }
    Ok(out)
}

/// The edges among `edges` (another body's, from [`side_edges`]) lying on planar faces of
/// `faces_body`, no farther from the face's plane than `reach` at either end of the stretch over
/// the face, in an open inside corner: the edge's face that faces the face most faces it, the
/// other rises off it, and the face goes on past the edge on the air side. Each stretch of an
/// edge over a face is its own entry.
///
/// # Errors
/// Those of reading the body's topology and of the planarity, normal, boundary-crossing and
/// point-on-face queries.
pub fn edges_on_faces(
    k: &Kernel,
    faces_body: &mut Brep,
    edges: &[SideEdge],
    reach: f64,
    tol: f64,
) -> Result<Vec<EdgeOnFace>> {
    let mut out = Vec::new();
    if !(reach.is_finite() && reach >= 0.0 && tol.is_finite() && tol > 0.0) {
        return Ok(out);
    }
    let mut planes = Vec::new();
    for f in get_faces(faces_body)? {
        if let Some(p) = plane_of(k, faces_body, f)? {
            planes.push((f, p));
        }
    }
    for side in edges {
        let [p0, p1] = side.ends;
        for &(f, plane) in &planes {
            let n = plane.normal;
            // The face beside the edge that faces `f` most lies against it; the other rises.
            let (c, r) = if side.faces[0].1.normal.dot(n) <= side.faces[1].1.normal.dot(n) {
                (0, 1)
            } else {
                (1, 0)
            };
            let (Some(&(against, pc)), Some(&(rising, pr))) =
                (side.faces.get(c), side.faces.get(r))
            else {
                continue;
            };
            let (nc, nr) = (pc.normal, pr.normal);
            if nc.dot(n) >= 0.0 || nr.dot(n) <= nc.dot(n) {
                continue;
            }
            // An edge wholly beyond reach of the plane on one side is no candidate.
            let (h0, h1) = (plane.height(p0), plane.height(p1));
            if (h0 > reach && h1 > reach) || (h0 < -reach && h1 < -reach) {
                continue;
            }
            let (Some(&rise), Some(&into_against)) = (side.inward.get(r), side.inward.get(c))
            else {
                continue;
            };
            // Convex at the edge and rising off the face: open air between `rising` and the face.
            if rise.dot(nc) >= 0.0 || rise.dot(n) <= 0.0 {
                continue;
            }
            for [t0, t1] in runs_on_face(k, faces_body, f, plane, [p0, p1], tol)? {
                let run = [lerp(p0, p1, t0), lerp(p0, p1, t1)];
                let gap = run.map(|p| plane.height(p));
                if gap.iter().any(|g| g.abs() > reach) {
                    continue;
                }
                // Off the edge on the air side the face must go on, or there is no corner. The
                // step is taken in the face's plane, so a plate leaning on its edge is probed on
                // the face too.
                let Ok(away) = (into_against - n * into_against.dot(n)).unitize() else {
                    continue;
                };
                let Ok(air) = (rise - away).unitize() else {
                    continue;
                };
                let mid = plane.foot(lerp(run[0], run[1], 0.5));
                let probe = mid - away * (10.0 * tol);
                if point_on_face(k, faces_body, f, probe, tol)?.is_none() {
                    continue;
                }
                out.push(EdgeOnFace {
                    edge: side.edge,
                    against,
                    rising,
                    face: f,
                    run,
                    gap,
                    air,
                });
            }
        }
    }
    Ok(out)
}

/// Edges of two bodies (each from [`side_edges`]) side by side within `reach` over the stretch
/// they share, a face beside each facing the other within `reach`, and the other faces beside
/// them flush: parallel within the kernel's angle tolerance ([`ANG_TOL_RAD`]) and the other edge
/// in their plane within `tol`. A pair is kept only when it holds measured from either edge, so
/// swapping the two lists gives the same pairs, each entry's fields swapped (its run and gap then
/// measured from the other edge).
#[must_use]
pub fn flush_edges(a: &[SideEdge], b: &[SideEdge], reach: f64, tol: f64) -> Vec<FlushEdges> {
    let mut out = Vec::new();
    if !(reach.is_finite() && reach >= 0.0 && tol.is_finite() && tol > 0.0) {
        return out;
    }
    for sa in a {
        for sb in b {
            for i in 0..2 {
                for j in 0..2 {
                    let (Some(here), Some(_)) = (
                        side_by_side(sa, sb, [i, j], reach, tol),
                        side_by_side(sb, sa, [j, i], reach, tol),
                    ) else {
                        continue;
                    };
                    let (Some(&(fa, _)), Some(&(fb, _))) =
                        (sa.faces.get(1 - i), sb.faces.get(1 - j))
                    else {
                        continue;
                    };
                    out.push(FlushEdges {
                        edges: [sa.edge, sb.edge],
                        flush: [fa, fb],
                        run: here.0,
                        gap: here.1,
                        air: here.2,
                    });
                }
            }
        }
    }
    out
}

/// Measured from `sa`: the stretch of `sa` that `sb` shares, both edges within `reach` of each
/// other at its ends, `sa`'s face `facing[0]` and `sb`'s face `facing[1]` facing each other with
/// `sb`'s edge within `reach` of the first's plane, and the other faces flush (parallel within
/// [`ANG_TOL_RAD`], `sb`'s edge within `tol` of `sa`'s other face's plane). The run's ends on
/// `sa`, the gap from its facing face and its flush face's normal.
fn side_by_side(
    sa: &SideEdge,
    sb: &SideEdge,
    facing: [usize; 2],
    reach: f64,
    tol: f64,
) -> Option<([Point3; 2], [f64; 2], Vec3)> {
    let [p0, p1] = sa.ends;
    let along = Vec3::between(p0, p1);
    let length = along.length();
    let dir = along.unitize().ok()?;
    let [q0, q1] = sb.ends;
    let (s0, s1) = (
        dir.dot(Vec3::between(p0, q0)),
        dir.dot(Vec3::between(p0, q1)),
    );
    if (s1 - s0).abs() <= tol {
        return None;
    }
    let (lo, hi) = (s0.min(s1).max(0.0), s0.max(s1).min(length));
    if hi - lo <= tol {
        return None;
    }
    let on_b = |s: f64| lerp(q0, q1, (s - s0) / (s1 - s0));
    let on_a = |s: f64| p0 + dir * s;
    if [lo, hi]
        .iter()
        .any(|&s| Vec3::between(on_a(s), on_b(s)).length() > reach)
    {
        return None;
    }
    let [i, j] = facing;
    let (&(_, fa), &(_, ta)) = (sa.faces.get(i)?, sa.faces.get(1 - i)?);
    let (&(_, fb), &(_, tb)) = (sb.faces.get(j)?, sb.faces.get(1 - j)?);
    if fa.normal.dot(fb.normal) >= 0.0 || ta.normal.dot(tb.normal) <= 0.0 {
        return None;
    }
    // Flush faces lie in one plane: parallel within the kernel's angle tolerance, and the other
    // edge on this one's plane within `tol`.
    if ta.normal.dot(tb.normal) < det::cos(ANG_TOL_RAD) {
        return None;
    }
    if [lo, hi].iter().any(|&s| ta.height(on_b(s)).abs() > tol) {
        return None;
    }
    let gap = [lo, hi].map(|s| fa.height(on_b(s)));
    if gap.iter().any(|g| g.abs() > reach) {
        return None;
    }
    Some(([on_a(lo), on_a(hi)], gap, ta.normal))
}

/// The stretches of the run from `run[0]` to `run[1]`, with their parameters in [0, 1] and the
/// gap at their ends (`gap`, the run's at its two ends, taken along it: a contact's gap is linear
/// along its straight run), where `body` leaves the space beside the run open. Decided at the run
/// itself, not at a standoff: the run is cut where it meets `body`'s faces ([`face_hits`] along
/// it), and each piece, however short, is tested at its middle ([`BrepClassifier`]), both at
/// `body`'s own zone tolerance ([`brep_zone_tol_3d`]), so a point that close to a face is a hit
/// and a piece's middle speaks for all of it. A piece is taken where its middle is in `body`'s
/// material, or on its boundary with `body` on the `air` side (the middle moved twice the zone
/// tolerance along the unit `air`, an entry's own, is in its material or on its boundary): a part
/// standing in the corner or lying over the joint, however thin, takes the stretch it stands on.
/// Open pieces next to each other are joined; an open stretch no longer than `tol` is dropped.
/// All of the run when `body` keeps clear. For a caller cutting a contact found between two
/// bodies where a third one stands on it; `t` and `gap` are the given run's, so a stretch can be
/// cut again by another body.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `tol` that is not finite and positive, a run of no length,
/// a point, gap or `air` that is not finite, or `air` of no length; [`SolidError::UnsureRegion`]
/// for a piece's middle in a region the kernel is unsure is material; those of the hits and the
/// classification.
pub fn open_stretches(
    k: &Kernel,
    body: &mut Brep,
    run: [Point3; 2],
    gap: [f64; 2],
    air: Vec3,
    tol: f64,
) -> Result<Vec<OpenStretch>> {
    if !(tol.is_finite() && tol > 0.0 && gap.iter().all(|g| g.is_finite())) {
        return Err(SolidError::invalid_input(
            OP,
            "a tolerance that is not finite and positive, or a gap that is not finite",
        ));
    }
    // (scaled: a finite direction of any size, its square past the floating range included)
    let (_, air) = air
        .length_and_unit()
        .ok_or_else(|| SolidError::invalid_input(OP, "an air direction of no length"))?;
    let [p0, p1] = run;
    let along = Vec3::between(p0, p1);
    let length = along.length();
    let ray = Ray::new(p0, along)?;
    let mut cuts = vec![0.0, 1.0];
    for hit in face_hits(k, body, ray)? {
        let t = hit.distance / length;
        if t > 0.0 && t < 1.0 {
            cuts.push(t);
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let zone = brep_zone_tol_3d(k, body, SmallTopoType::NormalSize);
    let mut classifier = BrepClassifier::of_brep(body);
    let mut taken = |p: Point3| -> Result<Option<bool>> {
        let pc = classifier.point_3d_classify(k, p, zone, true)?;
        match (pc.point_class(), pc.object()) {
            (PointClassType::Region, Some(EntityRef::Region(r))) => {
                Ok(Some(region_material(classifier.brep(), r)?))
            }
            (PointClassType::Region, _) => Err(SolidError::invalid_input(
                OP,
                "a region classified without its region",
            )),
            // on the boundary: the caller looks at the air side
            _ => Ok(None),
        }
    };
    let mut out: Vec<[f64; 2]> = Vec::new();
    let mut joined = false;
    for w in cuts.windows(2) {
        let &[t0, t1] = w else {
            continue;
        };
        let mid = lerp(p0, p1, 0.5 * (t0 + t1));
        let open = match taken(mid)? {
            Some(material) => !material,
            None => taken(mid + air * (2.0 * zone))? == Some(false),
        };
        if !open {
            joined = false;
            continue;
        }
        match out.last_mut() {
            Some(last) if joined => last[1] = t1,
            _ => out.push([t0, t1]),
        }
        joined = true;
    }
    out.retain(|[t0, t1]| (t1 - t0) * length > tol);
    let at = |t: f64| gap[0] + (gap[1] - gap[0]) * t;
    Ok(out
        .into_iter()
        .map(|t| OpenStretch {
            t,
            run: t.map(|t| lerp(p0, p1, t)),
            gap: t.map(at),
        })
        .collect())
}

/// The parts of a straight contact not already reported from the opposite body's edges.
/// Two faces can meet in several places. Only coincident stretches count twice, even if a
/// parallel edge across a gap projects onto the same interval. Keep the run's direction.
pub fn unshared_stretches(
    run: [Point3; 2],
    gap: [f64; 2],
    others: impl Iterator<Item = [Point3; 2]>,
    tol: f64,
) -> Vec<OpenStretch> {
    let whole = OpenStretch {
        t: [0.0, 1.0],
        run,
        gap,
    };
    let [a, b] = run;
    let Some((length, axis)) = Vec3::between(a, b).length_and_unit() else {
        return vec![whole];
    };
    let mut covered = Vec::new();
    for [p, q] in others {
        if off_axis(p, a, axis) > tol || off_axis(q, a, axis) > tol {
            continue;
        }
        let [x, y] = [p, q].map(|v| Vec3::between(a, v).dot(axis));
        let lo = x.min(y).max(0.0);
        let hi = x.max(y).min(length);
        if hi - lo > tol {
            covered.push([lo, hi]);
        }
    }
    if covered.is_empty() {
        return vec![whole];
    }
    // Sweep the union in distance along the original edge. Cut the gap only once,
    // even when several overlapping edges cover the middle of the run.
    covered.sort_by(|x, y| x[0].total_cmp(&y[0]));
    let mut start = 0.0_f64;
    let mut open = Vec::new();
    for [lo, hi] in covered.into_iter().chain([[length, length]]) {
        if lo - start > tol {
            let t = [start / length, lo / length];
            open.push(OpenStretch {
                t,
                run: [
                    if start == 0.0 { a } else { lerp(a, b, t[0]) },
                    if lo >= length { b } else { lerp(a, b, t[1]) },
                ],
                gap: t.map(|s| gap[0] + (gap[1] - gap[0]) * s),
            });
        }
        start = start.max(hi);
    }
    open
}

/// The intervals of `t` in [0, 1] where the foot of `p0 + t (p1 - p0)` on `plane` lies on face
/// `f`. The segment is cut where face `f`'s boundary edges cross the plane through it square to
/// the face (the kernel's curve/plane solve on each edge's curve), and each piece is tested at its
/// middle, so a narrow stretch of the face or a narrow hole in it is found wherever it lies.
fn runs_on_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    plane: FacePlane,
    [p0, p1]: [Point3; 2],
    tol: f64,
) -> Result<Vec<[f64; 2]>> {
    let (a, z) = (plane.foot(p0), plane.foot(p1));
    let along = Vec3::between(a, z);
    let length = along.length();
    let (Ok(dir), Ok(across)) = (along.unitize(), plane.normal.cross(along).unitize()) else {
        return Ok(Vec::new());
    };
    let mut cuts = vec![0.0, 1.0];
    for e in face::edges(b, f, None, false, None)? {
        // An edge without a curve is a point: it crosses nothing. The edge's evaluation copy
        // carries its tolerance, which crossing a spline edge with the plane reads; the edge's own
        // curve has none recorded (SmEdge::GetTolerance unported for a bare curve), and a coped
        // tube's spline edges failed there.
        let Some(curve) = edge::evaluation_curve(b, e)? else {
            continue;
        };
        let interval = edge::interval(b, e)?;
        for s in curve_plane_parameters(k, &curve, &interval, a, across)? {
            let &p = curve
                .evaluate(k, s, 0, true, false)?
                .first()
                .ok_or_else(|| SolidError::invalid_input(OP, "an evaluation without its point"))?;
            let t = dir.dot(Vec3::between(a, p)) / length;
            if t > 0.0 && t < 1.0 {
                cuts.push(t);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    let mut runs: Vec<[f64; 2]> = Vec::new();
    for w in cuts.windows(2) {
        let &[t0, t1] = w else {
            continue;
        };
        if (t1 - t0) * length <= tol {
            continue;
        }
        let mid = lerp(a, z, 0.5 * (t0 + t1));
        if point_on_face(k, b, f, mid, tol)?.is_none() {
            continue;
        }
        match runs.last_mut() {
            Some(last) if (t0 - last[1]) * length <= tol => last[1] = t1,
            _ => runs.push([t0, t1]),
        }
    }
    Ok(runs)
}

/// Face `f`'s plane when it is planar, through a vertex of its first edge, its normal the face's
/// outward one at that edge; `None` (no candidate) for a face without surface or edges, or that is
/// not planar.
///
/// # Errors
/// Those of the planarity and normal queries, and [`SolidError::InvalidInput`] for a normal or
/// point that is not finite.
fn plane_of(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<FacePlane>> {
    let Some(surface) = face::surface(b, f)? else {
        return Ok(None);
    };
    let planarity = surface.is_planar(k, face::tolerance(b, f)?)?;
    if !planarity.is_planar {
        return Ok(None);
    }
    let Some(&e) = face::edges(b, f, None, false, None)?.first() else {
        return Ok(None);
    };
    let Some(fu) = outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let frame = face_normal_at_edge(k, b, e, f, fu)?;
    let Some(Some(v)) = edge::vertices(b, e, None)?.first().copied() else {
        return Ok(None);
    };
    let normal = frame.normal.value;
    let point = vertex::point(b, v)?;
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    if !(finite(normal) && finite(point)) {
        return Err(SolidError::invalid_input(
            OP,
            "a face plane that is not finite",
        ));
    }
    Ok(Some(FacePlane { point, normal }))
}

fn lerp(a: Point3, b: Point3, t: f64) -> Point3 {
    a + Vec3::between(a, b) * t
}

/// A circular edge, shorter than a whole circle, between a planar face square to the circle's
/// axis (the edge lies on it) and a cylindrical face about that axis: the top edge of a bent
/// flange or a pipe's end, where it goes round a bend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideArc {
    /// The edge.
    pub edge: EdgeId,
    /// Its start and end points.
    pub ends: [Point3; 2],
    /// The point halfway along it, which tells which way round it goes.
    pub mid: Point3,
    /// The circle's centre.
    pub centre: Point3,
    /// The circle's unit axis.
    pub axis: Vec3,
    /// The circle's radius.
    pub radius: f64,
    /// The planar face beside the edge, with its plane.
    pub flat: (FaceId, FacePlane),
    /// The cylindrical face beside the edge.
    pub round: FaceId,
    /// Whether the cylindrical face's outward normal points away from the axis (the outside of a
    /// bend), not towards it (the inside).
    pub convex: bool,
}

/// The circular edges of `b` ([`SideArc`]), each with exactly two faces, neither on both sides of
/// it: a planar face square to the circle's axis and a cylinder about that axis, of the circle's
/// radius within `tol`. Any other edge is passed over, and so is a circle or a cylinder the kernel
/// holds as a spline.
///
/// # Errors
/// Those of reading the body's topology, and of the arc, planarity, normal and evaluation
/// queries.
pub fn side_arcs(k: &Kernel, b: &mut Brep, tol: f64) -> Result<Vec<SideArc>> {
    let mut out = Vec::new();
    if !(tol.is_finite() && tol > 0.0) {
        return Ok(out);
    }
    let parallel = det::cos(ANG_TOL_RAD);
    for e in get_edges(b)? {
        // The edge's evaluation copy, which carries the edge's tolerance (the edge's own curve has
        // none recorded: SmEdge::GetTolerance unported for a bare curve). Only a circle the kernel
        // holds as one is an arc here: a spline is not taken for one from samples of it, which
        // bound nothing between them.
        let Some(ev) = edge::evaluation_curve(b, e)? else {
            continue;
        };
        let arc = match ev.kind() {
            CurveKind::Ellipse(circle) if circle.is_circle() => circle.is_arc(k, 9, tol)?,
            _ => None,
        };
        let Some((frame, radius, _, _)) = arc else {
            continue;
        };
        let (centre, axis) = (frame.origin(), frame.z_axis());
        if !(radius.is_finite() && radius > tol) {
            continue;
        }
        let vertices = edge::vertices(b, e, None)?;
        let &[Some(v0), Some(v1)] = vertices.as_slice() else {
            continue;
        };
        // A whole circle has one vertex at both ends: no run with two ends. An arc that nearly
        // closes has two, however close, and is kept.
        if v0 == v1 {
            continue;
        }
        let ends = [vertex::point(b, v0)?, vertex::point(b, v1)?];
        let span = edge::interval(b, e)?;
        let Some(&mid) = ev.evaluate(k, span.mid(), 0, true, false)?.first() else {
            continue;
        };
        let mut faces = Vec::new();
        let mut uses = Vec::new();
        let mut seam = false;
        for u in edge::edgeuses(b, e, None, None)? {
            let Some(f) = eu::face(b, u)? else {
                continue;
            };
            let fu = eu::faceuse(b, u)?;
            seam |= uses.contains(&(f, fu));
            uses.push((f, fu));
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
        let &[f0, f1] = faces.as_slice() else {
            continue;
        };
        if seam {
            continue;
        }
        let (flat, round) = match (plane_of(k, b, f0)?, plane_of(k, b, f1)?) {
            (Some(p), None) => ((f0, p), f1),
            (None, Some(p)) => ((f1, p), f0),
            _ => continue,
        };
        if flat.1.normal.dot(axis).abs() < parallel {
            continue;
        }
        let Some(surface) = face::surface(b, round)? else {
            continue;
        };
        let Some(AnalyticSupport::Cylinder {
            placement,
            radius: r,
        }) = AnalyticSupport::of(surface)
        else {
            continue;
        };
        if placement.z_axis().dot(axis).abs() < parallel
            || off_axis(placement.origin(), centre, axis) > tol
            || (r - radius).abs() > tol
        {
            continue;
        }
        let Some(fu) = outer_faceuse(b, round)? else {
            continue;
        };
        let normal = face_normal_at_edge(k, b, e, round, fu)?.normal.value;
        let Ok(outward) = radial(centre, axis, mid).unitize() else {
            continue;
        };
        out.push(SideArc {
            edge: e,
            ends,
            mid,
            centre,
            axis,
            radius,
            flat,
            round,
            convex: normal.dot(outward) > 0.0,
        });
    }
    Ok(out)
}

/// A circular edge of each body side by side ([`flush_arcs`]): on one circle's axis, their flat
/// faces flush and their cylinders facing across the gap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlushArcs {
    /// The first body's edge, then the second's.
    pub edges: [EdgeId; 2],
    /// The flush faces beside them, the first body's first.
    pub flush: [FaceId; 2],
    /// The stretch the arcs share, its ends on the first body's edge, from its start round
    /// `axis` by the right-hand rule to its end.
    pub run: [Point3; 2],
    /// The first body's circle's centre.
    pub centre: Point3,
    /// The unit axis the run turns about, from `run[0]` to `run[1]` by the right-hand rule.
    pub axis: Vec3,
    /// The first body's circle's radius.
    pub radius: f64,
    /// The angle the run turns through, radians, more than 0 and less than a whole turn.
    pub sweep: f64,
    /// The gap across the facing cylinders, the same at both ends; negative where the bodies
    /// overlap.
    pub gap: [f64; 2],
    /// The unit direction off the run into the open space over the joint: the first body's flush
    /// face's outward normal.
    pub air: Vec3,
}

/// Circular edges of two bodies (each from [`side_arcs`]) side by side within `reach`: on one
/// axis (parallel within [`ANG_TOL_RAD`], centres within `tol` of it), their flat faces flush
/// (parallel, pointing the same way, the second's whole circle within `tol` of the first's plane),
/// and their cylinders facing each other (the outside of one bend towards the inside of the other)
/// no farther apart than `reach` anywhere round.
/// Each stretch of angle the two arcs share is its own entry; a stretch no longer than `tol` is
/// none.
#[must_use]
pub fn flush_arcs(a: &[SideArc], b: &[SideArc], reach: f64, tol: f64) -> Vec<FlushArcs> {
    let mut out = Vec::new();
    if !(reach.is_finite() && reach >= 0.0 && tol.is_finite() && tol > 0.0) {
        return out;
    }
    let parallel = det::cos(ANG_TOL_RAD);
    for sa in a {
        let na = sa.flat.1.normal;
        for sb in b {
            let off = off_axis(sb.centre, sa.centre, sa.axis);
            // The sine of the angle between the axes.
            let tilt = sb.axis.cross(sa.axis).length();
            // Off the first flat face, a point of the second circle is its centre's height and at
            // most its radius times the sine of the angle between that face's normal and the
            // circle's axis more: bounded so over the whole circle, the stretch shared included.
            let height = sa.flat.1.height(sb.centre).abs() + sb.radius * na.cross(sb.axis).length();
            if sb.flat.1.normal.dot(na) < parallel
                || sb.axis.dot(sa.axis).abs() < parallel
                || off > tol
                || height > tol
            {
                continue;
            }
            // The outside of one bend faces the inside of the other.
            let gap = match (sa.convex, sb.convex) {
                (true, false) => sb.radius - sa.radius,
                (false, true) => sa.radius - sb.radius,
                _ => continue,
            };
            // A point of the second circle lies off the first circle's axis by its radius, give or
            // take the centre's offset and its radius times the squared sine of the tilt: the gap
            // anywhere round is within that of the radii's difference.
            if gap.abs() + off + sb.radius * tilt * tilt > reach {
                continue;
            }
            let Some(frame) = ArcFrame::new(sa) else {
                continue;
            };
            let (Some(ia), Some(ib)) = (frame.interval(sa), frame.interval(sb)) else {
                continue;
            };
            for shift in [-std::f64::consts::TAU, 0.0, std::f64::consts::TAU] {
                let lo = ia[0].max(ib[0] + shift);
                let hi = ia[1].min(ib[1] + shift);
                if (hi - lo) * sa.radius <= tol {
                    continue;
                }
                out.push(FlushArcs {
                    edges: [sa.edge, sb.edge],
                    flush: [sa.flat.0, sb.flat.0],
                    run: [frame.at(lo), frame.at(hi)],
                    centre: sa.centre,
                    axis: sa.axis,
                    radius: sa.radius,
                    sweep: hi - lo,
                    gap: [gap, gap],
                    air: na,
                });
            }
        }
    }
    out
}

/// Angles about a [`SideArc`]'s circle: 0 at its start, increasing round `u × w`.
struct ArcFrame {
    centre: Point3,
    radius: f64,
    u: Vec3,
    w: Vec3,
}

impl ArcFrame {
    fn new(s: &SideArc) -> Option<Self> {
        let u = radial(s.centre, s.axis, s.ends[0]).unitize().ok()?;
        let w = s.axis.cross(u).unitize().ok()?;
        Some(Self {
            centre: s.centre,
            radius: s.radius,
            u,
            w,
        })
    }

    /// `p`'s angle in [0, 2π).
    fn angle(&self, p: Point3) -> f64 {
        let r = Vec3::between(self.centre, p);
        let t = det::atan2(r.dot(self.w), r.dot(self.u));
        if t < 0.0 {
            t + std::f64::consts::TAU
        } else {
            t
        }
    }

    /// The angles `s` covers, `[lo, hi]` with `lo` in [0, 2π) and `hi` above it by less than a
    /// whole turn, read the way round its middle point lies.
    fn interval(&self, s: &SideArc) -> Option<[f64; 2]> {
        let (t0, t1, tm) = (
            self.angle(s.ends[0]),
            self.angle(s.ends[1]),
            self.angle(s.mid),
        );
        // Going up from t0, the middle comes before the end: t0 to t1; else the arc runs the other
        // way, so it covers t1 up to t0.
        let up = |from: f64, to: f64| {
            let d = to - from;
            if d < 0.0 {
                d + std::f64::consts::TAU
            } else {
                d
            }
        };
        let (lo, len) = if up(t0, tm) < up(t0, t1) {
            (t0, up(t0, t1))
        } else {
            (t1, up(t1, t0))
        };
        (len > 0.0 && len < std::f64::consts::TAU).then_some([lo, lo + len])
    }

    fn at(&self, t: f64) -> Point3 {
        self.centre + (self.u * det::cos(t) + self.w * det::sin(t)) * self.radius
    }
}

/// `p`'s distance from the line through `centre` along unit `axis`.
fn off_axis(p: Point3, centre: Point3, axis: Vec3) -> f64 {
    radial(centre, axis, p).length()
}

/// The part of `p - centre` square to unit `axis`.
fn radial(centre: Point3, axis: Vec3, p: Point3) -> Vec3 {
    let r = Vec3::between(centre, p);
    r - axis * r.dot(axis)
}
