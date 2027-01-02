//! Contact between flat parts, decided on their exact outlines.
//!
//! A flat part has only faces square to one direction (caps, at any number of levels) and walls
//! along it, flat or cylindrical, its outlines lines and arcs: a plate, a pin, a counterbored hole,
//! a boss. Between two levels its section is the same, so it is a stack of layers, each a straight
//! prism. A hole drilled across the direction (a cylinder or a cone, its axis square to it) leaves it
//! one too: where the hole passes, a layer keeps the most there can be and the least there is, and
//! against a part that is one prism, what it has between the levels the two share where the hole is a
//! round one with rims square to its axis (a pin going into a hole drilled into an edge). Two such
//! parts along one direction share volume where two of their layers do: where their
//! thicknesses overlap and their outlines share area. So what a contact sweep asks (do they overlap,
//! how far apart are they) is answered in one plane, without a mesh or an intersection of solids.
//!
//! A wall swept along the direction from a spline is held between two such outlines, one that holds
//! the part and one that lies in it ([`curves`]): what both say holds for the part.
//!
//! [`Directions`] reads a body, once, along each direction a pair needs; [`FlatPair`] answers for two
//! bodies where they stand. Whatever is not flat, or not decided here, is the caller's to decide on the
//! solids.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use cad_geom::axis_geom::{cone_radius_within, direction_in_plane, is_square_to, points_to_axis, span_along_axis, winding_turn};
use cad_geom::det::DetMath;

mod curved;
mod curves;
mod directions;
mod pair;
mod segments;

pub use curved::{Curved, CurvedContact, GAP_EPS, curved};
pub use directions::{Directions, Part};
pub use pair::{FlatPair, MetLayers};

use std::f64::consts::TAU;
use std::sync::{Arc, Mutex};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, planar_faces_on, planar_regions_boolean, plane_section_regions};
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
/// How finely the levels a layer is narrowed between are taken (mm): a part moved in its plane meets
/// another between the same levels, but for the last digits. Parts this near the same levels keep them
/// ([`FlatPair::keeps_levels`]).
const NARROW_LEVELS: f64 = 1e-9;
/// Most narrowings of one outline kept.
const MAX_NARROWED: usize = 64;
/// How far apart the two outlines that hold a curved wall and lie in it may be, as a share of the
/// part's size (the diagonal of its box): a thousandth of the meshes' chord tolerance, so that parts
/// come to rest that much nearer their touch than on the solids.
const BAND: f64 = 1e-6;

/// A flat part's outline in the body's own frame: its layers along the normal of `plane`, which is
/// through the origin, from the bottom up. A straight prism is one layer.
pub struct Outline {
    plane: Plane,
    layers: Vec<Layer>,
    /// How far its outlines reach from the origin in the plane, and its levels from the plane, put
    /// together: turning the plane by an angle moves no point of the part further than this times it.
    reach: f64,
    /// Its layers narrowed ([`Outline::narrowed`]): the layer, the levels in steps of
    /// [`NARROW_LEVELS`], and the layer narrowed between them (none where it is not).
    narrowed: Mutex<Vec<(usize, (i64, i64), Option<Arc<Layer>>)>>,
}

impl Outline {
    /// Where it comes among the outlines of its body.
    fn rank(&self) -> directions::Rank {
        (self.layers.iter().any(|l| l.least.is_some()), self.layers.len())
    }

    /// Layer `i` as a part the same all through from `lo` to `hi` (levels of this outline) meets it,
    /// where holes across it are known exactly ([`Layer::narrowed`]). Worked out once for each. It
    /// tells whether a part between those levels shares volume with the layer, and how far it is from
    /// it in the plane, which is no distance in space: nearer the top and bottom of a hole, over the
    /// part's corners, the hole is narrower, so a part moved to other levels can meet the layer sooner
    /// than that ([`FlatPair::gap`]).
    fn narrowed(&self, i: usize, lo: f64, hi: f64) -> Option<Arc<Layer>> {
        let layer = self.layers.get(i)?;
        layer.across.as_ref()?;
        let step = |x: f64| (x / NARROW_LEVELS).round();
        let (lo, hi) = (step(lo.max(layer.lo)), step(hi.min(layer.hi)));
        if !(lo.abs() < 1e15 && hi.abs() < 1e15 && hi > lo) {
            return None;
        }
        #[allow(clippy::cast_possible_truncation)]
        let key = (i, (lo as i64, hi as i64));
        if let Ok(kept) = self.narrowed.lock()
            && let Some((.., found)) = kept.iter().find(|(k, levels, _)| (*k, *levels) == key)
        {
            return found.clone();
        }
        let found = layer.narrowed(lo * NARROW_LEVELS, hi * NARROW_LEVELS).map(Arc::new);
        if let Ok(mut kept) = self.narrowed.lock()
            && kept.len() < MAX_NARROWED
        {
            kept.push((key.0, key.1, found.clone()));
        }
        found
    }
}

/// The part between two levels, the same section from one to the other.
#[derive(Clone, Debug)]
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
    /// The holes that pass across it, where each is known exactly ([`Across`]); `None` where one is
    /// not, or none passes.
    across: Option<Vec<Across>>,
    /// Whether its section has walls of curves, held between two outlines ([`curves`]): `regions`
    /// then holds the part and `least` lies in it, the curves between them.
    curved: bool,
}

/// A round hole across a layer, its cut known: about the axis at `level`, through `centre` along
/// `run` (a unit direction of the plane), of `radius`, its wall from `from` to `to` along `run`
/// (from `centre`) between two rims square to the axis.
#[derive(Clone, Copy, Debug)]
struct Across {
    level: f64,
    centre: Vec2,
    run: Vec2,
    radius: f64,
    from: f64,
    to: f64,
}

impl Across {
    /// What the hole takes away of every section from `lo` to `hi`: a slot as long as its wall, as
    /// wide as the hole is at the level of those furthest from its axis. `None` where that is nothing.
    fn slot(&self, lo: f64, hi: f64) -> Option<Region2> {
        let off = (lo - self.level).abs().max((hi - self.level).abs());
        let wide = (self.radius * self.radius - off * off).max(0.0).sqrt();
        (wide > READ).then(|| self.strip(wide))
    }

    /// The strip of the plane `wide` either side of the axis, along the wall.
    fn strip(&self, wide: f64) -> Region2 {
        let at = |along: f64, side: f64| self.centre + self.run * along + self.run.perp() * side;
        let outer = Loop2::polygon(&[at(self.from, -wide), at(self.to, -wide), at(self.to, wide), at(self.from, wide)]);
        Region2 { outer, holes: Vec::new() }
    }
}

impl Layer {
    fn new(lo: f64, hi: f64, regions: Vec<Region2>) -> Self {
        let segs = regions.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).map(|s| (*s, s.bounds())).collect();
        Self { lo, hi, regions, segs, least: None, across: None, curved: false }
    }

    /// The layer as a part the same all through from `lo` to `hi` meets it: what any of its sections
    /// between those levels has. A part like that shares volume with the layer where it shares area
    /// with one of them, and every hole across takes away of each of them a slot no narrower than it
    /// takes away where it is narrowest ([`Across::slot`]). Where no two of the holes come near each
    /// other that is what the layer has between those levels, the least there is too; else it is the
    /// most there can be, the least as before. `None` where the holes are not known ([`Layer::across`]).
    fn narrowed(&self, lo: f64, hi: f64) -> Option<Layer> {
        let across = self.across.as_ref()?;
        let mut regions = self.regions.clone();
        for slot in across.iter().filter_map(|a| a.slot(lo, hi)) {
            regions = planar_regions_boolean(&regions, std::slice::from_ref(&slot), BoolOp::Cut, READ).ok()?;
        }
        // Holes whose whole strips' boxes do not meet: the slots of one take nothing of another's.
        let boxes: Vec<_> = across.iter().map(|a| a.strip(a.radius).outer.segs.iter().map(Seg2::bounds).reduce(|x, y| x.union(&y))).collect();
        let apart = boxes.iter().enumerate().all(|(i, x)| {
            boxes.iter().skip(i + 1).all(|y| match (x, y) {
                (Some(x), Some(y)) => x.max.x < y.min.x || y.max.x < x.min.x || x.max.y < y.min.y || y.max.y < x.min.y,
                _ => false,
            })
        });
        let least = if apart { None } else { self.least.clone() };
        let layer = Layer { least, ..Layer::new(self.lo, self.hi, regions) };
        layer.is_usable().then_some(layer)
    }

    /// The least there is of the layer ([`Layer::least`]): the layer itself where no hole passes.
    fn least(&self) -> &Layer {
        self.least.as_deref().unwrap_or(self)
    }

    /// The layer whose section `regions` has walls swept from `walls`: as the outline that holds it,
    /// with the one that lies in it as the least there is ([`curves::bounded`]). As it is where none of
    /// those walls crosses the section.
    fn curved(lo: f64, hi: f64, regions: Vec<Region2>, walls: &[cad_geom::arc_bands::WallCurve], band: f64) -> Option<Layer> {
        let free = regions.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).any(|s| !matches!(s, Seg2::Line { .. } | Seg2::Arc { .. }));
        if !free {
            return Some(Layer::new(lo, hi, regions));
        }
        let (outer, inner) = curves::bounded(&regions, walls, band)?;
        Some(Layer { least: Some(Box::new(Layer::new(lo, hi, inner))), curved: true, ..Layer::new(lo, hi, outer) })
    }

    /// Whether holes pass across it: what it has of the part then depends on the levels.
    fn holed(&self) -> bool {
        self.least.is_some() && !self.curved
    }

    /// The least there is of the layer where holes pass across ([`Layer::least`]); the layer itself
    /// where none does, curved walls or not.
    fn without_holes(&self) -> &Layer {
        if self.curved { self } else { self.least() }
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
fn traces(body: &Body, surfaces: &[Option<FaceSurface>], plane: &Plane) -> Option<Vec<Trace>> {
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
        let Some(FaceSurface::Cylinder { origin, radius, axis }) = surface else { continue };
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

/// The section of `body` by `plane`, cut by the kernel.
fn section(body: &Body, plane: &Plane) -> Option<Vec<Region2>> {
    #[cfg(test)]
    SECTIONS_CUT.with(|c| c.set(c.get() + 1));
    plane_section_regions(body, plane, READ).ok()
}

/// The section of the layer of `body`, whose faces lie on `surfaces`, that ends at its lowest or its
/// highest caps, read from those, in `plane`: all of the layer's material ends at them and its walls run
/// along the normal, so they are its section. `out` is the side they face along the normal (1 or -1). A
/// cut through a wall swept from a spline is traced by the kernel step by step where the plane is not
/// square to the wall to the last digit, as a cap's normal often is not: that takes longer, and gives
/// many short pieces that may be further off the wall than a section is read to ([`READ`]), and leave
/// the part unread. A cap's edge has the wall's own curve. `None`, which leaves the layer to a cut,
/// where two caps share an edge (a cap in several faces: a cut has no edge between them), or a line or
/// an arc of one does not lie on a wall ([`on_a_wall`]).
fn capped(body: &Body, surfaces: &[Option<FaceSurface>], plane: &Plane, out: f64) -> Option<Vec<Region2>> {
    let caps = planar_faces_on(body, plane, READ).ok()?;
    let topology = body.topology();
    let mut seen = std::collections::HashSet::new();
    for cap in &caps {
        let edges = topology.face_edge_loops(cap.face)?;
        if plane.height(plane.origin + cap.outward) * out <= 0.0 || !edges.into_iter().flatten().all(|(e, _)| seen.insert(e)) {
            return None;
        }
    }
    let regions: Vec<Region2> = caps.into_iter().flat_map(|cap| cap.regions).collect();
    let on_walls = regions.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).all(|s| on_a_wall(s, surfaces, plane));
    (!regions.is_empty() && on_walls).then_some(regions)
}

/// Whether segment `s` of a cap in `plane` lies on a flat or a round wall of `surfaces`, to within what a
/// section is read to ([`READ`]). A cap's edges are read only to the kernel's own tolerance, which is
/// wider: a stretch of a spline that is nearly straight can come back as a line, which no wall has. A
/// free-form one is told by the curves of the walls ([`curves::bounded`]).
fn on_a_wall(s: &Seg2, surfaces: &[Option<FaceSurface>], plane: &Plane) -> bool {
    let n = plane.normal();
    surfaces.iter().flatten().any(|surface| match (s, surface) {
        (Seg2::Line { a, b }, FaceSurface::Plane { normal, point }) => {
            is_square_to(normal.vec(), n, PARALLEL)
                && Plane::from_normal(*point, normal.vec()).is_some_and(|w| [a, b].iter().all(|p| w.height(plane.to_world(**p)).abs() <= READ))
        }
        (Seg2::Arc { center, radius, .. }, FaceSurface::Cylinder { origin, radius: r, axis }) => {
            parallel(axis.vec(), n) && center.dist(plane.to_local(*origin)) + (radius - r).abs() <= READ
        }
        (Seg2::Line { .. } | Seg2::Arc { .. }, _) => false,
        _ => true,
    })
}

/// The caps of a body along a direction, and its walls that are no plain ones, as its faces tell.
struct Caps {
    /// Through the origin, along the direction.
    plane: Plane,
    /// The levels the caps are at, from the bottom up.
    levels: Vec<f64>,
    /// The faces that are walls of holes across, and those that are swept from splines.
    across: Vec<usize>,
    swept: Vec<usize>,
}

/// How far apart caps of a body of `size` are at two levels, and how near they are at one. Caps a rounding
/// error apart are at one level. Past a metre that error may be more than a section is read to, and caps
/// further apart than that, but too near to tell apart, leave the body unread: a boss lost between them
/// could be deeper than a touch.
fn level_steps(size: f64) -> (f64, f64) {
    let same = 1e-9 * size.max(1.0);
    (same, same.min(READ))
}

/// The caps along `n` of a body of `size` whose faces lie on `surfaces`, when every face is a cap, a wall
/// along `n` (flat, round or swept from a spline) or the wall of a hole across it.
fn caps_along(surfaces: &[Option<FaceSurface>], n: Vec3, size: f64) -> Option<Caps> {
    let plane = Plane::from_normal(Vec3::ZERO, n)?;
    let (mut levels, mut across, mut swept) = (Vec::new(), Vec::new(), Vec::new());
    for (f, surface) in surfaces.iter().enumerate() {
        match surface {
            Some(FaceSurface::Plane { normal, point }) if parallel(normal.vec(), n) => levels.push(plane.height(*point)),
            Some(FaceSurface::Plane { normal, .. }) if is_square_to(normal.vec(), n, PARALLEL) => {}
            Some(FaceSurface::Cylinder { axis, .. }) if parallel(axis.vec(), n) => {}
            Some(FaceSurface::Cylinder { axis, .. } | FaceSurface::Cone { axis, .. }) if is_square_to(axis.vec(), n, PARALLEL) => across.push(f),
            None => swept.push(f),
            _ => return None,
        }
    }
    // (Holes across a part with curved walls are not read.)
    if !swept.is_empty() && !across.is_empty() {
        return None;
    }
    let (same, near) = level_steps(size);
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|x, y| (*x - *y).abs() <= near);
    if levels.len() > MAX_LEVELS || levels.windows(2).any(|w| matches!(w, [lo, hi] if hi - lo <= same)) {
        return None;
    }
    Some(Caps { plane, levels, across, swept })
}

/// The least the rank of the outline along `caps` can be, `traces` those of its walls: no outline
/// ([`outline_along`]) comes before it. A wall that runs from one level to the next shows in the section
/// between them, or the part is not read ([`is_whole`]): so there is a layer there, of one piece at least.
/// A round hole across whose axis is in such a layer passes it, and has it cut into pieces, one with the
/// axis in it, which the hole passes too.
fn least_rank(surfaces: &[Option<FaceSurface>], caps: &Caps, traces: &[Trace], size: f64) -> directions::Rank {
    let near = level_steps(size).1;
    // (A section is taken further than this from the levels it is between: [`clear_level`].)
    let crossed = |lo: f64, hi: f64| traces.iter().any(|t| t.lo <= lo + 0.5 * near && t.hi >= hi - 0.5 * near);
    let shown: Vec<(f64, f64)> =
        caps.levels.windows(2).filter_map(|w| if let [lo, hi] = w { Some((*lo, *hi)) } else { None }).filter(|(lo, hi)| crossed(*lo, *hi)).collect();
    let passes = |f: &usize| match surfaces.get(*f) {
        Some(Some(FaceSurface::Cylinder { origin, radius, .. })) if *radius > 4.0 * near => {
            let level = caps.plane.height(*origin);
            shown.iter().any(|(lo, hi)| *lo <= level && level <= *hi)
        }
        _ => false,
    };
    (caps.across.iter().any(passes), shown.len().max(1))
}

/// The outline of `body`, whose faces lie on `surfaces`, along `caps`. Only a cap begins or ends a wall, so
/// a section between two levels with caps that no hole passes is the section all the way, as if the holes
/// were not there. `known`: the traces of its walls, where they were found before.
fn outline_along(body: &Body, surfaces: &[Option<FaceSurface>], caps: &Caps, known: Option<Vec<Trace>>) -> Option<Outline> {
    let Caps { plane, levels, across, swept } = caps;
    let plane = *plane;
    let (same, near) = level_steps(body.size());
    let walls: Vec<_> = swept.iter().map(|f| curves::wall_curve(body, *f, &plane)).collect::<Option<_>>()?;
    let band = BAND * body.size().max(1.0);
    // A part of one layer has every wall in its section: walls with more pieces than a section may have
    // leave it unread before it is cut.
    if levels.len() == 2 && curves::too_many_pieces(&walls, band) {
        return None;
    }
    let traces = known.map_or_else(|| traces(body, surfaces, &plane), Some)?;
    let bands = if across.is_empty() { Vec::new() } else { hole_bands(body, surfaces, across, &plane)? };
    // Which side of each hole's wall the material is on is asked first where there are fewer holes than
    // layers to read, as it was before: a boss among them then leaves the part unread at once. Where there
    // are more it is asked after the layers.
    let sides_first = bands.len() < levels.len();
    if sides_first && !bands.iter().all(|b| b.material_outside(body)) {
        return None;
    }
    // Each layer, the holes that pass it and the levels it is cut at for them, and no more layers than
    // are read.
    let (mut read, mut count) = (Vec::new(), 0);
    let (bottom, top) = (*levels.first()?, *levels.last()?);
    for pair in levels.windows(2) {
        let [lo, hi] = *pair else { continue };
        let passing: Vec<&Band> = bands.iter().filter(|b| b.lo < hi - near && b.hi > lo + near).collect();
        // A hole is read within one layer.
        if passing.iter().any(|b| b.lo < lo - near || b.hi > hi + near) {
            return None;
        }
        let level = clear_level(lo, hi, &passing)?;
        // Where walls are swept from splines the lowest and the highest layer are read from the caps
        // that end them, where they can be ([`capped`]).
        let end = match (walls.is_empty(), lo == bottom, hi == top) {
            (false, _, true) => Some((hi, 1.0)),
            (false, true, _) => Some((lo, -1.0)),
            _ => None,
        };
        let regions = match end.and_then(|(cap, out)| capped(body, surfaces, &plane.offset(cap), out)) {
            Some(regions) => regions,
            None => section(body, &plane.offset(level))?,
        };
        let layer = if walls.is_empty() { Layer::new(lo, hi, regions) } else { Layer::curved(lo, hi, regions, &walls, band)? };
        if !layer.is_usable() || !is_whole(&layer, level, &traces) {
            return None;
        }
        // (Nothing between two levels: a body in lumps, one above the other.)
        if layer.segs.is_empty() {
            continue;
        }
        let cuts = if passing.is_empty() { Vec::new() } else { cut_levels(&layer, &passing, same)? };
        count += cuts.len().saturating_sub(1).max(1);
        if count > MAX_LEVELS {
            return None;
        }
        read.push((layer, passing, cuts));
    }
    // Then what takes longer for a part with many holes: each hole's wall has the material outside it
    // (where that is not yet asked), then the pieces the holes cut the layers into.
    if read.is_empty() || !(sides_first || bands.iter().all(|b| b.material_outside(body))) {
        return None;
    }
    let mut layers = Vec::new();
    for (layer, passing, cuts) in read {
        if passing.is_empty() {
            layers.push(layer);
        } else {
            layers.extend(holed(&layer, &passing, &cuts, same)?);
        }
    }
    let far = |x: f64, y: f64| x.abs().max(y.abs());
    let across = layers.iter().flat_map(|l| &l.segs).map(|(_, b)| far(b.min.x, b.max.x).det_hypot(far(b.min.y, b.max.y)));
    let reach = across.fold(0.0, f64::max) + levels.iter().fold(0.0, |most: f64, h| most.max(h.abs()));
    (!layers.is_empty()).then_some(Outline { plane, layers, reach, narrowed: Mutex::default() })
}

/// The band of a hole across a part: the levels it is between, and its strip in the plane, as wide as
/// the hole and longer than the part.
struct Band {
    lo: f64,
    hi: f64,
    strip: Region2,
    /// The hole's cut, where it is known.
    exact: Option<Across>,
    /// Its wall, asked last which side its material is on ([`Band::material_outside`]).
    wall: Wall,
}

/// The wall of a hole across: face `face` about the axis through `on_axis` along `axis`, `point` on it.
struct Wall {
    face: usize,
    point: Vec3,
    on_axis: Vec3,
    axis: Vec3,
}

impl Band {
    /// Whether the material is outside the hole's wall: its normal out of the material points to the
    /// axis. A boss or the outside of a pipe is no hole. Asked of a part only once the rest of its
    /// outline that is quick to read is read, its layers no more than are read ([`outline_along`]):
    /// each answer takes the kernel a time that grows with the size of the whole part, so asked of every
    /// hole of a part with many holes it took a time that grew with the square of their count.
    fn material_outside(&self, body: &Body) -> bool {
        let Wall { face, point, on_axis, axis } = self.wall;
        #[cfg(test)]
        SIDES_ASKED.with(|c| c.set(c.get() + 1));
        body.face_normal_at(face, point).ok().flatten().is_some_and(|out| points_to_axis(out, point, on_axis, axis, 1e-6))
    }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread has asked which side of a hole's wall its material is on.
    static SIDES_ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many sections this thread has had the kernel cut.
    static SECTIONS_CUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The bands of the holes whose walls are faces `across`, square to the normal of `plane`. `None`
/// unless each is the whole wall of a hole ([`whole_hole`]): then what the hole takes away is inside
/// it, within its band.
fn hole_bands(body: &Body, surfaces: &[Option<FaceSurface>], across: &[usize], plane: &Plane) -> Option<Vec<Band>> {
    let bounds = body.exact_bounds().ok()?;
    let corners: Vec<Vec3> = (0..8)
        .map(|k| Vec3::new([bounds.min.x, bounds.max.x][k & 1], [bounds.min.y, bounds.max.y][(k >> 1) & 1], [bounds.min.z, bounds.max.z][k >> 2]))
        .collect();
    let mut out = Vec::new();
    for f in across {
        let (on_axis, axis) = match surfaces.get(*f)?.as_ref()? {
            FaceSurface::Cylinder { origin, axis, .. } => (*origin, axis.vec()),
            FaceSurface::Cone { apex, axis, .. } => (*apex, axis.vec()),
            _ => return None,
        };
        let (wall, along) = whole_hole(body, *f, on_axis, axis, plane.normal())?;
        let reach = match surfaces.get(*f)?.as_ref()? {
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
        // A round hole whose rims are square to its axis: its cut is known.
        let exact = match (surfaces.get(*f)?.as_ref()?, along) {
            (FaceSurface::Cylinder { radius, .. }, Some((from, to))) => Some(Across { level, centre, run, radius: *radius, from, to }),
            _ => None,
        };
        let wall = Wall { face: *f, point: wall, on_axis, axis };
        out.push(Band { lo: level - reach, hi: level + reach, strip: Region2 { outer: strip, holes: Vec::new() }, exact, wall });
    }
    Some(out)
}

/// Whether face `f`, on a cylinder or a cone about the axis through `on_axis` along `axis`, square to
/// `n`, is the whole wall of a hole: its boundary two rims that each go once round the axis (a seam of
/// its surface between them is no boundary), the material outside it ([`Band::material_outside`], asked
/// apart). Such a face takes away what is inside it and nothing else. A slotted hole, half a hole or a
/// rounded edge is not one. A point of the wall, when it is, and where each rim is square to the axis,
/// how far along it from `on_axis` the wall runs between them.
fn whole_hole(body: &Body, f: usize, on_axis: Vec3, axis: Vec3, n: Vec3) -> Option<(Vec3, Option<(f64, f64)>)> {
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
    let [first, second] = &rims[..] else { return None };
    if !rims.iter().all(once_round) {
        return None;
    }
    let wall = *first.first()?;
    let ([lo0, hi0], [lo1, hi1]) = (span_along_axis(first, on_axis, axis)?, span_along_axis(second, on_axis, axis)?);
    let along = (hi0 - lo0 <= READ && hi1 - lo1 <= READ).then(|| (lo0.min(lo1), hi0.max(hi1)));
    Some((wall, along))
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

/// The levels `layer`, which `bands` pass, is cut at: its own and each hole's lowest and highest level,
/// from the bottom up. As for a part's caps, `None` where two of them are more than `READ` apart and too
/// near to tell apart (`same`): the end of a hole lost between them could be deeper than a touch.
fn cut_levels(layer: &Layer, bands: &[&Band], same: f64) -> Option<Vec<f64>> {
    let near = same.min(READ);
    let inside = bands.iter().flat_map(|b| [b.lo, b.hi]).filter(|l| *l > layer.lo + near && *l < layer.hi - near);
    let mut levels: Vec<f64> = [layer.lo, layer.hi].into_iter().chain(inside).collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|x, y| (*x - *y).abs() <= near);
    (!levels.windows(2).any(|w| matches!(w, [lo, hi] if hi - lo <= same))).then_some(levels)
}

/// `layer`, which `bands` pass, cut at `levels` ([`cut_levels`]). Each piece keeps the layer's section,
/// the most there can be, and where holes pass it the least there is: that section less each hole's
/// whole band, from side to side.
fn holed(layer: &Layer, bands: &[&Band], levels: &[f64], same: f64) -> Option<Vec<Layer>> {
    let near = same.min(READ);
    let mut out = Vec::new();
    for pair in levels.windows(2) {
        let [lo, hi] = *pair else { continue };
        let mut least: Option<Vec<Region2>> = None;
        for band in bands.iter().filter(|b| b.lo < hi - near && b.hi > lo + near) {
            let from = least.as_deref().unwrap_or(&layer.regions);
            least = Some(planar_regions_boolean(from, std::slice::from_ref(&band.strip), BoolOp::Cut, READ).ok()?);
        }
        // Where every hole passing is known, what the piece has between any two levels is known too.
        let across = least.as_ref().and_then(|_| bands.iter().filter(|b| b.lo < hi - near && b.hi > lo + near).map(|b| b.exact).collect());
        let piece = Layer { least: least.map(|r| Box::new(Layer::new(lo, hi, r))), across, ..Layer::new(lo, hi, layer.regions.clone()) };
        if !piece.is_usable() {
            return None;
        }
        out.push(piece);
    }
    Some(out)
}

#[cfg(test)]
mod tests;
