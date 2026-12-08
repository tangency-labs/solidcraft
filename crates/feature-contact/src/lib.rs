//! Contact between flat parts, decided on their exact outlines.
//!
//! A flat part has only faces square to one direction (caps, at any number of levels) and walls
//! along it, flat or cylindrical, its outlines lines and arcs: a plate, a pin, a counterbored hole,
//! a boss. Between two levels its section is the same, so it is a stack of layers, each a straight
//! prism. Two such parts along one direction share volume where two of their layers do: where their
//! thicknesses overlap and their outlines share area. So what a contact sweep asks (do they overlap,
//! how far apart are they) is answered in one plane, without a mesh or an intersection of solids.
//!
//! [`outlines`] reads a body, once; [`FlatPair`] answers for two bodies where they stand. Whatever
//! is not flat, or not decided here, is the caller's to decide on the solids.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use solidcraft_math::det::DetMath;

mod pair;
mod segments;

pub use pair::{FlatPair, MetLayers};

use cad_values::{Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, FaceSurface, face_surface, plane_section_regions};
use solidcraft_math::prelude::*;

use segments::{Boxed, clearance};

/// How far directions may be off parallel or square (rad).
const PARALLEL: f64 = 1e-9;
/// How far a section's pieces may end apart and still join, and how near a curve has to be to a line
/// or an arc to be read as one (mm).
const READ: f64 = 1e-6;
/// Bodies with more faces are not read.
const MAX_FACES: usize = 1024;
/// Most directions tried for one body's caps: a plate's walls face many ways, and may come first.
const MAX_AXES: usize = 64;
/// Bodies with caps at more levels are not read.
const MAX_LEVELS: usize = 64;
/// Furthest coordinate, and largest radius, of an outline (mm): past it a double has too few digits
/// left to tell where two segments meet ([`segments::MEET`]).
const MAX_REACH: f64 = 1e6;

/// A flat part's outline in the body's own frame: its layers along the normal of `plane`, which is
/// through the origin, from the bottom up. A straight prism is one layer.
pub struct Outline {
    plane: Plane,
    layers: Vec<Layer>,
    /// How far its outlines reach from the origin in the plane, and its levels from the plane, put
    /// together: turning the plane by an angle moves no point of the part further than this times it.
    reach: f64,
}

/// The part between two levels, the same section from one to the other.
struct Layer {
    lo: f64,
    hi: f64,
    /// The section: the material is to the left of every loop.
    regions: Vec<Region2>,
    /// Every segment of `regions`, with its box.
    segs: Vec<Boxed>,
}

impl Layer {
    fn new(lo: f64, hi: f64, regions: Vec<Region2>) -> Self {
        let segs = regions.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).map(|s| (*s, s.bounds())).collect();
        Self { lo, hi, regions, segs }
    }

    /// Whether the layer is of lines and arcs alone, near enough to the origin to be compared.
    fn is_usable(&self) -> bool {
        let near = |x: f64| x.abs() <= MAX_REACH;
        let at = |p: Vec2| near(p.x) && near(p.y);
        // (The ends, not the box, which leaves out a point that is no number.)
        let usable = |(s, _): &Boxed| {
            let kind = match s {
                Seg2::Line { .. } => true,
                Seg2::Arc { center, radius, .. } => at(*center) && near(*radius),
                _ => false,
            };
            kind && at(s.start()) && at(s.end())
        };
        near(self.lo) && near(self.hi) && self.segs.iter().all(usable)
    }
}

/// Every way `body` is a stack of prisms with outlines of lines and arcs, those of fewest layers
/// first. None for a body that is not a flat part.
pub fn outlines(body: &Body) -> Vec<Outline> {
    let faces = body.face_count();
    if body.is_mesh() || faces > MAX_FACES || body.is_surface() {
        return Vec::new();
    }
    let Some(surfaces) = (0..faces).map(|f| face_surface(body, f)).collect::<Option<Vec<_>>>() else {
        return Vec::new();
    };
    let mut axes: Vec<Vec3> = Vec::new();
    for surface in &surfaces {
        if let FaceSurface::Plane { normal, .. } = surface
            && axes.len() < MAX_AXES
            && !axes.iter().any(|a| parallel(*a, normal.vec()))
        {
            axes.push(normal.vec());
        }
    }
    let mut read: Vec<Outline> = axes.into_iter().filter_map(|n| outline_along(body, &surfaces, n)).collect();
    read.sort_by_key(|o| o.layers.len());
    read
}

fn parallel(a: Vec3, b: Vec3) -> bool {
    a.cross(b).len() <= PARALLEL
}

/// What a section has to show of the walls it crosses, with the levels it is there between: the foot
/// of an edge along the walls, or the circle of a round one.
struct Trace {
    lo: f64,
    hi: f64,
    of: Mark,
}

enum Mark {
    Foot(Vec2),
    Circle { center: Vec2, radius: f64 },
}

/// The traces of every wall of `body`, whose faces lie on `surfaces`, along the normal of `plane`.
fn traces(body: &Body, surfaces: &[FaceSurface], plane: &Plane) -> Option<Vec<Trace>> {
    let topology = body.topology();
    let ends = |e: usize| -> Option<[Vec3; 2]> {
        let [a, b] = topology.edge_vertices(e)?;
        Some([body.vertex_point(a as usize)?, body.vertex_point(b as usize)?])
    };
    let mut out = Vec::new();
    for e in 0..body.edge_count() {
        let [a, b] = ends(e)?;
        let (ha, hb) = (plane.height(a), plane.height(b));
        if (ha - hb).abs() > READ {
            out.push(Trace { lo: ha.min(hb), hi: ha.max(hb), of: Mark::Foot(plane.to_local(a)) });
        }
    }
    for (f, surface) in surfaces.iter().enumerate() {
        let FaceSurface::Cylinder { origin, radius, .. } = surface else { continue };
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for (e, _) in topology.face_edge_loops(f)?.into_iter().flatten() {
            for p in ends(e as usize)? {
                (lo, hi) = (lo.min(plane.height(p)), hi.max(plane.height(p)));
            }
        }
        // (Nothing known of where it is: no section can be shown to be whole.)
        if lo > hi {
            return None;
        }
        out.push(Trace { lo, hi, of: Mark::Circle { center: plane.to_local(*origin), radius: *radius } });
    }
    Some(out)
}

/// Whether a section at `level` shows every wall it crosses. The kernel's section leaves out a face it
/// fails on. Where the rest does not close it says so, but a loop that is lost whole leaves no trace: a
/// hole filled, a boss gone. Each loop either has a corner or a join, where an edge runs along the
/// walls, or is the circle of one round wall, and no other loop runs through the same place.
fn is_whole(layer: &Layer, level: f64, traces: &[Trace]) -> bool {
    const NEAR: f64 = 10.0 * READ;
    let crossed: Vec<&Trace> = traces.iter().filter(|t| t.lo <= level && level <= t.hi).collect();
    // The radii of the other round walls about a centre: an arc that shows one of them shows only the
    // one it is nearest to. (A wall in several faces has one radius.)
    let others = |c: Vec2, r: f64| {
        crossed.iter().filter_map(move |t| match t.of {
            Mark::Circle { center, radius } if center.dist(c) <= NEAR && (radius - r).abs() > READ => Some(radius),
            _ => None,
        })
    };
    crossed.iter().all(|t| match t.of {
        Mark::Foot(p) => clearance(p, &layer.segs) <= NEAR,
        Mark::Circle { center: c, radius: r } => layer.segs.iter().any(|(s, _)| {
            matches!(s, Seg2::Arc { center, radius, .. } if center.dist(c) <= NEAR && (radius - r).abs() <= NEAR
                && others(c, r).all(|o| (radius - o).abs() > (radius - r).abs()))
        }),
    })
}

/// The outline along `n`, when every face is a cap or a wall along `n`. Only a cap begins or ends a
/// wall, so the section half way between two levels with caps is the section all the way.
fn outline_along(body: &Body, surfaces: &[FaceSurface], n: Vec3) -> Option<Outline> {
    let plane = Plane::from_normal(Vec3::ZERO, n)?;
    let mut levels = Vec::new();
    for surface in surfaces {
        match surface {
            FaceSurface::Plane { normal, point } if parallel(normal.vec(), n) => levels.push(plane.height(*point)),
            FaceSurface::Plane { normal, .. } if normal.vec().dot(n).abs() <= PARALLEL => {}
            FaceSurface::Cylinder { axis, .. } if parallel(axis.vec(), n) => {}
            _ => return None,
        }
    }
    // Caps a rounding error apart are at one level. Past a metre that error may be more than a section
    // is read to, and caps further apart than that, but too near to tell apart, leave the body unread:
    // a boss lost between them could be deeper than a touch.
    let same = 1e-9 * body.size().max(1.0);
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|x, y| (*x - *y).abs() <= same.min(READ));
    if levels.len() > MAX_LEVELS || levels.windows(2).any(|w| matches!(w, [lo, hi] if hi - lo <= same)) {
        return None;
    }
    let traces = traces(body, surfaces, &plane)?;
    let mut layers = Vec::new();
    for pair in levels.windows(2) {
        let [lo, hi] = *pair else { continue };
        let middle = 0.5 * (lo + hi);
        let regions = plane_section_regions(body, &plane.offset(middle), READ).ok()?;
        let layer = Layer::new(lo, hi, regions);
        if !layer.is_usable() || !is_whole(&layer, middle, &traces) {
            return None;
        }
        // (Nothing between two levels: a body in lumps, one above the other.)
        if !layer.segs.is_empty() {
            layers.push(layer);
        }
    }
    let far = |x: f64, y: f64| x.abs().max(y.abs());
    let across = layers.iter().flat_map(|l| &l.segs).map(|(_, b)| far(b.min.x, b.max.x).det_hypot(far(b.min.y, b.max.y)));
    let reach = across.fold(0.0, f64::max) + levels.iter().fold(0.0, |most: f64, h| most.max(h.abs()));
    (!layers.is_empty()).then_some(Outline { plane, layers, reach })
}

#[cfg(test)]
mod tests;
