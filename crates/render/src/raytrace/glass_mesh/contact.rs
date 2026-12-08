use super::{Stage, Task, forbidden_contact, invalid};
use crate::optical_boundary::{coplanar_edge_bad, in_triangle, opposite, predicate_domain, projection, side};
use crate::{
    ProductScene,
    job::{self, CancelToken, RaytraceOptions},
};
use cad_values::Vec3;

impl Task {
    pub(super) fn step_contact_build(&mut self, cancel: &CancelToken) -> job::Result<()> {
        let index = self.contact_index.as_mut().ok_or_else(|| invalid("missing CPU optical contact hierarchy"))?;
        if index.step(|i| self.faces.get(i).map(|face| face.p), cancel)? {
            self.stage = Stage::Contact;
        }
        Ok(())
    }

    pub(super) fn step_contact(&mut self, options: &RaytraceOptions, cancel: &CancelToken) -> job::Result<()> {
        let Some(a) = self.faces.get(self.pair.0).copied() else {
            self.contact_index = None;
            self.contact_query = None;
            self.stage = Stage::Sources;
            self.medium = 0;
            self.triangle = 0;
            self.vertex = 0;
            return Ok(());
        };
        let index = self.contact_index.as_ref().ok_or_else(|| invalid("missing CPU optical contact hierarchy"))?;
        if self.contact_query.is_none() {
            self.contact_query = Some(index.query(a.p)?);
        }
        let query = self.contact_query.as_mut().ok_or_else(|| invalid("missing CPU optical contact traversal"))?;
        match index.query_step(query, cancel)? {
            None => {
                self.contact_query = None;
                self.pair.0 += 1;
            }
            Some(Some(other)) if other > self.pair.0 => {
                let b = self.faces.get(other).ok_or_else(|| invalid("missing CPU optical contact candidate"))?;
                if forbidden_contact(a.p, b.p, a.medium == b.medium) {
                    let first = options.dielectrics.get(a.medium).map_or("unknown", |input| input.body_name.as_str());
                    let second = options.dielectrics.get(b.medium).map_or("unknown", |input| input.body_name.as_str());
                    return Err(invalid(&format!("CPU glass boundaries intersect, touch, overlap or self-intersect: {first} / {second}")));
                }
            }
            Some(_) => {}
        }
        Ok(())
    }

    pub(super) fn step_sources(&mut self, scene: &ProductScene, options: &RaytraceOptions) -> job::Result<()> {
        let Some(input) = options.dielectrics.get(self.medium) else {
            self.stage = Stage::Volume;
            self.medium = 0;
            self.vertex = 0;
            return Ok(());
        };
        let body = scene.meshes.get(input.body_index).ok_or_else(|| invalid("CPU glass source-contact body"))?;
        let Some(indices) = body.mesh.triangles.get(self.triangle) else {
            self.medium += 1;
            self.triangle = 0;
            self.vertex = 0;
            return Ok(());
        };
        let mut p = [Vec3::ZERO; 3];
        for (p, index) in p.iter_mut().zip(indices) {
            *p = *body.mesh.positions.get(*index as usize).ok_or_else(|| invalid("CPU glass source-contact vertex"))?;
        }
        let areas = options.area_lights.as_ref().map_or(0, Vec::len);
        if let Some(light) = options.area_lights.as_ref().and_then(|lights| lights.get(self.vertex)) {
            let vector = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
            let c = vector(light.center_mm);
            let u = vector(light.edge_u_mm) * 0.5;
            let v = vector(light.edge_v_mm) * 0.5;
            let q = [c - u - v, c + u - v, c + u + v, c - u + v];
            predicate_domain(&q)?;
            if forbidden_contact(p, [q[0], q[1], q[2]], false) || forbidden_contact(p, [q[0], q[2], q[3]], false) {
                return Err(invalid("CPU glass cannot touch an analytic area emitter"));
            }
            self.vertex += 1;
        } else if let Some(light) = self.vertex.checked_sub(areas).and_then(|at| options.punctual_lights.as_ref().and_then(|lights| lights.get(at))) {
            let q = Vec3::new(light.position_mm[0], light.position_mm[1], light.position_mm[2]);
            predicate_domain(&[q])?;
            if side(p, q) == 0.0 && in_triangle(p, q, projection(p)) {
                return Err(invalid("CPU point or spot source lies on a glass boundary"));
            }
            self.vertex += 1;
        } else {
            self.triangle += 1;
            self.vertex = 0;
        }
        Ok(())
    }
}

/// Source-plane exclusion is limited to the producing body and the exact f64
/// plane, so a parallel opposite interface or another body's occluder remains.
pub(in crate::raytrace) fn same_plane(a: [Vec3; 3], b: [Vec3; 3]) -> bool {
    b.into_iter().all(|p| side(a, p) == 0.0)
}

/// Exact contact between a finite pre-clip segment and one optical triangle.
/// Touches, endpoints and coplanar stretches count: none is silently classified
/// as a constant medium. The existing camera's clipped projection is not changed.
pub(in crate::raytrace) fn origin_segment_contact(t: [Vec3; 3], a: Vec3, b: Vec3) -> job::Result<bool> {
    predicate_domain(&[a, b])?;
    let sa = side(t, a);
    let sb = side(t, b);
    if (sa > 0.0 && sb > 0.0) || (sa < 0.0 && sb < 0.0) {
        return Ok(false);
    }
    let drop = projection(t);
    if (sa == 0.0 && in_triangle(t, a, drop)) || (sb == 0.0 && in_triangle(t, b, drop)) {
        return Ok(true);
    }
    if opposite(sa, sb) {
        let signs = [side([a, b, t[0]], t[1]), side([a, b, t[1]], t[2]), side([a, b, t[2]], t[0])];
        return Ok(!signs.iter().any(|s| *s < 0.0) || !signs.iter().any(|s| *s > 0.0));
    }
    if sa == 0.0 && sb == 0.0 {
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            if coplanar_edge_bad([[a, b], [t[i], t[j]]], [t, t], false, drop) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A scattered origin must not round back onto its producing/endpoint plane.
/// This conservative precision check uses the same exact predicate domain as
/// the certificate; it never nudges a point to manufacture an interior sample.
pub(in crate::raytrace) fn origin_on_plane(triangle: [Vec3; 3], point: Vec3) -> job::Result<bool> {
    predicate_domain(&triangle)?;
    predicate_domain(&[point])?;
    Ok(side(triangle, point) == 0.0)
}
