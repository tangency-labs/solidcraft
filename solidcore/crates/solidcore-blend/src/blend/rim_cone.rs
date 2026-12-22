//! The plan of an equal chamfer of a bore's rim (or a boss's) that a thread's groove crosses:
//! for an application that builds the chamfer the blend executives refuse there as the cut
//! of the chamfer's cone, a triangle turned about the bore's axis.
//!
//! Not upstream (solidcore's; tangency-labs/solidcraft#12993). A modelled thread's helical
//! groove meets the flat face round a bore (or a boss's flat end) in curves that leave the
//! crest's circle almost tangentially and run out to the groove's root, so the rim is not one
//! circle but a chain, and the flat face narrows to a point where the groove's curves leave
//! the crest's arc: no blend along the rim ends there. The chamfer cut there is the
//! countersink of the bore as it was before it was threaded: the cut by the cone at 45° to the
//! axis through the circles the chamfer's distance in from the crest's circle along the flat
//! face and along the crest's cylinder, which trims the thread's first teeth. Two cuts
//! commute, so that cone's cut of the threaded part is the chamfered bore, threaded.
//!
//! [`plan`] decides where that construction applies and lays out the section; the application
//! only turns it, intersects, cuts and checks. It applies to picked edges that all lie in one
//! loop of a planar face, the rim, where:
//! - the rim has an arc of a circle about an axis square to the face between the face and a
//!   circular cylinder about that axis of the circle's radius, convex (the part's material in
//!   the wedge between them), and every such arc of the rim lies on a cylinder about the same
//!   axis whose material is on the same side: outside it (a bore) on an inner loop, inside it
//!   (a boss) on the outer loop. The crest is the innermost of a bore's circles, the outermost
//!   of a boss's (a groove with a flat root leaves arcs of the root's circle too);
//! - the rim has at least one other edge, and every other edge lies between the face and a
//!   thread's flank or root: a screw-swept wall about the crest's axis (a B-spline net that
//!   keeps its screw sweep's definition, as a modelled thread's flanks do), or a cylinder or
//!   cone about that axis; and at least one of them is a screw-swept wall. A rim that is the
//!   crest's whole circle, or whose wall is split into several cylinder faces with nothing
//!   else on it, is the executives' to build or refuse.
//!
//! A rim that runs into a slot, a face of the part beside it or another hole gets no plan. The
//! chamfer then is of the whole rim, whichever of its edges were picked, and its distance runs
//! from the crest's circle. The plan takes one rim: a request that also picks other edges (a
//! second rim, an outer edge of the part) gets none. The thread's own edges are no others: a
//! tangent chain from the rim runs on into its crest's edges ([`threaded_rim`]).
//!
//! The section is the chamfer's triangle, carried on past the crest's cylinder and above the
//! flat face by an eighth of the distance into the air there, so that the cut has no face on
//! the part's: what it takes off is the part's material within the ring the chamfer takes off
//! the bore as it was before it was threaded, [`RimCone::ring_volume`] at most. Whether the
//! section holds nothing else is [`RimCone::holds_only_the_ring`]'s to say, on the part's
//! material within it: its faces are the cone's and the rim's (the flat face's plane, the
//! crest's cylinder or a root's on the material's side of it, the thread's screw-swept walls),
//! and no other. A face of the section's margins there (its flat end above the face, its
//! cylinder past the crest's) is material where the plan takes air (a counterbore's wall, a
//! plate below a short boss, a blind hole's floor); a face of the part of any other kind is
//! where the chamfer runs off the flat face (past a side of the part, into a slot or a notch).

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_executive::session::fit_size::{circle_of, support_of, Support};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::procedural_sweep::{Motion, ProceduralSweep};
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, loopuse, Brep, EdgeId, FaceId};

/// The most two unit directions (the circles' axes, the planar face's normal and the
/// cylinders' axes) may differ by for the plan to take them as one axis.
const SAME_AXIS: f64 = 1e-9;

/// How far the section reaches past the crest's cylinder and above the flat face, into the
/// air, as a share of the chamfer's distance.
const MARGIN: f64 = 0.125;

/// The cone a chamfer of a threaded rim is cut by, turned from a section in the half plane of
/// the axis and [`RimCone::radial`]: `(ρ, h)` is the point `centre + radial ρ + axis h`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RimCone {
    /// The centre of the crest's circle, on the flat face's plane.
    pub centre: Point3,
    /// The axis: the flat face's outward unit normal.
    pub axis: Vec3,
    /// The unit direction square to the axis from the centre to the middle of an arc of the
    /// crest.
    pub radial: Vec3,
    /// The crest's radius: the circle the chamfer's distance runs from.
    pub radius: f64,
    /// The chamfer's distance along the flat face, from the crest's circle.
    pub distance: f64,
    /// The chamfer's distance down the crest's cylinder, from the flat face: [`Self::distance`]
    /// for an equal chamfer (at 45° to the axis), `distance / tan(angle)` for one at `angle` to
    /// the axis (a thread's chamfered end, [`RimCone::at_end`]).
    pub depth: f64,
    /// Whether the cylinder is a bore (the material outside it), not a boss.
    pub bore: bool,
    /// The section `(ρ, h)`: [`section_of`] of the radius, the distances and the side.
    pub section: [[f64; 2]; 3],
    /// The tolerance the points are found within: a billionth of the part's size.
    pub tolerance: f64,
    /// The part's zone tolerance (at least [`Self::tolerance`]): how far apart two places,
    /// axes' points or radii may be for the plan to take them as one.
    pub zone: f64,
}

impl RimCone {
    /// The point `(ρ, h)` of the section's half plane.
    #[must_use]
    pub fn at(&self, [rho, h]: [f64; 2]) -> Point3 {
        self.centre + self.radial * rho + self.axis * h
    }

    /// The volume of the ring the chamfer takes off the bore (or boss) as it was before it was
    /// threaded: the triangle of the crest's circle and the chamfer's feet, `d h / 2` (`d` along
    /// the face, `h` down the wall), turned about the axis at its centroid's radius `r ± d / 3`
    /// (Pappus). The cut takes off the part's material within it, so no more than this.
    #[must_use]
    pub fn ring_volume(&self) -> f64 {
        let (d, h) = (self.distance, self.depth);
        let centroid = if self.bore {
            self.radius + d / 3.0
        } else {
            self.radius - d / 3.0
        };
        std::f64::consts::PI * d * h * centroid
    }

    /// The cone of the chamfer of a thread's end, where the application knows the crest and the
    /// chamfer from the thread rather than from the rim's edges: `centre` the crest's circle's
    /// centre on the end's flat face, `axis` that face's outward normal, `radius` the crest's
    /// radius there, `distance` the chamfer's foot in from the crest along the face (out from
    /// it in a bore) and `depth` its foot down the crest's wall, `bore` whether the material is
    /// outside the crest, `wall` how far the crest's wall runs on from the end face (the section
    /// reaches no more than half way from the chamfer's foot to its far end, so its cut stays
    /// clear of a shallow hole's bottom; `f64::INFINITY` where nothing is there). The
    /// tolerances are `b`'s as [`plan`] takes them. The cut and its checks are the same as a
    /// planned rim's. `None` where the numbers make no section: a centre or axis not finite, an
    /// axis of no length, a radius, distance or depth not positive and finite, or a boss's
    /// section that reaches its axis.
    ///
    /// # Errors
    /// The kernel's errors from the bounding box and the zone tolerance.
    #[allow(clippy::too_many_arguments)]
    pub fn at_end(
        k: &Kernel,
        b: &mut Brep,
        centre: Point3,
        axis: Vec3,
        radius: f64,
        distance: f64,
        depth: f64,
        bore: bool,
        wall: f64,
    ) -> Result<Option<RimCone>> {
        let positive = |x: f64| x > 0.0 && x.is_finite();
        if !(positive(radius) && positive(distance) && positive(depth)) || wall.is_nan() {
            return Ok(None);
        }
        let finite = |v: [f64; 3]| v.iter().all(|x| x.is_finite());
        if !(finite([centre.x, centre.y, centre.z]) && finite([axis.x, axis.y, axis.z])) {
            return Ok(None);
        }
        let Ok(axis) = axis.unitize() else {
            return Ok(None);
        };
        // any direction square to the axis: the section is turned a whole turn
        let across = if axis.x.abs() < 0.9 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let Ok(radial) = (across - axis * across.dot(axis)).unitize() else {
            return Ok(None);
        };
        let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
            .size()
            .length();
        if !(size > 0.0 && size.is_finite()) {
            return Ok(None);
        }
        let tolerance = (size * 1e-9).max(1e-9);
        let zone = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
        // the end's flat face: the plane square to the axis nearest the centre, within half the
        // chamfer, on which the crest's circle lies (the thread's end as the application
        // measured it may stand off the face by its own rounding)
        let mut centre = centre;
        let mut nearest = 0.5 * distance.min(depth);
        let mut offset = None;
        for &f in b.face_list() {
            if let Some(Support::Plane(p, n)) = support_of(b, f)? {
                let along = (p - centre).dot(axis);
                if n.cross(axis).length() <= SAME_AXIS && along.abs() <= nearest {
                    nearest = along.abs();
                    offset = Some(along);
                }
            }
        }
        if let Some(along) = offset {
            centre += axis * along;
        }
        // the margin, short of half the wall left past the chamfer's foot on it
        let left = 0.5 * (wall - depth);
        let margin = if left > zone {
            MARGIN.min(left / depth)
        } else {
            MARGIN
        };
        let section = section_with(radius, distance, depth, bore, margin);
        if section.iter().any(|&[rho, _]| rho <= zone) {
            return Ok(None);
        }
        Ok(Some(RimCone {
            centre,
            axis,
            radial,
            radius,
            distance,
            depth,
            bore,
            section,
            tolerance,
            zone,
        }))
    }

    /// Whether `taken`, the volume of the part's material within the section turned about the
    /// axis, is the ring's: some, and no more than [`Self::ring_volume`] but for the volume's
    /// own accuracy ([`RING_SLACK`] of it). It is an upper bound only (the groove's air fills
    /// part of the ring); [`Self::holds_only_the_ring`] says what the material is.
    #[must_use]
    pub fn takes_only_the_ring(&self, taken: f64) -> bool {
        taken > 0.0 && taken <= self.ring_volume() * (1.0 + RING_SLACK)
    }

    /// Whether the direction `a` through the point `o` is the axis.
    fn about_axis(&self, o: Point3, a: Vec3) -> bool {
        a.cross(self.axis).length() <= SAME_AXIS
            && (o - self.centre).cross(self.axis).length() <= self.zone
    }

    /// Whether face `f` of `b` lies on the chamfer's cone: a cone about the axis whose radius is
    /// the chamfer's foot `r ± d` on the flat face's plane and the crest's `r` the depth down
    /// its wall.
    ///
    /// # Errors
    /// The kernel's errors reading the face.
    pub fn is_cone_face(&self, b: &Brep, f: FaceId) -> Result<bool> {
        let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
            return Ok(false);
        };
        let SurfaceKind::Cone(c) = surface.kind() else {
            return Ok(false);
        };
        if c.is_cylinder() {
            return Ok(false);
        }
        let canonical = c.canonical();
        let (o, z) = (canonical.origin.origin(), canonical.origin.z_axis());
        if !self.about_axis(o, z) {
            return Ok(false);
        }
        let s = if self.bore { 1.0 } else { -1.0 };
        let on_face = (self.centre - o).dot(z);
        let down_wall = (self.centre - self.axis * self.depth - o).dot(z);
        Ok(
            (c.radius(on_face).abs() - (self.radius + s * self.distance)).abs() <= self.zone
                && (c.radius(down_wall).abs() - self.radius).abs() <= self.zone,
        )
    }

    /// Whether face `f` of `b` is one of the faces a threaded rim's ring is bounded by: the
    /// flat face's plane, a cylinder about the axis on the material's side of the crest's (the
    /// crest's own, a flat root's), a screw-swept wall about the axis (a thread's flank, or
    /// its root where it runs out), or a plane through the axis (a groove's square end).
    ///
    /// # Errors
    /// The kernel's errors reading the face.
    pub fn bounds_the_ring(&self, b: &Brep, f: FaceId) -> Result<bool> {
        Ok(match support_of(b, f)? {
            // the flat face's plane, or a plane through the axis: where a thread's groove stops
            // square, ending in its own profile (short of a blind hole's bottom or a shoulder)
            Some(Support::Plane(p, n)) => {
                (n.cross(self.axis).length() <= SAME_AXIS
                    && (p - self.centre).dot(self.axis).abs() <= self.zone)
                    || (n.dot(self.axis).abs() <= SAME_AXIS
                        && (p - self.centre).dot(n).abs() <= self.zone)
            }
            Some(Support::Cylinder(o, a, rho)) => {
                self.about_axis(o, a)
                    && if self.bore {
                        rho >= self.radius - self.zone
                    } else {
                        rho <= self.radius + self.zone
                    }
            }
            None => screw_wall(b, f)?.is_some_and(|(o, a)| self.about_axis(o, a)),
        })
    }

    /// Whether `within`, the part's material within the section turned about the axis, is the
    /// ring's alone: it has a face on the chamfer's cone ([`Self::is_cone_face`]), and every
    /// other face of it bounds the ring ([`Self::bounds_the_ring`]). A face of the section's
    /// margins (its flat end, its cylinder past the crest's) is material where the plan takes
    /// air, and a face of the part of any other kind is where the chamfer runs off the flat
    /// face; either way the cut would take off more than the chamfer.
    ///
    /// # Errors
    /// The kernel's errors reading the faces.
    pub fn holds_only_the_ring(&self, within: &Brep) -> Result<bool> {
        let mut cone = false;
        for &f in within.face_list() {
            if self.is_cone_face(within, f)? {
                cone = true;
            } else if !self.bounds_the_ring(within, f)? {
                return Ok(false);
            }
        }
        Ok(cone)
    }

    /// The faces of `b` on the chamfer's cone ([`Self::is_cone_face`]), by index in its face
    /// list: the faces the cut made (one, or more where a groove cuts the cone's band through).
    ///
    /// # Errors
    /// The kernel's errors reading the faces.
    pub fn cone_faces(&self, b: &Brep) -> Result<Vec<usize>> {
        let mut made = Vec::new();
        for (i, &f) in b.face_list().iter().enumerate() {
            if self.is_cone_face(b, f)? {
                made.push(i);
            }
        }
        Ok(made)
    }
}

/// How far the part's material within the cone's section may exceed the chamfer's ring, as a
/// share of the ring: the volume's own accuracy.
pub const RING_SLACK: f64 = 1e-6;

/// The section `(ρ, h)` of the equal chamfer of distance `d` of a crest of radius `r`, of a
/// bore or a boss: [`section_of`] with `d` along the face and down the wall, the cone at 45° to
/// the axis.
#[must_use]
pub fn section(r: f64, d: f64, bore: bool) -> [[f64; 2]; 3] {
    section_of(r, d, d, bore)
}

/// The section `(ρ, h)` of the chamfer of a crest of radius `r`, of a bore or a boss, `d` along
/// the flat face and `depth` down the crest's cylinder: the chamfer's triangle (the crest's
/// circle, its foot `r ± d` on the flat face and its foot `depth` down the crest's cylinder)
/// carried on along its cone by `MARGIN d` past the cylinder, and `MARGIN depth` above the
/// face. Its corners are the corner past the cylinder below the foot on it, the corner above
/// the face past the foot on it, and the corner above the face past the cylinder; the first two
/// lie on the cone through both feet.
#[must_use]
pub fn section_of(r: f64, d: f64, depth: f64, bore: bool) -> [[f64; 2]; 3] {
    section_with(r, d, depth, bore, MARGIN)
}

/// [`section_of`] carried on by `margin` (a share of `d` and `depth`) in place of `MARGIN`.
fn section_with(r: f64, d: f64, depth: f64, bore: bool, margin: f64) -> [[f64; 2]; 3] {
    let (m, up) = (margin * d, margin * depth);
    let s = if bore { 1.0 } else { -1.0 };
    [
        [r - s * m, -(depth + up)],
        [r + s * (d + m), up],
        [r - s * m, up],
    ]
}

/// An arc of a circle between a planar face square to its axis and a cylinder about the axis.
struct Arc {
    centre: Point3,
    axis: Vec3,
    radius: f64,
    plane: FaceId,
    /// The planar face's outward unit normal at the edge's middle.
    up: Vec3,
    /// Whether the cylinder is a bore's: its outward normal at the edge's middle points to the
    /// axis.
    bore: bool,
    /// The unit direction square to the axis from the centre to the edge's middle.
    radial: Vec3,
}

/// The equal chamfer of distance `d` of `edges` as a cut by its cone ([`RimCone`]), or `None`
/// where the construction does not apply (see the module's note): edges not all in one loop of a
/// planar face of the first, a loop with no arc of a crest, with arcs about different axes or of
/// both sides, of the wrong kind for its side, with no edge but the crest's arcs, with an edge
/// to a face other than a thread's or with none to a screw-swept wall, or a distance not
/// positive and finite or that leaves a boss no axis inside the section.
///
/// # Errors
/// The kernel's errors from the topology walks, the evaluations and the bounding box.
pub fn plan(k: &Kernel, b: &mut Brep, edges: &[EdgeId], d: f64) -> Result<Option<RimCone>> {
    if !(d > 0.0 && d.is_finite()) {
        return Ok(None);
    }
    let Some(&first) = edges.first() else {
        return Ok(None);
    };
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    for face in faces_of(b, first)? {
        if !matches!(support_of(b, face)?, Some(Support::Plane(..))) {
            continue;
        }
        if let Some(plan) = plan_on(k, b, face, edges, d, zone, tolerance)? {
            return Ok(Some(plan));
        }
    }
    Ok(None)
}

/// Whether `edges` lie in one loop of a planar face beside the first of them, and an edge of
/// that loop borders a screw-swept wall (a modelled thread's flank): the event [`plan`] reads
/// in full, read from the topology and the faces' kinds alone, with no evaluation and no
/// bounding box, so a caller can ask it of every chamfer before it decides which construction
/// builds one. `false` for no edges.
///
/// # Errors
/// The kernel's errors from the topology walks.
pub fn crosses_a_screw_wall(b: &Brep, edges: &[EdgeId]) -> Result<bool> {
    let Some(&first) = edges.first() else {
        return Ok(false);
    };
    for face in faces_of(b, first)? {
        if !matches!(support_of(b, face)?, Some(Support::Plane(..))) {
            continue;
        }
        let Some((_, rim)) = rim_loop(b, face, edges)? else {
            continue;
        };
        if borders_a_screw_wall(b, face, &rim)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The edges of `edges` that make up a threaded rim's pick, where the rest are the thread's own:
/// some of them lie in one loop of a planar face that borders a screw-swept wall
/// ([`crosses_a_screw_wall`] of those), and every other one lies on a screw-swept wall (a
/// thread's flank or crest edge). A chamfer's tangent chain from a threaded rim runs on into the
/// thread's crest edges, which leave the crest's arc almost tangentially, a turn at a time down
/// the whole thread; the rim's chamfer trims the thread's first teeth whichever of them are
/// picked, so it is the chamfer of the rim alone. `None` where no such rim is picked, or an edge
/// picked is neither the rim's nor the thread's (a second rim, an edge of the part beside it).
///
/// # Errors
/// The kernel's errors from the topology walks.
pub fn threaded_rim(b: &Brep, edges: &[EdgeId]) -> Result<Option<Vec<EdgeId>>> {
    for &start in edges {
        for face in faces_of(b, start)? {
            if !matches!(support_of(b, face)?, Some(Support::Plane(..))) {
                continue;
            }
            let Some((_, rim)) = rim_loop(b, face, &[start])? else {
                continue;
            };
            if !borders_a_screw_wall(b, face, &rim)? {
                continue;
            }
            let mut on_rim = Vec::new();
            for &e in edges {
                if rim.contains(&e) {
                    on_rim.push(e);
                } else if !on_a_screw_wall(b, e)? {
                    return Ok(None);
                }
            }
            return Ok(Some(on_rim));
        }
    }
    Ok(None)
}

/// Whether an edge of `rim`, a loop of the planar face `face`, borders a screw-swept wall.
fn borders_a_screw_wall(b: &Brep, face: FaceId, rim: &[EdgeId]) -> Result<bool> {
    for &e in rim {
        for wall in faces_of(b, e)? {
            if wall != face && screw_wall(b, wall)?.is_some() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether edge `e` lies on a screw-swept wall: a face beside it is one.
fn on_a_screw_wall(b: &Brep, e: EdgeId) -> Result<bool> {
    for face in faces_of(b, e)? {
        if screw_wall(b, face)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// [`plan`] on the planar face `plane`.
fn plan_on(
    k: &Kernel,
    b: &mut Brep,
    plane: FaceId,
    picked: &[EdgeId],
    d: f64,
    zone: f64,
    tolerance: f64,
) -> Result<Option<RimCone>> {
    let Some((outer, rim)) = rim_loop(b, plane, picked)? else {
        return Ok(None);
    };
    let mut arcs = Vec::new();
    let mut others = Vec::new();
    for &e in &rim {
        match arc_of(k, b, e, zone)? {
            Some(a) if a.plane == plane => arcs.push(a),
            _ => others.push(e),
        }
    }
    // a rim of arcs alone (the crest's whole circle, or a wall split into several cylinder
    // faces) is no thread's: the executives' to build or refuse
    if others.is_empty() {
        return Ok(None);
    }
    // the crest: the innermost of a bore's circles, the outermost of a boss's, every arc about
    // one axis and of one side, the side the loop's kind gives
    let Some((first, rest)) = arcs.split_first() else {
        return Ok(None);
    };
    let mut crest = first;
    for a in rest {
        let coaxial = a.axis.cross(crest.axis).length() <= SAME_AXIS
            && (a.centre - crest.centre).cross(crest.axis).length() <= zone
            && (a.centre - crest.centre).dot(crest.axis).abs() <= zone;
        if !coaxial || a.bore != crest.bore {
            return Ok(None);
        }
        if (a.radius < crest.radius) == crest.bore {
            crest = a;
        }
    }
    if outer == crest.bore {
        return Ok(None);
    }
    let (r, bore) = (crest.radius, crest.bore);
    let section = section(r, d, bore);
    if section.iter().any(|&[rho, _]| rho <= zone) {
        return Ok(None);
    }
    let cone = RimCone {
        centre: crest.centre,
        axis: crest.up,
        radial: crest.radial,
        radius: r,
        distance: d,
        depth: d,
        bore,
        section,
        tolerance,
        zone,
    };
    // every other edge of the rim between the face and a thread's flank or root, and some
    // between the face and a screw-swept wall: a groove a thread cut
    let mut screw = false;
    for &e in &others {
        for face in faces_of(b, e)? {
            if face == plane {
                continue;
            }
            match wall_of(b, face, &cone)? {
                Wall::Screw => screw = true,
                Wall::Coaxial => {}
                Wall::Other => return Ok(None),
            }
        }
    }
    Ok(screw.then_some(cone))
}

/// The faces of edge `e`'s edge uses.
fn faces_of(b: &Brep, e: EdgeId) -> Result<Vec<FaceId>> {
    let mut faces = Vec::new();
    for u in b.edge(e)?.edgeuses.clone() {
        let face = match eu1::faceuse(b, u)? {
            Some(fu) => b.faceuse(fu)?.face,
            None => None,
        };
        if let Some(f) = face {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }
    Ok(faces)
}

/// Edge `e` as an [`Arc`]: `None` where it is not an arc of a circle between a planar face
/// square to the circle's axis through its centre and a cylinder about that axis of its radius,
/// or is concave.
fn arc_of(k: &Kernel, b: &mut Brep, e: EdgeId, zone: f64) -> Result<Option<Arc>> {
    let Some(curve) = edge::evaluation_curve(b, e)? else {
        return Ok(None);
    };
    let Some((centre, axis, radius)) = circle_of(&curve) else {
        return Ok(None);
    };
    if !(radius > zone && radius.is_finite()) || is_concave_edge(k, b, e)? {
        return Ok(None);
    }
    let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(None);
    };
    if u1 == u0 {
        return Ok(None);
    }
    let t = b.edge(e)?.interval.evaluate(0.5);
    let middle = curve.evaluate_point(k, t)?;
    let (f0, n0) = outward(k, b, u0, t)?;
    let (f1, n1) = outward(k, b, u1, t)?;
    let fits = |p: Point3, n: Vec3, o: Point3, a: Vec3, rho: f64| {
        n.cross(axis).length() <= SAME_AXIS
            && (p - centre).dot(axis).abs() <= zone
            && a.cross(axis).length() <= SAME_AXIS
            && (o - centre).cross(axis).length() <= zone
            && (rho - radius).abs() <= zone
    };
    let (plane, up, out) = match (support_of(b, f0)?, support_of(b, f1)?) {
        (Some(Support::Plane(p, n)), Some(Support::Cylinder(o, a, rho)))
            if fits(p, n, o, a, rho) =>
        {
            (f0, n0, n1)
        }
        (Some(Support::Cylinder(o, a, rho)), Some(Support::Plane(p, n)))
            if fits(p, n, o, a, rho) =>
        {
            (f1, n1, n0)
        }
        _ => return Ok(None),
    };
    let to_middle = middle - centre;
    let Ok(radial) = (to_middle - up * to_middle.dot(up)).unitize() else {
        return Ok(None);
    };
    // a bore's cylinder faces its axis, a boss's away from it
    let lean = out.dot(radial);
    if lean.is_nan() || lean.abs() < 0.5 {
        return Ok(None);
    }
    Ok(Some(Arc {
        centre,
        axis,
        radius,
        plane,
        up,
        bore: lean < 0.0,
        radial,
    }))
}

/// Whether the loop of planar face `plane` that holds every edge of `picked` is the face's
/// outer loop (the kernel's: the first loop use of the face's use, as
/// [`loopuse::is_outer_loop`] reads it), with its edges; `None` where no loop holds them all.
fn rim_loop(b: &Brep, plane: FaceId, picked: &[EdgeId]) -> Result<Option<(bool, Vec<EdgeId>)>> {
    for (i, lu) in face4::upward_loopuses(b, plane, false, None)?
        .into_iter()
        .enumerate()
    {
        let mut edges = Vec::new();
        for e in loopuse::edges(b, lu, None)? {
            match e {
                Some(e) => edges.push(e),
                None => return Ok(None),
            }
        }
        if picked.iter().all(|p| edges.contains(p)) {
            return Ok(Some((i == 0, edges)));
        }
    }
    Ok(None)
}

/// What kind of wall beside the rim a face is, about the crest's axis.
enum Wall {
    /// A screw-swept wall about the axis: a thread's flank, or its root where it runs out.
    Screw,
    /// A cylinder or cone about the axis: a thread's root or crest.
    Coaxial,
    /// Any other face: no thread's.
    Other,
}

/// The kind of wall face `f` is about `cone`'s axis.
fn wall_of(b: &Brep, f: FaceId, cone: &RimCone) -> Result<Wall> {
    if screw_wall(b, f)?.is_some_and(|(o, a)| cone.about_axis(o, a)) {
        return Ok(Wall::Screw);
    }
    let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(Wall::Other);
    };
    Ok(match surface.kind() {
        SurfaceKind::Cone(c) => {
            let canonical = c.canonical();
            if cone.about_axis(canonical.origin.origin(), canonical.origin.z_axis()) {
                Wall::Coaxial
            } else {
                Wall::Other
            }
        }
        _ => Wall::Other,
    })
}

/// The axis (a point and the unit direction) of face `f`'s screw-swept wall: a B-spline net
/// that keeps the definition of a sweep by a screw motion. `None` for any other face.
fn screw_wall(b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    Ok(match surface.kept_sweep().map(ProceduralSweep::motion) {
        Some(Motion::Screw(m)) => Some((m.origin(), m.axis())),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    /// A plan on the crest of radius 5 about the z axis through the origin, of distance `d`.
    fn cone(d: f64, bore: bool) -> RimCone {
        RimCone {
            centre: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radial: Vec3::new(1.0, 0.0, 0.0),
            radius: 5.0,
            distance: d,
            depth: d,
            bore,
            section: section(5.0, d, bore),
            tolerance: 1e-9,
            zone: 1e-9,
        }
    }

    /// The section's corners, for d = 2 on r = 5 (margin 0.25): a bore's reach out to the foot
    /// on the face, 7, and in past the crest, 4.75; a boss's in to 3 and out past it, 5.25.
    /// The first two lie on the line through both feet at 45° (ρ - h = r + d for a bore, ρ + h
    /// = r - d for a boss).
    #[test]
    fn the_section_is_the_chamfers_triangle_and_its_margins() {
        assert_eq!(
            section(5.0, 2.0, true),
            [[4.75, -2.25], [7.25, 0.25], [4.75, 0.25]]
        );
        assert_eq!(
            section(5.0, 2.0, false),
            [[5.25, -2.25], [2.75, 0.25], [5.25, 0.25]]
        );
        for [rho, h] in &section(5.0, 2.0, true)[..2] {
            assert_eq!(rho - h, 7.0);
        }
        for [rho, h] in &section(5.0, 2.0, false)[..2] {
            assert_eq!(rho + h, 3.0);
        }
    }

    /// A chamfer 2 along the face and 4 down the wall (a thread's end at 26.57° to the axis):
    /// the margins are an eighth of each, 0.25 out and 0.5 up, and the first two corners lie on
    /// the cone through the feet (7, 0) and (5, -4) of a bore, (3, 0) and (5, -4) of a boss:
    /// h = 2 (ρ - 7) and h = 2 (3 - ρ). Its ring is π 2 4 (5 ± 2/3).
    #[test]
    fn an_unequal_section_runs_on_the_cone_through_both_feet() {
        assert_eq!(
            section_of(5.0, 2.0, 4.0, true),
            [[4.75, -4.5], [7.25, 0.5], [4.75, 0.5]]
        );
        assert_eq!(
            section_of(5.0, 2.0, 4.0, false),
            [[5.25, -4.5], [2.75, 0.5], [5.25, 0.5]]
        );
        for [rho, h] in &section_of(5.0, 2.0, 4.0, true)[..2] {
            assert_eq!(*h, 2.0 * (rho - 7.0));
        }
        for [rho, h] in &section_of(5.0, 2.0, 4.0, false)[..2] {
            assert_eq!(*h, 2.0 * (3.0 - rho));
        }
        let mut c = cone(2.0, true);
        c.depth = 4.0;
        let pi = std::f64::consts::PI;
        assert!((c.ring_volume() - pi * 8.0 * (5.0 + 2.0 / 3.0)).abs() < 1e-12);
    }

    /// The ring off a bore of r = 5 at d = 3: π 9 (5 + 1) = 54π; off a boss: π 9 (5 - 1) = 36π.
    /// Some material and up to the ring (and its accuracy) is the ring's; none, or a millionth
    /// more than the slack allows, is not.
    #[test]
    fn the_ring_is_the_triangle_turned_at_its_centroid() {
        let pi = std::f64::consts::PI;
        assert_eq!(cone(3.0, true).ring_volume(), 54.0 * pi);
        assert_eq!(cone(3.0, false).ring_volume(), 36.0 * pi);
        let c = cone(3.0, true);
        let ring = c.ring_volume();
        assert!(c.takes_only_the_ring(ring));
        assert!(c.takes_only_the_ring(ring * 0.5));
        assert!(!c.takes_only_the_ring(0.0));
        assert!(!c.takes_only_the_ring(-1.0));
        assert!(!c.takes_only_the_ring(ring * (1.0 + 2.0 * RING_SLACK)));
        assert!(!c.takes_only_the_ring(f64::NAN));
    }

    /// A plain hole's rim and a plain shaft's are each one whole circle: no thread crosses
    /// them, so they get no plan at any size, and no size that is not a positive number gets
    /// one either.
    /// A thread's end on a d10 shaft 20 long: the end's cone where the numbers make a section,
    /// none where the centre or the axis is not finite (or the axis has no length).
    #[test]
    fn a_threads_end_needs_a_finite_centre_and_axis() -> Result<()> {
        let mut k = Kernel::default();
        let mut shaft = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 20.0)?;
        let up = Vec3::new(0.0, 0.0, 1.0);
        let top = Point3::new(0.0, 0.0, 20.0);
        let end = |k: &Kernel, b: &mut Brep, c: Point3, a: Vec3| {
            RimCone::at_end(k, b, c, a, 5.0, 1.0, 1.0, false, f64::INFINITY)
        };
        let cone = end(&k, &mut shaft, top, up)?.expect("the end's cone");
        assert_eq!(cone.section, section(5.0, 1.0, false));
        for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(end(&k, &mut shaft, Point3::new(x, 0.0, 20.0), up)?, None);
            assert_eq!(end(&k, &mut shaft, top, Vec3::new(0.0, x, 1.0))?, None);
        }
        assert_eq!(end(&k, &mut shaft, top, Vec3::new(0.0, 0.0, 0.0))?, None);
        Ok(())
    }

    #[test]
    fn a_plain_rim_gets_no_plan() -> Result<()> {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-15.0, -15.0, 0.0), 30.0, 30.0, 30.0)?;
        let drill = create_cylinder(&mut k, Point3::new(0.0, 0.0, -1.0), 5.0, 32.0)?;
        let mut holed = crate::boolean::api_brep::boolean(
            &mut k,
            block,
            drill,
            crate::geom::a_object::BooleanOperation::Difference,
        )?
        .result;
        let mut shaft = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 20.0)?;
        for (b, z) in [(&mut holed, 30.0), (&mut shaft, 20.0)] {
            let mut rims = Vec::new();
            for e in b.edges().ids().collect::<Vec<_>>() {
                let Some(curve) = edge::evaluation_curve(b, e)? else {
                    continue;
                };
                if let Some((c, _, r)) = circle_of(&curve) {
                    if (c.z - z).abs() < 1e-9 && (r - 5.0).abs() < 1e-9 {
                        rims.push(e);
                    }
                }
            }
            assert_eq!(rims.len(), 1, "the top rim at z = {z}");
            assert!(!crosses_a_screw_wall(b, &rims)?, "z = {z}");
            assert!(!crosses_a_screw_wall(b, &[])?);
            for d in [0.5, 1.0, 2.0, 0.0, -1.0, f64::NAN, f64::INFINITY] {
                assert_eq!(plan(&k, b, &rims, d)?, None, "z = {z}, d = {d}");
            }
            assert_eq!(plan(&k, b, &[], 1.0)?, None);
        }
        Ok(())
    }

    /// A plain hole drilled in two halves (two half cylinders cut one after the other) has a
    /// wall of two cylinder faces and a rim of two arcs of one radius on them, and no thread:
    /// it gets no plan, whichever arc is picked, alone or with the other.
    #[test]
    fn a_plain_rim_of_two_arcs_on_two_cylinder_faces_gets_no_plan() -> Result<()> {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-15.0, -15.0, 0.0), 30.0, 30.0, 30.0)?;
        let mut holed = block;
        for (from, to) in [(0.0, 180.0), (180.0, 360.0)] {
            let half = crate::primitive::api_primitives::create_partial_cylinder(
                &mut k,
                Point3::new(0.0, 0.0, -1.0),
                5.0,
                32.0,
                from,
                to,
            )?;
            // without the cut's own cleanup, which would make one face of the wall's halves
            holed = crate::boolean::api_brep::boolean_with_options(
                &mut k,
                holed,
                half,
                crate::geom::a_object::BooleanOperation::Difference,
                crate::boolean::merge::MergeOptions {
                    boolean_post_process: false,
                    ..Default::default()
                },
            )?
            .result;
        }
        let mut arcs = Vec::new();
        for e in holed.edges().ids().collect::<Vec<_>>() {
            let Some(curve) = edge::evaluation_curve(&holed, e)? else {
                continue;
            };
            if let Some((c, _, r)) = circle_of(&curve) {
                if (c.z - 30.0).abs() < 1e-9 && (r - 5.0).abs() < 1e-9 {
                    arcs.push(e);
                }
            }
        }
        assert_eq!(arcs.len(), 2, "the top rim's two arcs");
        let mut walls = Vec::new();
        for &e in &arcs {
            for f in faces_of(&holed, e)? {
                if matches!(support_of(&holed, f)?, Some(Support::Cylinder(..))) {
                    walls.push(f);
                }
            }
        }
        walls.dedup();
        assert_eq!(walls.len(), 2, "the wall's two faces");
        for picked in [&arcs[..1], &arcs[1..], &arcs[..]] {
            assert!(!crosses_a_screw_wall(&holed, picked)?);
            for d in [0.5, 1.0, 2.0] {
                assert_eq!(plan(&k, &mut holed, picked, d)?, None, "d = {d}");
            }
        }
        Ok(())
    }
}
