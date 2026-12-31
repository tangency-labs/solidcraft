//! 3D sketch Trim and Extend on drawn 3D lines and arcs (#25678).
//!
//! Intersections are computed in exact 3D geometry in the target wire's coordinate space against
//! every other 3D wire in the sketch (lines, arcs, splines, points, linked 3D curves), every 2D
//! planar curve lifted onto the sketch plane, and every 3D point constrained onto the target wire.

use cad_geom::det::DetMath;
use std::f64::consts::TAU;

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::model::{CurveKind, Result, Sketch, SketchError, in_range3};
use crate::wire::{ARC_TOL, BREAK_GAP, Wire, WireArc, arc_polyline, arc_sweep, drawn_polyline, over_plane_arc_point, over_plane_point};
use crate::wire_solve::{WireConstraintKind, WirePoint};

/// Distance within which two 3D curves or a point and a curve count as intersecting (mm).
const INTERSECT_TOL: f64 = 1e-4;
/// How far an unobstructed 3D line extends when nothing is in its way (mm), matching 2D Extend.
const EXTEND_REACH: f64 = 50.0;
/// Cap on intersection segment checks so huge sketches stay responsive.
const MAX_INTERSECT_SEGMENTS: usize = 100_000;

/// Coordinate conversion between the sketch's component space and world space,
/// together with the sketch's plane in both spaces.
#[derive(Clone, Copy, Debug)]
pub struct WireFrame {
    pub world_plane: Plane,
    pub component_plane: Plane,
    pub component_to_world: [[f64; 4]; 4],
    pub world_to_component: [[f64; 4]; 4],
}

impl WireFrame {
    /// Identity frame for a sketch in the root (world) component.
    pub fn identity(plane: Plane) -> Self {
        let eye = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        Self { world_plane: plane, component_plane: plane, component_to_world: eye, world_to_component: eye }
    }

    pub fn plane_in(&self, space: crate::WireSpace) -> Plane {
        match space {
            crate::WireSpace::Component => self.component_plane,
            crate::WireSpace::World => self.world_plane,
        }
    }

    pub fn convert_point(&self, from: crate::WireSpace, to: crate::WireSpace, p: Vec3) -> Vec3 {
        if from == to {
            return p;
        }
        let m = match (from, to) {
            (crate::WireSpace::Component, crate::WireSpace::World) => &self.component_to_world,
            (crate::WireSpace::World, crate::WireSpace::Component) => &self.world_to_component,
            _ => return p,
        };
        apply_point(m, p)
    }

    pub fn convert_vector(&self, from: crate::WireSpace, to: crate::WireSpace, v: Vec3) -> Vec3 {
        if from == to {
            return v;
        }
        let m = match (from, to) {
            (crate::WireSpace::Component, crate::WireSpace::World) => &self.component_to_world,
            (crate::WireSpace::World, crate::WireSpace::Component) => &self.world_to_component,
            _ => return v,
        };
        apply_vector(m, v)
    }

    pub fn world_to(&self, to: crate::WireSpace, p: Vec3) -> Vec3 {
        self.convert_point(crate::WireSpace::World, to, p)
    }

    pub fn to_world(&self, from: crate::WireSpace, p: Vec3) -> Vec3 {
        self.convert_point(from, crate::WireSpace::World, p)
    }
}

/// Column-major 4x4 affine point transform, matching `solidcraft_doc::apply_point`.
fn apply_point(m: &[[f64; 4]; 4], p: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
        m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
        m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
    )
}

/// Column-major 4x4 affine vector transform, matching `solidcraft_doc::apply_vector`.
fn apply_vector(m: &[[f64; 4]; 4], v: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * v.x + m[1][0] * v.y + m[2][0] * v.z,
        m[0][1] * v.x + m[1][1] * v.y + m[2][1] * v.z,
        m[0][2] * v.x + m[1][2] * v.y + m[2][2] * v.z,
    )
}

/// Where a Trim or Extend pick landed: a 2D point on the sketch plane (projected onto the 3D wire
/// along the plane's normal) or a 3D world point directly on the wire.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WirePick {
    Plane(Vec2),
    World(Vec3),
}

/// Result of trimming a drawn 3D wire.
#[derive(Clone, Debug, PartialEq)]
pub enum WireTrimOutcome {
    /// No interior boundaries crossed the wire; the entire wire was deleted.
    Deleted(String),
    /// One end piece was removed; the remaining wire keeps its id.
    Shortened { id: String },
    /// A middle piece was removed; the first part keeps `kept` and the second gets `created`.
    Split { kept: String, created: String },
}

/// Result of extending one or two drawn 3D wires.
#[derive(Clone, Debug, PartialEq)]
pub struct WireExtendOutcome {
    /// Moved endpoint ref (`w1.start`/`w1.end`), or new wire id if an extension segment was added.
    pub moved: String,
    /// Wire ids whose endpoints should be joined to coincident neighbours.
    pub touched_wires: Vec<String>,
}

#[derive(Clone, Copy)]
enum WireShape {
    Line(Vec3, Vec3),
    Arc(WireArc, f64),
}

impl WireShape {
    fn of(w: &Wire, verb: &str) -> Result<Self> {
        if w.link.is_some() {
            return Err(SketchError::Invalid(format!("`{}` follows the geometry it was made from: break its link first", w.id)));
        }
        if let Some(of) = &w.handle_of {
            return Err(SketchError::Invalid(format!("`{}` is a tangent handle of `{}`: drag its end instead", w.id, of.wire)));
        }
        match (w.arc, w.control, w.fit.as_slice()) {
            (Some(arc), _, _) => {
                let sweep = arc_sweep(&arc);
                if !(sweep.is_finite() && sweep > 1e-12 && arc.radius.is_finite() && arc.radius > 1e-12) {
                    return Err(SketchError::Invalid(format!("3D arc `{}` is degenerate", w.id)));
                }
                Ok(Self::Arc(arc, sweep))
            }
            (None, None, [a, b]) => {
                if a.dist(*b) <= 1e-12 {
                    return Err(SketchError::Invalid(format!("3D line `{}` is degenerate", w.id)));
                }
                Ok(Self::Line(*a, *b))
            }
            _ => Err(SketchError::Invalid(format!("{verb} works on drawn 3D lines and arcs; `{}` is a 3D spline or point", w.id))),
        }
    }

    fn point(&self, f: f64) -> Vec3 {
        match self {
            Self::Line(a, b) => *a + (*b - *a) * f,
            Self::Arc(arc, sweep) => {
                let u = arc.start - arc.center;
                let e = arc.normal.cross(u);
                let t = sweep * f;
                arc.center + u * t.det_cos() + e * t.det_sin()
            }
        }
    }

    fn fraction(&self, p: Vec3) -> Option<f64> {
        let f = match self {
            Self::Line(a, b) => {
                let d = *b - *a;
                let l2 = d.len2();
                if l2 <= 1e-24 {
                    return None;
                }
                (p - *a).dot(d) / l2
            }
            Self::Arc(arc, sweep) => {
                let (u, v) = (arc.start - arc.center, p - arc.center);
                let mut angle = u.cross(v).dot(arc.normal).det_atan2(u.dot(v));
                if angle < 0.0 {
                    angle += TAU;
                }
                if angle > *sweep && TAU - angle < angle - *sweep {
                    angle -= TAU;
                }
                angle / *sweep
            }
        };
        f.is_finite().then_some(f)
    }

    fn pick_point(&self, w: &Wire, frame: &WireFrame, pick: WirePick) -> Option<Vec3> {
        match pick {
            WirePick::World(p_world) => {
                let p = frame.world_to(w.space, p_world);
                let f = self.fraction(p)?.clamp(0.0, 1.0);
                Some(self.point(f))
            }
            WirePick::Plane(q) => {
                let plane = frame.plane_in(w.space);
                let near = over_plane_point(&w.pts, &plane, q, false).unwrap_or_else(|| {
                    let on_plane = plane.to_world(q);
                    let f = self.fraction(on_plane).unwrap_or(0.0).clamp(0.0, 1.0);
                    self.point(f)
                });
                Some(match self {
                    Self::Arc(arc, _) => over_plane_arc_point(arc, &plane, q, near, &w.pts),
                    Self::Line(..) => near,
                })
            }
        }
    }

    fn piece_polyline(&self, f0: f64, f1: f64) -> Result<Vec<Vec3>> {
        let a = self.point(f0);
        let b = self.point(f1);
        match self {
            Self::Line(..) => drawn_polyline(&[a, b]),
            Self::Arc(old, _) => {
                let arc = WireArc { start: a, end: b, ..*old };
                Ok(arc_polyline(&arc, ARC_TOL))
            }
        }
    }

    fn piece_geometry(
        &self,
        f0: f64,
        f1: f64,
        exact_start: Option<Vec3>,
        exact_end: Option<Vec3>,
    ) -> Result<(Vec<Vec3>, Option<WireArc>, Vec<Vec3>)> {
        let a = exact_start.unwrap_or_else(|| self.point(f0));
        let b = exact_end.unwrap_or_else(|| self.point(f1));
        match self {
            Self::Line(..) => {
                let fit = vec![a, b];
                let pts = drawn_polyline(&fit)?;
                Ok((fit, None, pts))
            }
            Self::Arc(old, _) => {
                let through = self.point(0.5 * (f0 + f1));
                let arc = WireArc { start: a, end: b, ..*old };
                Ok((vec![a, through, b], Some(arc), arc_polyline(&arc, ARC_TOL)))
            }
        }
    }
}

/// Exact 3D circle or bounded circular arc used as a cutter/stop.
#[derive(Clone, Copy)]
struct Circle3 {
    center: Vec3,
    normal: Vec3,
    radius: f64,
    /// When `Some((start_dir, sweep))`, bounded to `[0, sweep]` CCW about `normal` from `start_dir`.
    arc: Option<(Vec3, f64)>,
}

impl Circle3 {
    fn from_wire_arc(arc: &WireArc, frame: &WireFrame, from: crate::WireSpace, to: crate::WireSpace) -> Option<Self> {
        let center = frame.convert_point(from, to, arc.center);
        let start = frame.convert_point(from, to, arc.start);
        let normal = frame.convert_vector(from, to, arc.normal).normalized()?;
        let start_dir = (start - center).normalized()?;
        let radius = start.dist(center);
        let sweep = arc_sweep(arc);
        if !(radius.is_finite() && radius > 1e-12 && sweep.is_finite() && sweep > 1e-12) {
            return None;
        }
        Some(Self { center, normal, radius, arc: Some((start_dir, sweep)) })
    }

    fn contains(&self, p: Vec3, tol: f64) -> bool {
        let v = p - self.center;
        if v.dot(self.normal).abs() > tol {
            return false;
        }
        if (v.len() - self.radius).abs() > tol {
            return false;
        }
        let Some((u, sweep)) = self.arc else { return true };
        let e = self.normal.cross(u);
        let mut ang = v.dot(e).det_atan2(v.dot(u));
        if ang < 0.0 {
            ang += TAU;
        }
        let ang_tol = (tol / self.radius).min(0.1);
        ang <= sweep + ang_tol || ang >= TAU - ang_tol
    }
}

/// Closest-point intersection of infinite line `(a, dir)` (unit `dir`) with segment `[p0, p1]`
/// (or infinite line through `p0, p1` when `infinite`). Returns signed distance `s` along `(a, dir)`.
fn line_vs_segment_3d(a: Vec3, dir: Vec3, p0: Vec3, p1: Vec3, infinite: bool, out: &mut Vec<f64>) {
    let v = p1 - p0;
    let c = v.len2();
    if c <= 1e-24 {
        let s = (p0 - a).dot(dir);
        if (a + dir * s).dist(p0) <= INTERSECT_TOL {
            out.push(s);
        }
        return;
    }
    let w0 = a - p0;
    let b = dir.dot(v);
    let d = dir.dot(w0);
    let e = v.dot(w0);
    let denom = c - b * b;
    if denom.abs() > 1e-16 * c {
        let s_ray = (b * e - c * d) / denom;
        let t_seg = (e - b * d) / denom;
        if infinite {
            if (a + dir * s_ray).dist(p0 + v * t_seg) <= INTERSECT_TOL {
                out.push(s_ray);
            }
        } else {
            let t_clamped = t_seg.clamp(0.0, 1.0);
            let q = p0 + v * t_clamped;
            let s_near = (q - a).dot(dir);
            if (a + dir * s_near).dist(q) <= INTERSECT_TOL {
                out.push(s_near);
            }
        }
    } else if !infinite {
        for q in [p0, p1] {
            let s = (q - a).dot(dir);
            if (a + dir * s).dist(q) <= INTERSECT_TOL {
                out.push(s);
            }
        }
    }
}

/// Intersections of infinite line `(a, dir)` (unit `dir`) with `circle` (exact 3D).
/// Returns signed distances `s` along `(a, dir)`.
fn line_vs_circle_3d(a: Vec3, dir: Vec3, circle: &Circle3, out: &mut Vec<f64>) {
    let da = (a - circle.center).dot(circle.normal);
    let dn = dir.dot(circle.normal);
    if dn.abs() > 1e-7 {
        let s = -da / dn;
        let hit = a + dir * s;
        if circle.contains(hit, INTERSECT_TOL) {
            out.push(s);
        }
    } else if da.abs() <= INTERSECT_TOL {
        // Coplanar: project onto circle's plane and solve |oc + dir_p * s|^2 = r^2.
        let dir_p = dir - circle.normal * dn;
        let dir_p_len2 = dir_p.len2();
        if dir_p_len2 <= 1e-24 {
            return;
        }
        let oc = (a - circle.center) - circle.normal * da;
        let b = oc.dot(dir_p);
        let c = oc.len2() - circle.radius * circle.radius;
        let disc = b * b - dir_p_len2 * c;
        let tol_disc = (2.0 * circle.radius * INTERSECT_TOL + INTERSECT_TOL * INTERSECT_TOL) * dir_p_len2;
        if disc < -tol_disc {
            return;
        }
        let root = disc.max(0.0).sqrt();
        for s in [(-b - root) / dir_p_len2, (-b + root) / dir_p_len2] {
            let hit = a + dir * s;
            if circle.contains(hit, INTERSECT_TOL) {
                out.push(s);
            }
        }
    }
}

/// Intersections of target circle `(arc.center, arc.normal, arc.radius)` with segment `[p0, p1]`
/// (or infinite line when `infinite`). Returns 3D intersection points on the target circle.
fn circle_vs_segment_3d(arc: &WireArc, p0: Vec3, p1: Vec3, infinite: bool, out: &mut Vec<Vec3>) {
    let v = p1 - p0;
    let len = v.len();
    if len <= 1e-12 {
        let target = Circle3 { center: arc.center, normal: arc.normal, radius: arc.radius, arc: None };
        if target.contains(p0, INTERSECT_TOL) {
            out.push(p0);
        }
        return;
    }
    let dir = v / len;
    let target = Circle3 { center: arc.center, normal: arc.normal, radius: arc.radius, arc: None };
    let mut dists = Vec::new();
    line_vs_circle_3d(p0, dir, &target, &mut dists);
    for s in dists {
        if infinite || (s >= -INTERSECT_TOL && s <= len + INTERSECT_TOL) {
            let s_clamped = if infinite { s } else { s.clamp(0.0, len) };
            let hit = p0 + dir * s_clamped;
            if target.contains(hit, INTERSECT_TOL) {
                out.push(hit);
            }
        }
    }
}

/// Intersections of target circle `arc` with another 3D circle/arc `other`.
fn circle_vs_circle_3d(arc: &WireArc, other: &Circle3, out: &mut Vec<Vec3>) {
    let cross = arc.normal.cross(other.normal);
    let cross_len = cross.len();
    if cross_len <= 1e-6 {
        // Parallel planes: check coplanarity.
        if (other.center - arc.center).dot(arc.normal).abs() > INTERSECT_TOL {
            return;
        }
        let d_vec = (other.center - arc.center) - arc.normal * (other.center - arc.center).dot(arc.normal);
        let d = d_vec.len();
        if d <= 1e-12 {
            // Concentric: bounded arc endpoints can still mark a cut if radii match.
            if (arc.radius - other.radius).abs() <= INTERSECT_TOL
                && let Some((u, sweep)) = other.arc
            {
                let e = other.normal.cross(u);
                out.push(other.center + u * other.radius);
                out.push(other.center + (u * sweep.det_cos() + e * sweep.det_sin()) * other.radius);
            }
            return;
        }
        if d > arc.radius + other.radius + INTERSECT_TOL || d < (arc.radius - other.radius).abs() - INTERSECT_TOL {
            return;
        }
        let ex = d_vec / d;
        let ey = arc.normal.cross(ex);
        let x = (d * d + arc.radius * arc.radius - other.radius * other.radius) / (2.0 * d);
        let h2 = (arc.radius * arc.radius - x * x).max(0.0);
        let h = h2.sqrt();
        for sign in [-1.0, 1.0] {
            let hit = arc.center + ex * x + ey * (sign * h);
            if other.contains(hit, INTERSECT_TOL) {
                out.push(hit);
            }
        }
    } else {
        // Intersect the two planes to get their line, then intersect that line with `arc`'s circle.
        let ldir = cross / cross_len;
        let c1 = arc.center.dot(arc.normal);
        let c2 = other.center.dot(other.normal);
        let l0 = (other.normal.cross(ldir) * c1 + ldir.cross(arc.normal) * c2) / cross_len;
        let target = Circle3 { center: arc.center, normal: arc.normal, radius: arc.radius, arc: None };
        let mut dists = Vec::new();
        line_vs_circle_3d(l0, ldir, &target, &mut dists);
        for s in dists {
            let hit = l0 + ldir * s;
            if other.contains(hit, INTERSECT_TOL) {
                out.push(hit);
            }
        }
    }
}

fn hit_seg(shape: WireShape, p0: Vec3, p1: Vec3, infinite: bool, seg_budget: &mut usize, on_hit: &mut impl FnMut(Vec3)) -> Result<()> {
    if *seg_budget == 0 {
        return Err(SketchError::Invalid("too many curve segments to intersect safely".into()));
    }
    *seg_budget -= 1;
    match shape {
        WireShape::Line(a, b) => {
            let Some(dir) = (b - a).normalized() else { return Ok(()) };
            let mut dists = Vec::new();
            line_vs_segment_3d(a, dir, p0, p1, infinite, &mut dists);
            for s in dists {
                on_hit(a + dir * s);
            }
        }
        WireShape::Arc(arc, _) => {
            let mut pts = Vec::new();
            circle_vs_segment_3d(&arc, p0, p1, infinite, &mut pts);
            for p in pts {
                on_hit(p);
            }
        }
    }
    Ok(())
}

fn hit_circle(shape: WireShape, circle: &Circle3, on_hit: &mut impl FnMut(Vec3)) {
    match shape {
        WireShape::Line(a, b) => {
            let Some(dir) = (b - a).normalized() else { return };
            let mut dists = Vec::new();
            line_vs_circle_3d(a, dir, circle, &mut dists);
            for s in dists {
                on_hit(a + dir * s);
            }
        }
        WireShape::Arc(arc, _) => {
            let mut pts = Vec::new();
            circle_vs_circle_3d(&arc, circle, &mut pts);
            for p in pts {
                on_hit(p);
            }
        }
    }
}

fn hit_point(shape: WireShape, pt: Vec3, on_hit: &mut impl FnMut(Vec3)) {
    match shape {
        WireShape::Line(a, b) => {
            let Some(dir) = (b - a).normalized() else { return };
            let s = (pt - a).dot(dir);
            let q = a + dir * s;
            if q.dist(pt) <= INTERSECT_TOL {
                on_hit(q);
            }
        }
        WireShape::Arc(arc, _) => {
            let target = Circle3 { center: arc.center, normal: arc.normal, radius: arc.radius, arc: None };
            if target.contains(pt, INTERSECT_TOL) {
                on_hit(pt);
            }
        }
    }
}

/// Collect every exact 3D intersection of `shape`'s unbounded support (in `space`) against all
/// other 3D wires, all 2D curves lifted via `plane`, and all 3D points constrained onto `skip_id`.
/// For `WireShape::Line`, invokes `on_hit` with each hit point; for `WireShape::Arc`, invokes
/// `on_hit` with each hit point on the arc's circle.
fn collect_support_hits(
    sk: &Sketch,
    skip_id: &str,
    space: crate::WireSpace,
    shape: WireShape,
    frame: &WireFrame,
    mut on_hit: impl FnMut(Vec3),
) -> Result<()> {
    let mut seg_budget = MAX_INTERSECT_SEGMENTS;
    let plane = frame.plane_in(space);
    let plane_normal = plane.x.cross(plane.y).normalized();

    // 1. All other 3D wires in the sketch.
    for ow in &sk.wires {
        if ow.id == skip_id || ow.ink_diameter.is_some() || ow.handle_of.is_some() {
            continue;
        }
        if let Some(oarc) = &ow.arc {
            if let Some(c) = Circle3::from_wire_arc(oarc, frame, ow.space, space) {
                hit_circle(shape, &c, &mut on_hit);
            }
            continue;
        }
        if ow.control.is_none() && ow.fit.len() == 1 {
            if let Some(&p) = ow.fit.first() {
                hit_point(shape, frame.convert_point(ow.space, space, p), &mut on_hit);
            }
            continue;
        }
        if ow.control.is_none() && ow.fit.len() == 2 {
            if let (Some(&p0), Some(&p1)) = (ow.fit.first(), ow.fit.get(1)) {
                hit_seg(
                    shape,
                    frame.convert_point(ow.space, space, p0),
                    frame.convert_point(ow.space, space, p1),
                    false,
                    &mut seg_budget,
                    &mut on_hit,
                )?;
            }
            continue;
        }
        for seg in ow.pts.windows(2) {
            if let (Some(&p0), Some(&p1)) = (seg.first(), seg.get(1)) {
                hit_seg(
                    shape,
                    frame.convert_point(ow.space, space, p0),
                    frame.convert_point(ow.space, space, p1),
                    false,
                    &mut seg_budget,
                    &mut on_hit,
                )?;
            }
        }
    }

    // 2. All 2D planar curves in the sketch, lifted into 3D on the sketch plane.
    for (ci, curve) in sk.curves.iter().enumerate() {
        if curve.spline_guide_owner().is_some() {
            continue;
        }
        match &curve.kind {
            CurveKind::Line { a, b } => {
                if let (Some(pa), Some(pb)) = (sk.point(*a), sk.point(*b)) {
                    hit_seg(shape, plane.to_world(pa), plane.to_world(pb), curve.infinite, &mut seg_budget, &mut on_hit)?;
                }
            }
            CurveKind::Circle { c, r } => {
                if let (Some(pc), Some(normal)) = (sk.point(*c), plane_normal)
                    && *r > 1e-12
                {
                    let circle = Circle3 { center: plane.to_world(pc), normal, radius: *r, arc: None };
                    hit_circle(shape, &circle, &mut on_hit);
                }
            }
            CurveKind::Arc { c, a, b } => {
                if let (Some(pc), Some(pa), Some(pb), Some(normal)) = (sk.point(*c), sk.point(*a), sk.point(*b), plane_normal) {
                    let center = plane.to_world(pc);
                    let start = plane.to_world(pa);
                    let end = plane.to_world(pb);
                    let radius = start.dist(center);
                    if let Some(u) = (start - center).normalized()
                        && radius > 1e-12
                    {
                        let v = end - center;
                        let mut sweep = u.cross(v).dot(normal).det_atan2(u.dot(v));
                        if sweep <= 0.0 {
                            sweep += TAU;
                        }
                        let circle = Circle3 { center, normal, radius, arc: Some((u, sweep)) };
                        hit_circle(shape, &circle, &mut on_hit);
                    }
                }
            }
            _ => {
                let poly = sk.polyline(ci);
                for seg in poly.windows(2) {
                    if let (Some(&a), Some(&b)) = (seg.first(), seg.get(1))
                        && a.dist(b) > 1e-12
                    {
                        hit_seg(shape, plane.to_world(a), plane.to_world(b), false, &mut seg_budget, &mut on_hit)?;
                    }
                }
            }
        }
    }

    // 3. Any 3D point explicitly constrained onto `skip_id`.
    for c in &sk.wire_constraints {
        let wp = match &c.kind {
            WireConstraintKind::PointOnLine { p, line } | WireConstraintKind::Midpoint { p, line } if line == skip_id => Some(p),
            WireConstraintKind::PointOnCurve { p, curve } if curve == skip_id => Some(p),
            _ => None,
        };
        if let Some(wp) = wp
            && let Some(ow) = sk.wire_index(&wp.wire).and_then(|i| sk.wires.get(i))
            && let Some(&pt) = ow.fit.get(wp.index)
        {
            hit_point(shape, frame.convert_point(ow.space, space, pt), &mut on_hit);
        }
    }

    Ok(())
}

/// Sorted interior cut fractions `f ∈ (0, 1)` along `w`.
fn wire_trim_cuts(sk: &Sketch, w: &Wire, shape: WireShape, frame: &WireFrame) -> Result<Vec<f64>> {
    let start = shape.point(0.0);
    let end = shape.point(1.0);
    let mut raw: Vec<f64> = Vec::new();
    collect_support_hits(sk, &w.id, w.space, shape, frame, |hit| {
        let Some(f) = shape.fraction(hit) else { return };
        if f <= 0.0 || f >= 1.0 {
            return;
        }
        let q = shape.point(f);
        if q.dist(start) >= BREAK_GAP && q.dist(end) >= BREAK_GAP {
            raw.push(f);
        }
    })?;
    raw.sort_by(f64::total_cmp);
    let mut cuts: Vec<f64> = Vec::with_capacity(raw.len());
    for f in raw {
        if cuts.last().is_none_or(|&prev| shape.point(prev).dist(shape.point(f)) >= BREAK_GAP) {
            cuts.push(f);
        }
    }
    Ok(cuts)
}

/// Pick the `[lo, hi]` cut span containing `pick_f`.
fn pick_span(cuts: &[f64], pick_f: f64) -> (f64, f64) {
    let mut lo = 0.0;
    for &c in cuts {
        if pick_f < c {
            return (lo, c);
        }
        lo = c;
    }
    (lo, 1.0)
}

/// Whether `point` is already held by another wire or a 3D constraint (so Extend should leave the
/// existing end where it is and add a new segment from it, matching 2D `grow_line`).
fn wire_end_is_held(sk: &Sketch, id: &str, end_idx: usize, end_pt: Vec3, space: crate::WireSpace, frame: &WireFrame) -> bool {
    // Joined to another wire's endpoint (even before explicit Coincident) or constrained at this end.
    for ow in &sk.wires {
        if ow.id == id || ow.ink_diameter.is_some() || ow.handle_of.is_some() || ow.fit.is_empty() {
            continue;
        }
        let last = ow.fit.len() - 1;
        for idx in if last == 0 { vec![0] } else { vec![0, last] } {
            if let Some(&p) = ow.fit.get(idx)
                && frame.convert_point(ow.space, space, p).dist(end_pt) <= INTERSECT_TOL
            {
                return true;
            }
        }
    }
    let is_this_end = |p: &WirePoint| p.wire == id && p.index == end_idx;
    for c in &sk.wire_constraints {
        match &c.kind {
            WireConstraintKind::Coincident { a, b } | WireConstraintKind::Symmetric { a, b, .. } if is_this_end(a) || is_this_end(b) => return true,
            WireConstraintKind::Fix { p, .. }
            | WireConstraintKind::OnPlane { p, .. }
            | WireConstraintKind::PlaneDistance { p, .. }
            | WireConstraintKind::LineDistance { p, .. }
                if is_this_end(p) =>
            {
                return true;
            }
            WireConstraintKind::Distance { a, b, .. } | WireConstraintKind::AxisDistance { a, b, .. } if is_this_end(a) || is_this_end(b) => {
                return true;
            }
            WireConstraintKind::Equal { a, b, arcs: false } if a == id || b == id => return true,
            WireConstraintKind::ArcLength { arc, .. } if arc == id && !c.driven => return true,
            WireConstraintKind::Tangent { line, arc, line_end, arc_end }
                if (line == id && *line_end == end_idx) || (arc == id && *arc_end == end_idx) =>
            {
                return true;
            }
            WireConstraintKind::TangentCurve { curve, end: Some(e), .. } | WireConstraintKind::TangentToPlane { curve, end: Some(e), .. }
                if curve == id && *e == end_idx =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Check if another 3D line shares `end_pt` and continues straight out in direction `dir`.
fn has_collinear_continuation(sk: &Sketch, id: &str, end_pt: Vec3, dir: Vec3, space: crate::WireSpace, frame: &WireFrame) -> bool {
    for ow in &sk.wires {
        if ow.id == id || ow.ink_diameter.is_some() || ow.arc.is_some() || ow.control.is_some() || ow.handle_of.is_some() {
            continue;
        }
        let [pa, pb] = ow.fit.as_slice() else { continue };
        let a = frame.convert_point(ow.space, space, *pa);
        let b = frame.convert_point(ow.space, space, *pb);
        let other = if a.dist(end_pt) <= INTERSECT_TOL {
            Some(b)
        } else if b.dist(end_pt) <= INTERSECT_TOL {
            Some(a)
        } else {
            None
        };
        if let Some(other) = other {
            let v = other - end_pt;
            if v.cross(dir).len() < 1e-6 && v.dot(dir) > 1e-6 {
                return true;
            }
        }
    }
    false
}

/// Check if another 3D arc on the same circle already continues past `end_pt` in the growth
/// direction of `arc` at `at_end`.
fn has_same_circle_continuation(sk: &Sketch, id: &str, arc: &WireArc, at_end: bool, space: crate::WireSpace, frame: &WireFrame) -> bool {
    let end_pt = if at_end { arc.end } else { arc.start };
    let radial = end_pt - arc.center;
    let grow_vec = if at_end { arc.normal.cross(radial) } else { radial.cross(arc.normal) };
    let Some(grow_tan) = grow_vec.normalized() else { return false };
    for ow in &sk.wires {
        if ow.id == id || ow.ink_diameter.is_some() {
            continue;
        }
        let Some(oarc) = &ow.arc else { continue };
        let Some(c) = Circle3::from_wire_arc(oarc, frame, ow.space, space) else { continue };
        if c.center.dist(arc.center) > INTERSECT_TOL || (c.radius - arc.radius).abs() > INTERSECT_TOL || c.normal.cross(arc.normal).len() > 1e-6 {
            continue;
        }
        if !c.contains(end_pt, INTERSECT_TOL) {
            continue;
        }
        let o_start = frame.convert_point(ow.space, space, oarc.start);
        let o_end = frame.convert_point(ow.space, space, oarc.end);
        let at_o_start = o_start.dist(end_pt) <= INTERSECT_TOL;
        let at_o_end = o_end.dist(end_pt) <= INTERSECT_TOL;
        if at_o_start {
            if let Some(o_tan) = c.normal.cross(o_start - c.center).normalized()
                && o_tan.dot(grow_tan) > 0.5
            {
                return true;
            }
        } else if at_o_end {
            if let Some(o_tan) = (o_end - c.center).cross(c.normal).normalized()
                && o_tan.dot(grow_tan) > 0.5
            {
                return true;
            }
        } else {
            // `end_pt` lies strictly inside `oarc`, which continues in both directions along the circle.
            return true;
        }
    }
    false
}

/// Find the point a 3D line or arc grows to from the end nearest `pick`.
/// Returns `(at_end, end_pt, hit_pt)`.
fn wire_extend_target(sk: &Sketch, w: &Wire, shape: WireShape, frame: &WireFrame, pick: WirePick) -> Result<(bool, Vec3, Vec3)> {
    let pick_pt = shape.pick_point(w, frame, pick).ok_or_else(|| SketchError::Invalid("nothing to extend there".into()))?;
    match shape {
        WireShape::Line(a, b) => {
            let at_end = pick_pt.dist(b) <= pick_pt.dist(a);
            let (end_pt, other_end) = if at_end { (b, a) } else { (a, b) };
            let dir = (end_pt - other_end).normalized().ok_or_else(|| SketchError::Invalid("cannot determine extension direction".into()))?;
            if has_collinear_continuation(sk, &w.id, end_pt, dir, w.space, frame) {
                return Err(SketchError::Invalid("that end is connected to other geometry".into()));
            }
            let mut best: Option<(f64, Vec3)> = None;
            collect_support_hits(sk, &w.id, w.space, shape, frame, |hit| {
                let travel = (hit - end_pt).dot(dir);
                if travel <= INTERSECT_TOL {
                    return;
                }
                if best.is_none_or(|(d, _)| travel < d - 1e-6) {
                    best = Some((travel, end_pt + dir * travel));
                }
            })?;
            let hit = best.map_or(end_pt + dir * EXTEND_REACH, |(_, q)| q);
            if !in_range3(hit) {
                return Err(SketchError::Invalid("3D point out of range".into()));
            }
            Ok((at_end, end_pt, hit))
        }
        WireShape::Arc(arc, sweep) => {
            let at_end = pick_pt.dist(arc.end) <= pick_pt.dist(arc.start);
            if has_same_circle_continuation(sk, &w.id, &arc, at_end, w.space, frame) {
                return Err(SketchError::Invalid("that end is connected to other geometry".into()));
            }
            let end_pt = if at_end { arc.end } else { arc.start };
            let u = (arc.start - arc.center).normalized().ok_or_else(|| SketchError::Invalid("3D arc is degenerate".into()))?;
            let e = arc.normal.cross(u);
            let end_ang = if at_end { sweep } else { 0.0 };
            let reach = TAU - sweep;
            let ang_tol = (INTERSECT_TOL / arc.radius).max(1e-7);
            let mut best: Option<(f64, Vec3)> = None;
            collect_support_hits(sk, &w.id, w.space, shape, frame, |hit| {
                let v = hit - arc.center;
                let mut ang = v.dot(e).det_atan2(v.dot(u));
                if ang < 0.0 {
                    ang += TAU;
                }
                let travel = if at_end { (ang - end_ang).rem_euclid(TAU) } else { (end_ang - ang).rem_euclid(TAU) };
                if travel <= ang_tol || travel >= reach - ang_tol {
                    return;
                }
                if best.is_none_or(|(d, _)| travel < d - 1e-7) {
                    let target_ang = if at_end { end_ang + travel } else { end_ang - travel };
                    let exact = arc.center + (u * target_ang.det_cos() + e * target_ang.det_sin()) * arc.radius;
                    best = Some((travel, exact));
                }
            })?;
            let Some((_, hit)) = best else {
                return Err(SketchError::Invalid("nothing in the way of that 3D arc to extend to".into()));
            };
            if !in_range3(hit) {
                return Err(SketchError::Invalid("3D point out of range".into()));
            }
            Ok((at_end, end_pt, hit))
        }
    }
}

/// Apply an extension of `w` from `at_end` to `hit` (both in `w.space`).
fn apply_wire_extension(
    sk: &mut Sketch,
    wi: usize,
    shape: WireShape,
    at_end: bool,
    end_pt: Vec3,
    hit: Vec3,
    frame: &WireFrame,
) -> Result<WireExtendOutcome> {
    if !in_range3(hit) {
        return Err(SketchError::Invalid("3D point out of range".into()));
    }
    let w = sk.wires.get(wi).cloned().ok_or_else(|| SketchError::Invalid("wire missing".into()))?;
    let id = w.id.clone();
    let last_index = w.fit.len().saturating_sub(1);
    let end_idx = if at_end { last_index } else { 0 };
    let held = wire_end_is_held(sk, &id, end_idx, end_pt, w.space, frame);

    match shape {
        WireShape::Line(..) => {
            if held {
                let added = sk.add_drawn_wire_in(&[end_pt, hit], w.space)?;
                Ok(WireExtendOutcome { moved: added.clone(), touched_wires: vec![added] })
            } else {
                // Release point-on-curve and midpoint relations on the moved end so the line can run past it.
                sk.wire_constraints.retain(|c| match &c.kind {
                    WireConstraintKind::Midpoint { p, .. }
                    | WireConstraintKind::PointOnLine { p, .. }
                    | WireConstraintKind::PointOnCurve { p, .. } => !(p.wire == id && p.index == end_idx),
                    _ => true,
                });
                let mut fit = w.fit.clone();
                if let Some(slot) = fit.get_mut(end_idx) {
                    *slot = hit;
                }
                let pts = drawn_polyline(&fit)?;
                if let Some(target) = sk.wires.get_mut(wi) {
                    target.fit = fit;
                    target.pts = pts;
                }
                let role = if at_end { "end" } else { "start" };
                Ok(WireExtendOutcome { moved: format!("{id}.{role}"), touched_wires: vec![id] })
            }
        }
        WireShape::Arc(arc, _) => {
            let u = (arc.start - arc.center).normalized().ok_or_else(|| SketchError::Invalid("3D arc is degenerate".into()))?;
            let e = arc.normal.cross(u);
            let angle_of = |p: Vec3| {
                let v = p - arc.center;
                let a = v.dot(e).det_atan2(v.dot(u));
                if a < 0.0 { a + TAU } else { a }
            };
            let point_at = |a: f64| arc.center + (u * a.det_cos() + e * a.det_sin()) * arc.radius;
            if held {
                let (new_start, new_end) = if at_end { (end_pt, hit) } else { (hit, end_pt) };
                let a0 = angle_of(new_start);
                let mut sw = (angle_of(new_end) - a0).rem_euclid(TAU);
                if sw <= 1e-12 {
                    sw = TAU;
                }
                let through = point_at(a0 + 0.5 * sw);
                let added = sk.add_drawn_arc_in(&[new_start, through, new_end], w.space)?;
                Ok(WireExtendOutcome { moved: added.clone(), touched_wires: vec![added] })
            } else {
                sk.wire_constraints.retain(|c| match &c.kind {
                    WireConstraintKind::Midpoint { p, .. }
                    | WireConstraintKind::PointOnLine { p, .. }
                    | WireConstraintKind::PointOnCurve { p, .. } => !(p.wire == id && p.index == end_idx),
                    _ => true,
                });
                let new_arc = if at_end { WireArc { end: hit, ..arc } } else { WireArc { start: hit, ..arc } };
                let new_sweep = arc_sweep(&new_arc);
                let new_u = (new_arc.start - new_arc.center).normalized().ok_or_else(|| SketchError::Invalid("3D arc is degenerate".into()))?;
                let new_e = new_arc.normal.cross(new_u);
                let half = 0.5 * new_sweep;
                let through = new_arc.center + (new_u * half.det_cos() + new_e * half.det_sin()) * new_arc.radius;
                let pts = arc_polyline(&new_arc, ARC_TOL);
                if let Some(target) = sk.wires.get_mut(wi) {
                    target.fit = vec![new_arc.start, through, new_arc.end];
                    target.arc = Some(new_arc);
                    target.pts = pts;
                }
                let role = if at_end { "end" } else { "start" };
                Ok(WireExtendOutcome { moved: format!("{id}.{role}"), touched_wires: vec![id] })
            }
        }
    }
}

/// Update wire constraints after trimming `id` to keep start (`keep_start`), end (`keep_end`),
/// and optionally remap end constraints to `split_end_wire`.
fn remap_trim_constraints(
    constraints: &mut Vec<crate::WireConstraint>,
    id: &str,
    last_index: usize,
    is_arc: bool,
    keep_start: bool,
    keep_end: bool,
    split_end_wire: Option<&str>,
) {
    let touches_removed = |p: &WirePoint| -> bool {
        if p.wire != id {
            return false;
        }
        if p.index == 0 {
            !keep_start
        } else if p.index == last_index {
            !keep_end
        } else {
            // Middle fit point of a trimmed arc moved.
            true
        }
    };
    let remap_point = |p: &mut WirePoint| {
        if p.wire == id
            && p.index == last_index
            && let Some(new_id) = split_end_wire
        {
            p.wire = new_id.to_string();
        }
    };
    constraints.retain_mut(|c| {
        if !c.kind.wires().contains(&id) {
            return true;
        }
        match &mut c.kind {
            // A midpoint belongs to the original whole line, not a retained piece.
            WireConstraintKind::Midpoint { line, .. } if line == id => false,
            // Length equality no longer matches after trimming the line.
            WireConstraintKind::Equal { a, b, arcs: false } if a == id || b == id => false,
            // Nor does the whole arc's length fit a piece of it.
            WireConstraintKind::ArcLength { arc, .. } if arc == id && !c.driven => false,
            WireConstraintKind::Coincident { a, b } | WireConstraintKind::Symmetric { a, b, .. } => {
                if touches_removed(a) || touches_removed(b) {
                    return false;
                }
                remap_point(a);
                remap_point(b);
                true
            }
            WireConstraintKind::Distance { a, b, .. } | WireConstraintKind::AxisDistance { a, b, .. } => {
                // Drop own-length distance on the trimmed line, or any distance to a removed end.
                if (a.wire == id && b.wire == id) || touches_removed(a) || touches_removed(b) {
                    return false;
                }
                remap_point(a);
                remap_point(b);
                true
            }
            WireConstraintKind::Midpoint { p, .. }
            | WireConstraintKind::PointOnLine { p, .. }
            | WireConstraintKind::Fix { p, .. }
            | WireConstraintKind::OnPlane { p, .. }
            | WireConstraintKind::PlaneDistance { p, .. }
            | WireConstraintKind::LineDistance { p, .. }
            | WireConstraintKind::PointOnCurve { p, .. } => {
                if touches_removed(p) {
                    return false;
                }
                remap_point(p);
                true
            }
            WireConstraintKind::Tangent { line, arc, line_end, arc_end } => {
                if line == id {
                    let keep = if *line_end == 0 { keep_start } else { keep_end };
                    if !keep {
                        return false;
                    }
                    if *line_end == last_index
                        && let Some(new_id) = split_end_wire
                    {
                        *line = new_id.to_string();
                    }
                }
                if arc == id && is_arc {
                    let keep = if *arc_end == 0 { keep_start } else { keep_end };
                    if !keep {
                        return false;
                    }
                    if *arc_end == last_index
                        && let Some(new_id) = split_end_wire
                    {
                        *arc = new_id.to_string();
                    }
                }
                true
            }
            WireConstraintKind::TangentCurve { curve, end: Some(e), .. } | WireConstraintKind::TangentToPlane { curve, end: Some(e), .. } => {
                if curve == id {
                    let keep = if *e == 0 { keep_start } else { keep_end };
                    if !keep {
                        return false;
                    }
                    if *e == last_index
                        && let Some(new_id) = split_end_wire
                    {
                        *curve = new_id.to_string();
                    }
                }
                true
            }
            // Whole-curve direction/circle constraints stay on the kept piece `id`.
            _ => true,
        }
    });
}

impl Sketch {
    /// Preview the 3D world polyline of the piece that `trim_drawn_wire` would remove at `pick`.
    pub fn trim_drawn_wire_piece(&self, id: &str, frame: &WireFrame, pick: WirePick) -> Option<Vec<Vec3>> {
        let wi = self.wire_index(id)?;
        let w = self.wires.get(wi)?;
        let shape = WireShape::of(w, "Trim").ok()?;
        let pick_pt = shape.pick_point(w, frame, pick)?;
        let pick_f = shape.fraction(pick_pt)?.clamp(0.0, 1.0);
        let cuts = wire_trim_cuts(self, w, shape, frame).ok()?;
        let (lo, hi) = pick_span(&cuts, pick_f);
        let pts = shape.piece_polyline(lo, hi).ok()?;
        Some(pts.into_iter().map(|p| frame.to_world(w.space, p)).collect())
    }

    /// Trim the picked piece of drawn 3D line or arc `id` between its nearest 3D intersections
    /// (with other 3D wires, 2D planar curves lifted onto `plane`, and constrained 3D points).
    /// With no interior boundaries, deletes the whole wire.
    pub fn trim_drawn_wire(&mut self, id: &str, frame: &WireFrame, pick: WirePick) -> Result<WireTrimOutcome> {
        let wi = self.wire_index(id).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        let w = self.wires.get(wi).cloned().ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        let shape = WireShape::of(&w, "Trim")?;
        let pick_pt = shape.pick_point(&w, frame, pick).ok_or_else(|| SketchError::Invalid("nothing to trim there".into()))?;
        let pick_f = shape.fraction(pick_pt).ok_or_else(|| SketchError::Invalid("nothing to trim there".into()))?.clamp(0.0, 1.0);
        let cuts = wire_trim_cuts(self, &w, shape, frame)?;
        let (lo, hi) = pick_span(&cuts, pick_f);

        if lo == 0.0 && hi == 1.0 {
            self.remove_wires(&[id.to_string()]);
            return Ok(WireTrimOutcome::Deleted(id.to_string()));
        }

        let start = shape.point(0.0);
        let end = shape.point(1.0);
        let last_index = w.fit.len().saturating_sub(1);
        let is_arc = matches!(shape, WireShape::Arc(..));

        if lo == 0.0 {
            // Remove [0, hi], keep [hi, 1] under `id`.
            let (fit, arc, pts) = shape.piece_geometry(hi, 1.0, None, Some(end))?;
            let mut constraints = self.wire_constraints.clone();
            remap_trim_constraints(&mut constraints, id, last_index, is_arc, false, true, None);
            if let Some(target) = self.wires.get_mut(wi) {
                target.fit = fit;
                target.arc = arc;
                target.pts = pts;
            }
            self.wire_constraints = constraints;
            self.prune_wire_constraints();
            self.validate_wire_constraints()?;
            Ok(WireTrimOutcome::Shortened { id: id.to_string() })
        } else if hi == 1.0 {
            // Remove [lo, 1], keep [0, lo] under `id`.
            let (fit, arc, pts) = shape.piece_geometry(0.0, lo, Some(start), None)?;
            let mut constraints = self.wire_constraints.clone();
            remap_trim_constraints(&mut constraints, id, last_index, is_arc, true, false, None);
            if let Some(target) = self.wires.get_mut(wi) {
                target.fit = fit;
                target.arc = arc;
                target.pts = pts;
            }
            self.wire_constraints = constraints;
            self.prune_wire_constraints();
            self.validate_wire_constraints()?;
            Ok(WireTrimOutcome::Shortened { id: id.to_string() })
        } else {
            // Remove middle [lo, hi], keep [0, lo] under `id` and [hi, 1] under a fresh id.
            let (fit0, arc0, pts0) = shape.piece_geometry(0.0, lo, Some(start), None)?;
            let (fit1, arc1, pts1) = shape.piece_geometry(hi, 1.0, None, Some(end))?;
            let created = self.fresh("w")?;
            let mut first = w.clone();
            first.fit = fit0;
            first.arc = arc0;
            first.pts = pts0;
            let mut second = w;
            second.id.clone_from(&created);
            second.fit = fit1;
            second.arc = arc1;
            second.pts = pts1;

            let size = |wire: &Wire| wire.pts.len().saturating_add(wire.fit.len());
            let kept_wires = self.wires.iter().enumerate().filter(|(i, _)| *i != wi);
            let count = kept_wires.clone().count().saturating_add(2);
            let points = kept_wires.map(|(_, wire)| size(wire)).fold(size(&first).saturating_add(size(&second)), usize::saturating_add);
            if count > crate::link::MAX_LINK_ENTITIES || points > 1_000_000 {
                return Err(SketchError::Invalid("3D curves exceed the stored geometry budget".into()));
            }

            let mut constraints = self.wire_constraints.clone();
            remap_trim_constraints(&mut constraints, id, last_index, is_arc, true, true, Some(&created));
            self.wires.splice(wi..=wi, [first, second]);
            self.wire_constraints = constraints;
            // A blend on the curve's end follows the second piece, which has that end now.
            self.move_blend_ends(id, crate::wire_blend::WireEnd::End, &created);
            self.prune_wire_constraints();
            self.validate_wire_constraints()?;
            Ok(WireTrimOutcome::Split { kept: id.to_string(), created })
        }
    }

    /// Preview the 3D world polyline that `extend_drawn_wire` would add from the end nearest `pick`.
    pub fn extend_drawn_wire_preview(&self, id: &str, frame: &WireFrame, pick: WirePick) -> Option<Vec<Vec3>> {
        let wi = self.wire_index(id)?;
        let w = self.wires.get(wi)?;
        let shape = WireShape::of(w, "Extend").ok()?;
        let (at_end, end_pt, hit) = wire_extend_target(self, w, shape, frame, pick).ok()?;
        let pts = match shape {
            WireShape::Line(..) => vec![end_pt, hit],
            WireShape::Arc(arc, _) => {
                let ext_arc = if at_end { WireArc { start: end_pt, end: hit, ..arc } } else { WireArc { start: hit, end: end_pt, ..arc } };
                arc_polyline(&ext_arc, ARC_TOL)
            }
        };
        Some(pts.into_iter().map(|p| frame.to_world(w.space, p)).collect())
    }

    /// Extend the end of drawn 3D line or arc `id` nearest `pick` out to the nearest 3D
    /// intersection with another wire or lifted 2D curve (or by 50 mm for an unobstructed 3D line).
    pub fn extend_drawn_wire(&mut self, id: &str, frame: &WireFrame, pick: WirePick) -> Result<WireExtendOutcome> {
        let wi = self.wire_index(id).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        let w = self.wires.get(wi).cloned().ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        let shape = WireShape::of(&w, "Extend")?;
        let (at_end, end_pt, hit) = wire_extend_target(self, &w, shape, frame, pick)?;
        apply_wire_extension(self, wi, shape, at_end, end_pt, hit, frame)
    }

    /// Extend two drawn 3D lines or arcs until they meet at a common 3D intersection point.
    pub fn extend_drawn_wire_pair(&mut self, id_a: &str, id_b: &str, frame: &WireFrame, picks: Option<[WirePick; 2]>) -> Result<WireExtendOutcome> {
        if id_a == id_b {
            return Err(SketchError::Invalid("give two different curves to extend together".into()));
        }
        let wi_a = self.wire_index(id_a).ok_or_else(|| SketchError::Unknown(id_a.to_string()))?;
        let wi_b = self.wire_index(id_b).ok_or_else(|| SketchError::Unknown(id_b.to_string()))?;
        let w_a = self.wires.get(wi_a).cloned().ok_or_else(|| SketchError::Unknown(id_a.to_string()))?;
        let w_b = self.wires.get(wi_b).cloned().ok_or_else(|| SketchError::Unknown(id_b.to_string()))?;
        let shape_a = WireShape::of(&w_a, "Extend")?;
        let shape_b_own = WireShape::of(&w_b, "Extend")?;

        // Express both unbounded supports in `w_a.space` to compute exact 3D meetings.
        let mut meetings: Vec<Vec3> = Vec::new();
        match (shape_a, shape_b_own) {
            (WireShape::Line(a0, a1), WireShape::Line(b0, b1)) => {
                let b0 = frame.convert_point(w_b.space, w_a.space, b0);
                let b1 = frame.convert_point(w_b.space, w_a.space, b1);
                let Some(dir_a) = (a1 - a0).normalized() else {
                    return Err(SketchError::Invalid("cannot determine extension direction".into()));
                };
                let mut dists = Vec::new();
                line_vs_segment_3d(a0, dir_a, b0, b1, true, &mut dists);
                for s in dists {
                    meetings.push(a0 + dir_a * s);
                }
            }
            (WireShape::Line(a0, a1), WireShape::Arc(arc_b, _)) => {
                let Some(dir_a) = (a1 - a0).normalized() else {
                    return Err(SketchError::Invalid("cannot determine extension direction".into()));
                };
                if let Some(mut c) = Circle3::from_wire_arc(&arc_b, frame, w_b.space, w_a.space) {
                    c.arc = None;
                    let mut dists = Vec::new();
                    line_vs_circle_3d(a0, dir_a, &c, &mut dists);
                    for s in dists {
                        meetings.push(a0 + dir_a * s);
                    }
                }
            }
            (WireShape::Arc(arc_a, _), WireShape::Line(b0, b1)) => {
                let b0 = frame.convert_point(w_b.space, w_a.space, b0);
                let b1 = frame.convert_point(w_b.space, w_a.space, b1);
                circle_vs_segment_3d(&arc_a, b0, b1, true, &mut meetings);
            }
            (WireShape::Arc(arc_a, _), WireShape::Arc(arc_b, _)) => {
                if let Some(mut c) = Circle3::from_wire_arc(&arc_b, frame, w_b.space, w_a.space) {
                    c.arc = None;
                    circle_vs_circle_3d(&arc_a, &c, &mut meetings);
                }
            }
        }
        if meetings.is_empty() {
            return Err(SketchError::Invalid("those two 3D curves do not meet in 3D".into()));
        }

        // Check how a wire reaches meeting point `q` (in that wire's space).
        let reach_for = |w: &Wire, shape: WireShape, pick: Option<WirePick>, q: Vec3| -> Option<(bool, Vec3, f64)> {
            let preferred_end = pick.and_then(|pk| shape.pick_point(w, frame, pk));
            match shape {
                WireShape::Line(a, b) => {
                    let candidates: Vec<bool> = match preferred_end {
                        Some(p) => vec![p.dist(b) <= p.dist(a)],
                        None => vec![false, true],
                    };
                    let mut best: Option<(bool, Vec3, f64)> = None;
                    for at_end in candidates {
                        let (end_pt, other_end) = if at_end { (b, a) } else { (a, b) };
                        let dir = (end_pt - other_end).normalized()?;
                        let travel = (q - end_pt).dot(dir);
                        if travel < -INTERSECT_TOL {
                            continue;
                        }
                        if has_collinear_continuation(self, &w.id, end_pt, dir, w.space, frame) && travel > INTERSECT_TOL {
                            continue;
                        }
                        let t = travel.max(0.0);
                        if best.is_none_or(|(_, _, d)| t < d) {
                            best = Some((at_end, end_pt, t));
                        }
                    }
                    best
                }
                WireShape::Arc(arc, sweep) => {
                    let u = (arc.start - arc.center).normalized()?;
                    let e = arc.normal.cross(u);
                    let v = q - arc.center;
                    let mut ang = v.dot(e).det_atan2(v.dot(u));
                    if ang < 0.0 {
                        ang += TAU;
                    }
                    let reach = TAU - sweep;
                    let ang_tol = (INTERSECT_TOL / arc.radius).max(1e-7);
                    let candidates: Vec<bool> = match preferred_end {
                        Some(p) => vec![p.dist(arc.end) <= p.dist(arc.start)],
                        None => vec![false, true],
                    };
                    let mut best: Option<(bool, Vec3, f64)> = None;
                    for at_end in candidates {
                        let end_ang = if at_end { sweep } else { 0.0 };
                        let mut travel = if at_end { (ang - end_ang).rem_euclid(TAU) } else { (end_ang - ang).rem_euclid(TAU) };
                        if travel >= TAU - ang_tol {
                            travel = 0.0;
                        }
                        // Reject closing an arc onto its own opposite endpoint (which would create
                        // degenerate identical endpoints) or growing into a same-circle continuation.
                        if travel > ang_tol && (travel >= reach - ang_tol || has_same_circle_continuation(self, &w.id, &arc, at_end, w.space, frame))
                        {
                            continue;
                        }
                        let dist = travel * arc.radius;
                        let end_pt = if at_end { arc.end } else { arc.start };
                        if best.is_none_or(|(_, _, d)| dist < d) {
                            best = Some((at_end, end_pt, dist));
                        }
                    }
                    best
                }
            }
        };

        let pick_a = picks.map(|p| p[0]);
        let pick_b = picks.map(|p| p[1]);
        let mut chosen: Option<(f64, Vec3, (bool, Vec3, f64), (bool, Vec3, f64))> = None;
        for q_a in meetings {
            let q_b = frame.convert_point(w_a.space, w_b.space, q_a);
            let Some(ra) = reach_for(&w_a, shape_a, pick_a, q_a) else { continue };
            let Some(rb) = reach_for(&w_b, shape_b_own, pick_b, q_b) else { continue };
            let total = ra.2 + rb.2;
            if chosen.is_none_or(|(best, ..)| total < best) {
                chosen = Some((total, q_a, ra, rb));
            }
        }
        let Some((_, q_a, (at_end_a, end_pt_a, travel_a), (at_end_b, end_pt_b, travel_b))) = chosen else {
            return Err(SketchError::Invalid("neither end of those 3D curves grows towards where they meet".into()));
        };
        let q_b = frame.convert_point(w_a.space, w_b.space, q_a);
        let mut staged = self.clone();
        let mut touched = Vec::new();
        let mut moved = String::new();
        if travel_a > INTERSECT_TOL {
            let wi_a = staged.wire_index(id_a).ok_or_else(|| SketchError::Unknown(id_a.to_string()))?;
            let out = apply_wire_extension(&mut staged, wi_a, shape_a, at_end_a, end_pt_a, q_a, frame)?;
            moved = out.moved;
            touched.extend(out.touched_wires);
        } else {
            touched.push(id_a.to_string());
        }
        if travel_b > INTERSECT_TOL {
            let wi_b = staged.wire_index(id_b).ok_or_else(|| SketchError::Unknown(id_b.to_string()))?;
            let out = apply_wire_extension(&mut staged, wi_b, shape_b_own, at_end_b, end_pt_b, q_b, frame)?;
            if moved.is_empty() {
                moved = out.moved;
            }
            touched.extend(out.touched_wires);
        } else {
            touched.push(id_b.to_string());
        }
        if moved.is_empty() {
            moved = format!("{id_a}.{}", if at_end_a { "end" } else { "start" });
        }
        *self = staged;
        Ok(WireExtendOutcome { moved, touched_wires: touched })
    }
}
