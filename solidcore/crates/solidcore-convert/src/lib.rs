//! # solidcore-convert
//!
//! The one conversion between the record's plain data ([`solidcore_record`]) and the kernel's
//! values ([`solidcore`]): vectors, frames, planes, curves, surfaces and pcurves, both ways. The
//! kernel never sees the record (docs/layers.md §3), so every layer that holds records and calls
//! the kernel (the modelling layer, the mesher, the applications' boundary until the modelling
//! layer holds it) converts here, and nowhere else.
//!
//! Every function copies fields from one form to the other, and none computes: no square root,
//! trigonometry, product or solve (clippy `disallowed-methods`, this crate's `clippy.toml`, as
//! the record's). Each record kind has its kernel kind with the same fields, so every conversion
//! preserves the round trip within the record's geometry depth limit. The bare name converts the record to the
//! kernel, by reference (the caller keeps its record); `record_*` converts the kernel's value
//! back to the record, by value where it holds vectors that are moved rather than copied (the
//! caller has the value from the kernel), by reference for frames and planes.
//!
//! Arithmetic operators cannot be banned by clippy: review is the guard that none is used here.
//!
//! | Record | Kernel | To the kernel | Back |
//! |---|---|---|---|
//! | [`Vec3`] | [`solidcore::Vec3`] | [`vec3`] | [`record_vec3`], [`record_pair`], [`record_triple`], [`record_list`], [`record_table`] |
//! | [`Frame`] | [`k::Frame`] | [`frame`] | [`record_frame`] |
//! | [`Plane`] (origin and in-plane axes) | [`k::Frame`] | [`plane`] | [`record_plane`] |
//! | [`Curve`] | [`k::Curve`] | [`curve`] | [`record_curve`] |
//! | [`Surface`] | [`k::Surface`] | [`surface`] | [`record_surface`] |
//! | [`Curve2`] | [`k::Curve2`] | [`curve2`] | [`record_curve2`] |
//! | [`Vec2`] | [`solidcore::math::Vec2`] | [`vec2`] | [`record_vec2`] |
//! | [`Seg2`] | [`kp::Seg2`] | [`seg2`] | [`record_seg2`] |
//! | [`Loop2`] | [`kp::Loop2`] | [`loop2`] | [`record_loop2`] |
//! | [`Region2`] (a planar profile) | [`kp::Region2`] | [`region2`] | [`record_region2`] |
//! | [`BlendDefinition`](solidcore_record::brep::blend::BlendDefinition) (a face's blend) | `FaceDefinition` | [`blend::blend`] | [`blend::record_blend`] |
//!
//! [`brep`] converts the record's B-rep to the kernel's body and back; [`cell_grid`] the cell
//! grid's spec and plan; [`develop`] a sheet metal part's surfaces and its flat pattern; [`frame`]
//! frame-stock pieces, members and gusset supports; [`shaft_spline`] a shaft spline's numbers,
//! plan and outlines.

#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

pub mod blend;
pub mod brep;
pub mod cell_grid;
pub mod curve_context;
pub mod develop;
pub mod frame;
pub mod round_face;
pub mod shaft_spline;
pub mod sweep;

use solidcore::eval as k;
use solidcore::prism::profile as kp;
use solidcore_record::brep::{Curve, Curve2, Frame, Invalid, Surface, MAX_DEPTH};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

/// The record's vector as the kernel's.
#[must_use]
pub fn vec3(v: Vec3) -> solidcore::Vec3 {
    solidcore::Vec3::new(v.x, v.y, v.z)
}

/// A kernel vector as the record's.
#[must_use]
pub fn record_vec3(v: solidcore::Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// Two kernel vectors (a point and a derivative, or a point and a normal) as the record's.
#[must_use]
pub fn record_pair((a, b): (solidcore::Vec3, solidcore::Vec3)) -> (Vec3, Vec3) {
    (record_vec3(a), record_vec3(b))
}

/// Three kernel vectors (a point and two derivatives, or three second derivatives) as the
/// record's.
#[must_use]
pub fn record_triple(
    (a, b, c): (solidcore::Vec3, solidcore::Vec3, solidcore::Vec3),
) -> (Vec3, Vec3, Vec3) {
    (record_vec3(a), record_vec3(b), record_vec3(c))
}

/// Kernel vectors as the record's, in order.
#[must_use]
pub fn record_list(v: &[solidcore::Vec3]) -> Vec<Vec3> {
    v.iter().copied().map(record_vec3).collect()
}

/// A table of partial derivatives in the record's vectors: `d[i][j]` is `∂^(i+j) S / ∂u^i ∂v^j`.
pub type Table = [[Vec3; k::MAX_PARTIAL_ORDER + 1]; k::MAX_PARTIAL_ORDER + 1];

/// The kernel's table of partial derivatives ([`k::Partials`]) in the record's vectors.
#[must_use]
pub fn record_table(d: &k::Partials) -> Table {
    d.map(|row| row.map(record_vec3))
}

/// A record frame as the kernel's.
#[must_use]
pub fn frame(f: &Frame) -> k::Frame {
    k::Frame {
        origin: f.origin,
        x_axis: f.x_axis,
        y_axis: f.y_axis,
    }
}

/// A kernel frame as the record's.
#[must_use]
pub fn record_frame(f: &k::Frame) -> Frame {
    Frame {
        origin: f.origin,
        x_axis: f.x_axis,
        y_axis: f.y_axis,
    }
}

/// A sketch plane (its origin and in-plane axes) as the kernel's frame of the same three.
#[must_use]
pub fn plane(p: &Plane) -> k::Frame {
    k::Frame {
        origin: p.origin.into(),
        x_axis: p.x.into(),
        y_axis: p.y.into(),
    }
}

/// A kernel frame as the sketch plane of its origin and axes.
#[must_use]
pub fn record_plane(f: &k::Frame) -> Plane {
    Plane {
        origin: f.origin.into(),
        x: f.x_axis.into(),
        y: f.y_axis.into(),
    }
}

// Preflight bounds recursion before conversion, including before consuming kernel geometry.
macro_rules! depth_check {
    ($curve:ident, $surface:ident, $types:ident) => {
        fn $curve(c: &$types::Curve, depth: usize) -> bool {
            if depth > MAX_DEPTH {
                return false;
            }
            match c {
                $types::Curve::SurfaceIntersection {
                    surfaces, leader, ..
                } => surfaces.iter().all(|s| $surface(s, depth + 1)) && $curve(leader, depth + 1),
                $types::Curve::OnSurface { surface, .. } => $surface(surface, depth + 1),
                _ => true,
            }
        }
        fn $surface(s: &$types::Surface, depth: usize) -> bool {
            if depth > MAX_DEPTH {
                return false;
            }
            match s {
                $types::Surface::PlacedRevolution { profile, .. } => $curve(profile, depth + 1),
                _ => true,
            }
        }
    };
}
use solidcore_record::brep as r;
depth_check!(record_curve_fits, record_surface_fits, r);
depth_check!(kernel_curve_fits, kernel_surface_fits, k);

// Dropping a rejected owned tree recursively would itself overflow the stack.
enum KernelNode {
    Curve(k::Curve),
    Surface(k::Surface),
}
fn dismantle(root: KernelNode) {
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        match node {
            KernelNode::Curve(k::Curve::SurfaceIntersection {
                surfaces: [a, b],
                leader,
                ..
            }) => {
                pending.push(KernelNode::Curve(*leader));
                pending.push(KernelNode::Surface(*a));
                pending.push(KernelNode::Surface(*b));
            }
            KernelNode::Curve(k::Curve::OnSurface { surface, .. }) => {
                pending.push(KernelNode::Surface(*surface));
            }
            KernelNode::Surface(k::Surface::PlacedRevolution { profile, .. }) => {
                pending.push(KernelNode::Curve(*profile));
            }
            _ => {}
        }
    }
}

/// A record curve as the kernel's; refuses geometry deeper than [`MAX_DEPTH`].
pub fn curve(c: &Curve) -> Result<k::Curve, Invalid> {
    if !record_curve_fits(c, 0) {
        return Err(Invalid("geometry depth"));
    }
    curve_inner(c)
}
fn curve_inner(c: &Curve) -> Result<k::Curve, Invalid> {
    Ok(match c {
        Curve::Line { start, end } => k::Curve::Line {
            start: *start,
            end: *end,
        },
        Curve::Circle { frame: f, radius } => k::Curve::Circle {
            frame: frame(f),
            radius: *radius,
        },
        Curve::Ellipse { frame: f, radii } => k::Curve::Ellipse {
            frame: frame(f),
            radii: *radii,
        },
        Curve::Polyline { points } => k::Curve::Polyline {
            points: points.clone(),
        },
        Curve::Spline { knots, points } => k::Curve::Spline {
            knots: knots.clone(),
            points: points.clone(),
        },
        Curve::RationalSpline { knots, homogeneous } => k::Curve::RationalSpline {
            knots: knots.clone(),
            homogeneous: homogeneous.clone(),
        },
        Curve::OnSurface {
            surface,
            uv_curve,
            domain,
        } => k::Curve::OnSurface {
            surface: Box::new(surface_inner(surface)?),
            uv_curve: curve2(uv_curve),
            domain: *domain,
        },
        Curve::OnSurfaceRef {
            owner,
            uv_curve,
            domain,
        } => k::Curve::OnSurfaceRef {
            owner: *owner,
            uv_curve: curve2(uv_curve),
            domain: *domain,
        },
        Curve::SurfaceIntersection {
            surfaces: [a, b],
            leader,
            tolerance,
        } => k::Curve::SurfaceIntersection {
            surfaces: [Box::new(surface_inner(a)?), Box::new(surface_inner(b)?)],
            leader: Box::new(curve_inner(leader)?),
            tolerance: *tolerance,
        },
    })
}

/// A kernel curve as the record's; refuses geometry deeper than [`MAX_DEPTH`].
pub fn record_curve(c: k::Curve) -> Result<Curve, Invalid> {
    if !kernel_curve_fits(&c, 0) {
        dismantle(KernelNode::Curve(c));
        return Err(Invalid("geometry depth"));
    }
    Ok(record_curve_inner(c))
}
fn record_curve_inner(c: k::Curve) -> Curve {
    match c {
        k::Curve::Line { start, end } => Curve::Line { start, end },
        k::Curve::Circle { frame: f, radius } => Curve::Circle {
            frame: record_frame(&f),
            radius,
        },
        k::Curve::Ellipse { frame: f, radii } => Curve::Ellipse {
            frame: record_frame(&f),
            radii,
        },
        k::Curve::Polyline { points } => Curve::Polyline { points },
        k::Curve::Spline { knots, points } => Curve::Spline { knots, points },
        k::Curve::RationalSpline { knots, homogeneous } => {
            Curve::RationalSpline { knots, homogeneous }
        }
        k::Curve::OnSurface {
            surface,
            uv_curve,
            domain,
        } => Curve::OnSurface {
            surface: Box::new(record_surface_inner(*surface)),
            uv_curve: record_curve2(uv_curve),
            domain,
        },
        k::Curve::OnSurfaceRef {
            owner,
            uv_curve,
            domain,
        } => Curve::OnSurfaceRef {
            owner,
            uv_curve: record_curve2(uv_curve),
            domain,
        },
        k::Curve::SurfaceIntersection {
            surfaces: [a, b],
            leader,
            tolerance,
        } => Curve::SurfaceIntersection {
            surfaces: [
                Box::new(record_surface_inner(*a)),
                Box::new(record_surface_inner(*b)),
            ],
            leader: Box::new(record_curve_inner(*leader)),
            tolerance,
        },
    }
}

/// A portable procedural sweep as the kernel's DTO, copying each stored field.
#[must_use]
pub fn procedural_sweep(
    s: &solidcore_record::brep::sweep::ProceduralSweepRecord,
) -> solidcore::eval::geometry::sweep::ProceduralSweepRecord {
    sweep::procedural_sweep(s)
}

/// The kernel's procedural-sweep DTO as the portable record.
#[must_use]
pub fn record_procedural_sweep(
    s: solidcore::eval::geometry::sweep::ProceduralSweepRecord,
) -> solidcore_record::brep::sweep::ProceduralSweepRecord {
    sweep::record_procedural_sweep(s)
}

/// A record surface as the kernel's; refuses geometry deeper than [`MAX_DEPTH`].
pub fn surface(s: &Surface) -> Result<k::Surface, Invalid> {
    if !record_surface_fits(s, 0) {
        return Err(Invalid("geometry depth"));
    }
    surface_inner(s)
}
/// A blend label has no kernel surface of its own: its geometry is the face's NURBS form, and its
/// definition crosses with [`blend`].
fn surface_inner(s: &Surface) -> Result<k::Surface, Invalid> {
    Ok(match s {
        Surface::ProceduralSweep(s) => {
            k::Surface::ProceduralSweep(Box::new(sweep::procedural_sweep(s)))
        }
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => k::Surface::Plane {
            origin: *origin,
            u_axis: *u_axis,
            v_axis: *v_axis,
        },
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => k::Surface::PlaneThrough {
            origin: *origin,
            u_point: *u_point,
            v_point: *v_point,
        },
        Surface::Cylinder { frame: f, radius } => k::Surface::Cylinder {
            frame: frame(f),
            radius: *radius,
        },
        Surface::Cone {
            frame: f,
            radius_at_origin,
            half_angle,
        } => k::Surface::Cone {
            frame: frame(f),
            radius_at_origin: *radius_at_origin,
            half_angle: *half_angle,
        },
        Surface::Sphere { frame: f, radius } => k::Surface::Sphere {
            frame: frame(f),
            radius: *radius,
        },
        Surface::Torus {
            frame: f,
            major_radius,
            minor_radius,
            tube_start,
        } => k::Surface::Torus {
            frame: frame(f),
            major_radius: *major_radius,
            minor_radius: *minor_radius,
            tube_start: *tube_start,
        },
        Surface::BallPatch { center, radius } => k::Surface::BallPatch {
            center: *center,
            radius: *radius,
        },
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => k::Surface::Spline {
            u_knots: u_knots.clone(),
            v_knots: v_knots.clone(),
            points: points.clone(),
        },
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => k::Surface::RationalSpline {
            u_knots: u_knots.clone(),
            v_knots: v_knots.clone(),
            homogeneous: homogeneous.clone(),
        },
        Surface::PlacedRevolution {
            profile,
            origin,
            axis,
            matrix,
            forward,
        } => k::Surface::PlacedRevolution {
            profile: Box::new(curve_inner(profile)?),
            origin: *origin,
            axis: *axis,
            matrix: *matrix,
            forward: *forward,
        },
        Surface::Blend { .. } => {
            return Err(Invalid(
                "a blend's label: its geometry is the face's NURBS form",
            ))
        }
        Surface::Sweep { .. } => {
            return Err(Invalid(
                "a sweep's label: its geometry is the face's NURBS form",
            ))
        }
    })
}

/// A kernel surface as the record's; refuses geometry deeper than [`MAX_DEPTH`].
pub fn record_surface(s: k::Surface) -> Result<Surface, Invalid> {
    if !kernel_surface_fits(&s, 0) {
        dismantle(KernelNode::Surface(s));
        return Err(Invalid("geometry depth"));
    }
    Ok(record_surface_inner(s))
}
fn record_surface_inner(s: k::Surface) -> Surface {
    match s {
        k::Surface::ProceduralSweep(s) => {
            Surface::ProceduralSweep(Box::new(sweep::record_procedural_sweep(*s)))
        }
        k::Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => Surface::Plane {
            origin,
            u_axis,
            v_axis,
        },
        k::Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        },
        k::Surface::Cylinder { frame: f, radius } => Surface::Cylinder {
            frame: record_frame(&f),
            radius,
        },
        k::Surface::Cone {
            frame: f,
            radius_at_origin,
            half_angle,
        } => Surface::Cone {
            frame: record_frame(&f),
            radius_at_origin,
            half_angle,
        },
        k::Surface::Sphere { frame: f, radius } => Surface::Sphere {
            frame: record_frame(&f),
            radius,
        },
        k::Surface::Torus {
            frame: f,
            major_radius,
            minor_radius,
            tube_start,
        } => Surface::Torus {
            frame: record_frame(&f),
            major_radius,
            minor_radius,
            tube_start,
        },
        k::Surface::BallPatch { center, radius } => Surface::BallPatch { center, radius },
        k::Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => Surface::Spline {
            u_knots,
            v_knots,
            points,
        },
        k::Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        },
        k::Surface::PlacedRevolution {
            profile,
            origin,
            axis,
            matrix,
            forward,
        } => Surface::PlacedRevolution {
            profile: Box::new(record_curve_inner(*profile)),
            origin,
            axis,
            matrix,
            forward,
        },
    }
}

/// A record pcurve as the kernel's.
#[must_use]
pub fn curve2(c: &Curve2) -> k::Curve2 {
    match c {
        Curve2::Spline { knots, points } => k::Curve2::Spline {
            knots: knots.clone(),
            points: points.clone(),
        },
        Curve2::RationalSpline { knots, homogeneous } => k::Curve2::RationalSpline {
            knots: knots.clone(),
            homogeneous: homogeneous.clone(),
        },
    }
}

/// A kernel pcurve as the record's.
#[must_use]
pub fn record_curve2(c: k::Curve2) -> Curve2 {
    match c {
        k::Curve2::Spline { knots, points } => Curve2::Spline { knots, points },
        k::Curve2::RationalSpline { knots, homogeneous } => {
            Curve2::RationalSpline { knots, homogeneous }
        }
    }
}

/// The record's planar vector as the kernel's.
#[must_use]
pub fn vec2(v: Vec2) -> solidcore::math::Vec2 {
    solidcore::math::Vec2::new(v.x, v.y)
}

/// A kernel planar vector as the record's.
#[must_use]
pub fn record_vec2(v: solidcore::math::Vec2) -> Vec2 {
    Vec2::new(v.x, v.y)
}

/// A record profile segment as the kernel's, field for field.
#[must_use]
pub fn seg2(s: &Seg2) -> kp::Seg2 {
    match *s {
        Seg2::Line { a, b } => kp::Seg2::Line {
            a: vec2(a),
            b: vec2(b),
        },
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => kp::Seg2::Arc {
            center: vec2(center),
            radius,
            start,
            sweep,
        },
        Seg2::Cubic { p0, p1, p2, p3 } => kp::Seg2::Cubic {
            p0: vec2(p0),
            p1: vec2(p1),
            p2: vec2(p2),
            p3: vec2(p3),
        },
        Seg2::Conic { a, apex, b, w } => kp::Seg2::Conic {
            a: vec2(a),
            apex: vec2(apex),
            b: vec2(b),
            w,
        },
        Seg2::Bezier { n, p } => kp::Seg2::Bezier { n, p: p.map(vec2) },
    }
}

/// A kernel profile segment as the record's, field for field.
#[must_use]
pub fn record_seg2(s: &kp::Seg2) -> Seg2 {
    match *s {
        kp::Seg2::Line { a, b } => Seg2::Line {
            a: record_vec2(a),
            b: record_vec2(b),
        },
        kp::Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center: record_vec2(center),
            radius,
            start,
            sweep,
        },
        kp::Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
            p0: record_vec2(p0),
            p1: record_vec2(p1),
            p2: record_vec2(p2),
            p3: record_vec2(p3),
        },
        kp::Seg2::Conic { a, apex, b, w } => Seg2::Conic {
            a: record_vec2(a),
            apex: record_vec2(apex),
            b: record_vec2(b),
            w,
        },
        kp::Seg2::Bezier { n, p } => Seg2::Bezier {
            n,
            p: p.map(record_vec2),
        },
    }
}

/// A record profile loop as the kernel's.
#[must_use]
pub fn loop2(l: &Loop2) -> kp::Loop2 {
    kp::Loop2 {
        segs: l.segs.iter().map(seg2).collect(),
    }
}

/// A kernel profile loop as the record's.
#[must_use]
pub fn record_loop2(l: &kp::Loop2) -> Loop2 {
    Loop2 {
        segs: l.segs.iter().map(record_seg2).collect(),
    }
}

/// A record planar region (outer loop less its holes) as the kernel's.
#[must_use]
pub fn region2(r: &Region2) -> kp::Region2 {
    kp::Region2 {
        outer: loop2(&r.outer),
        holes: r.holes.iter().map(loop2).collect(),
    }
}

/// A kernel planar region as the record's.
#[must_use]
pub fn record_region2(r: &kp::Region2) -> Region2 {
    Region2 {
        outer: record_loop2(&r.outer),
        holes: r.holes.iter().map(record_loop2).collect(),
    }
}

/// The kernel's standing of an imported cubic as the record's.
#[must_use]
pub fn record_cubic_standing(
    s: solidcore::curve::hermite_curve::CubicStanding,
) -> solidcore_record::curve_query::CubicStanding {
    use solidcore::curve::hermite_curve::CubicStanding as K;
    use solidcore_record::curve_query::CubicStanding as R;
    match s {
        K::Chord => R::Chord,
        K::Curve => R::Curve,
        K::Refused => R::Refused,
    }
}
