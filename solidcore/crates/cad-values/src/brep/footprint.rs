//! The heap a record holds: what keeping a record costs a cache with a byte budget.
//!
//! Every list is counted by its capacity, so the count is the bytes the allocator gave the record,
//! not only the ones in use. A blend definition is counted by its items
//! ([`blend::BlendDefinition::items`]), each one a 3D point (`[f64; 3]`): `items` counts a control
//! point once and a knot or a weight once, so a net's points, which are what grows, are charged
//! what they hold, and its knots and weights a little more.
//!
//! A value held with other records ([`Shared`]) is counted whole in each: a cache may let go of
//! the others first, and the count is then what this record keeps.

use std::mem::size_of;

use super::sweep::{SweepDefinition, SweepMotion};
use super::{Brep, Curve, Curve2, Face, Loop, Shared, Shell, Surface, blend};

/// The bytes a list of `T` holds on the heap, by its capacity.
fn list<T>(v: &Vec<T>) -> usize {
    v.capacity().saturating_mul(size_of::<T>())
}

/// The bytes a shared value holds, given what its own lists hold: itself and its two counters.
fn shared<T>(value: &Shared<T>, lists: fn(&T) -> usize) -> usize {
    size_of::<T>()
        .saturating_add(2 * size_of::<usize>())
        .saturating_add(lists(value))
}

impl Brep {
    /// The bytes this record holds on the heap: every list by its capacity, every boxed part,
    /// and the knots, points and pcurves of its splines. The record itself (`size_of::<Brep>()`)
    /// is not included: it sits where its owner keeps it.
    pub fn heap_bytes(&self) -> usize {
        let regions = self.regions.iter().fold(list(&self.regions), |n, r| {
            n.saturating_add(list(&r.shells))
        });
        let shells = self
            .shells
            .iter()
            .fold(list(&self.shells), |n, s| n.saturating_add(shell(s)));
        let faces = self
            .faces
            .iter()
            .fold(list(&self.faces), |n, f| n.saturating_add(face(f)));
        let edges = self.edges.iter().fold(list(&self.edges), |n, e| {
            n.saturating_add(curve(&e.curve))
                .saturating_add(e.nurbs.as_ref().map_or(0, |n| shared(n, curve)))
                .saturating_add(list(&e.uses))
        });
        regions
            .saturating_add(shells)
            .saturating_add(faces)
            .saturating_add(edges)
            .saturating_add(list(&self.vertices))
    }
}

fn shell(s: &Shell) -> usize {
    match s {
        Shell::Faces { faces, wires } => list(faces).saturating_add(list(wires)),
        Shell::Wire { edges } => list(edges),
        Shell::Vertex { .. } => 0,
    }
}

fn face(f: &Face) -> usize {
    let loops = f.loops.iter().fold(list(&f.loops), |n, l| match l {
        Loop::Edges { edges } => edges.iter().fold(n.saturating_add(list(edges)), |n, e| {
            n.saturating_add(shared(&e.pcurve, curve2))
        }),
        Loop::Vertex { .. } => n,
    });
    surface(&f.surface)
        .saturating_add(f.nurbs.as_ref().map_or(0, |n| shared(n, surface)))
        .saturating_add(loops)
}

fn curve2(c: &Curve2) -> usize {
    match c {
        Curve2::Spline { knots, points } => list(knots).saturating_add(list(points)),
        Curve2::RationalSpline { knots, homogeneous } => {
            list(knots).saturating_add(list(homogeneous))
        }
    }
}

fn curve(c: &Curve) -> usize {
    match c {
        Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. } => 0,
        Curve::Polyline { points } => list(points),
        Curve::Spline { knots, points } => list(knots).saturating_add(list(points)),
        Curve::RationalSpline { knots, homogeneous } => {
            list(knots).saturating_add(list(homogeneous))
        }
        Curve::SurfaceIntersection {
            surfaces, leader, ..
        } => surfaces
            .iter()
            .fold(size_of::<Curve>().saturating_add(curve(leader)), |n, s| {
                n.saturating_add(size_of::<Surface>())
                    .saturating_add(surface(s))
            }),
    }
}

fn surface(s: &Surface) -> usize {
    match s {
        Surface::Plane { .. }
        | Surface::PlaneThrough { .. }
        | Surface::Cylinder { .. }
        | Surface::Cone { .. }
        | Surface::Sphere { .. }
        | Surface::Torus { .. }
        | Surface::BallPatch { .. } => 0,
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => points.iter().fold(
            list(u_knots)
                .saturating_add(list(v_knots))
                .saturating_add(list(points)),
            |n, row| n.saturating_add(list(row)),
        ),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => homogeneous.iter().fold(
            list(u_knots)
                .saturating_add(list(v_knots))
                .saturating_add(list(homogeneous)),
            |n, row| n.saturating_add(list(row)),
        ),
        Surface::PlacedRevolution { profile, .. } => {
            size_of::<Curve>().saturating_add(curve(profile))
        }
        Surface::Blend { definition } => size_of::<blend::BlendDefinition>()
            .saturating_add(definition.items().saturating_mul(size_of::<[f64; 3]>())),
        Surface::Sweep { definition } => {
            size_of::<SweepDefinition>().saturating_add(sweep(definition))
        }
    }
}

fn sweep(d: &SweepDefinition) -> usize {
    let law = match &d.motion {
        SweepMotion::Screw { law, .. } => law
            .as_ref()
            .map_or(0, |l| list(&l.angles).saturating_add(list(&l.offsets))),
    };
    curve(&d.profile)
        .saturating_add(list(&d.stations))
        .saturating_add(list(&d.half_angles))
        .saturating_add(law)
}
