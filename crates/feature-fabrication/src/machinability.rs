//! What a milling cutter can and cannot do to a body, read from the record's exact faces and
//! edges (the router's [`solidcraft_kernel::query::Query`]): the inside corners a round cutter leaves, the faces no setup
//! reaches, and the walls too thin to hold.
//!
//! A *setup* is a direction the cutter comes from, along its axis. A face is *reached* from a
//! setup when no part of it faces away from the cutter (its normal out of the material has no
//! negative component along the setup beyond rounding) and, for a plane or a cylinder, a ray
//! from a point inside the face, set a hair off it, along the setup meets no face of the body
//! (nothing shades it). The stock's underside, a plane square to the setup at the lowest level
//! of the body, counts as reached. Other surfaces are not judged: they are neither reached nor
//! undercuts, and [`Report::unjudged`] lists them with their surface kind. The shadow test is skipped
//! for a body whose faces squared times its setups pass [`MAX_RAY_WORK`] (the report says so:
//! [`Report::shadows`]); the faces are then judged by orientation alone.
//!
//! Five findings, each against the setups given:
//! - [`Round`]: a concave cylindrical wall (material outside the cylinder, so an inside
//!   fillet, a pocket's rounded corner, the end of a slot) whose axis runs along a setup, with
//!   its radius and the extent of the wall along the axis. A wall that closes round the axis
//!   (a seam: a drilled hole) is not a corner and is left out. A round that a setup *not*
//!   along its axis is proven to reach (a shadow ray went out clear) is left out too: a flat
//!   cutter from that side cuts it, so adding a setup never adds a finding. Without the shadow
//!   test nothing is cleared.
//! - [`Corner`]: a straight edge along a setup between two planar faces in an inside corner (any
//!   angle but flat): radius zero, no round cutter cuts it. Left out, as a round is, when a
//!   setup not along the edge reaches both faces.
//! - [`Undercut`]: a face no setup reaches.
//! - [`ThinWall`]: two planar faces facing away from each other, with material between them, at
//!   a distance under the limit, over a stretch where both lie on their faces. Only opposite
//!   parallel planes are judged.
//! - [`Gap`]: two planar walls facing toward each other along a reachable setup, with clear air
//!   between them, at a distance up to the gap limit, over a stretch where both lie on their
//!   faces. Only opposite parallel planes are judged.
//!
//! Every face is read as its label says (the surface, not its NURBS form): `forward` of a
//! a record face's side is whether the shell uses the face along the natural normal of that
//! label, and the caller turns it so when the record's NURBS form runs against its label. A
//! round kept as a blend definition has no label here and is not seen.
//!
//! Not upstream: SolidCraft's machinability check (tangency-labs/solidcraft#24119).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::{Refused, Result};
use cad_values::Vec3;
use solidcraft_feature_holes::hole_stacks::{edge_points, frame_axis};
use solidcraft_kernel::api::record::brep::{Curve, Surface};
use solidcraft_kernel::api::topology::{TopoLoop, TopoShell};
use solidcraft_kernel::query::Query;
use solidcraft_kernel::{Body, watch};
use solidcraft_math::prelude::*;

/// What [`analyse_body`] names in its refusals.
const OP: &str = "machinability";

/// The window installs a kernel watch around the command. Cancellation is sticky:
/// passes can drop their work, but the caller must never publish a partial report.
fn checkpoint() -> Result<()> {
    if watch::cancelled() {
        return Err(Refused { kind: crate::RefusedKind::Failed, operation: OP, reason: "cancelled".into() });
    }
    Ok(())
}

/// Bound work between polls even for samples or pairs that need no kernel query.
fn stop_scan(done: usize) -> bool {
    done.is_multiple_of(256) && watch::cancelled()
}

/// Most faces one call reads; a larger body is refused rather than answered slowly.
const MAX_FACES: usize = 20_000;
/// Most setups one call takes.
pub const MAX_SETUPS: usize = 64;
/// The most (faces squared times setups) the shadow test is run for.
pub const MAX_RAY_WORK: usize = 2_000_000;
/// Most pairs of planar faces the thin-wall pass compares.
const MAX_PAIRS: usize = 100_000_000;
/// Most points the thin-wall pass tests against faces.
const MAX_CHECKS: usize = 400_000;
/// Two unit directions are parallel, either way round, when their dot is this close to one.
const PARALLEL: f64 = 1.0 - 1e-9;
/// A normal's component along a setup below minus this faces away from the cutter: allows for
/// rounding in a wall that is square to the setup.
const BACK: f64 = 1e-6;
/// The sag (mm) the boundary of a curved face is sampled to.
const SAG: f64 = 1e-3;
/// Lengths (mm) closer than this are one level, and an overlap this narrow is none.
const LEVEL: f64 = 1e-6;
/// How far (mm) from a face's surface a point may be and still lie on it.
const ACCEPT: f64 = 1e-6;
/// How far (mm) off a face a shadow ray starts.
const OFFSET: f64 = 1e-3;
/// Two planar faces whose crease is under this (a dot of normals, about 0.06°) are one surface.
const CREASE: f64 = 1e-3;
/// Largest wall limit accepted (mm): far past any real part.
const MAX_WALL: f64 = 1.0e6;
/// Largest gap limit accepted (mm): covers twice [`MAX_WALL`] (`2 × min_internal_radius_mm`).
const MAX_GAP: f64 = 2.0 * MAX_WALL;
/// Points per side of the grid a wall's overlap is tried on.
const GRID: usize = 5;
/// Most boundary points a plane face's inside point is tried from.
const TRIES: usize = 16;

/// A concave cylindrical wall along a setup: an inside corner of a given radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    /// The record face.
    pub face: usize,
    /// The radius (mm).
    pub radius: f64,
    /// The unit axis of the cylinder.
    pub axis: Vec3,
    /// The first setup the axis runs along, by its index.
    pub setup: usize,
    /// The extent of the wall along the axis (mm).
    pub depth: f64,
    /// A point on the wall's boundary, near its middle.
    pub at: Vec3,
}

/// A sharp inside corner along a setup, between two planar faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// The record edge.
    pub edge: usize,
    /// The two record faces.
    pub faces: [usize; 2],
    /// The first setup the edge runs along, by its index.
    pub setup: usize,
    /// The edge's length (mm).
    pub length: f64,
    /// The middle of the edge.
    pub at: Vec3,
}

/// A face no setup reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Undercut {
    /// The record face.
    pub face: usize,
    /// A point on the face's boundary, near its middle.
    pub at: Vec3,
}

/// A face the reach test did not judge, so it is neither reached nor an undercut: its surface is
/// not a plane or a cylinder, or it has no shell side or boundary to read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unjudged {
    /// The record face.
    pub face: usize,
    /// The kind of its surface (`plane`, `cylinder`, `cone`, `sphere`, `torus`, `spline`,
    /// `revolution`, `blend` or `sweep`).
    pub surface: &'static str,
    /// A point on the face's boundary, near its middle (none for a face with no boundary).
    pub at: Option<Vec3>,
}

/// Two opposite parallel planar faces with material between them, closer than the limit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThinWall {
    /// The two record faces.
    pub faces: [usize; 2],
    /// The distance between them (mm).
    pub thickness: f64,
    /// A point in the middle of the wall, where both faces lie over each other.
    pub at: Vec3,
}

/// Two opposite parallel planar walls facing each other along a reachable setup, with clear air
/// between them (#25862).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// The two record faces.
    pub faces: [usize; 2],
    /// The first reachable setup both walls run along, by its index.
    pub setup: usize,
    /// The distance between them (mm).
    pub width: f64,
    /// A point in the middle of the gap, where both faces lie over each other with clear air.
    pub at: Vec3,
}

/// What [`analyse_body`] found, in record order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// For each judged face, in setup order, (reached, confirmed). The stock underside
    /// counts as confirmed. Orientation alone can give (true, false).
    pub reach: Vec<Option<Row>>,
    /// The setups as unit directions, in the order given.
    pub setups: Vec<Vec3>,
    /// Whether faces were tested for shadows by every setup. False when the body has too many
    /// faces, or a ray met a face it cannot be tested against (a blend, torus or spline): faces
    /// are then judged by orientation alone, and no extra setup clears a corner or a round.
    pub shadows: bool,
    /// Whether the thin-wall pass ran to the end (false: too many planar faces; none reported).
    pub thin_walls_checked: bool,
    /// Whether the gap pass ran to the end without an untested surface blocking proof of clear air
    /// (false: too many planar faces, or an untested face's box crossed a candidate gap segment).
    pub gaps_checked: bool,
    /// The inside corners cut by a round.
    pub rounds: Vec<Round>,
    /// The sharp inside corners.
    pub corners: Vec<Corner>,
    /// The faces no setup reaches.
    pub undercuts: Vec<Undercut>,
    /// The faces that were not judged for reach, so none of them is an undercut here.
    pub unjudged: Vec<Unjudged>,
    /// The walls under the limit.
    pub thin_walls: Vec<ThinWall>,
    /// The planar wall-to-wall air gaps up to the gap limit along a reachable setup.
    pub gaps: Vec<Gap>,
}

/// One plane face, as the thin-wall pass reads it.
struct Slab {
    face: usize,
    normal: Vec3,
    point: Vec3,
}

/// How a face turns toward or away from a direction.
#[derive(Clone, Copy)]
enum Skin {
    /// A plane: its outward unit normal.
    Plane(Vec3),
    /// A cylinder: a point and unit direction of its axis, its radius, and `1` where the
    /// material is inside (the normal points away from the axis), `-1` where outside.
    Cylinder { origin: Vec3, axis: Vec3, radius: f64, sign: f64 },
}

impl Skin {
    /// The outward unit normal at `p`, a point of the face.
    fn normal_at(self, p: Vec3) -> Option<Vec3> {
        match self {
            Skin::Plane(n) => Some(n),
            Skin::Cylinder { origin, axis, sign, .. } => {
                let rel = p - origin;
                Some((rel - axis * rel.dot(axis)).normalized()? * sign)
            }
        }
    }
}

/// The skin of a face on `surface` that its shell uses along its natural normal when `forward`.
fn skin_of(surface: &Surface, forward: bool) -> Option<Skin> {
    if let Surface::Cylinder { frame, radius } = surface {
        let (origin, axis) = frame_axis(frame)?;
        if !(radius.is_finite() && *radius > 0.0) {
            return None;
        }
        return Some(Skin::Cylinder { origin, axis, radius: *radius, sign: if forward { 1.0 } else { -1.0 } });
    }
    crate::dogbone::outward(surface, forward).map(Skin::Plane)
}

/// What the check reads of a body beside its [`Query`]: its faces and straight edges, by index.
struct Shape {
    faces: Vec<Side>,
    edges: usize,
    straight: Vec<Straight>,
}

/// One face of a [`Shape`].
struct Side {
    surface: Surface,
    loops: Vec<TopoLoop>,
    /// Whether its shell uses the face along the natural normal of `surface`; `None` for a face in
    /// no shell, or whose side cannot be read.
    forward: Option<bool>,
    /// The point of each of its loops of one vertex, in loop order; `None` where it cannot be read.
    points: Vec<Option<Vec3>>,
}

/// A straight edge between two faces.
struct Straight {
    edge: usize,
    faces: [usize; 2],
    curve: Curve,
    interval: [f64; 2],
}

impl Shape {
    /// What the check reads of `body`.
    ///
    /// # Errors
    /// A body of more than [`MAX_FACES`] faces, or one with a face the kernel does not give.
    fn of(body: &Body) -> Result<Shape> {
        let topology = body.topology();
        if topology.face_count() > MAX_FACES {
            return Err(invalid("a body of more than 20000 faces"));
        }
        // Each face's first and last use by a shell: `Body::face_sense` answers for the first,
        // and a face between two shells is read here from the last.
        let mut uses: Vec<Option<[bool; 2]>> = vec![None; topology.face_count()];
        for shell in topology.shells() {
            checkpoint()?;
            if let TopoShell::Faces { faces, .. } = shell {
                for (face, forward) in faces {
                    if let Some(slot) = uses.get_mut(face as usize) {
                        *slot = Some([slot.map_or(forward, |[first, _]| first), forward]);
                    }
                }
            }
        }
        let faces = uses
            .into_iter()
            .enumerate()
            .map(|(f, used)| {
                checkpoint()?;
                let loops = topology.face_loops(f).ok_or_else(|| invalid("a body with a face that cannot be read"))?;
                let points = loops
                    .iter()
                    .filter_map(|l| match l {
                        TopoLoop::Vertex(v) => Some(body.vertex_point(*v as usize)),
                        TopoLoop::Edges(_) => None,
                    })
                    .collect();
                let forward = used.and_then(|[first, last]| Some(body.face_sense(f)? != (first != last)));
                let exact = body.face_exact(f).ok_or_else(|| invalid("a body with a face that cannot be read"))?;
                Ok(Side { surface: exact.surface, loops, forward, points })
            })
            .collect::<Result<Vec<Side>>>()?;
        let straight = (0..topology.edge_count())
            .take_while(|_| !watch::cancelled())
            .filter_map(|edge| {
                let faces = topology.edge_face_pair(edge).filter(|[a, b]| a != b)?.map(|f| f as usize);
                let exact = body.edge_exact(edge)?;
                let interval = exact.interval;
                let curve = exact.form.unwrap_or(exact.curve);
                matches!(curve, Curve::Line { .. }).then_some(Straight { edge, faces, curve, interval })
            })
            .collect();
        checkpoint()?;
        Ok(Shape { faces, edges: topology.edge_count(), straight })
    }
}

/// The rounds, corners, undercuts, thin walls and gaps of `body` against `setups`
/// (directions, in any length; each is made a unit vector), with walls thinner than `min_wall`
/// (mm) and air gaps up to `max_gap` (mm) reported.
///
/// # Errors
/// A cancelled check fails without a report. Invalid input includes no setups or more than
/// [`MAX_SETUPS`], a setup with no direction, a wall or gap limit that is not in 0…10⁶, a body
/// of more than 20000 faces. (Too many planar faces to compare for thin walls or gaps is no error:
/// the pass is skipped and [`Report::thin_walls_checked`] / [`Report::gaps_checked`] is false.)
pub fn analyse_body(body: &Body, setups: &[Vec3], min_wall: f64, max_gap: f64) -> Result<Report> {
    analyse(&Query::of(body), || Shape::of(body), setups, min_wall, max_gap)
}

/// [`analyse_body`] of the body `query` asks, whose faces and edges `shape` reads once the call is
/// known to be one the module can read.
fn analyse(query: &Query, shape: impl FnOnce() -> Result<Shape>, setups: &[Vec3], min_wall: f64, max_gap: f64) -> Result<Report> {
    if setups.is_empty() || setups.len() > MAX_SETUPS {
        return Err(invalid("one to 64 setups"));
    }
    let mut units = Vec::new();
    for s in setups {
        units.push(s.normalized().ok_or_else(|| invalid("a setup needs a finite, non-zero direction"))?);
    }
    if !(min_wall.is_finite() && (0.0..=MAX_WALL).contains(&min_wall)) {
        return Err(invalid("the wall limit must be from 0 to 10⁶ mm"));
    }
    if !(max_gap.is_finite() && (0.0..=MAX_GAP).contains(&max_gap)) {
        return Err(invalid("the gap limit must be from 0 to 2×10⁶ mm"));
    }
    checkpoint()?;
    let shape = shape()?;
    let samples: Vec<Vec<Vec3>> = (0..shape.edges)
        .take_while(|_| !watch::cancelled())
        .map(|e| {
            query.edge_points(e, SAG).map(|pts| pts.into_iter().map(|(_, p)| p).filter(|p| p.is_finite()).collect::<Vec<Vec3>>()).unwrap_or_default()
        })
        .collect();
    checkpoint()?;
    let bounds: Vec<Vec<Vec3>> = shape.faces.iter().take_while(|_| !watch::cancelled()).map(|f| boundary(&f.loops, &f.points, &samples)).collect();
    checkpoint()?;
    let shadows = shape.faces.len().saturating_mul(shape.faces.len()).saturating_mul(units.len()) <= MAX_RAY_WORK;
    let failed = std::cell::Cell::new(false);
    let reach = reachability(query, &shape, &bounds, &samples, &units, shadows, &failed);
    checkpoint()?;
    let slabs = collect_slabs(&shape, &bounds);
    checkpoint()?;
    let (thin_walls, thin_walls_checked) = thin_walls(query, &slabs, &bounds, min_wall);
    checkpoint()?;
    let (gaps, gaps_checked) = gaps(query, &slabs, &bounds, &units, &reach, max_gap);
    checkpoint()?;
    let report = Report {
        rounds: rounds(&shape, &bounds, &units, &reach),
        corners: corners(&shape, &units, &reach),
        undercuts: undercuts(&reach, &bounds),
        unjudged: unjudged(&shape, &reach, &bounds),
        thin_walls,
        thin_walls_checked,
        gaps,
        gaps_checked,
        reach,
        shadows: shadows && !failed.get(),
        setups: units,
    };
    checkpoint()?;
    Ok(report)
}

/// The refusal for a call this module cannot read.
fn invalid(reason: &'static str) -> Refused {
    Refused::invalid(OP, reason)
}

/// The sampled points of a face's boundary: the samples of its loops' edges and the points of its
/// vertex loops (`points`, in loop order).
fn boundary(loops: &[TopoLoop], points: &[Option<Vec3>], samples: &[Vec<Vec3>]) -> Vec<Vec3> {
    let mut out = Vec::new();
    let mut points = points.iter();
    for l in loops {
        match l {
            TopoLoop::Edges(edges) => {
                for (edge, _) in edges {
                    if let Some(points) = samples.get(*edge as usize) {
                        out.extend(points.iter().copied());
                    }
                }
            }
            TopoLoop::Vertex(_) => out.extend(points.next().copied().flatten().filter(|p| p.is_finite())),
        }
    }
    out
}

/// The first setup `direction` (a unit vector) runs along, either way round.
fn along_setup(direction: Vec3, setups: &[Vec3]) -> Option<usize> {
    setups.iter().position(|d| direction.dot(*d).abs() >= PARALLEL)
}

/// Whether some setup that does not run along `direction` is proven to reach every face of
/// `faces` (a shadow ray went out clear from each): a flat cutter from that side cuts them.
/// Without the proof (no shadow test, a face the ray cannot be tested against) nothing is
/// cleared.
fn cleared(direction: Vec3, setups: &[Vec3], reach: &[Option<Row>], faces: &[usize]) -> bool {
    setups.iter().enumerate().any(|(i, d)| {
        direction.dot(*d).abs() < PARALLEL
            && faces.iter().all(|f| reach.get(*f).and_then(|r| r.as_ref()).and_then(|r| r.get(i)).is_some_and(|pair| pair.1))
    })
}

/// The mean of `points`.
fn mean_of(points: &[Vec3]) -> Option<Vec3> {
    if points.is_empty() {
        return None;
    }
    let mut sum = Vec3::ZERO;
    for p in points {
        sum += *p;
    }
    Some(sum / points.len() as f64)
}

/// The point of `points` nearest their mean: a boundary point to name a face by.
fn representative(points: &[Vec3]) -> Option<Vec3> {
    let mean = mean_of(points)?;
    points.iter().copied().min_by(|a, b| a.dist(mean).total_cmp(&b.dist(mean)))
}

/// Whether a face's loops use one edge twice: a cylinder closing round its axis.
fn has_seam(loops: &[TopoLoop]) -> bool {
    let mut seen: Vec<u32> = Vec::new();
    for l in loops {
        if let TopoLoop::Edges(edges) = l {
            for (edge, _) in edges {
                if seen.contains(edge) {
                    return true;
                }
                seen.push(*edge);
            }
        }
    }
    false
}

/// A point inside face `f` and the unit normal there, out of the material.
fn interior(query: &Query, f: usize, skin: Skin, points: &[Vec3]) -> Option<(Vec3, Vec3)> {
    let mean = mean_of(points)?;
    match skin {
        Skin::Plane(n) => {
            let tries = std::iter::once(mean).chain(points.iter().take(TRIES).map(|p| (mean + *p) * 0.5));
            for q in tries {
                if query.face_contains(f, q, ACCEPT) {
                    return Some((q, n));
                }
            }
            None
        }
        Skin::Cylinder { origin, axis, radius, sign } => {
            let rel = mean - origin;
            let h = rel.dot(axis);
            let radial = (rel - axis * h).normalized()?;
            let q = origin + axis * h + radial * radius;
            query.face_contains(f, q, ACCEPT).then_some((q, radial * sign))
        }
    }
}

/// A face's row, one pair per setup: whether the face is reached from it (by orientation, and
/// not shaded where that was tested), and whether that is proven (a shadow ray went out clear),
/// so that the face may clear a corner.
type Row = Vec<(bool, bool)>;

/// How far (mm) a ray from the body can go and still meet it. A ray along a wall whose plane is
/// turned a rounding off it meets that plane some 10¹⁵ mm away, where the kernel can't place the
/// point on the wall: past this distance there is nothing to test (#41968). Every point of a face on
/// a plane, a cylinder or a cone lies between two points of its boundary, and a sphere lies about
/// its centre; with any other face, or an edge that gives no points, there is no limit.
fn farthest<'a>(surfaces: impl IntoIterator<Item = &'a Surface>, samples: &[Vec<Vec3>], bounds: &[Vec<Vec3>]) -> f64 {
    if samples.iter().any(Vec::is_empty) {
        return f64::INFINITY;
    }
    let mut points: Vec<Vec3> = bounds.iter().flatten().copied().collect();
    for surface in surfaces {
        match surface {
            Surface::Plane { .. } | Surface::Cylinder { .. } | Surface::Cone { .. } => {}
            Surface::Sphere { frame, radius } => {
                let (centre, r) = (Vec3::from(frame.origin), radius.abs());
                points.extend([centre - Vec3::new(r, r, r), centre + Vec3::new(r, r, r)]);
            }
            _ => return f64::INFINITY,
        }
    }
    let Some(&first) = points.first() else {
        return f64::INFINITY;
    };
    // Any two points of the body are at most twice that far apart; twice again, as the boundaries'
    // points are samples and the ray starts a hair off the body.
    let reach = points.iter().map(|p| p.dist(first)).fold(0.0, f64::max);
    if reach.is_finite() { 4.0 * reach + 1.0 } else { f64::INFINITY }
}

/// For each face its row (`None`: not judged: not a plane or a cylinder, no shell side, or no
/// boundary). Where `shadows` is off, no pair proves anything.
fn reachability(
    query: &Query,
    shape: &Shape,
    bounds: &[Vec<Vec3>],
    samples: &[Vec<Vec3>],
    setups: &[Vec3],
    shadows: bool,
    failed: &std::cell::Cell<bool>,
) -> Vec<Option<Row>> {
    let far = farthest(shape.faces.iter().map(|f| &f.surface), samples, bounds);
    // The lowest level of the body along each setup, from every edge's samples.
    let lowest: Vec<f64> = setups
        .iter()
        .take_while(|_| !watch::cancelled())
        .map(|d| samples.iter().flatten().map(|p| p.dot(*d)).fold(f64::INFINITY, f64::min))
        .collect();
    shape
        .faces
        .iter()
        .enumerate()
        .take_while(|_| !watch::cancelled())
        .map(|(f, face)| {
            let points = bounds.get(f).map_or(&[][..], Vec::as_slice);
            let (Some(forward), Some(first)) = (face.forward, points.first()) else {
                return None;
            };
            let skin = skin_of(&face.surface, forward)?;
            // How far each setup runs along the face's normal at its least.
            let mut least = vec![f64::INFINITY; setups.len()];
            for (i, p) in points.iter().enumerate() {
                if stop_scan(i) {
                    return None;
                }
                let Some(n) = skin.normal_at(*p) else {
                    continue;
                };
                for (l, d) in least.iter_mut().zip(setups) {
                    *l = l.min(n.dot(*d));
                }
            }
            if least.iter().any(|l| !l.is_finite()) {
                return None;
            }
            let sight = if shadows { interior(query, f, skin, points) } else { None };
            Some(
                least
                    .iter()
                    .zip(setups)
                    .zip(&lowest)
                    .take_while(|_| !watch::cancelled())
                    .map(|((l, d), low)| {
                        // The underside: a plane square to the setup, at the lowest level.
                        let base = matches!(skin, Skin::Plane(n) if n.dot(*d) <= -PARALLEL) && first.dot(*d) <= *low + LEVEL;
                        if base {
                            (true, true)
                        } else if *l < -BACK {
                            (false, false)
                        } else {
                            match shaded(query, sight, *d, far, failed) {
                                Some(shade) => (!shade, !shade),
                                // Not tested: reached as far as orientation goes, but nothing
                                // is proven, so it clears no corner.
                                None => (true, false),
                            }
                        }
                    })
                    .collect(),
            )
        })
        .collect()
}

/// Whether the ray from the inside point `sight` (and its normal) along `d` meets a face within
/// `far`: one it is known to meet shades it, whatever the others are. `None` when there is no
/// point, or it meets none and a face is left that it cannot be tested against exactly (which sets
/// `failed`).
fn shaded(query: &Query, sight: Option<(Vec3, Vec3)>, d: Vec3, far: f64, failed: &std::cell::Cell<bool>) -> Option<bool> {
    let (q, n) = sight?;
    let (hits, untested) = query.ray_known(q + n * OFFSET, d, ACCEPT, far);
    if hits.is_empty() && untested.is_some() {
        failed.set(true);
        return None;
    }
    Some(!hits.is_empty())
}

/// The concave cylinder faces whose axis runs along a setup, that do not close round it and
/// that no other setup reaches.
fn rounds(shape: &Shape, bounds: &[Vec<Vec3>], setups: &[Vec3], reach: &[Option<Row>]) -> Vec<Round> {
    let mut out = Vec::new();
    for (f, face) in shape.faces.iter().enumerate() {
        if watch::cancelled() {
            break;
        }
        let Surface::Cylinder { frame, radius } = &face.surface else {
            continue;
        };
        // Material outside the cylinder: the shell uses the face against its natural normal,
        // which points away from the axis.
        if face.forward != Some(false) || !(radius.is_finite() && *radius > 0.0) {
            continue;
        }
        if has_seam(&face.loops) {
            continue;
        }
        let Some((point, axis)) = frame_axis(frame) else {
            continue;
        };
        let Some(setup) = along_setup(axis, setups) else {
            continue;
        };
        if cleared(axis, setups, reach, &[f]) {
            continue;
        }
        let points = bounds.get(f).map_or(&[][..], Vec::as_slice);
        let Some(at) = representative(points) else {
            continue;
        };
        let (lo, hi) = points.iter().map(|p| (*p - point).dot(axis)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(h), hi.max(h)));
        if hi - lo <= LEVEL {
            continue;
        }
        out.push(Round { face: f, radius: *radius, axis, setup, depth: hi - lo, at });
    }
    out
}

/// A planar face along the straight edge `e` as one wall of an inside corner: its outward unit
/// normal, and the unit direction from the edge into the face (square to the edge, in the
/// face's plane). `None` where the face is not planar, no shell uses it, or it uses `e` other
/// than once.
fn wall(shape: &Shape, f: usize, e: usize, edge: Vec3) -> Option<(Vec3, Vec3)> {
    let face = shape.faces.get(f)?;
    let forward = face.forward?;
    let outward = crate::dogbone::outward(&face.surface, forward)?;
    let natural = if forward { outward } else { -outward };
    let mut found = None;
    for l in &face.loops {
        if let TopoLoop::Edges(edges) = l {
            for (_, along) in edges.iter().filter(|(edge, _)| *edge as usize == e) {
                if found.is_some() {
                    return None;
                }
                found = Some(*along);
            }
        }
    }
    let along = if found? { edge } else { -edge };
    // Loops run counter-clockwise about the natural normal, the face on their left.
    Some((outward, natural.cross(along).normalized()?))
}

/// The straight edges along a setup between two planar faces in an inside corner, that no
/// other setup reaches both faces of.
fn corners(shape: &Shape, setups: &[Vec3], reach: &[Option<Row>]) -> Vec<Corner> {
    let mut out = Vec::new();
    for Straight { edge: e, faces: [a, b], curve, interval } in &shape.straight {
        if watch::cancelled() {
            break;
        }
        let (e, a, b) = (*e, *a, *b);
        let Some(([start, end], _)) = edge_points(Some(curve), *interval) else {
            continue;
        };
        let Some(direction) = (end - start).normalized() else {
            continue;
        };
        let Some(setup) = along_setup(direction, setups) else {
            continue;
        };
        let (Some((out_a, into_a)), Some((out_b, into_b))) = (wall(shape, a, e, direction), wall(shape, b, e, direction)) else {
            continue;
        };
        // Each face leans into the other's outside: an inside corner, of any angle but flat.
        let inside = into_a.dot(out_b) > CREASE && into_b.dot(out_a) > CREASE;
        if inside && !cleared(direction, setups, reach, &[a, b]) {
            out.push(Corner { edge: e, faces: [a, b], setup, length: start.dist(end), at: (start + end) * 0.5 });
        }
    }
    out
}

/// The faces judged and reached from no setup.
fn undercuts(reach: &[Option<Row>], bounds: &[Vec<Vec3>]) -> Vec<Undercut> {
    let mut out = Vec::new();
    for (f, row) in reach.iter().enumerate() {
        if row.as_ref().is_some_and(|r| !r.iter().any(|pair| pair.0)) {
            let points = bounds.get(f).map_or(&[][..], Vec::as_slice);
            if let Some(at) = representative(points) {
                out.push(Undercut { face: f, at });
            }
        }
    }
    out
}

/// The faces `reachability` left without a row: not judged, so no setup reaches them and none
/// names them an undercut.
fn unjudged(shape: &Shape, reach: &[Option<Row>], bounds: &[Vec<Vec3>]) -> Vec<Unjudged> {
    let mut out = Vec::new();
    for (f, (row, face)) in reach.iter().zip(&shape.faces).enumerate() {
        if row.is_none() {
            let points = bounds.get(f).map_or(&[][..], Vec::as_slice);
            out.push(Unjudged { face: f, surface: surface_kind(&face.surface), at: representative(points) });
        }
    }
    out
}

/// The name of a surface's kind, for a reply.
fn surface_kind(surface: &Surface) -> &'static str {
    match surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => "plane",
        Surface::Cylinder { .. } => "cylinder",
        Surface::Cone { .. } => "cone",
        Surface::Sphere { .. } | Surface::BallPatch { .. } => "sphere",
        Surface::Torus { .. } => "torus",
        Surface::Spline { .. } | Surface::RationalSpline { .. } => "spline",
        Surface::PlacedRevolution { .. } => "revolution",
        Surface::Blend { .. } => "blend",
        Surface::Sweep { .. } => "sweep",
    }
}

/// Two unit vectors square to `n` and to each other.
fn across(n: Vec3) -> Option<(Vec3, Vec3)> {
    let helper = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = n.cross(helper).normalized()?;
    let v = n.cross(u).normalized()?;
    Some((u, v))
}

/// The extent of `points` along `u` and `v`: `[[u_min, u_max], [v_min, v_max]]`.
fn extent(points: &[Vec3], u: Vec3, v: Vec3) -> [[f64; 2]; 2] {
    let mut e = [[f64::INFINITY, f64::NEG_INFINITY], [f64::INFINITY, f64::NEG_INFINITY]];
    for p in points {
        for (range, axis) in e.iter_mut().zip([u, v]) {
            let h = p.dot(axis);
            range[0] = range[0].min(h);
            range[1] = range[1].max(h);
        }
    }
    e
}

/// Planar faces with a known outward normal and non-empty boundary, shared by the thin-wall and
/// gap passes.
fn collect_slabs(shape: &Shape, bounds: &[Vec<Vec3>]) -> Vec<Slab> {
    let mut slabs = Vec::new();
    for (f, face) in shape.faces.iter().enumerate() {
        if watch::cancelled() {
            break;
        }
        let (Some(forward), Some(point)) = (face.forward, bounds.get(f).and_then(|b| b.first())) else {
            continue;
        };
        if let Some(normal) = crate::dogbone::outward(&face.surface, forward) {
            slabs.push(Slab { face: f, normal, point: *point });
        }
    }
    slabs
}

/// The budgets of the thin-wall and gap passes: pairs of planar faces compared, points tested
/// against faces.
#[derive(Clone, Copy)]
struct Limits {
    max_pairs: usize,
    max_checks: usize,
}

/// Width (per component of a unit normal) of the cells the thin-wall pass buckets normals in.
/// Two normals that pass the opposite-normals test differ (one against the other negated) by
/// under 7e-5 per component, so the negated normal's cell and its 26 neighbours hold every
/// partner.
const NORMAL_CELL: f64 = 1e-3;

/// The opposite parallel planar faces closer than `min_wall` with material between them.
///
/// The walls, and whether the pass ran to the end: past its budgets (pairs compared, points
/// tested against faces) it gives up and says no walls were checked.
fn thin_walls(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], min_wall: f64) -> (Vec<ThinWall>, bool) {
    thin_walls_with(query, slabs, bounds, min_wall, Limits { max_pairs: MAX_PAIRS, max_checks: MAX_CHECKS })
}

/// [`thin_walls`] under the budgets `limits`.
///
/// The answer is that of comparing every pair of slabs `(i, j)`, `i < j`, in that order (see
/// [`thin_walls_scan`]): the same walls in the same order, and the same give-up at the same
/// point. [`PlaneIndex`] only picks which pairs [`wall_between`] is asked about; it never decides
/// one. The pair budget counts the pairs of the full scan, so a body with more planar faces than
/// it allows gives up whether or not the index could have read it.
fn thin_walls_with(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], min_wall: f64, limits: Limits) -> (Vec<ThinWall>, bool) {
    // The full scan gives up at pair `max_pairs + 1`, or earlier on the point budget, and both
    // give up with the same answer: so it gives up for sure when it has that many pairs.
    let all_pairs = slabs.len().saturating_mul(slabs.len().saturating_sub(1)) / 2;
    if all_pairs > limits.max_pairs {
        return (Vec::new(), false);
    }
    match PlaneIndex::new(slabs, min_wall) {
        Some(index) => {
            #[cfg(test)]
            probe::indexed();
            thin_walls_indexed(query, slabs, bounds, min_wall, limits, &index)
        }
        None => thin_walls_scan(query, slabs, bounds, min_wall, limits),
    }
}

/// Every pair of slabs, in order: the pass as it was before the index, kept for slabs the index
/// cannot bucket (a normal or point that is not finite, a normal that is not a unit vector).
fn thin_walls_scan(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], min_wall: f64, limits: Limits) -> (Vec<ThinWall>, bool) {
    let mut out = Vec::new();
    let (mut pairs, mut checks) = (0usize, 0usize);
    for (i, a) in slabs.iter().enumerate() {
        for b in slabs.iter().skip(i + 1) {
            if stop_scan(pairs) {
                return (Vec::new(), false);
            }
            pairs += 1;
            if pairs > limits.max_pairs {
                return (Vec::new(), false);
            }
            match wall_between(query, bounds, a, b, min_wall, &mut checks, limits.max_checks) {
                Ok(Some(wall)) => out.push(wall),
                Ok(None) => {}
                Err(()) => return (Vec::new(), false),
            }
        }
    }
    (out, true)
}

/// The pass over the pairs the index lists for each slab, in the order of the full scan.
fn thin_walls_indexed(
    query: &Query,
    slabs: &[Slab],
    bounds: &[Vec<Vec3>],
    min_wall: f64,
    limits: Limits,
    index: &PlaneIndex,
) -> (Vec<ThinWall>, bool) {
    let mut out = Vec::new();
    let mut checks = 0usize;
    let mut partners: Vec<usize> = Vec::new();
    for (i, (a, d_a)) in slabs.iter().zip(&index.offsets).enumerate() {
        if watch::cancelled() {
            return (Vec::new(), false);
        }
        index.partners(i, a.normal, *d_a, min_wall, &mut partners);
        for (n, j) in partners.iter().enumerate() {
            if stop_scan(n) {
                return (Vec::new(), false);
            }
            let Some(b) = slabs.get(*j) else {
                continue;
            };
            match wall_between(query, bounds, a, b, min_wall, &mut checks, limits.max_checks) {
                Ok(Some(wall)) => out.push(wall),
                Ok(None) => {}
                Err(()) => return (Vec::new(), false),
            }
        }
    }
    (out, true)
}

/// Whether slabs `a` (the earlier) and `b` are a thin wall: the test of one pair, the only place
/// a wall is decided. `Err` when the point budget is spent.
fn wall_between(
    query: &Query,
    bounds: &[Vec<Vec3>],
    a: &Slab,
    b: &Slab,
    min_wall: f64,
    checks: &mut usize,
    max_checks: usize,
) -> std::result::Result<Option<ThinWall>, ()> {
    #[cfg(test)]
    probe::pair();
    if a.normal.dot(b.normal) > -PARALLEL {
        return Ok(None);
    }
    // Facing away from each other with b behind a: the material lies between.
    let thickness = a.normal.dot(a.point) - a.normal.dot(b.point);
    if !(thickness > LEVEL && thickness < min_wall) {
        return Ok(None);
    }
    let (Some((u, v)), Some(pa), Some(pb)) = (across(a.normal), bounds.get(a.face), bounds.get(b.face)) else {
        return Ok(None);
    };
    let (ea, eb) = (extent(pa, u, v), extent(pb, u, v));
    let lo = [ea[0][0].max(eb[0][0]), ea[1][0].max(eb[1][0])];
    let hi = [ea[0][1].min(eb[0][1]), ea[1][1].min(eb[1][1])];
    if !(hi[0] - lo[0] > LEVEL && hi[1] - lo[1] > LEVEL) {
        return Ok(None);
    }
    let grid = Grid { axes: [u, v], lo, hi, thickness };
    let found = overlap(query, a, b, &grid, checks, max_checks)?;
    Ok(found.map(|at| ThinWall { faces: [a.face, b.face], thickness, at }))
}

/// Slabs bucketed by their normal's cell, each bucket sorted by offset along the normal: a
/// pre-filter for [`wall_between`], which still decides every pair it is asked about.
///
/// Two slabs pass the opposite-normals test only when their unit normals are within 7e-5 of
/// each other negated, so a partner's normal lies in the cell of the negated normal or one of
/// its neighbours. Its thickness `a.n·a.p − a.n·b.p` is then within `slack` of the sum of the two
/// offsets `n·p` along each own normal, so a partner's offset lies in a window.
struct PlaneIndex {
    cells: std::collections::BTreeMap<[i64; 3], Vec<(f64, usize)>>,
    /// Each slab's offset `normal·point` along its own normal, in slab order.
    offsets: Vec<f64>,
    /// How far the sum of two offsets can be from the thickness (plus rounding), mm.
    slack: f64,
}

impl PlaneIndex {
    /// The index of `slabs`, or `None` (read every pair) when a normal or point is not finite, a
    /// normal is not a unit vector, or the wall limit is not finite.
    fn new(slabs: &[Slab], min_wall: f64) -> Option<PlaneIndex> {
        if !min_wall.is_finite() {
            return None;
        }
        let mut cells: std::collections::BTreeMap<[i64; 3], Vec<(f64, usize)>> = std::collections::BTreeMap::new();
        let mut offsets = Vec::new();
        let mut reach = 0.0f64;
        for (i, s) in slabs.iter().enumerate() {
            if !(s.normal.is_finite() && s.point.is_finite() && (s.normal.dot(s.normal) - 1.0).abs() <= 1e-9) {
                return None;
            }
            let d = s.normal.dot(s.point);
            if !d.is_finite() {
                return None;
            }
            reach = reach.max(s.point.x.abs()).max(s.point.y.abs()).max(s.point.z.abs());
            cells.entry(cell_of(s.normal)).or_default().push((d, i));
            offsets.push(d);
        }
        for list in cells.values_mut() {
            list.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        }
        // |a.n + b.n| < 1e-4 for a pair that passes, |p| <= 2·reach, so the offsets' sum is off by
        // under 2e-4·reach; the rest is far more than the rounding of the dot products.
        let slack = 2e-4 * reach + 1e-6;
        slack.is_finite().then_some(PlaneIndex { cells, offsets, slack })
    }

    /// The slabs after slab `i` (normal `n`, offset `d`) that may be a thin wall with it, in slab
    /// order, put in `out`.
    fn partners(&self, i: usize, n: Vec3, d: f64, min_wall: f64, out: &mut Vec<usize>) {
        out.clear();
        let lo = LEVEL - self.slack - d;
        let hi = min_wall + self.slack - d;
        let base = cell_of(-n);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(list) = self.cells.get(&[base[0] + dx, base[1] + dy, base[2] + dz]) else {
                        continue;
                    };
                    let first = list.partition_point(|e| e.0 < lo);
                    for (offset, j) in list.iter().skip(first) {
                        if *offset > hi {
                            break;
                        }
                        if *j > i {
                            out.push(*j);
                        }
                    }
                }
            }
        }
        out.sort_unstable();
    }
}

/// The cell of a unit normal.
fn cell_of(n: Vec3) -> [i64; 3] {
    [(n.x / NORMAL_CELL).floor() as i64, (n.y / NORMAL_CELL).floor() as i64, (n.z / NORMAL_CELL).floor() as i64]
}

/// Counts of the thin-wall and gap passes' work, for tests: the pairs [`wall_between`] was asked
/// about, whether the index (not the full scan) ran, and the rays the gap pass cast.
#[cfg(test)]
mod probe {
    use std::cell::Cell;

    thread_local! {
        static PAIRS: Cell<usize> = const { Cell::new(0) };
        static INDEXED: Cell<bool> = const { Cell::new(false) };
        static RAYS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn pair() {
        PAIRS.with(|c| c.set(c.get() + 1));
    }

    pub(super) fn indexed() {
        INDEXED.with(|c| c.set(true));
    }

    pub(super) fn ray() {
        RAYS.with(|c| c.set(c.get() + 1));
    }

    /// Zero the counters.
    pub(super) fn reset() {
        PAIRS.with(|c| c.set(0));
        INDEXED.with(|c| c.set(false));
        RAYS.with(|c| c.set(0));
    }

    /// The rays the gap pass cast since [`reset`].
    pub(super) fn rays() -> usize {
        RAYS.with(Cell::get)
    }

    /// The pairs tested since [`reset`].
    pub(super) fn pairs() -> usize {
        PAIRS.with(Cell::get)
    }

    /// Whether the index ran since [`reset`].
    pub(super) fn used_index() -> bool {
        INDEXED.with(Cell::get)
    }
}

/// The opposite parallel planar walls facing toward each other along a reachable setup, with clear
/// air between them and distance up to `max_gap` (#25862).
///
/// The gaps, and whether the pass ran to the end: past its budgets (pairs compared, points tested
/// against faces) it gives up and says no gaps were checked.
fn gaps(query: &Query, slabs: &[Slab], bounds: &[Vec<Vec3>], setups: &[Vec3], reach: &[Option<Row>], max_gap: f64) -> (Vec<Gap>, bool) {
    gaps_with(query, slabs, bounds, setups, reach, max_gap, Limits { max_pairs: MAX_PAIRS, max_checks: MAX_CHECKS })
}

/// [`gaps`] under the budgets `limits`.
fn gaps_with(
    query: &Query,
    slabs: &[Slab],
    bounds: &[Vec<Vec3>],
    setups: &[Vec3],
    reach: &[Option<Row>],
    max_gap: f64,
    limits: Limits,
) -> (Vec<Gap>, bool) {
    if max_gap <= LEVEL {
        return (Vec::new(), true);
    }
    let mut out = Vec::new();
    let mut checked = true;
    let (mut pairs, mut checks) = (0usize, 0usize);
    let mut sights = Sights { reach: max_gap, points: std::collections::HashMap::new() };
    for (i, a) in slabs.iter().enumerate() {
        // What is learned about a point of wall `a` serves only the pairs `a` leads.
        sights.points.clear();
        for b in slabs.iter().skip(i + 1) {
            if stop_scan(pairs) {
                return (Vec::new(), false);
            }
            pairs += 1;
            if pairs > limits.max_pairs {
                return (Vec::new(), false);
            }
            if a.normal.dot(b.normal) > -PARALLEL {
                continue;
            }
            // Facing toward each other with b in front of a along a.normal: air lies between.
            let width = a.normal.dot(b.point) - a.normal.dot(a.point);
            if !(width > LEVEL && width <= max_gap) {
                continue;
            }
            // A cutter can only enter between two opposite walls from a setup square to their
            // normals (along the walls) that reaches both faces.
            let Some(setup) = setups.iter().enumerate().position(|(s, d)| {
                a.normal.dot(*d).abs() <= BACK
                    && reach.get(a.face).and_then(|r| r.as_ref()).and_then(|r| r.get(s)).is_some_and(|pair| pair.0)
                    && reach.get(b.face).and_then(|r| r.as_ref()).and_then(|r| r.get(s)).is_some_and(|pair| pair.0)
            }) else {
                continue;
            };
            let (Some((u, v)), Some(pa), Some(pb)) = (across(a.normal), bounds.get(a.face), bounds.get(b.face)) else {
                continue;
            };
            let (ea, eb) = (extent(pa, u, v), extent(pb, u, v));
            let lo = [ea[0][0].max(eb[0][0]), ea[1][0].max(eb[1][0])];
            let hi = [ea[0][1].min(eb[0][1]), ea[1][1].min(eb[1][1])];
            if !(hi[0] - lo[0] > LEVEL && hi[1] - lo[1] > LEVEL) {
                continue;
            }
            let grid = Grid { axes: [u, v], lo, hi, thickness: width };
            let Ok(sample) = gap_overlap(query, a, b, &grid, &mut checks, limits.max_checks, &mut sights) else {
                return (Vec::new(), false);
            };
            match sample {
                GapSample::Clear(at) => out.push(Gap { faces: [a.face, b.face], setup, width, at }),
                GapSample::Uncertain => checked = false,
                GapSample::Blocked => {}
            }
        }
    }
    (out, checked)
}

/// Center-out sampling order over `0..GRID` so rectangular gaps report their geometric middle.
const CENTER_OUT: [usize; GRID] = [2, 1, 3, 0, 4];

/// What [`gap_overlap`] established across the overlap grid between two facing walls.
enum GapSample {
    /// At least one grid point lies on both walls with proven clear air between them.
    Clear(Vec3),
    /// Every overlapping grid point was blocked by an intervening face (or did not overlap).
    Blocked,
    /// No grid point was proven clear, and at least one ray encountered an untested surface whose
    /// enclosing box reached the gap segment.
    Uncertain,
}

/// A point in the middle of the air gap between walls `a` and `b`, where a grid over the overlap
/// has a point on both faces with no other face (tested or untested) blocking the line of sight
/// between them. `checks` counts the points tried over the whole call, and `Err` is returned once
/// it passes `max_checks`; `sights` holds what was learned about `a`'s points for its other pairs.
fn gap_overlap(
    query: &Query,
    a: &Slab,
    b: &Slab,
    grid: &Grid,
    checks: &mut usize,
    max_checks: usize,
    sights: &mut Sights,
) -> std::result::Result<GapSample, ()> {
    let [u, v] = grid.axes;
    let reach = sights.reach;
    let mut saw_untested = false;
    for i in CENTER_OUT {
        for j in CENTER_OUT {
            *checks += 1;
            if *checks > max_checks || watch::cancelled() {
                return Err(());
            }
            let s = grid.lo[0] + (grid.hi[0] - grid.lo[0]) * ((i as f64 + 0.5) / GRID as f64);
            let t = grid.lo[1] + (grid.hi[1] - grid.lo[1]) * ((j as f64 + 0.5) / GRID as f64);
            let on_a = a.point + u * (s - a.point.dot(u)) + v * (t - a.point.dot(v));
            let on_b = on_a + a.normal * grid.thickness;
            let sight = sights.points.entry([on_a.x.to_bits(), on_a.y.to_bits(), on_a.z.to_bits()]).or_insert_with(|| Sight {
                on_a: query.face_contains(a.face, on_a, ACCEPT),
                cast: false,
                ahead: None,
            });
            if !(sight.on_a && query.face_contains(b.face, on_b, ACCEPT)) {
                continue;
            }
            // A point a ray already left from: one ray out to the gap limit answers for every
            // partner (#28852). Without an untested face on it, its answer is the short ray's.
            if sight.cast {
                let ahead = sight.ahead.get_or_insert_with(|| Ahead::of(query, a, on_a, reach));
                if ahead.blocks(b.face, grid.thickness) {
                    continue;
                }
                if !ahead.untested {
                    return Ok(GapSample::Clear(on_a + a.normal * (grid.thickness * 0.5)));
                }
            }
            sight.cast = true;
            // Reject pairs separated by solid material (e.g. a rib between two grooves), and do
            // not treat an untested surface whose box reaches the segment as clear air.
            // Certified enclosures may exclude unreadable faces outside this finite segment.
            #[cfg(test)]
            probe::ray();
            let (hits, untested) = query.ray_known_in_segment(on_a, a.normal, ACCEPT, grid.thickness);
            let blocked = hits.iter().any(|(dist, face, _)| *face != a.face && *face != b.face && *dist > ACCEPT && *dist < grid.thickness - ACCEPT);
            if blocked {
                continue;
            }
            if untested.is_some() {
                saw_untested = true;
                continue;
            }
            return Ok(GapSample::Clear(on_a + a.normal * (grid.thickness * 0.5)));
        }
    }
    Ok(if saw_untested { GapSample::Uncertain } else { GapSample::Blocked })
}

/// The points of one wall the gap pass tried, by their bits (#28852). A wall meets many partners
/// over the same grid points (parallel grooves, fins), and each is asked the same of it.
struct Sights {
    /// How far a point's long ray reads: the gap limit, as far as any partner lies.
    reach: f64,
    points: std::collections::HashMap<[u64; 3], Sight>,
}

/// One point of a wall: whether it lies on the wall, whether a ray left it, and its long ray.
struct Sight {
    on_a: bool,
    cast: bool,
    ahead: Option<Ahead>,
}

/// What the ray from a point of wall `a` along its normal out to the gap limit meets, `a` left
/// out: the nearest face, the nearest of any other face, and whether a face went untested. A
/// meeting or an untested face within a partner's distance is one this ray finds as well.
#[derive(Clone, Copy)]
struct Ahead {
    first: Option<(f64, usize)>,
    other: f64,
    untested: bool,
}

impl Ahead {
    fn of(query: &Query, a: &Slab, on_a: Vec3, reach: f64) -> Ahead {
        #[cfg(test)]
        probe::ray();
        let (hits, untested) = query.ray_known_in_segment(on_a, a.normal, ACCEPT, reach);
        let met = || hits.iter().filter(|(dist, face, _)| *face != a.face && *dist > ACCEPT);
        let first = met().map(|(dist, face, _)| (*dist, *face)).min_by(|x, y| x.0.total_cmp(&y.0));
        let other = first.map_or(f64::INFINITY, |(_, f)| met().filter(|h| h.1 != f).map(|h| h.0).fold(f64::INFINITY, f64::min));
        Ahead { first, other, untested: untested.is_some() }
    }

    /// Whether a face other than `b` lies on the ray short of `b`, `thickness` away: the blocker
    /// test of [`gap_overlap`].
    fn blocks(self, b: usize, thickness: f64) -> bool {
        let nearest = match self.first {
            None => return false,
            Some((dist, face)) if face != b => dist,
            Some(_) => self.other,
        };
        nearest < thickness - ACCEPT
    }
}

/// The overlap of two slabs: unit vectors across their normal, the corners of the overlap along
/// them, and the distance between the faces.
struct Grid {
    axes: [Vec3; 2],
    lo: [f64; 2],
    hi: [f64; 2],
    thickness: f64,
}

/// A point in the middle of the wall between slabs `a` and `b`, where a grid over the overlap
/// has a point lying on both faces. `checks` counts the points tried over the whole call, and
/// `Err` is returned once it passes `max_checks`.
fn overlap(query: &Query, a: &Slab, b: &Slab, grid: &Grid, checks: &mut usize, max_checks: usize) -> std::result::Result<Option<Vec3>, ()> {
    let [u, v] = grid.axes;
    for i in 0..GRID {
        for j in 0..GRID {
            *checks += 1;
            if *checks > max_checks || watch::cancelled() {
                return Err(());
            }
            let s = grid.lo[0] + (grid.hi[0] - grid.lo[0]) * ((i as f64 + 0.5) / GRID as f64);
            let t = grid.lo[1] + (grid.hi[1] - grid.lo[1]) * ((j as f64 + 0.5) / GRID as f64);
            let on_a = a.point + u * (s - a.point.dot(u)) + v * (t - a.point.dot(v));
            let on_b = on_a - a.normal * grid.thickness;
            if query.face_contains(a.face, on_a, ACCEPT) && query.face_contains(b.face, on_b, ACCEPT) {
                return Ok(Some(on_a - a.normal * (grid.thickness * 0.5)));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "machinability_record.rs"]
mod of_record;
