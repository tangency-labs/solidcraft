//! Contact between flat parts, decided on their exact outlines.
//!
//! A flat part has only faces square to one direction (caps, at any number of levels) and walls
//! along it, flat or cylindrical, its outlines lines and arcs: a plate, a pin, a counterbored hole,
//! a boss. Between two levels its section is the same, so it is a stack of layers, each a straight
//! prism. A hole drilled across the direction (a cylinder or a cone, its axis square to it) leaves it
//! one too: where the hole passes, a layer keeps the most there can be and the least there is. Two such parts along one direction share volume where two of their layers do: where their
//! thicknesses overlap and their outlines share area. So what a contact sweep asks (do they overlap,
//! how far apart are they) is answered in one plane, without a mesh or an intersection of solids.
//!
//! [`outlines`] reads a body, once; [`FlatPair`] answers for two bodies where they stand. Whatever
//! is not flat, or not decided here, is the caller's to decide on the solids.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use cad_geom::axis_geom::{cone_radius_within, direction_in_plane, is_square_to, points_to_axis, winding_turn};
use cad_geom::det::DetMath;

mod pair;
mod segments;

pub use pair::{FlatPair, MetLayers};

use std::f64::consts::TAU;

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, face_surface, planar_regions_boolean, plane_section_regions};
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
    /// Where holes pass through the layer across the direction, `regions` is the most there can be (as
    /// if they were not there) and this the least there is: the section less each hole's whole band,
    /// from side to side. `None`: the section is the same all the way through.
    least: Option<Box<Layer>>,
}

impl Layer {
    fn new(lo: f64, hi: f64, regions: Vec<Region2>) -> Self {
        let segs = regions.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).map(|s| (*s, s.bounds())).collect();
        Self { lo, hi, regions, segs, least: None }
    }

    /// The least there is of the layer ([`Layer::least`]): the layer itself where no hole passes.
    fn least(&self) -> &Layer {
        self.least.as_deref().unwrap_or(self)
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
        near(self.lo) && near(self.hi) && self.segs.iter().all(usable) && self.least.as_deref().is_none_or(Layer::is_usable)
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
    // Those that are the part all the way through before those with holes across them.
    read.sort_by_key(|o| (o.layers.iter().any(|l| l.least.is_some()), o.layers.len()));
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
        let FaceSurface::Cylinder { origin, radius, axis } = surface else { continue };
        // (A hole across shows in no section that is taken.)
        if !parallel(axis.vec(), plane.normal()) {
            continue;
        }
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

/// The outline along `n`, when every face is a cap, a wall along `n` or the wall of a hole across it.
/// Only a cap begins or ends a wall, so a section between two levels with caps that no hole passes is
/// the section all the way, as if the holes were not there.
fn outline_along(body: &Body, surfaces: &[FaceSurface], n: Vec3) -> Option<Outline> {
    let plane = Plane::from_normal(Vec3::ZERO, n)?;
    let (mut levels, mut across) = (Vec::new(), Vec::new());
    for (f, surface) in surfaces.iter().enumerate() {
        match surface {
            FaceSurface::Plane { normal, point } if parallel(normal.vec(), n) => levels.push(plane.height(*point)),
            FaceSurface::Plane { normal, .. } if is_square_to(normal.vec(), n, PARALLEL) => {}
            FaceSurface::Cylinder { axis, .. } if parallel(axis.vec(), n) => {}
            FaceSurface::Cylinder { axis, .. } | FaceSurface::Cone { axis, .. } if is_square_to(axis.vec(), n, PARALLEL) => across.push(f),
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
    let bands = if across.is_empty() { Vec::new() } else { hole_bands(body, surfaces, &across, &plane)? };
    let mut layers = Vec::new();
    for pair in levels.windows(2) {
        let [lo, hi] = *pair else { continue };
        let passing: Vec<&Band> = bands.iter().filter(|b| b.lo < hi - same && b.hi > lo + same).collect();
        // A hole is read within one layer.
        if passing.iter().any(|b| b.lo < lo - same || b.hi > hi + same) {
            return None;
        }
        let level = clear_level(lo, hi, &passing)?;
        let regions = plane_section_regions(body, &plane.offset(level), READ).ok()?;
        let layer = Layer::new(lo, hi, regions);
        if !layer.is_usable() || !is_whole(&layer, level, &traces) {
            return None;
        }
        // (Nothing between two levels: a body in lumps, one above the other.)
        if layer.segs.is_empty() {
            continue;
        }
        if passing.is_empty() {
            layers.push(layer);
        } else {
            layers.extend(holed(&layer, &passing, same)?);
        }
    }
    let far = |x: f64, y: f64| x.abs().max(y.abs());
    let across = layers.iter().flat_map(|l| &l.segs).map(|(_, b)| far(b.min.x, b.max.x).det_hypot(far(b.min.y, b.max.y)));
    let reach = across.fold(0.0, f64::max) + levels.iter().fold(0.0, |most: f64, h| most.max(h.abs()));
    (!layers.is_empty() && layers.len() <= MAX_LEVELS).then_some(Outline { plane, layers, reach })
}

/// The band of a hole across a part: the levels it is between, and its strip in the plane, as wide as
/// the hole and longer than the part.
struct Band {
    lo: f64,
    hi: f64,
    strip: Region2,
}

/// The bands of the holes whose walls are faces `across`, square to the normal of `plane`. `None`
/// unless each is the whole wall of a hole ([`whole_hole`]): then what the hole takes away is inside
/// it, within its band.
fn hole_bands(body: &Body, surfaces: &[FaceSurface], across: &[usize], plane: &Plane) -> Option<Vec<Band>> {
    let bounds = body.exact_bounds().ok()?;
    let corners: Vec<Vec3> = (0..8)
        .map(|k| Vec3::new([bounds.min.x, bounds.max.x][k & 1], [bounds.min.y, bounds.max.y][(k >> 1) & 1], [bounds.min.z, bounds.max.z][k >> 2]))
        .collect();
    let mut out = Vec::new();
    for f in across {
        let (on_axis, axis) = match surfaces.get(*f)? {
            FaceSurface::Cylinder { origin, axis, .. } => (*origin, axis.vec()),
            FaceSurface::Cone { apex, axis, .. } => (*apex, axis.vec()),
            _ => return None,
        };
        let wall = whole_hole(body, *f, on_axis, axis, plane.normal())?;
        let reach = match surfaces.get(*f)? {
            FaceSurface::Cone { half_angle, .. } => {
                // As wide as the cone is where the part ends, on the side of the apex the wall is on.
                cone_radius_within(on_axis, axis, *half_angle, wall, bounds.min, bounds.max)
            }
            FaceSurface::Cylinder { radius, .. } => *radius,
            _ => return None,
        };
        if !(reach.is_finite() && reach > 0.0) {
            return None;
        }
        let (level, centre) = (plane.height(on_axis), plane.to_local(on_axis));
        let run = direction_in_plane(plane, axis)?;
        let long = run * (corners.iter().map(|c| c.dist(on_axis)).fold(0.0, f64::max) + reach + 1.0);
        let wide = run.perp() * reach;
        let strip = Loop2::polygon(&[centre - long - wide, centre + long - wide, centre + long + wide, centre - long + wide]);
        out.push(Band { lo: level - reach, hi: level + reach, strip: Region2 { outer: strip, holes: Vec::new() } });
    }
    Some(out)
}

/// Whether face `f`, on a cylinder or a cone about the axis through `on_axis` along `axis`, square to
/// `n`, is the whole wall of a hole: its boundary two rims that each go once round the axis (a seam of
/// its surface between them is no boundary), the material outside it. Such a face takes away what is
/// inside it and nothing else. A slotted hole, half a hole, a rounded edge, a boss or the outside of a
/// pipe is not one. A point of the wall, when it is.
fn whole_hole(body: &Body, f: usize, on_axis: Vec3, axis: Vec3, n: Vec3) -> Option<Vec3> {
    const STEPS: u32 = 16;
    let loops = body.topology().face_edge_loops(f)?;
    // An edge the face has twice is a seam of its surface.
    let seam = |e: u32| loops.iter().flatten().filter(|(x, _)| *x == e).count() > 1;
    // Each rim, as points along it in turn.
    let mut rims: Vec<Vec<Vec3>> = Vec::new();
    for edges in &loops {
        // From after a seam, where there is one, so that each run of edges between seams is whole.
        let start = edges.iter().position(|(e, _)| seam(*e)).map_or(0, |k| k + 1);
        let mut rim: Vec<Vec3> = Vec::new();
        for (e, forward) in edges.iter().cycle().skip(start).take(edges.len()) {
            if seam(*e) {
                if !rim.is_empty() {
                    rims.push(std::mem::take(&mut rim));
                }
                continue;
            }
            let curve = body.edge_curve(*e as usize)?;
            let [t0, t1] = curve.interval();
            for k in 0..=STEPS {
                let part = f64::from(k) / f64::from(STEPS);
                rim.push(curve.point(if *forward { t0 + (t1 - t0) * part } else { t1 - (t1 - t0) * part })?);
            }
        }
        if !rim.is_empty() {
            rims.push(rim);
        }
    }
    let closes = 1e-6 * body.size().max(1.0);
    // Back where it started, once round the axis.
    let once_round = |rim: &Vec<Vec3>| match (rim.first(), rim.last()) {
        (Some(first), Some(last)) => first.dist(*last) <= closes && (winding_turn(rim, on_axis, axis, n).abs() / TAU - 1.0).abs() <= 0.01,
        _ => false,
    };
    let [first, _] = &rims[..] else { return None };
    if !rims.iter().all(once_round) {
        return None;
    }
    let wall = *first.first()?;
    // The normal out of the material points to the axis: the material is outside the wall.
    let out = body.face_normal_at(f, wall).ok().flatten()?;
    points_to_axis(out, wall, on_axis, axis, 1e-6).then_some(wall)
}

/// The middle of the widest stretch from `lo` to `hi` that none of `bands` passes, where the section
/// shows no hole across.
fn clear_level(lo: f64, hi: f64, bands: &[&Band]) -> Option<f64> {
    if bands.is_empty() {
        return Some(0.5 * (lo + hi));
    }
    let mut taken: Vec<(f64, f64)> = bands.iter().map(|b| (b.lo, b.hi)).collect();
    taken.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (mut from, mut widest) = (lo, (0.0, lo));
    for (l, h) in taken.into_iter().chain([(hi, hi)]) {
        if l - from > widest.0 {
            widest = (l - from, 0.5 * (from + l));
        }
        from = from.max(h);
    }
    (widest.0 > READ).then_some(widest.1)
}

/// `layer`, which `bands` pass, cut at each hole's lowest and highest level. Each piece keeps the
/// layer's section, the most there can be, and where holes pass it the least there is: that section
/// less each hole's whole band, from side to side.
fn holed(layer: &Layer, bands: &[&Band], same: f64) -> Option<Vec<Layer>> {
    let inside = bands.iter().flat_map(|b| [b.lo, b.hi]).filter(|l| *l > layer.lo + same && *l < layer.hi - same);
    let mut levels: Vec<f64> = [layer.lo, layer.hi].into_iter().chain(inside).collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|x, y| (*x - *y).abs() <= same);
    let mut out = Vec::new();
    for pair in levels.windows(2) {
        let [lo, hi] = *pair else { continue };
        let mut least: Option<Vec<Region2>> = None;
        for band in bands.iter().filter(|b| b.lo < hi - same && b.hi > lo + same) {
            let from = least.as_deref().unwrap_or(&layer.regions);
            least = Some(planar_regions_boolean(from, std::slice::from_ref(&band.strip), BoolOp::Cut, READ).ok()?);
        }
        let piece = Layer { least: least.map(|r| Box::new(Layer::new(lo, hi, r))), ..Layer::new(lo, hi, layer.regions.clone()) };
        if !piece.is_usable() {
            return None;
        }
        out.push(piece);
    }
    Some(out)
}

#[cfg(test)]
mod tests;
