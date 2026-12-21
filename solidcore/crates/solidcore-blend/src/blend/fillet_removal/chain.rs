//! Remove a chain of four-sided rounds as one local edit. The selected neighbours
//! identify the ends of each section even when all four of its edges are tangent.

use std::collections::{BTreeMap, BTreeSet};

use super::chain_edit::{remove_chain, Junction, Section};
use super::{
    bspline_part_with_nurb, defect, delete_fillet_face, edge_curve, editing_disabled, face_surface,
    null, own, refused, stopped,
};
use crate::blend::fillet_exact::{
    circle_spine_station, classify_blend_spine, BlendQuadric, BlendSpine, ExactBlend, QuadricKind,
};
use crate::curve::curve::Curve;
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::curve::line::Line;
use crate::error::blend::{BlendFailure, RemovalRefusal as R, RemovalStop};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::context::Context;
use crate::geom::extent1d::Extent1d;
use crate::geom::geom_utility::p2::{intersect_two_planes, PlanesIntersection};
use crate::geom::global_solver::SolverOperation;
use crate::geom::object::ObjectRef;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::implicit::{curve_lies_on, curve_off_bound, AnalyticSupport};
use crate::topology::brep::p3::with_kernel_callbacks;
use crate::topology::brep::p9::make_vertex_split_edge;
use crate::topology::brep::validation;
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId, VertexId};

/// Delete the selected round sections together and join their surviving supports along
/// the sharp edges. The selection is taken one group at a time, a group being the faces
/// joined to each other by shared edges (two separate rounds are two groups). A group of one
/// face uses the ordinary straight or ring removal; a larger group must form one open or
/// closed chain. A refusal of any group restores the original B-rep.
///
/// # Errors
///
/// Returns an error for an empty or repeated selection, a non-manifold or incomplete
/// chain, or when the sharp edges or the side edges cannot be continued on their supports.
pub fn delete_fillet_faces(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    tol_3d: Option<f64>,
) -> Result<()> {
    if faces.is_empty() {
        return Err(null("no fillet faces selected"));
    }
    if !b.editing_enabled() {
        return Err(editing_disabled());
    }
    let selected: BTreeSet<_> = faces.iter().copied().collect();
    if selected.len() != faces.len() {
        return Err(null("a fillet face was selected more than once"));
    }
    let tol = match tol_3d {
        Some(t) => t,
        None => selected.iter().try_fold(0_f64, |t, &id| -> Result<f64> {
            let face_tol = face::p2::tolerance(b, id)?;
            if !face_tol.is_finite() || face_tol < 0.0 {
                return Err(null("invalid fillet removal tolerance"));
            }
            Ok(t.max(face_tol))
        })?,
    };
    if !tol.is_finite() || tol <= 0.0 {
        return Err(null("invalid fillet removal tolerance"));
    }
    let edit = |k: &mut Kernel| {
        b.with_rollback_untouched(
            |b| {
                for group in joined_groups(b, &selected)? {
                    delete_group(k, b, &group, tol)?;
                }
                Ok(())
            },
            Result::is_ok,
        )
    };
    Context::with_committed_notifications(k, edit)
}

/// The selected faces in groups joined by shared edges, each group in face order and the
/// groups in the order of their first faces. Removing one group leaves the faces of the
/// others as they are (only their neighbours change), so the groups are read up front.
fn joined_groups(b: &Brep, selected: &BTreeSet<FaceId>) -> Result<Vec<BTreeSet<FaceId>>> {
    let mut groups = Vec::new();
    let mut placed = BTreeSet::new();
    for &start in selected {
        if placed.contains(&start) {
            continue;
        }
        let mut group = BTreeSet::new();
        let mut visit = vec![start];
        while let Some(f) = visit.pop() {
            if !group.insert(f) {
                continue;
            }
            for e in face::p4::edges(b, f, None, false, None)? {
                visit.extend(
                    edge::faces(b, e, None)?
                        .into_iter()
                        .filter(|g| selected.contains(g) && !group.contains(g)),
                );
            }
        }
        placed.extend(group.iter().copied());
        groups.push(group);
    }
    Ok(groups)
}

/// Delete one group of joined round sections: a face alone by the ordinary removal, more
/// than one as a chain.
fn delete_group(k: &mut Kernel, b: &mut Brep, group: &BTreeSet<FaceId>, tol: f64) -> Result<()> {
    let Some(&first) = group.first() else {
        return Err(defect("a group holds the face it was started from"));
    };
    if let Some((sections, junctions)) = lens_plan(k, b, group, tol)? {
        return remove_checked(k, b, &sections, &junctions, tol);
    }
    // A lone round goes to the ordinary removal, unless it has five edges and reads as a
    // round with a split end (read on a copy, so any other face reaches the ordinary removal
    // exactly as it was).
    if group.len() == 1 {
        let five = face::p4::edges(b, first, None, false, None)?.len() == 5;
        let split = five && {
            let mut scratch = b.clone_standing_for_self()?;
            Band::read(k, &mut scratch, first, group).is_ok()
        };
        if !split {
            return delete_fillet_face(k, b, first, Some(tol));
        }
    }
    let mut bands = BTreeMap::new();
    for &id in group {
        bands.insert(id, Band::read(k, b, id, group)?);
    }
    check_connected(first, &bands)?;
    let mut sections = Vec::new();
    let mut junctions = BTreeMap::new();
    let mut loose = Vec::new();
    for (&id, band) in &bands {
        sections.extend(band.plan(k, b, id, tol, &mut junctions, &mut loose)?);
    }
    let junctions: Vec<_> = junctions.into_values().chain(loose).collect();
    remove_checked(k, b, &sections, &junctions, tol)
}

/// [`remove_chain`], checked against the B-rep as it stood before.
fn remove_checked(
    k: &mut Kernel,
    b: &mut Brep,
    sections: &[Section],
    junctions: &[Junction],
    tol: f64,
) -> Result<()> {
    let input = validation::standing(k, &mut b.clone_standing_for_self()?)?;
    remove_chain(k, b, sections, junctions, tol)?;
    b.refresh_cached_topology();
    let found = validation::standing(k, &mut b.clone_standing_for_self()?)?;
    validate_chain(&input, &found)
}

/// Most steps of the alternating projection that finds a point where two supports meet.
const MEET_STEPS: usize = 200;

/// The least sine of the angle between two supports' normals where a lens's supports meet
/// between its rails (2 degrees, the removal's tangency): below it they lie on each other.
const CROSSING_SINE: f64 = 0.034_899_496_702_500_97;

/// `x` moved onto the quadric `q` along its normal: a plane, a sphere or a cylinder.
/// `None` for another kind, or for a point on a sphere's centre or a cylinder's axis.
fn onto(q: &BlendQuadric, x: Point3) -> Option<Point3> {
    match q.kind {
        QuadricKind::Plane | QuadricKind::Sphere | QuadricKind::Cylinder => q.foot(x),
        _ => None,
    }
}

/// The sharp edge of a lens ([`lens_plan`]): an arc of the plane section of a cylinder, about
/// `centre`, `rx` along `x` and `ry` along `y`, from the angle `start` (degrees) through `sweep`
/// more. A place on it is its angle past `start`, `0` to `sweep`.
struct Conic {
    centre: Point3,
    x: Vec3,
    y: Vec3,
    rx: f64,
    ry: f64,
    start: f64,
    sweep: f64,
}

impl Conic {
    /// The plane section of the cylinder `cyl` through `pa`, `q` and `pz` (all on it), as the
    /// arc from `pa` through `q` to `pz`. `None` where the plane runs along the axis or the
    /// points do not span it.
    fn through(cyl: &BlendQuadric, pa: Point3, q: Point3, pz: Point3) -> Option<Self> {
        let n = (pz - pa).cross(q - pa).unitize().ok()?;
        let tilt = cyl.dir.dot(n);
        if tilt.abs() <= EFF_ZERO {
            return None;
        }
        let centre = cyl.point + cyl.dir * ((pa - cyl.point).dot(n) / tilt);
        // The minor axis lies square to the axis and the plane, the cylinder's radius long; the
        // major axis is square to it in the plane, longer by the tilt.
        let (x, rx, ry) = match cyl.dir.cross(n).unitize() {
            Ok(minor) => (minor, cyl.radius, cyl.radius / tilt.abs()),
            // The plane square to the axis: a circle.
            Err(_) => ((pa - centre).unitize().ok()?, cyl.radius, cyl.radius),
        };
        let mut conic = Self {
            centre,
            x,
            y: n.cross(x),
            rx,
            ry,
            start: 0.0,
            sweep: 0.0,
        };
        // From `pa`, through `q`, to `pz`.
        conic.start = conic.angle(pa);
        if conic.along(q) > conic.along(pz) {
            conic.y = -conic.y;
            conic.start = conic.angle(pa);
        }
        conic.sweep = conic.along(pz);
        (conic.sweep > EFF_ZERO).then_some(conic)
    }

    /// The angle of `p` about the centre, in degrees.
    fn angle(&self, p: Point3) -> f64 {
        let w = p - self.centre;
        det::atan2(w.dot(self.y) / self.ry, w.dot(self.x) / self.rx).to_degrees()
    }

    /// How far past `start` the angle of `p` is, `0` to `360` degrees.
    fn along(&self, p: Point3) -> f64 {
        (self.angle(p) - self.start).rem_euclid(360.0)
    }

    /// The point `t` degrees past `start`.
    fn point(&self, t: f64) -> Point3 {
        let (s, c) = det::sin_cos((self.start + t).to_radians());
        self.centre + self.x * (self.rx * c) + self.y * (self.ry * s)
    }

    /// Where the arc crosses the plane through `o` square to `m`, strictly between its ends:
    /// the crossing nearest `near`. `None` where it does not cross there.
    fn crossing(&self, o: Point3, m: Vec3, near: Point3) -> Option<f64> {
        let (a, b) = (self.rx * self.x.dot(m), self.ry * self.y.dot(m));
        let c = (self.centre - o).dot(m);
        let r = det::hypot(a, b);
        if r <= EFF_ZERO {
            return None;
        }
        let ratio = -c / r;
        if ratio.abs() > 1.0 + EFF_ZERO {
            return None;
        }
        let (phi, half) = (det::atan2(b, a), det::acos(ratio.clamp(-1.0, 1.0)));
        let inside = EFF_ZERO * (1.0 + self.sweep);
        [phi + half, phi - half]
            .into_iter()
            .map(|angle| (angle.to_degrees() - self.start).rem_euclid(360.0))
            .filter(|t| *t > inside && *t < self.sweep - inside)
            .min_by(|s, t| {
                self.point(*s)
                    .distance(near)
                    .total_cmp(&self.point(*t).distance(near))
            })
    }

    /// The piece of the arc from `from` to `to` degrees past `start`, running that way.
    fn piece(&self, k: &Kernel, from: f64, to: f64) -> Result<Curve> {
        let options = EllipseOptions {
            dim: 3,
            nurb: None,
            inside_out: false,
        };
        // Made running forwards, from an angle in [0, 360), and turned round by the ellipse's
        // own reversal where it is to run backwards.
        let (lo, hi) = if from < to { (from, to) } else { (to, from) };
        let first = (self.start + lo).rem_euclid(360.0);
        let span = Extent1d::from_min_max(first, first + (hi - lo));
        let mut curve = Curve::from(Ellipse::new(
            k,
            self.centre,
            self.x,
            self.y,
            span,
            self.rx,
            self.ry,
            &options,
        )?);
        if from > to {
            let ivl = curve.natural_interval();
            curve.reverse_parameterization(k, &ivl)?;
        }
        Ok(curve)
    }
}

/// Where the arc `conic` crosses the cross edge `e` (from `v0` to `v1`) a lens's sections share:
/// in the plane the edge lies in (a rolling ball's arc), or, for a straight edge, the plane
/// through it and a side edge at its end that the removal runs on to the sharp corner. `None`
/// where no such plane is found or the arc does not cross it between its ends.
fn cross_along(
    k: &Kernel,
    b: &Brep,
    conic: &Conic,
    e: EdgeId,
    [v0, v1]: [VertexId; 2],
    strip: &BTreeSet<EdgeId>,
) -> Result<Option<f64>> {
    let (p0, p1) = (vertex::point(b, v0)?, vertex::point(b, v1)?);
    let mid = edge_curve(b, e)?.evaluate_point(k, edge::interval(b, e)?.mid())?;
    let mut normal = (p1 - p0).cross(mid - p0).unitize().ok();
    if normal.is_none() {
        'ends: for v in [v0, v1] {
            for side in vertex::edges(b, v, None)? {
                if strip.contains(&side) {
                    continue;
                }
                let Ok([a, z]) = endpoints(b, side) else {
                    continue;
                };
                let far = vertex::point(b, if a == v { z } else { a })?;
                if let Ok(n) = (p1 - p0).cross(far - p0).unitize() {
                    normal = Some(n);
                    break 'ends;
                }
            }
        }
    }
    Ok(normal.and_then(|m| conic.crossing(p0, m, mid)))
}

/// Not upstream: a round or chamfer that narrows to nothing at both ends, such as the one along
/// half a mitre's ellipse between two tubes, which ends where the tubes are tangent. It is one
/// face whose two edges (the rails) share both their vertices, or a strip of faces, each with
/// one rail on each of the same two supports, sharing a cross edge with the next (a tube's
/// seam splits the round there), its end faces' rails meeting at a tip. The supports, two
/// quadrics of which one is a cylinder, meet from tip to tip along a plane section of the
/// cylinder: the sharp edge, exact and proved to lie on both supports, cut where it crosses
/// each cross edge's plane. Each face is planned as a strip section, the tips staying where
/// they are and each cross edge closing to its point on the sharp edge, the side edges there
/// run on to it. `None` where the group is not such a lens, its supports are of other kinds,
/// or they do not meet along such a conic.
fn lens_plan(
    k: &Kernel,
    b: &Brep,
    group: &BTreeSet<FaceId>,
    tol: f64,
) -> Result<Option<(Vec<Section>, Vec<Junction>)>> {
    // Each face's rails, with the supports across them, and the edges it shares with the group.
    let mut faces = Vec::new();
    let mut strip = BTreeSet::new();
    for &f in group {
        let (mut rails, mut cross) = (Vec::new(), Vec::new());
        for e in face::p4::edges(b, f, None, false, None)? {
            let Ok(other) = neighbour(b, e, f) else {
                return Ok(None);
            };
            if group.contains(&other) {
                cross.push(e);
            } else {
                rails.push((e, other));
            }
            strip.insert(e);
        }
        faces.push((f, rails, cross));
    }
    let Some((_, first, _)) = faces.first() else {
        return Ok(None);
    };
    let [(_, s0), (_, s1)] = *first.as_slice() else {
        return Ok(None);
    };
    if s0 == s1 {
        return Ok(None);
    }
    // Each face's rails, the one on `s0` first, with their ends; the tips where two rails of
    // one face meet.
    let mut tips: Vec<VertexId> = Vec::new();
    let mut planned = Vec::new();
    for (f, rails, cross) in &faces {
        let [(ea, fa), (eb, fb)] = *rails.as_slice() else {
            return Ok(None);
        };
        let [r0, r1] = if (fa, fb) == (s0, s1) {
            [ea, eb]
        } else if (fa, fb) == (s1, s0) {
            [eb, ea]
        } else {
            return Ok(None);
        };
        if r0 == r1 {
            return Ok(None);
        }
        let (Ok(e0), Ok(e1)) = (endpoints(b, r0), endpoints(b, r1)) else {
            return Ok(None);
        };
        let shared: Vec<VertexId> = e0.iter().copied().filter(|v| e1.contains(v)).collect();
        if shared.len() + cross.len() != 2 {
            return Ok(None);
        }
        for v in shared {
            if !tips.contains(&v) {
                tips.push(v);
            }
        }
        planned.push((*f, [r0, r1], [e0, e1], cross.clone()));
    }
    let [ta, tz] = *tips.as_slice() else {
        return Ok(None);
    };
    let surfaces = [face_surface(b, s0)?, face_surface(b, s1)?];
    let quadric = |s: &crate::surface::surface::Surface| {
        BlendQuadric::from_surface(k, s, s.natural_uv_domain_with_nurb(k)?.mid(), tol)
    };
    // a support off its quadric is no lens's; a stop asked for is passed on
    let (q0, q1) = match (quadric(surfaces[0]), quadric(surfaces[1])) {
        (Ok(q0), Ok(q1)) => (q0, q1),
        (Err(e), _) | (_, Err(e)) if e.is_cancelled() => return Err(e),
        _ => return Ok(None),
    };
    let Some(cyl) = [q0, q1]
        .into_iter()
        .find(|q| q.kind == QuadricKind::Cylinder)
    else {
        return Ok(None);
    };
    // Where the supports meet between the first face's rails: from halfway between the rails'
    // middles, moved onto each support in turn until it stays put.
    let Some((_, [m0, m1], _, _)) = planned.first() else {
        return Ok(None);
    };
    let middle = |e: EdgeId| -> Result<Point3> {
        edge_curve(b, e)?.evaluate_point(k, edge::interval(b, e)?.mid())
    };
    let mut q = (middle(*m0)? + middle(*m1)?) * 0.5;
    for _ in 0..MEET_STEPS {
        let Some(next) = onto(&q0, q).and_then(|on0| onto(&q1, on0)) else {
            return Ok(None);
        };
        let moved = next.distance(q);
        q = next;
        if moved <= tol * 1e-3 {
            break;
        }
    }
    let on_both = |p: Point3| {
        [q0, q1]
            .iter()
            .all(|s| onto(s, p).is_some_and(|f| f.distance(p) <= tol))
    };
    let (pa, pz) = (vertex::point(b, ta)?, vertex::point(b, tz)?);
    if !(on_both(q) && on_both(pa) && on_both(pz)) {
        return Ok(None);
    }
    // The supports cross there, not two pieces of one surface lying on each other.
    let normal = |s: &BlendQuadric| match s.kind {
        QuadricKind::Plane => Some(s.dir),
        QuadricKind::Sphere => (q - s.point).unitize().ok(),
        QuadricKind::Cylinder => (q - s.point - s.dir * (q - s.point).dot(s.dir))
            .unitize()
            .ok(),
        _ => None,
    };
    let (Some(n0), Some(n1)) = (normal(&q0), normal(&q1)) else {
        return Ok(None);
    };
    if n0.cross(n1).length() <= CROSSING_SINE {
        return Ok(None);
    }
    let Some(conic) = Conic::through(&cyl, pa, q, pz) else {
        return Ok(None);
    };
    if conic.point(0.0).distance(pa) > tol || conic.point(conic.sweep).distance(pz) > tol {
        return Err(defect("a lens's sharp edge runs from tip to tip"));
    }
    // Each cross edge closes to where the sharp edge crosses it.
    let mut junctions: BTreeMap<EdgeId, (Junction, f64)> = BTreeMap::new();
    for (_, _, _, cross) in &planned {
        for &e in cross {
            if junctions.contains_key(&e) {
                continue;
            }
            let Ok(vertices) = endpoints(b, e) else {
                return Ok(None);
            };
            let Some(t) = cross_along(k, b, &conic, e, vertices, &strip)? else {
                return Ok(None);
            };
            let point = conic.point(t);
            junctions.insert(
                e,
                (
                    Junction {
                        cross_edge: Some(e),
                        vertices,
                        point,
                    },
                    t,
                ),
            );
        }
    }
    // A rail's end: a tip, or a vertex of a cross edge of its face, as its place on the arc.
    let along = |v: VertexId, cross: &[EdgeId]| -> Option<f64> {
        if v == ta {
            return Some(0.0);
        }
        if v == tz {
            return Some(conic.sweep);
        }
        cross
            .iter()
            .filter_map(|e| junctions.get(e))
            .find(|(j, _)| j.vertices.contains(&v))
            .map(|(_, t)| *t)
    };
    let Some(supports) = surfaces
        .into_iter()
        .map(AnalyticSupport::of)
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let mut sections = Vec::new();
    for (face_id, [r0, r1], [e0, e1], cross) in &planned {
        let [start0, end0] = *e0;
        let [start1, _] = *e1;
        let (Some(from), Some(to), Some(other)) = (
            along(start0, cross),
            along(end0, cross),
            along(start1, cross),
        ) else {
            return Ok(None);
        };
        if (from - to).abs() <= EFF_ZERO {
            return Ok(None);
        }
        let sharp = conic.piece(k, from, to)?;
        let ivl = sharp.natural_interval();
        if sharp
            .evaluate_point(k, ivl.min())?
            .distance(conic.point(from))
            > tol
            || sharp
                .evaluate_point(k, ivl.max())?
                .distance(conic.point(to))
                > tol
        {
            return Err(defect(
                "a lens's sharp edge piece ends where its section was cut",
            ));
        }
        // Proved to lie on both supports along its whole length, as a chain's sharp edge is.
        let net = own(
            bspline_part_with_nurb(&sharp)?,
            "an ellipse just made has a B-spline part",
        )?;
        for support in &supports {
            if !curve_lies_on(&net, &support.implicit())? {
                return Ok(None);
            }
        }
        let (t0, t1) = (edge::tolerance(b, *r0)?, edge::tolerance(b, *r1)?);
        if ![t0, t1].iter().all(|t| t.is_finite() && *t >= 0.0) {
            return Err(refused(R::RailTrimOutsideTolerance));
        }
        sections.push(Section {
            face: *face_id,
            rails: [*r0, *r1],
            rail_tolerance: t0.min(t1),
            sharp,
            // The second rail starts at the same end of the section as the first.
            rail_orientation: if (other - from).abs() < (other - to).abs() {
                OrientType::Same
            } else {
                OrientType::Opposite
            },
        });
    }
    let junctions = junctions.into_values().map(|(j, _)| j).collect();
    Ok(Some((sections, junctions)))
}

fn validate_chain(input: &validation::Standing, found: &validation::Standing) -> Result<()> {
    let why = if let Some(check) = found.check.first_new_failure_name(&input.check) {
        check
    } else if found.check.assert_valid.is_none() {
        "the edited body's geometry could not be checked"
    } else if input.manifold && !found.manifold {
        "the chain edit made a manifold solid non-manifold"
    } else {
        return Ok(());
    };
    Err(SolidError::blend(
        "blend::fillet_removal::validate_chain",
        BlendFailure::Defect { why },
    ))
}

fn neighbour(b: &Brep, edge_id: EdgeId, face_id: FaceId) -> Result<FaceId> {
    let faces = edge::faces(b, edge_id, None)?;
    match *faces.as_slice() {
        [a, other] if a == face_id && a != other => Ok(other),
        [other, a] if a == face_id && a != other => Ok(other),
        _ => Err(refused(R::EdgeNotBetweenTwoFaces)),
    }
}

fn endpoints(b: &Brep, edge_id: EdgeId) -> Result<[VertexId; 2]> {
    match edge::start_end_vertices(b, edge_id)? {
        (Some(a), Some(z)) if a != z => Ok([a, z]),
        _ => Err(refused(R::EdgeWithoutTwoVertices)),
    }
}

/// One end of a round split between two faces: its two edges in loop order (the first
/// beside the first rail), and the faces across them.
struct Split {
    edges: [EdgeId; 2],
    faces: [FaceId; 2],
}

struct Band {
    rails: [EdgeId; 2],
    supports: [FaceId; 2],
    ends: [EdgeId; 2],
    adjacent: [Option<FaceId>; 2],
    end_faces: [FaceId; 2],
    /// The second end, when two faces share it: then `ends[1]` and `end_faces[1]` are its
    /// first edge and face, and `adjacent[1]` is `None`.
    split: Option<Split>,
}

impl Band {
    fn read(k: &Kernel, b: &mut Brep, id: FaceId, selected: &BTreeSet<FaceId>) -> Result<Self> {
        let edges = face::p4::edges(b, id, None, false, None)?;
        let mut around = Vec::with_capacity(4);
        for eid in edges {
            around.push((eid, neighbour(b, eid, id)?));
        }
        if around.len() == 5 {
            return Self::read_split(k, b, &around, selected);
        }
        let [first, second, third, fourth]: [(_, _); 4] =
            around.try_into().map_err(|_| refused(R::NotFourEdges))?;
        // The two ends are opposite. Either one can be the selected join of an open strip.
        let [(end0, next0), (rail0, support0), (end1, next1), (rail1, support1)] =
            if selected.contains(&first.1) || selected.contains(&third.1) {
                [first, second, third, fourth]
            } else if selected.contains(&second.1) || selected.contains(&fourth.1) {
                [second, third, fourth, first]
            } else {
                return Err(refused(R::NotOneTangentChain));
            };
        let supports = [support0, support1];
        if supports[0] == supports[1] || supports.iter().any(|f| selected.contains(f)) {
            return Err(refused(R::RailsNotBetweenTwoFaces));
        }
        let rails = [rail0, rail1];
        for &rail in &rails {
            if !edge::is_tangent_edge(k, b, rail, 2.0, false)? {
                return Err(refused(R::OppositeEdgeNotTangent));
            }
        }
        let ends = [end0, end1];
        let end_faces = [next0, next1];
        let adjacent = end_faces.map(|f| selected.contains(&f).then_some(f));
        for (&end, next) in ends.iter().zip(adjacent) {
            if edge::is_tangent_edge(k, b, end, 2.0, false)? != next.is_some() {
                return Err(refused(R::AdjacentEdgesTangent));
            }
        }
        Ok(Self {
            rails,
            supports,
            ends,
            adjacent,
            end_faces,
            split: None,
        })
    }

    /// A round with five edges: an end (or the join to the next section of the chain), a
    /// rail, two edges across which two faces close the other end, and a rail. Exactly one
    /// turn of the loop must read so.
    fn read_split(
        k: &Kernel,
        b: &mut Brep,
        around: &[(EdgeId, FaceId)],
        selected: &BTreeSet<FaceId>,
    ) -> Result<Self> {
        let five: [(EdgeId, FaceId); 5] =
            around.try_into().map_err(|_| refused(R::NotFourEdges))?;
        let mut edges = five.map(|(eid, f)| (eid, f, false));
        for (eid, _, tangent) in &mut edges {
            *tangent = edge::is_tangent_edge(k, b, *eid, 2.0, false)?;
        }
        let mut found = None;
        for turn in 0..edges.len() {
            let mut turned = edges;
            turned.rotate_left(turn);
            let [first, second, third, fourth, fifth] = turned;
            let (end, next, end_tangent) = first;
            let (rail0, support0, tangent0) = second;
            let (cut0, face0, tangent_cut0) = third;
            let (cut1, face1, tangent_cut1) = fourth;
            let (rail1, support1, tangent1) = fifth;
            let joined = selected.contains(&next);
            let fits = tangent0
                && tangent1
                && !tangent_cut0
                && !tangent_cut1
                && end_tangent == joined
                && support0 != support1
                && face0 != face1
                && [support0, support1, face0, face1]
                    .iter()
                    .all(|f| !selected.contains(f));
            if !fits {
                continue;
            }
            if found.is_some() {
                return Err(refused(R::NotFourEdges));
            }
            found = Some(Self {
                rails: [rail0, rail1],
                supports: [support0, support1],
                ends: [end, cut0],
                adjacent: [joined.then_some(next), None],
                end_faces: [next, face0],
                split: Some(Split {
                    edges: [cut0, cut1],
                    faces: [face0, face1],
                }),
            });
        }
        found.ok_or_else(|| refused(R::NotFourEdges))
    }

    fn plan(
        &self,
        k: &mut Kernel,
        b: &mut Brep,
        id: FaceId,
        tol: f64,
        junctions: &mut BTreeMap<EdgeId, Junction>,
        loose: &mut Vec<Junction>,
    ) -> Result<Vec<Section>> {
        match &self.split {
            Some(split) => self.plan_split(k, b, id, split, tol, junctions, loose),
            None => Ok(vec![self.plan_four(k, b, id, tol, junctions)?]),
        }
    }

    fn plan_four(
        &self,
        k: &Kernel,
        b: &Brep,
        id: FaceId,
        tol: f64,
        junctions: &mut BTreeMap<EdgeId, Junction>,
    ) -> Result<Section> {
        let mid = edge_mid(k, b, self.rails[0])?;
        let spine = support_spine(k, b, self.supports, mid, tol)?;
        let rail0 = endpoints(b, self.rails[0])?;
        let rail1 = endpoints(b, self.rails[1])?;
        let mut corners = [Point3::ZERO; 2];
        let mut orientation = OrientType::Unknown;
        for ((eid, next), end_face) in self.ends.into_iter().zip(self.adjacent).zip(self.end_faces)
        {
            let vertices = endpoints(b, eid)?;
            let (start0, sense) = rail_sense(rail0, rail1, vertices)?;
            if orientation != OrientType::Unknown && orientation != sense {
                return Err(refused(R::SeamDoesNotJoinRails));
            }
            orientation = sense;
            let point = end_corner(k, b, &spine, eid, next.is_some(), end_face, tol)?;
            let joint = join(junctions, eid, vertices, point, tol)?;
            let [from, to] = &mut corners;
            *(if start0 { from } else { to }) = joint;
        }
        sharp_section(
            k,
            b,
            id,
            self.rails,
            self.supports,
            &spine,
            mid,
            corners,
            orientation,
            tol,
        )
    }

    /// A round whose second end two faces close, A beside the first rail and B beside the
    /// second. The supports' sharp edge runs from the first end until it leaves through one
    /// of them, B say (the one it reaches first): there it meets the side edge B has on the
    /// second support. The first rail is split at that point; its upper part and the second
    /// rail are glued on the sharp edge, and its lower part and the edge to B on the first
    /// support's intersection with B, down to where the A|B edge runs on to the first
    /// support. The edge to A collapses there. The mirror case swaps the rails.
    #[allow(clippy::too_many_arguments)]
    fn plan_split(
        &self,
        k: &mut Kernel,
        b: &mut Brep,
        id: FaceId,
        split: &Split,
        tol: f64,
        junctions: &mut BTreeMap<EdgeId, Junction>,
        loose: &mut Vec<Junction>,
    ) -> Result<Vec<Section>> {
        let [rail0, rail1] = self.rails;
        let [support_a, support_b] = self.supports;
        let [cut_a, cut_b] = split.edges;
        let [face_a, face_b] = split.faces;
        let spine = support_spine(k, b, self.supports, edge_mid(k, b, rail0)?, tol)?;
        let far = end_corner(
            k,
            b,
            &spine,
            self.ends[0],
            self.adjacent[0].is_some(),
            self.end_faces[0],
            tol,
        )?;
        let foot_a = shared_vertex(b, rail0, cut_a)?;
        let knee = shared_vertex(b, cut_a, cut_b)?;
        let foot_b = shared_vertex(b, cut_b, rail1)?;
        let leaves = |b: &Brep, face, support, at| -> Result<Option<Point3>> {
            Ok(match cutter(k, b, face, support, at, tol)? {
                Some((origin, normal)) => {
                    sharp_corner(&spine, vertex::point(b, at)?, origin, normal).ok()
                }
                None => None,
            })
        };
        let through_b = leaves(b, face_b, support_b, foot_b)?;
        let through_a = leaves(b, face_a, support_a, foot_a)?;
        let leaves_by_b = match (through_a, through_b) {
            (Some(a), Some(z)) => z.distance(far) <= a.distance(far),
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (None, None) => return Err(refused(R::CornerNeedsFittedIntersection)),
        };
        // (point, rail cut, rail kept whole, its foot, the cut rail's foot, the second
        // rail, the face it borders, the cut rail's support, the collapsing edge, the face
        // across it)
        let (point, cut, whole, partner, low_end, second, other, cut_support, cap, cap_face) =
            if leaves_by_b {
                let p = through_b.ok_or_else(|| defect("the chosen exit was found"))?;
                (
                    p, rail0, rail1, foot_b, foot_a, cut_b, face_b, support_a, cut_a, face_a,
                )
            } else {
                let p = through_a.ok_or_else(|| defect("the chosen exit was found"))?;
                (
                    p, rail1, rail0, foot_a, foot_b, cut_a, face_a, support_b, cut_b, face_b,
                )
            };
        let mid = edge_mid(k, b, whole)?;
        let (low, high, kink) = split_rail(k, b, cut, point, low_end, tol)?;
        let upper = if cut == rail0 {
            [high, rail1]
        } else {
            [rail0, high]
        };
        let far_vertices = endpoints(b, self.ends[0])?;
        let far = join(junctions, self.ends[0], far_vertices, far, tol)?;
        let first = section_between(
            k,
            b,
            id,
            upper,
            self.supports,
            &spine,
            mid,
            [(far_vertices, far), ([kink, partner], point)],
            tol,
        )?;
        let mid2 = edge_mid(k, b, second)?;
        let supports2 = [cut_support, other];
        let spine2 = support_spine(k, b, supports2, mid2, tol)?;
        let corner = run_on_corner(k, b, &spine2, knee, split, cut_support, cap_face, tol)?;
        let cap_vertices = endpoints(b, cap)?;
        let corner = join(junctions, cap, cap_vertices, corner, tol)?;
        let lower = section_between(
            k,
            b,
            id,
            [low, second],
            supports2,
            &spine2,
            mid2,
            [([kink, partner], point), (cap_vertices, corner)],
            tol,
        )?;
        loose.push(Junction {
            cross_edge: None,
            vertices: [kink, partner],
            point,
        });
        Ok(vec![first, lower])
    }
}

/// The point halfway along `e`'s parameter range.
fn edge_mid(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Point3> {
    edge_curve(b, e)?.evaluate_point(k, edge::interval(b, e)?.mid())
}

/// The vertex the edges `a` and `z` share.
fn shared_vertex(b: &Brep, a: EdgeId, z: EdgeId) -> Result<VertexId> {
    let [a0, a1] = endpoints(b, a)?;
    let ends = endpoints(b, z)?;
    match (ends.contains(&a0), ends.contains(&a1)) {
        (true, false) => Ok(a0),
        (false, true) => Ok(a1),
        _ => Err(refused(R::SeamDoesNotJoinRails)),
    }
}

/// Record the junction at `eid` (or check it against the one a neighbouring section
/// recorded) and give its point.
fn join(
    junctions: &mut BTreeMap<EdgeId, Junction>,
    eid: EdgeId,
    vertices: [VertexId; 2],
    point: Point3,
    tol: f64,
) -> Result<Point3> {
    let joint = junctions.entry(eid).or_insert(Junction {
        cross_edge: Some(eid),
        vertices,
        point,
    });
    if joint.point.distance(point) > tol {
        return Err(refused(R::SeamsCrossApart));
    }
    Ok(joint.point)
}

/// Which end the rails start at: whether `vertices` (one end's) hold the first rail's start,
/// and whether the second rail runs the same way.
fn rail_sense(
    rail0: [VertexId; 2],
    rail1: [VertexId; 2],
    vertices: [VertexId; 2],
) -> Result<(bool, OrientType)> {
    let start0 = vertices.contains(&rail0[0]);
    let start1 = vertices.contains(&rail1[0]);
    if start0 == vertices.contains(&rail0[1]) || start1 == vertices.contains(&rail1[1]) {
        return Err(refused(R::SeamDoesNotJoinRails));
    }
    let sense = if start0 == start1 {
        OrientType::Same
    } else {
        OrientType::Opposite
    };
    Ok((start0, sense))
}

/// The supports' intersection near `near`: a line or a circle, classified as a blend spine
/// at zero offset.
fn support_spine(
    k: &Kernel,
    b: &Brep,
    supports: [FaceId; 2],
    near: Point3,
    tol: f64,
) -> Result<ExactBlend> {
    let [a, z] = supports;
    let surfaces = [face_surface(b, a)?, face_surface(b, z)?];
    // At zero offset the existing blend spine classifier intersects the support
    // surfaces themselves. The nearest meridian crossing picks the local branch.
    let quadric = |s: &crate::surface::surface::Surface| {
        BlendQuadric::from_surface(k, s, s.natural_uv_domain_with_nurb(k)?.mid(), tol)
    };
    let faces = [quadric(surfaces[0])?, quadric(surfaces[1])?];
    let mut spine = ExactBlend {
        faces,
        offsets: faces,
        ..ExactBlend::default()
    };
    if faces.iter().all(|q| q.kind == QuadricKind::Plane) {
        let [a, b] = faces;
        let PlanesIntersection::Line { point, direction } =
            intersect_two_planes(a.point, a.dir, b.point, b.dir)?
        else {
            return Err(refused(R::TangentSurfacesDoNotMeet));
        };
        spine.spine = BlendSpine::Line;
        spine.point = point;
        spine.dir = direction;
    } else {
        classify_blend_spine(near, tol, &mut spine);
    }
    Ok(spine)
}

/// Where the sharp edge meets the end across `eid`: the plane of a planar end face, or the
/// circle's plane of a section shared with the next round of the chain.
fn end_corner(
    k: &Kernel,
    b: &Brep,
    spine: &ExactBlend,
    eid: EdgeId,
    joined: bool,
    end_face: FaceId,
    tol: f64,
) -> Result<Point3> {
    let vertices = endpoints(b, eid)?;
    let near = (vertex::point(b, vertices[0])? + vertex::point(b, vertices[1])?) * 0.5;
    let (origin, normal) = if joined {
        // A shared circular section lies in the rolling ball's normal plane.
        let curve = edge_curve(b, eid)?;
        let arc = Ellipse::is_nurb_curve_circle(k, curve, None)?
            .ok_or_else(|| refused(R::CornerNeedsFittedIntersection))?;
        let placement = arc.canonical().position;
        (placement.origin(), placement.z_axis())
    } else {
        let end = face_surface(b, end_face)?.is_planar(k, tol)?;
        if !end.is_planar {
            return Err(refused(R::CornerNeedsFittedIntersection));
        }
        (end.point, end.normal.unitize()?)
    };
    sharp_corner(spine, near, origin, normal)
}

/// The plane the sharp edge crosses where it leaves the round's split end through `face`
/// beside `support`, at the round's vertex `at`: the face's own plane, or, where the face is
/// tangent to a planar support along a straight side edge at `at` (a round's tangent line),
/// the plane through that line across the support. `None` for any other face.
fn cutter(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    support: FaceId,
    at: VertexId,
    tol: f64,
) -> Result<Option<(Point3, Vec3)>> {
    let own = face_surface(b, face)?.is_planar(k, tol)?;
    if own.is_planar {
        return Ok(own.normal.unitize().ok().map(|n| (own.point, n)));
    }
    let plane = face_surface(b, support)?.is_planar(k, tol)?;
    if !plane.is_planar {
        return Ok(None);
    }
    let mut sides = Vec::new();
    for e in vertex::edges(b, at, None)? {
        let faces = edge::faces(b, e, None)?;
        if faces.len() == 2 && faces.contains(&face) && faces.contains(&support) {
            sides.push(e);
        }
    }
    let [side] = sides[..] else {
        return Ok(None);
    };
    let line = edge_curve(b, side)?.is_linear(k, tol, false)?;
    if !line.linear {
        return Ok(None);
    }
    let across = line.line_tangent.cross(plane.normal);
    Ok(across.unitize().ok().map(|n| (line.line_point, n)))
}

/// Where the second section's sharp curve ends: where the edge between the split end's two
/// faces, at `knee`, runs on to the cut rail's support (a straight edge onto a plane), or
/// else where the curve meets the plane of the face across the collapsing edge.
#[allow(clippy::too_many_arguments)]
fn run_on_corner(
    k: &Kernel,
    b: &Brep,
    spine: &ExactBlend,
    knee: VertexId,
    split: &Split,
    support: FaceId,
    cap_face: FaceId,
    tol: f64,
) -> Result<Point3> {
    let mut between = Vec::new();
    for e in vertex::edges(b, knee, None)? {
        if split.edges.contains(&e) {
            continue;
        }
        let faces = edge::faces(b, e, None)?;
        if split.faces.iter().all(|f| faces.contains(f)) {
            between.push(e);
        }
    }
    if let [e] = between[..] {
        let line = edge_curve(b, e)?.is_linear(k, tol, false)?;
        let plane = face_surface(b, support)?.is_planar(k, tol)?;
        if line.linear && plane.is_planar {
            let n = plane.normal.unitize()?;
            let d = line.line_tangent;
            let den = d.dot(n);
            if den.abs() > EFF_ZERO {
                return Ok(line.line_point + d * ((plane.point - line.line_point).dot(n) / den));
            }
        }
    }
    let plane = face_surface(b, cap_face)?.is_planar(k, tol)?;
    if !plane.is_planar {
        return Err(refused(R::CornerNeedsFittedIntersection));
    }
    sharp_corner(
        spine,
        vertex::point(b, knee)?,
        plane.point,
        plane.normal.unitize()?,
    )
}

/// Split the rail `cut` where it comes nearest `point`, which must be well inside it. The
/// parts: the one at `low_end`, the other, and the new vertex.
fn split_rail(
    k: &mut Kernel,
    b: &mut Brep,
    cut: EdgeId,
    point: Point3,
    low_end: VertexId,
    tol: f64,
) -> Result<(EdgeId, EdgeId, VertexId)> {
    let span = edge::interval(b, cut)?;
    let at = edge_curve(b, cut)?.drop_point(
        k,
        &span,
        point,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    if !at.success {
        return Err(stopped(RemovalStop::RailDropStopped));
    }
    let margin = (span.max() - span.min()) * 1e-6;
    let t = at.parameter;
    if !(t > span.min() + margin && t < span.max() - margin) {
        return Err(refused(R::CornerNeedsFittedIntersection));
    }
    let out = with_kernel_callbacks(k, b, |k, b, env| {
        let key_of = env.key_of;
        let curve_ref = |e: EdgeId, kind: i64| ObjectRef {
            key: key_of(EntityRef::Edge(e)).key,
            type_code: kind,
        };
        make_vertex_split_edge(k, b, cut, t, env, &curve_ref)
    })?;
    let (true, Some([e1, e2]), Some(kink)) = (out.split, out.edges, out.vertex) else {
        return Err(refused(R::CornerNeedsFittedIntersection));
    };
    let (low, high) = if endpoints(b, e1)?.contains(&low_end) {
        (e1, e2)
    } else {
        (e2, e1)
    };
    Ok((low, high, kink))
}

/// The section of `rails` between two ends, each the pair of vertices that come together
/// there and their point.
#[allow(clippy::too_many_arguments)]
fn section_between(
    k: &Kernel,
    b: &Brep,
    id: FaceId,
    rails: [EdgeId; 2],
    supports: [FaceId; 2],
    spine: &ExactBlend,
    mid: Point3,
    ends: [([VertexId; 2], Point3); 2],
    tol: f64,
) -> Result<Section> {
    let rail0 = endpoints(b, rails[0])?;
    let rail1 = endpoints(b, rails[1])?;
    let mut corners = [None; 2];
    let mut orientation = OrientType::Unknown;
    for (vertices, point) in ends {
        let (start0, sense) = rail_sense(rail0, rail1, vertices)?;
        if orientation != OrientType::Unknown && orientation != sense {
            return Err(refused(R::SeamDoesNotJoinRails));
        }
        orientation = sense;
        let [from, to] = &mut corners;
        *(if start0 { from } else { to }) = Some(point);
    }
    let [Some(from), Some(to)] = corners else {
        return Err(refused(R::SeamDoesNotJoinRails));
    };
    sharp_section(
        k,
        b,
        id,
        rails,
        supports,
        spine,
        mid,
        [from, to],
        orientation,
        tol,
    )
}

/// The section of `rails` on the supports' sharp curve from `corners[0]` (at the first
/// rail's start) to `corners[1]`, proved to lie on both supports.
#[allow(clippy::too_many_arguments)]
fn sharp_section(
    k: &Kernel,
    b: &Brep,
    id: FaceId,
    rails: [EdgeId; 2],
    supports: [FaceId; 2],
    spine: &ExactBlend,
    mid: Point3,
    corners: [Point3; 2],
    orientation: OrientType,
    tol: f64,
) -> Result<Section> {
    let [from, to] = corners;
    if from.distance(to) <= tol {
        return Err(refused(R::TangentSurfacesDoNotMeet));
    }
    let sharp = match spine.spine {
        BlendSpine::Line => Curve::from(Line::create_line_segment(3, from, to, None)?),
        BlendSpine::Circle => {
            let interior = circle_spine_station(spine, mid)
                .ok_or_else(|| refused(R::TangentSurfacesDoNotMeet))?;
            Curve::from(Ellipse::circle_from_3_points(
                k, from, interior, to, 3, false,
            )?)
        }
        other => return Err(refused(R::UnsupportedSharpSpine(other))),
    };
    let [first, second] = rails;
    let budgets = [edge::tolerance(b, first)?, edge::tolerance(b, second)?];
    if !budgets.iter().all(|t| t.is_finite() && *t >= 0.0) {
        return Err(refused(R::RailTrimOutsideTolerance));
    }
    // Prove the entire new trim lies on both supports, including a long arc
    // across the parameter seam. A pair of accepted endpoints is insufficient. On a
    // support exactly (to rounding), or within the budget its trims must fit (the tighter
    // rail's tolerance) by a certified bound: the corners are worked out on the supports'
    // quadrics, which for an imported part stand off its faces' own surfaces by roundings
    // far inside that budget.
    let net = own(
        bspline_part_with_nurb(&sharp)?,
        "a line or circle just made has a B-spline part",
    )?;
    let budget = budgets[0].min(budgets[1]);
    for f in supports {
        let support = AnalyticSupport::of(face_surface(b, f)?)
            .ok_or_else(|| refused(R::TangentSurfacesDoNotMeet))?;
        let implicit = support.implicit();
        let on = curve_lies_on(&net, &implicit)?
            || curve_off_bound(&net, &implicit)?.is_some_and(|d| d <= budget);
        if !on {
            return Err(refused(R::TangentSurfacesDoNotMeet));
        }
    }
    Ok(Section {
        face: id,
        rails,
        rail_tolerance: budget,
        sharp,
        rail_orientation: orientation,
    })
}

/// Intersect the sharp support curve with the section or the real terminal face.
fn sharp_corner(spine: &ExactBlend, near: Point3, origin: Point3, normal: Vec3) -> Result<Point3> {
    let missing = || refused(R::TangentSurfacesDoNotMeet);
    let p = spine.point;
    let d = spine.dir;
    match spine.spine {
        BlendSpine::Line => {
            let den = d.dot(normal);
            if den.abs() <= EFF_ZERO {
                return Err(missing());
            }
            Ok(p + d * ((origin - p).dot(normal) / den))
        }
        BlendSpine::Circle => {
            let station = circle_spine_station(spine, near).ok_or_else(missing)?;
            let center = p + d * (station - p).dot(d);
            let projected = normal - d * normal.dot(d);
            let n = projected.unitize()?;
            let h = (origin - center).dot(normal) / projected.length();
            let r = station.distance(center);
            if h.abs() >= r {
                return Err(missing());
            }
            let foot = center + n * h;
            let half = d.cross(n) * ((r - h) * (r + h)).sqrt();
            let (a, z) = (foot + half, foot - half);
            Ok(if a.distance(near) < z.distance(near) {
                a
            } else {
                z
            })
        }
        other => Err(refused(R::UnsupportedSharpSpine(other))),
    }
}

fn check_connected(first: FaceId, bands: &BTreeMap<FaceId, Band>) -> Result<()> {
    let mut visit = vec![first];
    let mut seen = BTreeSet::new();
    while let Some(f) = visit.pop() {
        if seen.insert(f) {
            let band = bands
                .get(&f)
                .ok_or_else(|| defect("a band's neighbours are drawn from the bands"))?;
            visit.extend(band.adjacent.into_iter().flatten());
        }
    }
    if seen.len() != bands.len() {
        return Err(refused(R::NotOneTangentChain));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::assert_array::{labels::SURFACE_TYPE, AssertArray, AssertReport, ReportSpec};

    #[test]
    fn a_conic_support_intersection_names_the_unsupported_sharp_curve() {
        let spine = ExactBlend {
            spine: BlendSpine::Conic,
            ..Default::default()
        };
        let err = sharp_corner(&spine, Point3::ZERO, Point3::ZERO, Vec3::Z).unwrap_err();
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::RemovalRefused(R::UnsupportedSharpSpine(
                BlendSpine::Conic
            )))
        );
    }

    #[test]
    fn chain_validation_identifies_the_check_that_refused_the_edit() {
        let input = validation::Standing {
            check: validation::BrepCheck {
                pointers: validation::PointerCheck::Passed,
                pointer_reports: AssertArray::new(),
                assert_valid: Some(true),
                reports: AssertArray::new(),
            },
            manifold: true,
        };
        let check_reason = |found: &validation::Standing, why| {
            let err = validate_chain(&input, found).unwrap_err();
            assert_eq!(err.blend_failure(), Some(&BlendFailure::Defect { why }));
        };
        let mut found = input.clone();
        found.manifold = false;
        check_reason(&found, "the chain edit made a manifold solid non-manifold");
        found.check.assert_valid = None;
        check_reason(&found, "the edited body's geometry could not be checked");
        let report = AssertReport::new(ReportSpec {
            test_class: SURFACE_TYPE,
            test_index: 4,
            ..Default::default()
        })
        .unwrap();
        let name = report.name;
        found.check.assert_valid = Some(false);
        assert!(found.check.reports.add_unique_delete_duplicate(report));
        check_reason(&found, name);
        assert!(validate_chain(&found, &found).is_ok());
    }
}
