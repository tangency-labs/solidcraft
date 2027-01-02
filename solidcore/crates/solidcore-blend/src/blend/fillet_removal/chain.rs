//! Remove a chain of four-sided rounds as one local edit. The selected neighbours
//! identify the ends of each section even when all four of its edges are tangent. A
//! three-sided face of the chain whose edges all meet other chain faces tangentially is a
//! corner where three rounds meet (a ball's patch): each round's sharp edge runs on to the
//! third support, the plane where the three meet, and the corner's vertices close to that
//! one point. Two bands can also meet at a mitre, an edge across which they are not tangent
//! (two rounds of one face's rim over a sharp edge between its neighbours): they share one
//! support, and each one's sharp edge runs on to the other's second support. Where all three
//! supports are planes, both sharp edges end at the point where the three meet, and the mitre
//! closes to that point.

use std::collections::{BTreeMap, BTreeSet};

use super::chain_edit::{hold_as_support_circle, remove_chain, Junction, Section};
use super::ring::install_extended_surface;
use super::{
    bspline_part_with_nurb, defect, delete_fillet_face, edge_curve, editing_disabled, face_surface,
    null, own, refused, refused_for, OP,
};
use crate::blend::fillet_exact::{
    circle_spine_station, classify_blend_spine, BlendQuadric, BlendSpine, ExactBlend, QuadricKind,
};
use crate::blend::round_room::rounds_cross;
use crate::curve::curve::Curve;
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::curve::line::Line;
use crate::error::blend::{BlendFailure, RemovalRefusal as R};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::context::Context;
use crate::geom::extent1d::Extent1d;
use crate::geom::geom_utility::p2::{intersect_two_planes, PlanesIntersection};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::implicit::{curve_lies_on, curve_off_bound, AnalyticSupport, SupportKind};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::sweep::skin_flat_walls::flat_spline_plane;
use crate::topology::brep::p2::{replace_surface, OldSurface};
use crate::topology::brep::p3::with_kernel_callbacks;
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

/// A face between two rails that meet at one end and are joined by the edge `cross` at the other
/// ([`close_tip`]).
pub(in crate::blend) struct Tip {
    /// The face.
    pub(in crate::blend) face: FaceId,
    /// The rails, each shared with the neighbour that is carried on.
    pub(in crate::blend) rails: [EdgeId; 2],
    /// The edge between the rails' far ends, and those ends.
    pub(in crate::blend) cross: (EdgeId, [VertexId; 2]),
    /// The edge carried on to `point`, and the neighbour it bounds.
    pub(in crate::blend) onward: (EdgeId, FaceId),
    /// The vertex the rails meet at.
    pub(in crate::blend) apex: VertexId,
    /// Where the far ends close to.
    pub(in crate::blend) point: Point3,
    /// Where the two neighbours meet, from the apex to `point`.
    pub(in crate::blend) sharp: Curve,
    /// The neighbours whose surfaces end short of `sharp`, each with its surface continued at the
    /// same parameters.
    pub(in crate::blend) longer: Vec<(FaceId, Surface)>,
}

/// Takes the face of `tip` off `b`: its two neighbours across the rails are carried on to `sharp`,
/// and the edges that run on from the rails' far ends are carried on, or cut back, to `point`.
/// The result is checked against `b` as it stood, which a failure leaves as it was.
///
/// # Errors
/// Those of the edit ([`remove_chain`]); a check the result fails and `b` passed; those of
/// [`rounds_cross`], for a longer face, or one beside it, whose boundary crosses itself.
pub(in crate::blend) fn close_tip(k: &mut Kernel, b: &mut Brep, tip: Tip) -> Result<()> {
    let [first, second] = tip.rails;
    let from_apex =
        |b: &Brep, e: EdgeId| -> Result<bool> { Ok(edge::start_vertex(b, e)? == Some(tip.apex)) };
    let (one, two) = (from_apex(b, first)?, from_apex(b, second)?);
    let mut sharp = tip.sharp;
    if !one {
        let ivl = sharp.natural_interval();
        sharp.reverse_parameterization(k, &ivl)?;
    }
    let budget = edge::tolerance(b, first)?.min(edge::tolerance(b, second)?);
    let section = Section {
        face: tip.face,
        rails: tip.rails,
        rail_tolerance: budget,
        sharp,
        rail_orientation: if one == two {
            OrientType::Same
        } else {
            OrientType::Opposite
        },
    };
    let junction = Junction {
        cross_edge: tip.cross.0,
        vertices: tip.cross.1,
        point: tip.point,
    };
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let edit = |k: &mut Kernel| {
        b.with_rollback_untouched(
            |b| {
                let input = validation::standing(k, &mut b.clone_standing_for_self()?)?;
                for (f, surface) in tip.longer {
                    install_extended_surface(k, b, f, surface)?;
                }
                let (e, f) = tip.onward;
                hold_as_support_circle(k, b, e, f)?;
                remove_chain(k, b, &[section], &[junction], &[], budget)?;
                b.refresh_cached_topology();
                let found = validation::standing(k, &mut b.clone_standing_for_self()?)?;
                validate_chain(&input, &found)?;
                // the check reads topology and gaps only: a boundary may still cross itself
                rounds_cross(k, b, &[tip.onward.1])
            },
            Result::is_ok,
        )
    };
    let closed = Context::with_committed_notifications(k, edit);
    b.set_editing_enabled(editing);
    closed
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
        return remove_checked(k, b, &sections, &junctions, &[], tol);
    }
    if group.len() == 1 {
        return delete_fillet_face(k, b, first, Some(tol));
    }
    // A three-sided face whose edges all meet chain faces tangentially is a corner where three
    // rounds meet (a ball's patch); every other face is a four-sided band.
    let mut corners = BTreeMap::new();
    for &id in group {
        if let Some(corner) = Corner::read(k, b, id, group)? {
            corners.insert(id, corner);
        }
    }
    let mut bands = BTreeMap::new();
    for &id in group {
        if !corners.contains_key(&id) {
            bands.insert(id, Band::read(k, b, id, group)?);
        }
    }
    check_connected(first, &bands, &corners)?;
    // Each corner's three supports: those of the bands that meet it, the face each band does
    // not roll on being where its sharp edge ends.
    let mut third = BTreeMap::new();
    for (&c, corner) in &corners {
        let mut supports = BTreeSet::new();
        let mut meeting = Vec::new();
        for (&id, band) in &bands {
            if band.adjacent.contains(&Some(c)) {
                supports.extend(band.supports);
                meeting.push(id);
            }
        }
        if supports.len() != 3 || meeting.len() != corner.edges.len() {
            return Err(refused(R::CornerNeedsFittedIntersection));
        }
        for id in meeting {
            let band = bands
                .get(&id)
                .ok_or_else(|| defect("a corner's bands are drawn from the bands"))?;
            let rest: Vec<_> = supports
                .iter()
                .copied()
                .filter(|f| !band.supports.contains(f))
                .collect();
            let [face] = rest.as_slice() else {
                return Err(refused(R::CornerNeedsFittedIntersection));
            };
            third.insert((id, c), *face);
        }
    }
    // At a mitre each band's third support is the one the band across it does not share
    // with it. Only a mitre of three planes is taken: there the sharp edges are straight, the
    // three planes meet at one point, and the edge between the other two runs straight on to
    // it. Any other mitre, and bands that share both supports or neither, are refused as
    // every join that is not tangent was, and before anything is planned or a support is
    // named, so a caller with another way for those still takes it.
    for (&id, band) in &bands {
        k.check_cancelled(OP)?;
        for (next, mitred) in band.adjacent.into_iter().zip(band.mitred) {
            let (Some(next), true) = (next, mitred) else {
                continue;
            };
            let across = bands.get(&next).ok_or_else(|| {
                defect("a corner's edges are tangent, so a mitre joins two bands")
            })?;
            let rest: Vec<_> = across
                .supports
                .into_iter()
                .filter(|f| !band.supports.contains(f))
                .collect();
            let [face] = rest.as_slice() else {
                return Err(refused(R::AdjacentEdgesTangent));
            };
            for f in band.supports.into_iter().chain([*face]) {
                if !matches!(face_surface(b, f)?.kind(), SurfaceKind::Plane(_)) {
                    return Err(refused(R::AdjacentEdgesTangent));
                }
            }
            third.insert((id, next), *face);
        }
    }
    name_supports(k, b, &bands)?;
    let mut sections = Vec::new();
    let mut junctions = BTreeMap::new();
    for (&id, band) in &bands {
        sections.push(band.plan(k, b, id, tol, &corners, &third, &mut junctions)?);
    }
    // the three sharp edges at a corner end at one point
    for corner in corners.values() {
        let mut points = Vec::new();
        for e in corner.edges {
            let joint = junctions
                .get(&e)
                .ok_or_else(|| defect("a corner's edges are its bands' junctions"))?;
            points.push(joint.point);
        }
        if let Some(&p) = points.first() {
            if points.iter().any(|q| q.distance(p) > tol) {
                return Err(refused(R::SeamsCrossApart));
            }
        }
    }
    let junctions: Vec<_> = junctions.into_values().collect();
    let corners: Vec<_> = corners.into_keys().collect();
    remove_checked(k, b, &sections, &junctions, &corners, tol)
}

/// The supports of `bands` held as B-splines given the analytic surface they are, so that they can
/// run on to the sharp edge. A bar swept without turning has such walls: along a line and an arc of
/// its path a straight side of its section sweeps planes and a cylinder, each kept as the sweep's
/// B-spline. A support that is none of the analytic kinds stays as it is, and [`Band::plan`]
/// refuses it. The caller's rollback covers these edits too.
///
/// # Errors
///
/// A stop asked for; those of giving a face its surface; a body whose check that breaks.
fn name_supports(k: &mut Kernel, b: &mut Brep, bands: &BTreeMap<FaceId, Band>) -> Result<()> {
    let mut splines = BTreeSet::new();
    for f in bands.values().flat_map(|band| band.supports) {
        if AnalyticSupport::of(face_surface(b, f)?).is_none() {
            splines.insert(f);
        }
    }
    if splines.is_empty() {
        return Ok(());
    }
    let input = validation::standing(k, &mut b.clone_standing_for_self()?)?;
    for f in splines {
        let surface = face_surface(b, f)?;
        if let Some(plane) = flat_spline_plane(k, surface) {
            // The plane has parameters of its own: the trims are made again from the edges.
            let owner = b.owner_identity(EntityRef::Face(f));
            with_kernel_callbacks(k, b, |k, b, env| {
                replace_surface(k, b, env, f, plane, owner, OldSurface::Delete, true)
            })?;
        } else if let Some(curved) = curved_support(k, surface)? {
            // The same surface at the same parameters: the trims stay.
            install_extended_surface(k, b, f, curved)?;
        }
    }
    // The removal is checked against the body it starts from, which these edits changed.
    let named = validation::standing(k, &mut b.clone_standing_for_self()?)?;
    validate_chain(&input, &named)
}

/// The cylinder, cone, sphere or torus the B-spline `surface` is, at its own parameters, proved on
/// its control net ([`AnalyticSupport::build`]); `None` where it is none of them, or is not held as
/// a B-spline: a round's or a ball patch's net only stands for the surface that defines it.
fn curved_support(k: &Kernel, surface: &Surface) -> Result<Option<Surface>> {
    let SurfaceKind::BSpline(form) = surface.kind() else {
        return Ok(None);
    };
    for kind in [
        SupportKind::Cylinder,
        SupportKind::Cone,
        SupportKind::Sphere,
        SupportKind::Torus,
    ] {
        let named = AnalyticSupport::derive(k, kind, form).and_then(|a| a.build(k, form.copy()));
        match named {
            Ok(named) => return Ok(Some(named)),
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => {}
        }
    }
    // An arc of a few degrees is too short for the recogniser: read off the control rows instead.
    match AnalyticSupport::short_arc_cylinder(k, form) {
        Err(e) if !e.is_cancelled() => Ok(None),
        named => named,
    }
}

/// A corner of a chain: a three-sided face each of whose edges meets a face of the chain
/// tangentially, where three rounds meet (the ball's patch of a rounded box corner). Its
/// supports are the bands' supports; its three vertices close to the one point where they
/// meet.
struct Corner {
    edges: [EdgeId; 3],
}

impl Corner {
    /// The face `id` as a corner of the chain `selected`, or `None` for a face that is not one.
    fn read(
        k: &Kernel,
        b: &mut Brep,
        id: FaceId,
        selected: &BTreeSet<FaceId>,
    ) -> Result<Option<Self>> {
        let edges = face::p4::edges(b, id, None, false, None)?;
        let Ok(edges) = <[EdgeId; 3]>::try_from(edges) else {
            return Ok(None);
        };
        for e in edges {
            let Ok(next) = neighbour(b, e, id) else {
                return Ok(None);
            };
            if !selected.contains(&next) || !edge::is_tangent_edge(k, b, e, 2.0, false)? {
                return Ok(None);
            }
        }
        Ok(Some(Self { edges }))
    }
}

/// [`remove_chain`], checked against the B-rep as it stood before.
fn remove_checked(
    k: &mut Kernel,
    b: &mut Brep,
    sections: &[Section],
    junctions: &[Junction],
    corners: &[FaceId],
    tol: f64,
) -> Result<()> {
    let input = validation::standing(k, &mut b.clone_standing_for_self()?)?;
    remove_chain(k, b, sections, junctions, corners, tol)?;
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
    let quadric = |s: &Surface| {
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
                        cross_edge: e,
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

struct Band {
    rails: [EdgeId; 2],
    supports: [FaceId; 2],
    ends: [EdgeId; 2],
    adjacent: [Option<FaceId>; 2],
    end_faces: [FaceId; 2],
    /// Whether each end is a mitre: a join to the next band across which the two are not
    /// tangent.
    mitred: [bool; 2],
}

impl Band {
    fn read(k: &Kernel, b: &mut Brep, id: FaceId, selected: &BTreeSet<FaceId>) -> Result<Self> {
        let edges = face::p4::edges(b, id, None, false, None)?;
        let mut around = Vec::with_capacity(4);
        for eid in edges {
            around.push((eid, neighbour(b, eid, id)?));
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
        // An end on a face the chain leaves is sharp. A join to the next band is a shared
        // section, tangent, or a mitre.
        let mut mitred = [false; 2];
        for ((&end, next), mitre) in ends.iter().zip(adjacent).zip(&mut mitred) {
            let tangent = edge::is_tangent_edge(k, b, end, 2.0, false)?;
            if tangent && next.is_none() {
                return Err(refused(R::AdjacentEdgesTangent));
            }
            *mitre = !tangent && next.is_some();
        }
        Ok(Self {
            rails,
            supports,
            ends,
            adjacent,
            end_faces,
            mitred,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn plan(
        &self,
        k: &Kernel,
        b: &Brep,
        id: FaceId,
        tol: f64,
        corner_faces: &BTreeMap<FaceId, Corner>,
        third: &BTreeMap<(FaceId, FaceId), FaceId>,
        junctions: &mut BTreeMap<EdgeId, Junction>,
    ) -> Result<Section> {
        let rail = edge_curve(b, self.rails[0])?;
        let mid = rail.evaluate_point(k, edge::interval(b, self.rails[0])?.mid())?;
        let [a, z] = self.supports;
        let surfaces = [face_surface(b, a)?, face_surface(b, z)?];
        // At zero offset the existing blend spine classifier intersects the support
        // surfaces themselves. The nearest meridian crossing picks the local branch.
        let quadric = |s: &Surface| {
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
            classify_blend_spine(mid, tol, &mut spine);
        }
        let rail0 = endpoints(b, self.rails[0])?;
        let rail1 = endpoints(b, self.rails[1])?;
        let mut corners = [Point3::ZERO; 2];
        let mut orientation = OrientType::Unknown;
        for (((eid, next), end_face), mitred) in self
            .ends
            .into_iter()
            .zip(self.adjacent)
            .zip(self.end_faces)
            .zip(self.mitred)
        {
            let vertices = endpoints(b, eid)?;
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
            if orientation != OrientType::Unknown && orientation != sense {
                return Err(refused(R::SeamDoesNotJoinRails));
            }
            orientation = sense;
            let near = (vertex::point(b, vertices[0])? + vertex::point(b, vertices[1])?) * 0.5;
            let corner = next.filter(|n| corner_faces.contains_key(n));
            let point = if mitred {
                // At a mitre the sharp edge runs on to the third support, where the three
                // meet: a plane, the place it crosses (`delete_group` takes no other mitre).
                let face = *next
                    .and_then(|n| third.get(&(id, n)))
                    .ok_or_else(|| defect("each band at a mitre has its third support"))?;
                let plane = face_surface(b, face)?.is_planar(k, tol)?;
                if !plane.is_planar {
                    return Err(defect("a mitre's third support is a plane"));
                }
                sharp_corner(&spine, near, plane.point, plane.normal.unitize()?)?
            } else if let Some(c) = corner {
                // At a corner the sharp edge runs on to the third support, where the three
                // meet: a plane, or for a straight sharp edge a cylinder.
                let face = *third
                    .get(&(id, c))
                    .ok_or_else(|| defect("each band at a corner has its third support"))?;
                let surface = face_surface(b, face)?;
                let plane = surface.is_planar(k, tol)?;
                if plane.is_planar {
                    sharp_corner(&spine, near, plane.point, plane.normal.unitize()?)?
                } else {
                    // a support that stands off its quadric is no exact kind, so the corner is
                    // refused for that; a stop asked for is passed on
                    let support = match quadric(surface) {
                        Err(e) if !e.is_cancelled() => {
                            return Err(refused_for(R::CornerNeedsFittedIntersection, e));
                        }
                        read => read?,
                    };
                    straight_corner(&spine, near, &support)
                        .ok_or_else(|| refused(R::CornerNeedsFittedIntersection))?
                }
            } else if next.is_some() {
                // A shared circular section lies in the rolling ball's normal plane.
                let curve = edge_curve(b, eid)?;
                let arc = Ellipse::is_nurb_curve_circle(k, curve, None)?
                    .ok_or_else(|| refused(R::CornerNeedsFittedIntersection))?;
                let placement = arc.canonical().position;
                sharp_corner(&spine, near, placement.origin(), placement.z_axis())?
            } else {
                let end = face_surface(b, end_face)?.is_planar(k, tol)?;
                if !end.is_planar {
                    return Err(refused(R::CornerNeedsFittedIntersection));
                }
                sharp_corner(&spine, near, end.point, end.normal.unitize()?)?
            };
            let joint = junctions.entry(eid).or_insert(Junction {
                cross_edge: eid,
                vertices,
                point,
            });
            if joint.point.distance(point) > tol {
                return Err(refused(R::SeamsCrossApart));
            }
            let [from, to] = &mut corners;
            *(if start0 { from } else { to }) = joint.point;
        }
        let [from, to] = corners;
        if from.distance(to) <= tol {
            return Err(refused(R::TangentSurfacesDoNotMeet));
        }
        let sharp = match spine.spine {
            BlendSpine::Line => Curve::from(Line::create_line_segment(3, from, to, None)?),
            BlendSpine::Circle => {
                let interior = circle_spine_station(&spine, mid)
                    .ok_or_else(|| refused(R::TangentSurfacesDoNotMeet))?;
                Curve::from(Ellipse::circle_from_3_points(
                    k, from, interior, to, 3, false,
                )?)
            }
            other => return Err(refused(R::UnsupportedSharpSpine(other))),
        };
        let [first, second] = self.rails;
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
        for s in surfaces {
            let support =
                AnalyticSupport::of(s).ok_or_else(|| refused(R::TangentSurfacesDoNotMeet))?;
            let implicit = support.implicit();
            let on = curve_lies_on(&net, &implicit)?
                || curve_off_bound(&net, &implicit)?.is_some_and(|d| d <= budget);
            if !on {
                return Err(refused(R::TangentSurfacesDoNotMeet));
            }
        }
        Ok(Section {
            face: id,
            rails: self.rails,
            rail_tolerance: budget,
            sharp,
            rail_orientation: orientation,
        })
    }
}

/// Where the straight sharp edge of two flat supports crosses a corner's third support `q`, a
/// cylinder: the crossing nearest `near`. `None` where the edge is no line, runs along the
/// cylinder or misses it, or `q` is of another kind.
fn straight_corner(spine: &ExactBlend, near: Point3, q: &BlendQuadric) -> Option<Point3> {
    if spine.spine != BlendSpine::Line || q.kind != QuadricKind::Cylinder {
        return None;
    }
    // Square to the axis the cylinder is a circle about it.
    let across = |w: Vec3| w - q.dir * w.dot(q.dir);
    // The line from its point beside `near`, so that the crossing is worked out from close by.
    let start = spine.point + spine.dir * (near - spine.point).dot(spine.dir);
    let (d, w) = (across(spine.dir), across(start - q.point));
    let square = d.dot(d);
    if square <= EFF_ZERO {
        return None;
    }
    let half = d.dot(w);
    let inside = half * half - square * (w.dot(w) - q.radius * q.radius);
    if inside <= 0.0 {
        return None;
    }
    let root = inside.sqrt();
    [(root - half) / square, (-root - half) / square]
        .into_iter()
        .min_by(|s, t| s.abs().total_cmp(&t.abs()))
        .map(|t| start + spine.dir * t)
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

fn check_connected(
    first: FaceId,
    bands: &BTreeMap<FaceId, Band>,
    corners: &BTreeMap<FaceId, Corner>,
) -> Result<()> {
    let mut visit = vec![first];
    let mut seen = BTreeSet::new();
    while let Some(f) = visit.pop() {
        if !seen.insert(f) {
            continue;
        }
        if let Some(band) = bands.get(&f) {
            visit.extend(band.adjacent.into_iter().flatten());
        } else if corners.contains_key(&f) {
            visit.extend(
                bands
                    .iter()
                    .filter(|(_, band)| band.adjacent.contains(&Some(f)))
                    .map(|(&id, _)| id),
            );
        } else {
            return Err(defect("a band's neighbours are drawn from the bands"));
        }
    }
    if seen.len() != bands.len() + corners.len() {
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
