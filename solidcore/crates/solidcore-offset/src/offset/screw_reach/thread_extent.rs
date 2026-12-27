//! Physical exclusion of stationary faces outside the edited thread.

use super::{boxed, dot, Box3, Kernel, Result, Vec3};
use crate::geom::{extent1d::Extent1d, extent2d::Extent2d, extent3d::Extent3d, vector2d::Point2};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::query::face::p2::{face_vertices, point_classify, PointClassifyOptions};
use crate::surface::offset_definition::OffsetDefinition;
use crate::surface::plane::Plane;
use crate::surface::procedural_blend::BlendNet;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{edge, face::p2 as face_query, topology_traverser, vertex, Brep, FaceId};
use solidcore_kernel::blend::fillet_section::interval::Ivl;

pub(super) struct ThreadExtent {
    pub origin: Vec3,
    pub axis: Vec3,
    pub axial: Box3,
    pub transverse: [Box3; 2],
    pub radius: f64,
    pub height: Ivl,
}

/// A finite planar face is contained in the convex hull of its boundary.
pub(super) fn boundary_box(
    k: &Kernel,
    body: &Brep,
    edges: &[crate::topology::EdgeId],
) -> Result<Option<Extent3d>> {
    let mut boundary = Extent3d::new();
    for &id in edges {
        let Some(curve) = edge::curve(body, id)? else {
            return Ok(None);
        };
        let Some(bounds) = curve.certified_bounding_box(k, &edge::interval(body, id)?)? else {
            return Ok(None);
        };
        boundary = boundary.union(&bounds);
    }
    Ok(boundary.is_defined().then_some(boundary))
}

fn radial_range(x: Ivl, y: Ivl) -> Ivl {
    let (a, b) = (Ivl::new(x.mig(), x.mag()), Ivl::new(y.mig(), y.mag()));
    (a * a + b * b).sqrt()
}

impl ThreadExtent {
    fn transverse(&self, [x, y, z]: [Ivl; 3]) -> [Ivl; 2] {
        if ![Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].contains(&self.axis) {
            return self.transverse.map(|e| dot([x, y, z], e));
        }
        if self.axis.x != 0.0 {
            [y, z]
        } else if self.axis.y != 0.0 {
            [x, z]
        } else {
            [x, y]
        }
    }

    fn coordinates(&self, face: &Extent3d, zone: f64) -> [Ivl; 3] {
        let [x, y, z] = boxed(self.origin.to_array());
        let coordinate = |i, position| {
            Ivl::new(face.min_at(i), face.max_at(i)) - position + Ivl::new(-zone, zone)
        };
        [coordinate(0, x), coordinate(1, y), coordinate(2, z)]
    }

    fn clears(&self, face: &Extent3d, zone: f64) -> bool {
        if !(face.is_defined() && zone.is_finite() && zone >= 0.0) {
            return false;
        }
        let bounds = self.coordinates(face, zone);
        let axial = dot(bounds, self.axial);
        let [u, v] = self.transverse(bounds);
        axial.lo > self.height.hi
            || axial.hi < self.height.lo
            || radial_range(u, v).lo > self.radius
    }

    /// The caller passes only unmoved faces outside the thread's adjacent set.
    pub(super) fn clears_face(
        &self,
        k: &Kernel,
        body: &Brep,
        face: FaceId,
        scratch: &mut Option<Brep>,
    ) -> Result<bool> {
        let Some(surface) = face_query::surface(body, face)? else {
            return Ok(false);
        };
        let bound = surface.certified_bound();
        if !(bound.is_finite() && bound >= 0.0)
            || (bound == 0.0 && surface.net_is_fitted())
            || surface
                .offset_definition()
                .is_some_and(OffsetDefinition::is_uncertified)
        {
            return Ok(false);
        }
        if crate::query::face::p1::proved_bounding_box(k, body, face, scratch)?
            .is_some_and(|extent| self.clears(&extent, bound))
        {
            return Ok(true);
        }
        let edges = topology_traverser::face_edges(body, face)?;
        let mut tolerance = body.tolerance().max(face_query::tolerance(body, face)?);
        for id in face_vertices(body, face, false, None)? {
            tolerance = tolerance.max(vertex::tolerance(body, id)?);
        }
        for &id in &edges {
            tolerance = tolerance.max(edge::tolerance(body, id)?);
        }
        let zone = crate::geom::tol::zone_tol3d(k, 2.0 * tolerance);
        match surface.kind_with_nurb(k)? {
            SurfaceKind::Plane(plane) => {
                self.clears_planar_face(k, body, face, plane, &edges, zone, scratch)
            }
            SurfaceKind::BallPatch(ball) => {
                let b = boxed(ball.centre().to_array())
                    .map(|x| x + Ivl::new(-ball.radius(), ball.radius()));
                let [x, y, z] = b;
                Ok(self.clears(
                    &Extent3d::from_bounds(x.lo, y.lo, z.lo, x.hi, y.hi, z.hi),
                    zone,
                ))
            }
            _ => self.clears_surface(k, surface, (Ivl::from(zone) + Ivl::from(bound)).hi),
        }
    }

    /// A finite planar face is within its boundary box. Inside that box, the
    /// part of its plane that projects into the thread disk is connected if
    /// the projection is invertible. If every boundary curve stays outside
    /// the disk, a single interior witness decides the material side.
    fn clears_planar_face(
        &self,
        k: &Kernel,
        body: &Brep,
        face: FaceId,
        plane: &Plane,
        edges: &[crate::topology::EdgeId],
        zone: f64,
        scratch: &mut Option<Brep>,
    ) -> Result<bool> {
        if edges.is_empty() || face_query::outer_loops(body, face)?.len() != 1 {
            return Ok(false);
        }
        let Some(boundary) = boundary_box(k, body, edges)? else {
            return Ok(false);
        };
        if self.clears(&boundary, zone) {
            return Ok(true);
        }
        let origin = super::subtract(
            boxed(self.origin.to_array()),
            boxed(plane.position().origin().to_array()),
        );
        let [px, py] = self.transverse(origin);
        let [ux, uy] = self.transverse(
            boxed(plane.position().x_axis().to_array())
                .map(|value| value * Ivl::from(plane.uv_scale().x)),
        );
        let [vx, vy] = self.transverse(
            boxed(plane.position().y_axis().to_array())
                .map(|value| value * Ivl::from(plane.uv_scale().y)),
        );
        let determinant = ux * vy - uy * vx;
        if determinant.mig() == 0.0 {
            return Ok(false);
        }
        let u = ((px * vy - py * vx) / determinant).mid();
        let v = ((py * ux - px * uy) / determinant).mid();
        if !u.is_finite() || !v.is_finite() {
            return Ok(false);
        }
        let rx = Ivl::from(u) * ux + Ivl::from(v) * vx - px;
        let ry = Ivl::from(u) * uy + Ivl::from(v) * vy - py;
        if radial_range(rx, ry).hi >= self.radius {
            return Ok(false);
        }
        if !self.surrounded_by(k, body, edges, zone)? {
            return Ok(false);
        }
        if scratch.is_none() {
            *scratch = Some(body.clone_for_trial()?);
        }
        let Some(trial) = scratch.as_mut() else {
            return Ok(false);
        };
        let mut classification = PointClassification::new(0.0);
        point_classify(
            k,
            trial,
            face,
            Point2::new(u, v),
            &mut classification,
            PointClassifyOptions::default(),
        )?;
        Ok(classification.point_class() == PointClassType::Unknown)
    }

    /// Whether every point of `edges` is farther from the axis than the thread, with `zone`
    /// about each edge.
    fn surrounded_by(
        &self,
        k: &Kernel,
        body: &Brep,
        edges: &[crate::topology::EdgeId],
        zone: f64,
    ) -> Result<bool> {
        for &id in edges {
            let Some(curve) = edge::curve(body, id)? else {
                return Ok(false);
            };
            let mut cells = vec![(edge::interval(body, id)?, 0)];
            while let Some((cell, depth)) = cells.pop() {
                k.check_cancelled("thread_extent::surrounded_by")?;
                let Some(bounds) = curve.certified_bounding_box(k, &cell)? else {
                    return Ok(false);
                };
                let [x, y] = self.transverse(self.coordinates(&bounds, zone));
                if radial_range(x, y).lo > self.radius {
                    continue;
                }
                let mid = cell.mid();
                if depth >= 8 || !(cell.min() < mid && mid < cell.max()) {
                    return Ok(false);
                }
                cells.push((Extent1d::from_min_max(cell.min(), mid), depth + 1));
                cells.push((Extent1d::from_min_max(mid, cell.max()), depth + 1));
            }
        }
        Ok(true)
    }

    /// Whether the end plane `face` meets the thread's chamfer `cone` and nothing else within
    /// the extent: all its other edges run outside it, so the mouth moves over plain material.
    pub(super) fn surrounded_by_rest_of(
        &self,
        k: &Kernel,
        body: &Brep,
        face: FaceId,
        cone: FaceId,
    ) -> Result<bool> {
        let mouth = topology_traverser::face_edges(body, cone)?;
        let mut edges = topology_traverser::face_edges(body, face)?;
        edges.retain(|edge| !mouth.contains(edge));
        let mut tolerance = body.tolerance().max(face_query::tolerance(body, face)?);
        for &id in &edges {
            tolerance = tolerance.max(edge::tolerance(body, id)?);
        }
        let zone = crate::geom::tol::zone_tol3d(k, 2.0 * tolerance);
        self.surrounded_by(k, body, &edges, zone)
    }

    fn clears_surface(&self, k: &Kernel, surface: &Surface, zone: f64) -> Result<bool> {
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let blend = surface.procedural_blend();
        let sweep = surface.procedural_sweep();
        let net = blend.map(|blend| blend.net());
        let mut cells = vec![(domain, 0)];
        while let Some((cell, depth)) = cells.pop() {
            k.check_cancelled("thread_extent::clears_surface")?;
            let bounds = match net {
                Some(BlendNet::Approx(net)) => net.piece_box(&cell),
                Some(BlendNet::Exact(exact)) => exact.certified_bounding_box(k, &cell)?,
                None => match sweep {
                    Some(sweep) => sweep.net().piece_box(&cell),
                    None => surface.certified_bounding_box(k, &cell)?,
                },
            };
            let Some(bounds) = bounds else {
                return Ok(false);
            };
            if self.clears(&bounds, zone) {
                continue;
            }
            if depth >= 10 {
                return Ok(false);
            }
            let (u0, v0, u1, v1) = (cell.u_min(), cell.v_min(), cell.u_max(), cell.v_max());
            let (u, v) = ((u0 + u1) * 0.5, (v0 + v1) * 0.5);
            let parts = if depth % 2 == 0 && u0 < u && u < u1 {
                [
                    Extent2d::from_bounds(u0, v0, u, v1),
                    Extent2d::from_bounds(u, v0, u1, v1),
                ]
            } else if v0 < v && v < v1 {
                [
                    Extent2d::from_bounds(u0, v0, u1, v),
                    Extent2d::from_bounds(u0, v, u1, v1),
                ]
            } else {
                return Ok(false);
            };
            cells.extend(parts.map(|part| (part, depth + 1)));
        }
        Ok(true)
    }
}
