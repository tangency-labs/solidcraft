//! Whether a body's faces are all clear of a round pencil of space, from the body's exact
//! surfaces and edges (never its mesh): the proof a hole callout takes to skip measuring the
//! material in a hole's space (`solidcraft-doc`, `drawing::hole_callout`).

use solidcore_record::Vec3;
use solidcore_record::brep::blend::BlendDefinition;
use solidcore_record::brep::{Brep, Curve, Face, Loop, Surface};
use solidcraft_geom::Aabb3;

use crate::Body;

type V3 = [f64; 3];

/// How far an axis may stray from parallel (radians) and still be taken as parallel.
const PARALLEL: f64 = 1e-9;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn len2(a: f64, b: f64) -> f64 {
    let m = a.abs().max(b.abs());
    if m == 0.0 || !m.is_finite() {
        return m;
    }
    let (x, y) = (a / m, b / m);
    m * (x * x + y * y).sqrt()
}

fn unit(a: V3) -> Option<V3> {
    let l = len(a);
    (l.is_finite() && l > 1e-12).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

fn along(p: V3, d: V3, t: f64) -> V3 {
    [p[0] + d[0] * t, p[1] + d[1] * t, p[2] + d[2] * t]
}

fn finite(v: V3) -> bool {
    v.iter().all(|x| x.is_finite())
}

impl Body {
    /// Whether every face of this body is proved to lie more than `margin` from the solid
    /// cylinder of `radius` about the axis segment `top` to `bottom`, and no material of the
    /// body is inside it unless the body swallows it: `true` only when proved, `false` for any
    /// doubt (a mesh body, a tolerance not far under `margin`, a surface or edge it does not
    /// read, a failure of the kernel).
    ///
    /// Each face is placed by its exact surface, which holds the face:
    /// - a plane with the whole cylinder on one side of it by more than `margin`;
    /// - a cylinder with an axis parallel to the segment, with the pencil inside it or outside it
    ///   by more than `margin`;
    /// - a plane square to the axis that the segment crosses, by its trim: every edge of the face
    ///   (lines and circles) is more than `radius + margin` from the point `c` where the plane
    ///   meets the axis, so the disc of `radius` about `c` (all the cylinder there is in the
    ///   plane) is wholly in the face or wholly out of it, and the kernel says `c` is not on the
    ///   face (`point_lies_on_face`).
    ///
    /// Nothing else is placed (cone, sphere, torus, spline, a tilted plane across the axis).
    /// The pencil's inside is connected, so with every face clear of it, it is wholly inside
    /// the material or wholly outside it: the caller must have a point of it (on the axis) that
    /// is not in the material to conclude that the body holds none of it.
    pub fn faces_clear_of_cylinder(&self, top: Vec3, bottom: Vec3, radius: f64, margin: f64) -> bool {
        let (top, bottom) = ([top.x, top.y, top.z], [bottom.x, bottom.y, bottom.z]);
        let tol = self.tolerance();
        if self.is_mesh() || !(tol.is_finite() && tol <= margin / 4.0) || !(radius.is_finite() && radius > 0.0 && margin.is_finite() && margin > 0.0)
        {
            return false;
        }
        let record = self.record();
        if !(record.tolerance.is_finite() && record.tolerance <= margin / 4.0) || !finite(top) || !finite(bottom) {
            return false;
        }
        let span = sub(bottom, top);
        let Some(a) = unit(span) else { return false };
        let pencil = Pencil { top, bottom, a, length: len(span), radius, margin };
        record.faces.iter().enumerate().all(|(i, face)| self.face_clear(record, i, face, &pencil))
    }

    fn face_clear(&self, record: &Brep, i: usize, face: &Face, p: &Pencil) -> bool {
        match &face.surface {
            Surface::Plane { origin, u_axis, v_axis } => {
                if !(finite(*origin) && finite(*u_axis) && finite(*v_axis)) {
                    return false;
                }
                let Some(n) = unit(cross(*u_axis, *v_axis)) else { return false };
                // How far the axis's ends are from the plane, and how far the round side goes
                // either way of that.
                let (s_top, s_bottom) = (dot(n, sub(p.top, *origin)), dot(n, sub(p.bottom, *origin)));
                let tilt = len(cross(n, p.a));
                let spread = p.radius * tilt;
                if s_top.min(s_bottom) - spread > p.margin || s_top.max(s_bottom) + spread < -p.margin {
                    return true;
                }
                // A plane across the pencil: only one square to the axis is read, by its trim.
                let cos = dot(n, p.a);
                if !(tilt <= PARALLEL && cos.abs() > 0.5) {
                    return false;
                }
                let c = along(p.top, p.a, -s_top / cos);
                if !finite(c) {
                    return false;
                }
                let near = p.radius + p.margin;
                for l in &face.loops {
                    let Loop::Edges { edges } = l else { return false };
                    for oe in edges {
                        let Some(edge) = usize::try_from(oe.edge).ok().and_then(|k| record.edges.get(k)) else { return false };
                        if !edge_beyond(&edge.curve, c, p.a, near) {
                            return false;
                        }
                    }
                }
                matches!(self.point_lies_on_face(i, Vec3::new(c[0], c[1], c[2]), p.margin), Ok(None))
            }
            Surface::Cylinder { frame, radius } => {
                if !(finite(frame.origin) && finite(frame.x_axis) && finite(frame.y_axis) && radius.is_finite() && *radius > 0.0) {
                    return false;
                }
                let Some(z) = unit(cross(frame.x_axis, frame.y_axis)) else { return false };
                let tilt = len(cross(z, p.a));
                if tilt > PARALLEL {
                    return false;
                }
                let d = len(cross(sub(frame.origin, p.top), p.a));
                let drift = tilt * p.length;
                radius - (d + p.radius + drift) > p.margin || (d - p.radius - drift) - radius > p.margin
            }
            _ => false,
        }
    }

    /// Whether every face of this body is proved to lie clear of the run-on cylinder (`radius`
    /// about the axis segment from `origin` to `origin + normal * top`, strictly above
    /// `(p - origin) · normal > plane_limit`) within `column_box`: `true` only when every face is
    /// proved either disjoint from `column_box` (grown by `margin` plus the face's geometric
    /// tolerance), wholly at or below `plane_limit` along `normal`, or radially clear of the
    /// cylinder.
    ///
    /// Combined with a point inside the upper cylinder (`(p - origin) · normal > plane_limit`)
    /// classifying outside the body, this proves no material of the body enters the run-on column
    /// above `plane_limit`, so a hole's run-on check can skip `boolean(Intersect)` even when
    /// distant features (such as cylindrical lugs 15 mm away) raise the whole body's bounding box
    /// above the entry plane (#2974). `false` for any doubt (mesh body, non-finite inputs, or any
    /// face whose surface/edges cannot be bounded with certainty).
    pub fn faces_clear_above_plane_in_box(
        &self,
        origin: Vec3,
        normal: Vec3,
        radius: f64,
        top: f64,
        column_box: Aabb3,
        plane_limit: f64,
        margin: f64,
    ) -> bool {
        if self.is_mesh()
            || column_box.is_empty()
            || !vec3_finite(column_box.min)
            || !vec3_finite(column_box.max)
            || !(radius.is_finite() && radius > 0.0)
            || !(top.is_finite() && top > 0.0)
            || !(plane_limit.is_finite() && plane_limit >= 0.0)
            || !(margin.is_finite() && margin > 0.0)
        {
            return false;
        }
        let o = [origin.x, origin.y, origin.z];
        let n_raw = [normal.x, normal.y, normal.z];
        if !finite(o) || !finite(n_raw) {
            return false;
        }
        let Some(n) = unit(n_raw) else { return false };
        // A body another kernel holds: its kernel's proof, so no record of it is made.
        let column = solidcraft_kernel_api::RunOnColumn {
            origin: o,
            normal: n,
            radius,
            top,
            column_min: [column_box.min.x, column_box.min.y, column_box.min.z],
            column_max: [column_box.max.x, column_box.max.y, column_box.max.z],
            plane_limit,
            margin,
        };
        match self
            .held_body()
            .map(|held| crate::guard("run-on clearance", || held.faces_clear_of_run_on(&column).transpose().map_err(crate::KernelError::from)))
        {
            Some(Ok(Some(clear))) => return clear,
            Some(Err(e)) => log::warn!("the body's kernel gives no run-on clearance ({e}); its record answers"),
            Some(Ok(None)) | None => {}
        }
        let record = self.kernel_record();
        if !(record.tolerance.is_finite() && record.tolerance >= 0.0) {
            return false;
        }
        let face_margin = margin + record.tolerance;
        if !face_margin.is_finite() {
            return false;
        }
        let col = RunOnColumn { o, n, radius, top, box3: column_box, plane_limit, margin: face_margin };
        record.faces.iter().all(|face| face_clear_of_run_on(record, face, &col))
    }
}

/// The pencil: the axis from `top` to `bottom` (unit direction `a`, `length` long), its radius
/// and the margin the faces must clear it by.
struct Pencil {
    top: V3,
    bottom: V3,
    a: V3,
    length: f64,
    radius: f64,
    margin: f64,
}

/// Whether the curve (the whole line or circle it is a piece of) is more than `near` from the
/// point `c` on the axis `a`: a line by its distance, a circle square to the axis by its radius
/// and the distance of its centre from the axis.
fn edge_beyond(curve: &Curve, c: V3, a: V3, near: f64) -> bool {
    match curve {
        Curve::Line { start, end } => {
            if !(finite(*start) && finite(*end)) {
                return false;
            }
            let Some(d) = unit(sub(*end, *start)) else { return false };
            let dist = len(cross(sub(c, *start), d));
            dist.is_finite() && dist > near
        }
        Curve::Circle { frame, radius } => {
            if !(finite(frame.origin) && finite(frame.x_axis) && finite(frame.y_axis) && radius.is_finite() && *radius > 0.0) {
                return false;
            }
            let Some(z) = unit(cross(frame.x_axis, frame.y_axis)) else { return false };
            if len(cross(z, a)) > PARALLEL {
                return false;
            }
            let lateral = len(cross(sub(frame.origin, c), a));
            lateral.is_finite() && (lateral - radius).abs() > near
        }
        _ => false,
    }
}

fn vec3_finite(p: Vec3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

/// The run-on column tested by [`Body::faces_clear_above_plane_in_box`].
struct RunOnColumn {
    o: V3,
    n: V3,
    radius: f64,
    top: f64,
    box3: Aabb3,
    plane_limit: f64,
    margin: f64,
}

/// Whether `aabb` (holding every point of a face within `extra_bound` of its exact geometry) is
/// proved clear of `col`: either disjoint from `col.box3` after inflating by
/// `col.margin + extra_bound`, or wholly at or below `col.plane_limit` along `col.n` after
/// inflating by `record_tol + extra_bound`.
fn aabb_clear_of_run_on(aabb: Aabb3, extra_bound: f64, record_tol: f64, col: &RunOnColumn) -> bool {
    if aabb.is_empty() || !vec3_finite(aabb.min) || !vec3_finite(aabb.max) || !(extra_bound.is_finite() && extra_bound >= 0.0) {
        return false;
    }
    let box_pad = col.margin + extra_bound;
    if box_pad.is_finite() {
        let grown = aabb.inflated(box_pad);
        if vec3_finite(grown.min) && vec3_finite(grown.max) && !grown.meets(&col.box3) {
            return true;
        }
    }
    let plane_pad = record_tol + extra_bound;
    if !plane_pad.is_finite() {
        return false;
    }
    let grown = aabb.inflated(plane_pad);
    if !(vec3_finite(grown.min) && vec3_finite(grown.max)) {
        return false;
    }
    let mx = if col.n[0] >= 0.0 { grown.max.x } else { grown.min.x };
    let my = if col.n[1] >= 0.0 { grown.max.y } else { grown.min.y };
    let mz = if col.n[2] >= 0.0 { grown.max.z } else { grown.min.z };
    let top_dot = (mx - col.o[0]) * col.n[0] + (my - col.o[1]) * col.n[1] + (mz - col.o[2]) * col.n[2];
    top_dot.is_finite() && top_dot <= col.plane_limit
}

/// Extra deviation bound between a face's stored `nurbs` net and its procedural definition, or
/// `None` when the net's deviation is not directly stored on the record.
pub(crate) fn face_nurbs_extra_bound(surface: &Surface) -> Option<f64> {
    match surface {
        Surface::Blend { definition } => match definition.as_ref() {
            BlendDefinition::ExactRound(_) => Some(0.0),
            BlendDefinition::Procedural(r) if r.bound.is_finite() && r.bound >= 0.0 => Some(r.bound),
            BlendDefinition::Offset(r) if r.bound.is_finite() && r.bound >= 0.0 => Some(r.bound),
            _ => None,
        },
        Surface::Sweep { definition } => (definition.bound.is_finite() && definition.bound >= 0.0).then_some(definition.bound),
        _ => Some(0.0),
    }
}

/// Certified convex-hull AABB of a B-spline or positive-weight rational B-spline surface.
pub(crate) fn nurbs_surface_aabb(surface: &Surface) -> Option<Aabb3> {
    let mut bb = Aabb3::EMPTY;
    match surface {
        Surface::Spline { points, .. } => {
            if points.is_empty() {
                return None;
            }
            for row in points {
                if row.is_empty() {
                    return None;
                }
                for &[x, y, z] in row {
                    if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                        return None;
                    }
                    bb.add(Vec3::new(x, y, z));
                }
            }
        }
        Surface::RationalSpline { homogeneous, .. } => {
            if homogeneous.is_empty() {
                return None;
            }
            for row in homogeneous {
                if row.is_empty() {
                    return None;
                }
                for &[xw, yw, zw, w] in row {
                    if !(xw.is_finite() && yw.is_finite() && zw.is_finite() && w.is_finite() && w > 0.0) {
                        return None;
                    }
                    let p = Vec3::new(xw / w, yw / w, zw / w);
                    if !vec3_finite(p) {
                        return None;
                    }
                    bb.add(p);
                }
            }
        }
        _ => return None,
    }
    (!bb.is_empty() && vec3_finite(bb.min) && vec3_finite(bb.max)).then_some(bb)
}

/// Certified AABB of a 3D record curve over `interval`.
fn curve_aabb(curve: &Curve, interval: [f64; 2], depth: usize) -> Option<Aabb3> {
    if depth > 4 {
        return None;
    }
    let mut bb = Aabb3::EMPTY;
    match curve {
        Curve::Line { start, end } => {
            let [t0, t1] = interval;
            if !(finite(*start) && finite(*end) && t0.is_finite() && t1.is_finite()) {
                return None;
            }
            let d = sub(*end, *start);
            let p0 = along(*start, d, t0);
            let p1 = along(*start, d, t1);
            if !(finite(p0) && finite(p1)) {
                return None;
            }
            bb.add(Vec3::new(p0[0], p0[1], p0[2]));
            bb.add(Vec3::new(p1[0], p1[1], p1[2]));
        }
        Curve::Circle { frame, radius } => {
            if !(finite(frame.origin) && finite(frame.x_axis) && finite(frame.y_axis) && radius.is_finite() && *radius >= 0.0) {
                return None;
            }
            let ex = radius * len2(frame.x_axis[0], frame.y_axis[0]);
            let ey = radius * len2(frame.x_axis[1], frame.y_axis[1]);
            let ez = radius * len2(frame.x_axis[2], frame.y_axis[2]);
            let lo = Vec3::new(frame.origin[0] - ex, frame.origin[1] - ey, frame.origin[2] - ez);
            let hi = Vec3::new(frame.origin[0] + ex, frame.origin[1] + ey, frame.origin[2] + ez);
            if !(vec3_finite(lo) && vec3_finite(hi)) {
                return None;
            }
            bb.add(lo);
            bb.add(hi);
        }
        Curve::Ellipse { frame, radii: [rx, ry] } => {
            if !(finite(frame.origin) && finite(frame.x_axis) && finite(frame.y_axis) && rx.is_finite() && ry.is_finite() && *rx >= 0.0 && *ry >= 0.0)
            {
                return None;
            }
            let ex = len2(rx * frame.x_axis[0], ry * frame.y_axis[0]);
            let ey = len2(rx * frame.x_axis[1], ry * frame.y_axis[1]);
            let ez = len2(rx * frame.x_axis[2], ry * frame.y_axis[2]);
            let lo = Vec3::new(frame.origin[0] - ex, frame.origin[1] - ey, frame.origin[2] - ez);
            let hi = Vec3::new(frame.origin[0] + ex, frame.origin[1] + ey, frame.origin[2] + ez);
            if !(vec3_finite(lo) && vec3_finite(hi)) {
                return None;
            }
            bb.add(lo);
            bb.add(hi);
        }
        Curve::Polyline { points } | Curve::Spline { points, .. } => {
            if points.is_empty() {
                return None;
            }
            for &[x, y, z] in points {
                if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                    return None;
                }
                bb.add(Vec3::new(x, y, z));
            }
        }
        Curve::RationalSpline { homogeneous, .. } => {
            if homogeneous.is_empty() {
                return None;
            }
            for &[xw, yw, zw, w] in homogeneous {
                if !(xw.is_finite() && yw.is_finite() && zw.is_finite() && w.is_finite() && w > 0.0) {
                    return None;
                }
                let p = Vec3::new(xw / w, yw / w, zw / w);
                if !vec3_finite(p) {
                    return None;
                }
                bb.add(p);
            }
        }
        Curve::SurfaceIntersection { leader, tolerance, .. } => {
            if !(tolerance.is_finite() && *tolerance >= 0.0) {
                return None;
            }
            let inner = curve_aabb(leader, interval, depth + 1)?;
            bb = inner.inflated(*tolerance);
        }
    }
    (!bb.is_empty() && vec3_finite(bb.min) && vec3_finite(bb.max)).then_some(bb)
}

/// Certified AABB of all boundary loops (edges and vertices, each grown by its own tolerance) of
/// `face`.
fn face_loops_aabb(record: &Brep, face: &Face) -> Option<Aabb3> {
    if face.loops.is_empty() {
        return None;
    }
    let mut bb = Aabb3::EMPTY;
    let add_vertex = |bb: &mut Aabb3, idx: u32| -> Option<()> {
        let v = record.vertices.get(usize::try_from(idx).ok()?)?;
        if !(finite(v.point) && v.tolerance.is_finite() && v.tolerance >= 0.0) {
            return None;
        }
        let p = Vec3::new(v.point[0], v.point[1], v.point[2]);
        let vb = Aabb3 { min: p, max: p }.inflated(v.tolerance);
        *bb = bb.union(&vb);
        Some(())
    };
    for l in &face.loops {
        match l {
            Loop::Vertex { vertex } => add_vertex(&mut bb, *vertex)?,
            Loop::Edges { edges } => {
                for oe in edges {
                    let edge = record.edges.get(usize::try_from(oe.edge).ok()?)?;
                    if !(edge.tolerance.is_finite() && edge.tolerance >= 0.0) {
                        return None;
                    }
                    let eb =
                        edge.nurbs.as_ref().and_then(|n| curve_aabb(n, edge.interval, 0)).or_else(|| curve_aabb(&edge.curve, edge.interval, 0))?;
                    bb = bb.union(&eb.inflated(edge.tolerance));
                    add_vertex(&mut bb, edge.vertices[0])?;
                    add_vertex(&mut bb, edge.vertices[1])?;
                }
            }
        }
    }
    (!bb.is_empty() && vec3_finite(bb.min) && vec3_finite(bb.max)).then_some(bb)
}

/// Whether `face` is proved clear of `col` strictly above `col.plane_limit`.
fn face_clear_of_run_on(record: &Brep, face: &Face, col: &RunOnColumn) -> bool {
    // 1. Analytic checks that need no boundary walk and resolve planes and cylinders in O(1).
    match &face.surface {
        Surface::Plane { origin, u_axis, v_axis } => {
            if plane_clear_of_run_on(*origin, *u_axis, *v_axis, record.tolerance, col) {
                return true;
            }
            if let Some(bb) = face_loops_aabb(record, face)
                && aabb_clear_of_run_on(bb, 0.0, record.tolerance, col)
            {
                return true;
            }
        }
        Surface::PlaneThrough { origin, u_point, v_point } => {
            if plane_clear_of_run_on(*origin, sub(*u_point, *origin), sub(*v_point, *origin), record.tolerance, col) {
                return true;
            }
            if let Some(bb) = face_loops_aabb(record, face)
                && aabb_clear_of_run_on(bb, 0.0, record.tolerance, col)
            {
                return true;
            }
        }
        Surface::Cylinder { frame, radius } => {
            if finite(frame.origin)
                && finite(frame.x_axis)
                && finite(frame.y_axis)
                && radius.is_finite()
                && *radius > 0.0
                && let Some(z) = unit(cross(frame.x_axis, frame.y_axis))
            {
                let c_cross = cross(z, col.n);
                let tilt = len(c_cross);
                if tilt <= PARALLEL {
                    // Perpendicular distance from `col.o` to the cylinder axis `frame.origin + s * z`
                    // (invariant to axial offset of `frame.origin` along `z`); moving along `col.n`
                    // by `t in [0, col.top]` changes this distance by at most `tilt * col.top`.
                    let d = len(cross(sub(frame.origin, col.o), z));
                    let drift = tilt * col.top;
                    if d.is_finite()
                        && drift.is_finite()
                        && ((d - col.radius - drift) - *radius > col.margin || *radius - (d + col.radius + drift) > col.margin)
                    {
                        return true;
                    }
                } else if let Some(sep_dir) = unit(c_cross) {
                    let sep = dot(sub(frame.origin, col.o), sep_dir).abs();
                    if sep.is_finite() && sep - *radius - col.radius > col.margin {
                        return true;
                    }
                }
                // Finite axial slice from the cylinder face's boundary loops.
                if let Some(eb) = face_loops_aabb(record, face)
                    && let Some(cyl_bb) = cylinder_slice_aabb(frame.origin, z, *radius, eb)
                    && aabb_clear_of_run_on(cyl_bb, 0.0, record.tolerance, col)
                {
                    return true;
                }
            }
        }
        Surface::Sphere { frame, radius } if sphere_clear_of_run_on(frame.origin, *radius, record.tolerance, col) => {
            return true;
        }
        Surface::BallPatch { center, radius } if sphere_clear_of_run_on(*center, *radius, record.tolerance, col) => {
            return true;
        }
        Surface::Torus { frame, major_radius, minor_radius, .. }
            if major_radius.is_finite()
                && minor_radius.is_finite()
                && *major_radius >= 0.0
                && *minor_radius >= 0.0
                && sphere_clear_of_run_on(frame.origin, major_radius + minor_radius, record.tolerance, col) =>
        {
            return true;
        }
        _ => {}
    }
    // 2. Certified NURBS control-point convex-hull AABB (covers blends, fillets, sweeps,
    // splines, and analytic faces that carry a NURBS form).
    if let Some(extra) = face_nurbs_extra_bound(&face.surface)
        && let Some(bb) = face.nurbs.as_ref().and_then(nurbs_surface_aabb).or_else(|| nurbs_surface_aabb(&face.surface))
        && aabb_clear_of_run_on(bb, extra, record.tolerance, col)
    {
        return true;
    }
    false
}

/// Whether the infinite plane `(po, u_axis × v_axis)` is clear of `col` (either strictly on one
/// side of the whole cylinder, or parallel to `col.n` at or below `col.plane_limit`).
fn plane_clear_of_run_on(po: V3, u_axis: V3, v_axis: V3, record_tol: f64, col: &RunOnColumn) -> bool {
    if !(finite(po) && finite(u_axis) && finite(v_axis)) {
        return false;
    }
    let Some(pn) = unit(cross(u_axis, v_axis)) else { return false };
    let top_pt = along(col.o, col.n, col.top);
    let (s0, s1) = (dot(pn, sub(col.o, po)), dot(pn, sub(top_pt, po)));
    let tilt = len(cross(pn, col.n));
    let spread = col.radius * tilt;
    if s0.min(s1) - spread > col.margin || s0.max(s1) + spread < -col.margin {
        return true;
    }
    if tilt <= PARALLEL {
        let h = dot(sub(po, col.o), col.n);
        if h.is_finite() && h + record_tol <= col.plane_limit {
            return true;
        }
    }
    false
}

/// Exact certified AABB of the finite cylinder slice about `(origin, z)` of `radius` whose axial
/// span is bounded by the projection of `boundary_box` onto `z`.
fn cylinder_slice_aabb(origin: V3, z: V3, radius: f64, boundary_box: Aabb3) -> Option<Aabb3> {
    let mut v_min = f64::INFINITY;
    let mut v_max = f64::NEG_INFINITY;
    for x in [boundary_box.min.x, boundary_box.max.x] {
        for y in [boundary_box.min.y, boundary_box.max.y] {
            for zz in [boundary_box.min.z, boundary_box.max.z] {
                let v = dot(sub([x, y, zz], origin), z);
                if !v.is_finite() {
                    return None;
                }
                v_min = v_min.min(v);
                v_max = v_max.max(v);
            }
        }
    }
    if !(v_min <= v_max) {
        return None;
    }
    let mut lo = [0.0; 3];
    let mut hi = [0.0; 3];
    for k in 0..3 {
        let c0 = origin[k] + v_min * z[k];
        let c1 = origin[k] + v_max * z[k];
        let rad_k = radius * (1.0 - z[k] * z[k]).max(0.0).sqrt();
        lo[k] = c0.min(c1) - rad_k;
        hi[k] = c0.max(c1) + rad_k;
    }
    let min = Vec3::new(lo[0], lo[1], lo[2]);
    let max = Vec3::new(hi[0], hi[1], hi[2]);
    (vec3_finite(min) && vec3_finite(max)).then_some(Aabb3 { min, max })
}

fn sphere_clear_of_run_on(center: V3, radius: f64, record_tol: f64, col: &RunOnColumn) -> bool {
    if !(finite(center) && radius.is_finite() && radius >= 0.0) {
        return false;
    }
    let min = Vec3::new(center[0] - radius, center[1] - radius, center[2] - radius);
    let max = Vec3::new(center[0] + radius, center[1] + radius, center[2] + radius);
    aabb_clear_of_run_on(Aabb3 { min, max }, 0.0, record_tol, col)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoolOp, PointClass, boolean, box_solid, cylinder, fillet};

    fn column_box(origin: Vec3, radius: f64, top: f64, tol: f64) -> Aabb3 {
        Aabb3 { min: Vec3::new(origin.x - radius, origin.y - radius, origin.z), max: Vec3::new(origin.x + radius, origin.y + radius, origin.z + top) }
            .inflated(2.0 * tol + 1e-6)
    }

    #[test]
    fn distant_cylindrical_lugs_leave_run_on_column_clear() {
        let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(80.0, 60.0, 8.0)).unwrap();
        let filleted =
            fillet(&plate, &[Vec3::new(0.0, 0.0, 4.0), Vec3::new(80.0, 0.0, 4.0), Vec3::new(80.0, 60.0, 4.0), Vec3::new(0.0, 60.0, 4.0)], 4.0)
                .unwrap();
        let lug1 = cylinder(Vec3::new(65.0, 15.0, 8.0), Vec3::Z, 5.0, 12.0).unwrap();
        let lug2 = cylinder(Vec3::new(65.0, 45.0, 8.0), Vec3::Z, 5.0, 12.0).unwrap();
        let with_lug1 = boolean(&filleted, &lug1, BoolOp::Union).unwrap().unwrap();
        let body = boolean(&with_lug1, &lug2, BoolOp::Union).unwrap().unwrap();

        let slack = 2.0 * body.tolerance() + 1e-6;
        let plane_limit = 2.0 * slack;
        let top = 1.0;

        // Hole run-on 15+ mm away from both lugs: proved clear, upper midpoint is Outside.
        let far_origin = Vec3::new(25.0, 20.0, 8.0);
        let far_box = column_box(far_origin, 5.0, top, body.tolerance());
        assert!(body.faces_clear_above_plane_in_box(far_origin, Vec3::Z, 5.0, top, far_box, plane_limit, slack));
        assert_eq!(body.classify_point(far_origin + Vec3::Z * (0.5 * (plane_limit + top))).unwrap(), PointClass::Outside);

        // Hole run-on overlapping lug1: must NOT be reported clear.
        let hit_origin = Vec3::new(62.0, 15.0, 8.0);
        let hit_box = column_box(hit_origin, 5.0, top, body.tolerance());
        assert!(!body.faces_clear_above_plane_in_box(hit_origin, Vec3::Z, 5.0, top, hit_box, plane_limit, slack));

        // Run-on column completely engulfed inside a wide lug: faces are radially clear, so
        // `classify_point` catches that the upper column is Inside material.
        let wide_lug = cylinder(Vec3::new(25.0, 20.0, 8.0), Vec3::Z, 12.0, 12.0).unwrap();
        let engulfed = boolean(&filleted, &wide_lug, BoolOp::Union).unwrap().unwrap();
        assert!(engulfed.faces_clear_above_plane_in_box(far_origin, Vec3::Z, 5.0, top, far_box, plane_limit, slack));
        assert_eq!(engulfed.classify_point(far_origin + Vec3::Z * (0.5 * (plane_limit + top))).unwrap(), PointClass::Inside);
    }
}
