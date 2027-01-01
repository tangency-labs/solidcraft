//! The bores of a body — the round holes and obround slots a fastener can pass through — and
//! the stacks of bores that line up across touching bodies, for placing rivets, bolts and pins.
//!
//! Every answer comes from the record's own faces (`Brep`): an inward cylindrical
//! wall is a `Cylinder` face its shell reads against its natural normal, whose material side
//! then lies outside the cylinder; a wall that closes round the axis has a seam, an edge its
//! own loop uses twice, while a partial wall's sides are edges that run along the axis; two
//! partial walls of one radius and extent whose openings face each other across a gap are the
//! ends of an obround slot; a countersink or a chamfer that opens out of a wall's end is a
//! coaxial `Cone` face whose narrow rim is the wall's own circle, and the wall's extent runs on
//! through it. A cylinder with two whole circular rims gets its axial extent from the
//! rim planes, even when the face's NURBS swaps U and V. A wall whose NURBS puts the angle in
//! `v` (its seam or sides run along `u`) and whose rims are not two whole circles gets its axial
//! extent from the kernel's cylinder boundary-extent query, refusing a capped result that did not
//! meet [`SAG`]. Other extents use the faces'
//! `v` domains held to the `v` their loops' pcurves' control points bound. Axes, radii
//! and rims come from the faces' analytic data, the rest from
//! the boundary edges' evaluated ends and middles. Nothing here meshes the body, and no `u`
//! parameter or edge interval value is read for its own meaning: an interval only says where
//! an edge's points are.
//!
//! A body another kernel holds ([`body_bores`]) is read the same way from what its kernel gives,
//! its record not made. Its walls' extents are the heights of their faces' boundaries along the
//! axis: no kernel gives pcurves, and the parameter box it gives may be larger than the face.
//!
//! Within one body the slot ends are paired by comparing each pair (bounded by
//! [`MAX_FACES`]). Across bodies the round holes join through buckets of their lines' feet
//! (each line's nearest point to the origin, taken with its own holes' axis: the axes one
//! feature produces agree exactly, so such lines' feet land in the same or a neighbouring
//! bucket; axes that differ by more than rounding can, far along them, land further apart, and
//! such a pair is at the edge of the tolerance anyway), so a design of many parallel holes
//! compares only neighbours; every comparison the stacks pass makes counts against
//! [`MAX_CROSSES`], and past it the call refuses rather than go quiet for a long time.
//!
//! Not upstream: SolidCraft's hole stacks (tangency-labs/solidcraft#2073, MIT OR Apache-2.0),
//! reworked from the display tessellation onto the exact record.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use cad_geom::det::DetMath;
use std::cell::{Cell, OnceCell};
use std::collections::BTreeMap;

use cad_values::Vec3;
use solidcraft_kernel::Body;
use solidcraft_kernel::api::record::brep::{Brep, Curve, Curve2, Edge, Face, Frame, Loop, Shell, Surface};
use solidcraft_kernel::api::topology::{TopoLoop, TopoShell};
use solidcraft_kernel::query::Query;
use solidcraft_math::prelude::*;

pub use crate::hole_stacks_data::{Layer, Lone, Slot, Stack, Stacks};
use crate::{Refused, Result};

/// What [`stacks`] names in its refusals.
const OP: &str = "hole_stacks";
/// Most faces one call reads; a larger body answers no bores rather than a slow scan.
const MAX_FACES: usize = 20_000;
/// Below this, in mm, an edge's ends share a place round the axis (a side) or a height (a
/// rim): the record's analytic pieces meet exactly, and this only allows for rounding.
const NEAR: f64 = 1e-6;
/// A cone joins a wall when their axes are this close, in mm: SMLib places a cone's frame a
/// hair off its hole's, and a countersink is one feature with the hole it opens.
const COAXIAL: f64 = 1e-3;
/// How far a slot end's two sides may sit from one diameter, in radians: an obround end is cut
/// by one plane through the axis, so they sit on one exactly.
const SLOT_END: f64 = 0.6;
/// How far past half a turn, in radians, a partial wall must reach to be a hole a keyway or a
/// notch interrupts and not an end of an obround slot (whose two ends each cover exactly half).
const KEYWAY_OVER: f64 = 0.1;
/// Most comparisons the stacks pass makes before it refuses: past them there are too many
/// nearly-coaxial holes for one answer, and the caller narrows with names or diameter ranges.
const MAX_CROSSES: u64 = 4_000_000;
/// Two axes are parallel when their unit vectors' dot is this close to one either way round.
const PARALLEL: f64 = 1.0 - 1e-5;
/// Axial-extent tolerance, in mm, requested from the kernel's cylinder boundary-extent query:
/// a hundredth of the micrometre holes compare at.
const SAG: f64 = 1e-5;
/// Heights along an axis this close, in mm, are one: rounding alone parts them.
const LEVEL: f64 = 1e-9;

/// One bore of one body: a round hole, or an obround slot (`slot`).
#[derive(Clone, Debug, PartialEq)]
pub struct Bore {
    /// A point on the bore's axis: a round hole's own axis; a slot's, halfway between its ends.
    pub point: Vec3,
    /// The unit axis, either way round.
    pub axis: Vec3,
    /// The bore's diameter.
    pub d: f64,
    /// The wall's extent along `axis`, measured from `point`.
    pub t: [f64; 2],
    /// The slot's shape across the axis.
    pub slot: Option<Slot>,
    /// The record's faces that make the bore, ascending: its wall (both halves of a wall cut
    /// in two, both ends of a slot) and any countersink or chamfer cone that opens out of it.
    pub faces: Vec<usize>,
    /// The record's edges that run round the bore's axis at one height, ascending: the rims
    /// of those faces. A wall interrupted by a keyway has only the arcs it keeps; the seam of
    /// a closed wall and the sides of a partial one run along the axis and are not rims.
    pub rims: Vec<usize>,
}

/// What shapes the stacks: the largest gap between layers, and the largest offset between hole
/// axes, in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// The largest gap between layers of one stack, in mm.
    pub touching: f64,
    /// The largest offset between the axes of one line of holes, in mm.
    pub axis_tolerance: f64,
}

/// One cylindrical wall of one face: a full turn (a round hole) or a partial one.
struct Wall {
    /// A point on the axis.
    point: Vec3,
    /// Unit axis.
    axis: Vec3,
    radius: f64,
    /// The extent along `axis` from `point`.
    t: [f64; 2],
    /// `None` when the wall closes round the axis; else the unit direction from the axis to
    /// the middle of its opening.
    opening: Option<Vec3>,
    /// The record's face indices of the wall and the cones that extend it.
    faces: Vec<usize>,
    /// The record's rim edge indices of those faces.
    rims: Vec<usize>,
    /// How far round the axis the wall reaches, in radians: a whole turn when it closes.
    covered: f64,
    /// A partial wall that is no slot's end: one piece of a hole a keyway or notch interrupts,
    /// which only counts together with the coaxial pieces beside it ([`KEYWAY_OVER`]).
    piece: bool,
}

/// One conical face that may extend a wall: a countersink or a chamfer at a hole's end.
struct Cone {
    point: Vec3,
    axis: Vec3,
    /// The radius at `point`.
    radius_at_origin: f64,
    half_angle: f64,
    /// The extent along `axis` from `point`.
    t: [f64; 2],
    /// The record's face index.
    face: usize,
    /// The record's rim edge indices of the face.
    rims: Vec<usize>,
}

/// One line of holes: its axis and a point on it, and the bores that sit on it.
struct Line {
    point: Vec3,
    axis: Vec3,
    members: Vec<usize>,
}

/// An edge's two ends and its middle. `None` where the curve cannot be read or a point is not
/// finite.
pub fn edge_points(curve: Option<&Curve>, interval: [f64; 2]) -> Option<([Vec3; 2], Vec3)> {
    let curve = curve?;
    let at = |t: f64| solidcraft_kernel::curves::curve_point(curve, t);
    let a = at(interval[0])?;
    let b = at(interval[1])?;
    let mid = at(interval[0] / 2.0 + interval[1] / 2.0)?;
    (a.is_finite() && b.is_finite() && mid.is_finite()).then_some(([a, b], mid))
}

/// A walls' faces and rims together, ascending and without repeats.
fn union(a: &[usize], b: &[usize]) -> Vec<usize> {
    let mut all: Vec<usize> = a.iter().chain(b).copied().collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// How many times each of `edges`, a face's loops' edges, is used.
fn count_uses(edges: impl Iterator<Item = u32>) -> BTreeMap<usize, usize> {
    let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
    for e in edges {
        *uses.entry(e as usize).or_insert(0) += 1;
    }
    uses
}

/// How many times a face's loops use each edge.
fn edge_uses(f: &Face) -> BTreeMap<usize, usize> {
    count_uses(f.loops.iter().filter_map(|l| if let Loop::Edges { edges } = l { Some(edges) } else { None }).flatten().map(|u| u.edge))
}

/// The edges of a face that run round `axis` at one height: used once by its loops (a seam is
/// used twice) and not along the axis. A circle's own edge starts and ends at one point, so it
/// is told from a side by its height, not by its ends' separation.
fn rim_edges(uses: &BTreeMap<usize, usize>, axis: Vec3, edges: &[Option<([Vec3; 2], Vec3)>]) -> Vec<usize> {
    uses.iter()
        .filter(|(_, n)| **n == 1)
        .filter(|(e, _)| edges.get(**e).and_then(|x| x.as_ref()).is_some_and(|([a, b], _)| (*b - *a).dot(axis).abs() <= NEAR))
        .map(|(e, _)| *e)
        .collect()
}

/// Whether a face's material lies outside its surface: its shell then reads it against the
/// natural normal, which points away from the axis of a cylinder or cone.
fn material_outside(forward: Option<bool>) -> bool {
    forward == Some(false)
}

/// Each face's side as its label reads it: whether its shell uses the face along the natural
/// normal of its surface. A shell's `forward` is about the face's NURBS form, and a mirrored
/// body's form runs against its label, so it is turned to the label's. A face in no shell, or
/// whose form does not evaluate, has no known side.
fn label_forward(record: &Brep) -> Vec<Option<bool>> {
    let mut forward = vec![None; record.faces.len()];
    for shell in &record.shells {
        if let Shell::Faces { faces, .. } = shell {
            for of in faces {
                if let Some(slot) = forward.get_mut(of.face as usize) {
                    *slot = Some(of.forward);
                }
            }
        }
    }
    for (i, slot) in forward.iter_mut().enumerate() {
        *slot = match (*slot, solidcraft_kernel::query::face_form_turns(record, i)) {
            (Some(forward), Some(turns)) => Some(forward != turns),
            _ => None,
        };
    }
    forward
}

/// The bores of one record: every round hole, and every obround slot, with its wall's extent.
/// A countersink or chamfer at a hole's end counts towards its extent. Each bore names the
/// record's faces that make it and the edges that run round its axis ([`Bore::faces`],
/// [`Bore::rims`]). The coaxial partial walls of a hole a keyway or notch interrupts, which
/// together cover more than half a turn and [`KEYWAY_OVER`] more, are one round hole; partial
/// walls that cover half a turn or less and are not a slot's end are left out: a fastener cannot
/// follow them.
/// A body with more than [`MAX_FACES`] faces is refused: scanning it would cost more than
/// the answer is worth, and answering no bores would read as a body without holes.
///
/// # Errors
/// [`Refused`] with `operation` [`OP`] when the record holds more than [`MAX_FACES`] faces.
pub fn bores(record: &Brep) -> Result<Vec<Bore>> {
    if record.faces.len() > MAX_FACES {
        return Err(Refused { operation: OP, reason: "a body of more than 20000 faces" });
    }
    let edges: Vec<Option<([Vec3; 2], Vec3)>> = record.edges.iter().map(|e| edge_points(Some(e.parameters()), e.interval)).collect();
    let forward = label_forward(record);
    // Made the first time a wall's extent needs points of its edges.
    let query = OnceCell::new();
    let mut found = Rounds::default();
    for (face, (f, forward)) in record.faces.iter().zip(forward).enumerate() {
        if !material_outside(forward) || !matches!(f.surface, Surface::Cylinder { .. } | Surface::Cone { .. }) {
            continue;
        }
        let uses = edge_uses(f);
        found.read(face, &f.surface, &uses, &edges, |point, axis| match &f.surface {
            Surface::Cylinder { radius, .. } => record_wall_extent(face, f, &uses, (point, axis, *radius), record, &query),
            _ => frame_extent(f),
        });
    }
    Ok(found.bores())
}

/// [`bores`] of `body`: its record's where solidcore holds it, else read from what the kernel
/// holding it gives, with no record made. Where that kernel does not give how far a wall or a cone
/// whose material lies outside it reaches, the whole answer is its record's: a hole left out would
/// look like no hole. (A record that cannot be made stands in as an empty one, which a caller finds
/// with [`Body::brep_query`].)
///
/// # Errors
/// As [`bores`], and where such a body has no record in this build.
pub fn body_bores(body: &Body) -> Result<Vec<Bore>> {
    if body.held_body().is_none()
        && let Ok(record) = body.try_record()
    {
        return bores(record);
    }
    let topology = body.topology();
    if topology.face_count() > MAX_FACES {
        return Err(Refused { operation: OP, reason: "a body of more than 20000 faces" });
    }
    let edges: Vec<Option<([Vec3; 2], Vec3)>> =
        (0..topology.edge_count()).map(|e| body.edge_exact(e).and_then(|x| edge_points(Some(x.parameters()), x.interval))).collect();
    // The last use a shell makes of each face, as `label_forward` reads it, and whether it is the
    // way of the first, which `Body::face_sense` answers for.
    let mut used: Vec<Option<[bool; 2]>> = vec![None; topology.face_count()];
    for shell in topology.shells() {
        if let TopoShell::Faces { faces, .. } = shell {
            for (face, forward) in faces {
                if let Some(slot) = used.get_mut(face as usize) {
                    *slot = Some([slot.map_or(forward, |[first, _]| first), forward]);
                }
            }
        }
    }
    let (query, unread) = (OnceCell::new(), Cell::new(false));
    let mut found = Rounds::default();
    for (face, used) in used.into_iter().enumerate() {
        let Some([first, last]) = used else { continue };
        if !material_outside(body.face_sense(face).map(|sense| sense != (first != last))) {
            continue;
        }
        let Some(surface) = body.face_exact(face).map(|exact| exact.surface) else { continue };
        if !matches!(surface, Surface::Cylinder { .. } | Surface::Cone { .. }) {
            continue;
        }
        let Some(loops) = topology.face_loops(face) else { continue };
        let uses =
            count_uses(loops.iter().filter_map(|l| if let TopoLoop::Edges(edges) = l { Some(edges) } else { None }).flatten().map(|&(e, _)| e));
        found.read(face, &surface, &uses, &edges, |point, axis| {
            let extent = boundary_extent(body, &query, &loops, point, axis);
            unread.set(unread.get() || extent.is_none());
            extent
        });
        if unread.get() {
            let record = body.try_record().map_err(|_| Refused { operation: OP, reason: "a hole whose depth the body's kernel does not give" })?;
            return bores(record);
        }
    }
    Ok(found.bores())
}

/// The walls and cones read so far, whose material lies outside them.
#[derive(Default)]
struct Rounds {
    walls: Vec<Wall>,
    cones: Vec<Cone>,
}

impl Rounds {
    /// Takes face `face` on `surface`, whose loops use the edges `uses`, when it is a wall or a
    /// cone that can be read. `extent` gives how far it reaches along the axis it is handed, from
    /// the point on it.
    fn read(
        &mut self,
        face: usize,
        surface: &Surface,
        uses: &BTreeMap<usize, usize>,
        edges: &[Option<([Vec3; 2], Vec3)>],
        extent: impl FnOnce(Vec3, Vec3) -> Option<[f64; 2]>,
    ) {
        match surface {
            Surface::Cylinder { frame, radius } => self.walls.extend(wall(face, uses, frame, *radius, edges, extent)),
            Surface::Cone { frame, radius_at_origin, half_angle } if radius_at_origin.is_finite() && half_angle.is_finite() => {
                if let Some((point, axis)) = frame_axis(frame)
                    && let Some(t) = extent(point, axis)
                {
                    self.cones.push(Cone {
                        point,
                        axis,
                        radius_at_origin: *radius_at_origin,
                        half_angle: *half_angle,
                        t,
                        face,
                        rims: rim_edges(uses, axis, edges),
                    });
                }
            }
            _ => {}
        }
    }

    /// The bores they make.
    fn bores(mut self) -> Vec<Bore> {
        through_cones(&mut self.walls, &self.cones);
        pair_walls(&self.walls)
    }
}

/// How far the boundary of a face of `body` reaches along `axis` from `point`: the face too, as a
/// cylinder's or an open cone's height is greatest and least on its boundary. An edge that stays at
/// one height or is straight is read exactly, any other from points within [`SAG`] of it. `None`
/// where a loop cannot be read or has no height.
fn boundary_extent<'a>(body: &'a Body, query: &OnceCell<Query<'a>>, loops: &[TopoLoop], point: Vec3, axis: Vec3) -> Option<[f64; 2]> {
    // A point is a box of no size: both ends of its span are its height.
    let height = |p: Vec3| {
        let [h, _] = cad_geom::vec_geom::span_along(p, p, point, axis);
        h.is_finite().then_some(h)
    };
    let mut heights = Vec::new();
    for l in loops {
        let edges = match l {
            TopoLoop::Vertex(v) => {
                heights.push(height(body.vertex_point(*v as usize)?)?);
                continue;
            }
            TopoLoop::Edges(edges) => edges,
        };
        for &(e, _) in edges {
            let exact = body.edge_exact(e as usize)?;
            let [a, b] = exact.interval;
            let at = |s: f64| height(solidcraft_kernel::curves::curve_point(exact.parameters(), a + (b - a) * s)?);
            let read = match exact.curve {
                Curve::Line { .. } => Some([at(0.0)?, at(1.0)?]),
                // Three points of a circle at one height: all of it is.
                Curve::Circle { .. } => {
                    let [x, y, z] = [at(0.0)?, at(1.0 / 3.0)?, at(2.0 / 3.0)?];
                    ((y - x).abs() <= LEVEL && (z - x).abs() <= LEVEL).then_some([x, x])
                }
                _ => None,
            };
            match read {
                Some(ends) => heights.extend(ends),
                None => {
                    for (_, p) in query.get_or_init(|| Query::of(body)).edge_points(e as usize, SAG)? {
                        heights.push(height(p)?);
                    }
                }
            }
        }
    }
    let (lo, hi) = heights.into_iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(h), hi.max(h)));
    (lo < hi).then_some([lo, hi])
}

/// The bores the walls make: the halves of one cylinder close into round holes, facing slot ends
/// pair into slots, the pieces a keyway interrupts group, and a whole wall is a bore of its own.
/// Each pass takes, for each wall in order, the lowest unused later wall the exact test
/// ([`one_cylinder`], [`slot_of`]) accepts; [`Mates`] only leaves out later walls those tests
/// are certain to refuse.
fn pair_walls(walls: &[Wall]) -> Vec<Bore> {
    let mates = Mates::new(walls);
    let is_used = |used: &[bool], i: usize| used.get(i).copied().unwrap_or(true);
    let mut out = Vec::new();
    let mut used = vec![false; walls.len()];
    // Pieces of one cylinder: the sheet model cuts a hole's wall as two half faces, each with
    // two sides on one diameter and no seam. Two halves of one cylinder — the same axis line,
    // the same radius, the same extent — close into one round hole before slots pair, so
    // halves of two different holes cannot pair as a slot across the gap between them.
    for (i, a) in walls.iter().enumerate() {
        let Some(oa) = a.opening else { continue };
        if is_used(&used, i) {
            continue;
        }
        for j in mates.cylinder(walls, i) {
            let Some(b) = walls.get(j) else { continue };
            let Some(ob) = b.opening else { continue };
            if is_used(&used, j) || !one_cylinder(a, b) || oa.dot(ob) > -0.9 {
                continue;
            }
            for k in [i, j] {
                if let Some(x) = used.get_mut(k) {
                    *x = true;
                }
            }
            out.push(Bore {
                point: a.point,
                axis: a.axis,
                d: 2.0 * a.radius,
                t: a.t,
                slot: None,
                faces: union(&a.faces, &b.faces),
                rims: union(&a.rims, &b.rims),
            });
            break; // `a` is used: every later wall would be skipped
        }
    }
    for (i, a) in walls.iter().enumerate() {
        let Some(oa) = a.opening else { continue };
        if is_used(&used, i) {
            continue;
        }
        for j in mates.sized(walls, i) {
            let Some(b) = walls.get(j) else { continue };
            let Some(ob) = b.opening else { continue };
            if is_used(&used, j) {
                continue;
            }
            let Some((point, axis, t, slot)) = slot_of(a, oa, b, ob) else {
                continue;
            };
            for k in [i, j] {
                if let Some(x) = used.get_mut(k) {
                    *x = true;
                }
            }
            out.push(Bore { point, axis, d: 2.0 * a.radius, t, slot: Some(slot), faces: union(&a.faces, &b.faces), rims: union(&a.rims, &b.rims) });
            break;
        }
    }
    // The pieces of a hole a keyway or notch interrupts: coaxial partial walls of one radius
    // and extent, which together reach more than half a turn and [`KEYWAY_OVER`] more. A slot-end
    // candidate the slot pass could not pair is one more piece: a split wall's piece of about
    // half a turn looks like a slot's end.
    let loose = |w: &Wall| w.piece || w.opening.is_some();
    for (i, a) in walls.iter().enumerate() {
        if !loose(a) || is_used(&used, i) {
            continue;
        }
        let mut members = vec![i];
        for j in mates.cylinder(walls, i) {
            if let Some(b) = walls.get(j)
                && loose(b)
                && !is_used(&used, j)
                && one_cylinder(a, b)
            {
                members.push(j);
            }
        }
        let group: Vec<&Wall> = members.iter().filter_map(|m| walls.get(*m)).collect();
        let covered: f64 = group.iter().map(|w| w.covered).sum();
        if covered <= std::f64::consts::PI + KEYWAY_OVER {
            continue;
        }
        let mut faces = Vec::new();
        let mut rims = Vec::new();
        for w in &group {
            faces = union(&faces, &w.faces);
            rims = union(&rims, &w.rims);
        }
        for m in members {
            if let Some(x) = used.get_mut(m) {
                *x = true;
            }
        }
        out.push(Bore { point: a.point, axis: a.axis, d: 2.0 * a.radius, t: a.t, slot: None, faces, rims });
    }
    for (i, w) in walls.iter().enumerate() {
        if w.opening.is_some() || w.piece || is_used(&used, i) {
            continue; // an unpaired partial wall is not a bore
        }
        out.push(Bore { point: w.point, axis: w.axis, d: 2.0 * w.radius, t: w.t, slot: None, faces: w.faces.clone(), rims: w.rims.clone() });
    }
    out
}

/// Fewer partial walls than this are paired by scanning them all.
const MATES_MIN: usize = 16;
/// Fewer slots than this are scanned whole for each line.
const SLOT_INDEX_MIN: usize = 16;
/// The index only trusts coordinates, extents and sizes up to this, in mm: past it (and for
/// any value that is not finite) the exact tests run over every candidate, as they always did.
const COORD_LIMIT: f64 = 1e6;
/// Above the sine of the angle two axes make when they pass [`PARALLEL`] (4.5e-3).
const TILT: f64 = 5e-3;
/// Slack on the extent length two walls that pass [`one_cylinder`] or [`slot_of`] share: their
/// ends each sit within [`COAXIAL`] of each other, so the lengths do within twice that.
const LENGTH_SLACK: f64 = 2.0 * COAXIAL + 1e-6;

/// A line's foot: its nearest point to the origin.
fn feet_of(point: Vec3, axis: Vec3) -> Vec3 {
    point - axis * point.dot(axis)
}

/// Ids kept by the foot of their line, in buckets of one `cell`: a pre-filter, never a verdict.
struct FeetGrid {
    cell: f64,
    cells: BTreeMap<[i64; 3], Vec<usize>>,
}

impl FeetGrid {
    fn new(cell: f64) -> Self {
        Self { cell, cells: BTreeMap::new() }
    }

    fn key(&self, foot: Vec3) -> Option<[i64; 3]> {
        foot.is_finite().then(|| [bucket(foot.x, self.cell), bucket(foot.y, self.cell), bucket(foot.z, self.cell)])
    }

    fn insert(&mut self, id: usize, foot: Vec3) -> bool {
        let Some(k) = self.key(foot) else { return false };
        self.cells.entry(k).or_default().push(id);
        true
    }

    /// The ids in the bucket of `foot` and its neighbours, ascending.
    fn near(&self, foot: Vec3) -> Option<Vec<usize>> {
        let here = self.key(foot)?;
        let mut out = Vec::new();
        for dx in -1i64..=1 {
            for dy in -1i64..=1 {
                for dz in -1i64..=1 {
                    let (Some(x), Some(y), Some(z)) = (here[0].checked_add(dx), here[1].checked_add(dy), here[2].checked_add(dz)) else {
                        continue;
                    };
                    if let Some(ids) = self.cells.get(&[x, y, z]) {
                        out.extend_from_slice(ids);
                    }
                }
            }
        }
        out.sort_unstable();
        Some(out)
    }

    /// The slots that can lie within the axis tolerance of the line through `p` along `axis`.
    fn near_line(&self, p: Vec3, axis: Vec3) -> Option<Vec<usize>> {
        if p.is_finite() && axis.is_finite() && (axis.len() - 1.0).abs() <= 1e-6 { self.near(feet_of(p, axis)) } else { None }
    }
}

/// What can mate with a wall: [`one_cylinder`] and [`slot_of`] pair partial walls (an opening
/// or a piece), so only those are indexed. Two walls one test accepts have radii within
/// [`NEAR`], extents of one length (within [`LENGTH_SLACK`]) and, for [`one_cylinder`], lines
/// whose feet lie within the grid's cell of each other (a point of one line sits within
/// [`COAXIAL`] of the other, along a tilt under [`TILT`], at a distance along the line the
/// extents bound); for [`slot_of`] the first two hold. Anything the bounds do not cover (a value
/// that is not finite or past [`COORD_LIMIT`], a short list) is not indexed: every later partial
/// wall is a candidate.
struct Mates {
    /// The partial walls (`opening` or `piece`), ascending.
    loose: Vec<usize>,
    grid: Option<MateGrid>,
}

struct MateGrid {
    feet: FeetGrid,
    sizes: BTreeMap<[i64; 2], Vec<usize>>,
}

/// The bucket of a wall's radius and extent length, both fine enough that two walls a test
/// accepts sit in neighbouring buckets.
fn size_key(w: &Wall) -> [i64; 2] {
    [bucket(w.radius, 4.0 * NEAR), bucket(w.t[1] - w.t[0], 4.0 * COAXIAL)]
}

impl Mates {
    fn new(walls: &[Wall]) -> Self {
        let loose: Vec<usize> = walls.iter().enumerate().filter(|(_, w)| w.piece || w.opening.is_some()).map(|(i, _)| i).collect();
        let grid = if loose.len() >= MATES_MIN { Self::grid(walls, &loose) } else { None };
        Self { loose, grid }
    }

    fn grid(walls: &[Wall], loose: &[usize]) -> Option<MateGrid> {
        let (mut max_p, mut max_t) = (0.0f64, 0.0f64);
        for &i in loose {
            let w = walls.get(i)?;
            let sane = w.point.is_finite()
                && w.axis.is_finite()
                && (w.axis.len() - 1.0).abs() <= 1e-6
                && w.radius.is_finite()
                && w.radius <= COORD_LIMIT
                && w.t.iter().all(|t| t.is_finite() && t.abs() <= COORD_LIMIT)
                && w.point.len() <= COORD_LIMIT;
            if !sane {
                return None;
            }
            max_p = max_p.max(w.point.len());
            max_t = max_t.max(w.t[0].abs()).max(w.t[1].abs());
        }
        // `q`, the point of one line nearest the other's point, lies `along` from its own wall's
        // point, and `along` is bounded by the two extents that agree to within COAXIAL.
        let reach = COAXIAL + TILT * (max_p + 2.0 * max_t + 1.0);
        let mut feet = FeetGrid::new(4.0 * reach);
        let mut sizes: BTreeMap<[i64; 2], Vec<usize>> = BTreeMap::new();
        for &i in loose {
            let w = walls.get(i)?;
            if !feet.insert(i, feet_of(w.point, w.axis)) {
                return None;
            }
            sizes.entry(size_key(w)).or_default().push(i);
        }
        Some(MateGrid { feet, sizes })
    }

    /// The partial walls after `i`, ascending.
    fn after(&self, i: usize) -> Vec<usize> {
        let k = self.loose.partition_point(|&j| j <= i);
        self.loose.get(k..).unwrap_or(&[]).to_vec()
    }

    /// The later partial walls [`one_cylinder`] can accept with wall `i`, ascending.
    fn cylinder(&self, walls: &[Wall], i: usize) -> Vec<usize> {
        let (Some(g), Some(a)) = (&self.grid, walls.get(i)) else {
            return self.after(i);
        };
        let Some(near) = g.feet.near(feet_of(a.point, a.axis)) else {
            return self.after(i);
        };
        near.into_iter()
            .filter(|&j| {
                j > i
                    && walls
                        .get(j)
                        .is_some_and(|b| (a.radius - b.radius).abs() <= NEAR && ((a.t[1] - a.t[0]) - (b.t[1] - b.t[0])).abs() <= LENGTH_SLACK)
            })
            .collect()
    }

    /// The later partial walls [`slot_of`] can accept with wall `i`, ascending.
    fn sized(&self, walls: &[Wall], i: usize) -> Vec<usize> {
        let (Some(g), Some(a)) = (&self.grid, walls.get(i)) else {
            return self.after(i);
        };
        let [r, l] = size_key(a);
        let mut out = Vec::new();
        for dr in -1i64..=1 {
            for dl in -1i64..=1 {
                let (Some(r), Some(l)) = (r.checked_add(dr), l.checked_add(dl)) else { continue };
                if let Some(ids) = g.sizes.get(&[r, l]) {
                    out.extend(ids.iter().copied().filter(|&j| j > i));
                }
            }
        }
        out.sort_unstable();
        out
    }
}

/// The wall of one cylinder face, `face` of the body, whose loops use each edge as often as `uses`
/// says: a whole turn, a slot's end (two sides on
/// one diameter, with an opening between them), or a piece of a hole a keyway or notch
/// interrupts (any other partial wall; it counts only with its neighbours, see [`KEYWAY_OVER`]).
/// `extent` gives how far it reaches along its axis. `None` when that, its sides or its rim cannot
/// be read.
fn wall(
    face: usize,
    uses: &BTreeMap<usize, usize>,
    frame: &Frame,
    radius: f64,
    edges: &[Option<([Vec3; 2], Vec3)>],
    extent: impl FnOnce(Vec3, Vec3) -> Option<[f64; 2]>,
) -> Option<Wall> {
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let (point, axis) = frame_axis(frame)?;
    let x = Vec3::from(frame.x_axis);
    let y = Vec3::from(frame.y_axis);
    let seam = uses.values().any(|n| *n >= 2);
    let mut sides = Vec::new();
    let mut rim = None;
    for (e, n) in uses {
        let ([a, b], mid) = edges.get(*e).and_then(|x| x.as_ref())?;
        if *n >= 2 {
            continue; // the seam, in its two uses
        }
        let along = (*b - *a).dot(axis);
        let perp = (*b - *a) - axis * along;
        if perp.len() <= NEAR {
            if along.abs() > NEAR {
                sides.push(*a); // an edge along the axis: its end carries its angle
            }
        } else if rim.is_none() {
            // An edge around the axis, between the sides: its middle lies in the covered arc.
            rim = Some(*mid);
        }
    }
    let t = extent(point, axis)?;
    let rims = rim_edges(uses, axis, edges);
    let whole = |covered: f64, piece: bool, opening: Option<Vec3>| Wall {
        point,
        axis,
        radius,
        t,
        opening,
        faces: vec![face],
        rims: rims.clone(),
        covered,
        piece,
    };
    if seam {
        return Some(whole(std::f64::consts::TAU, false, None));
    }
    let angle = |p: Vec3| {
        let d = p - point;
        d.dot(y).det_atan2(d.dot(x))
    };
    // Every side's angle, a side split into collinear pieces counted once: a partial wall has
    // exactly two sides, and any other count is not one this reads.
    let mut angles: Vec<f64> = Vec::new();
    for side in &sides {
        let at = angle(*side);
        let apart = |b: f64| {
            let spread = (at - b).rem_euclid(std::f64::consts::TAU);
            spread.min(std::f64::consts::TAU - spread) * radius
        };
        if !angles.iter().any(|b| apart(*b) <= NEAR) {
            angles.push(at);
        }
    }
    let [a, b] = angles[..] else {
        return None;
    };
    let mid = rim?;
    // Counterclockwise from one side to the other is `ccw`; the rim's middle says whether that
    // way or the other way round is the wall.
    let ccw = (b - a).rem_euclid(std::f64::consts::TAU);
    let to_mid = (angle(mid) - a).rem_euclid(std::f64::consts::TAU);
    let covered = if to_mid <= ccw { ccw } else { std::f64::consts::TAU - ccw };
    // The two sides on one diameter: the end of an obround slot, which covers half a turn.
    let spread = (a - b).abs();
    let delta = spread.min(std::f64::consts::TAU - spread);
    if (delta - std::f64::consts::PI).abs() > SLOT_END || covered > std::f64::consts::PI + KEYWAY_OVER {
        return covered.is_finite().then(|| whole(covered, true, None));
    }
    let radial = mid - point - axis * (mid - point).dot(axis);
    let radial = radial.normalized()?;
    Some(whole(covered, false, Some(-radial)))
}

/// The extent of a record's cylinder face `f`, its face `face`, along the axis (`round`: a point on
/// it, its direction and the radius).
fn record_wall_extent<'a>(
    face: usize,
    f: &Face,
    uses: &BTreeMap<usize, usize>,
    round: (Vec3, Vec3, f64),
    record: &'a Brep,
    query: &OnceCell<Query<'a>>,
) -> Option<[f64; 2]> {
    let (point, axis, radius) = round;
    if let Some(t) = circular_rim_extent(uses, &record.edges, point, axis, radius) {
        return Some(t);
    }
    // A form with the angle in `v` has no height in its `v` domain: reading it would give the
    // wall's circumference as its extent. Ask the kernel for its boundary extent and do not treat
    // a capped result as exact.
    let q = query.get_or_init(|| Query::new(record));
    if q.cylinder_angle_in_v(face) == Some(true) {
        let extent = q.cylinder_axial_extent(face, SAG)?;
        return extent.within_tolerance.then_some(extent.range);
    }
    frame_extent(f)
}

/// For a wall bounded by one seam and two whole circular rims, project the two
/// circle centres onto the axis. The face domain is in NURBS parameters and may
/// put its angular coordinate in V (an extruded washer's bore does).
fn circular_rim_extent(uses: &BTreeMap<usize, usize>, edges: &[Edge], point: Vec3, axis: Vec3, radius: f64) -> Option<[f64; 2]> {
    if uses.len() != 3 || uses.values().filter(|&&n| n == 2).count() != 1 {
        return None;
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for (&i, &n) in uses {
        if n == 2 {
            continue;
        }
        if n != 1 {
            return None;
        }
        let edge = edges.get(i)?;
        let Curve::Circle { frame, radius: rim_radius } = &edge.curve else { return None };
        let (centre, normal) = frame_axis(frame)?;
        let delta = centre - point;
        let z = delta.dot(axis);
        if !z.is_finite()
            || !rim_radius.is_finite()
            || (rim_radius - radius).abs() > NEAR
            || (delta - axis * z).len() > NEAR
            || normal.cross(axis).len() > NEAR
            || edge.vertices[0] != edge.vertices[1]
        {
            return None;
        }
        lo = lo.min(z);
        hi = hi.max(z);
    }
    (lo < hi).then_some([lo, hi])
}

/// The frame's axis: its origin, on the axis, and its unit z.
pub fn frame_axis(frame: &Frame) -> Option<(Vec3, Vec3)> {
    let axis = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis)).normalized()?;
    let point = Vec3::from(frame.origin);
    (point.is_finite() && axis.is_finite()).then_some((point, axis))
}

/// The conventional axial extent fallback: the `v` span of the face's loops. The `v` domain is a
/// rectangle around the loops, and a body rebuilt later in a design's timeline can hold it
/// looser than the face's own boundary, so the loops' pcurves' control points bound it too
/// (a spline or rational spline lies within its control points' `v`, held inside the domain):
/// the tighter of the two holds. A face with no loops takes its domain. On a face held on a NURBS
/// form the span is in the form's `v`, and the extent is the heights of its two ends along the
/// label's axis ([`form_heights`]).
fn frame_extent(f: &Face) -> Option<[f64; 2]> {
    let (d0, d1) = (f.domain[1][0], f.domain[1][1]);
    if !(d0.is_finite() && d1.is_finite() && d0 < d1) {
        return None;
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    // A control point the hull cannot take (not finite, or a weight the convex-hull property
    // needs positive) leaves the loops' bound to the domain alone.
    let mut whole = true;
    for l in &f.loops {
        let Loop::Edges { edges } = l else { continue };
        for u in edges {
            let vs: Vec<Option<f64>> = match &*u.pcurve {
                Curve2::Spline { points, .. } => points.iter().map(|p| Some(p[1])).collect(),
                Curve2::RationalSpline { homogeneous, .. } => {
                    homogeneous.iter().map(|h| (h[2].is_finite() && h[2] > 0.0).then(|| h[1] / h[2])).collect()
                }
            };
            for v in vs {
                let v = match v {
                    Some(v) if v.is_finite() => v,
                    _ => {
                        whole = false;
                        continue;
                    }
                };
                let v = if v < d0 {
                    d0
                } else if v > d1 {
                    d1
                } else {
                    v
                };
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
    }
    // No loops at all, or one the hull cannot bound: the domain is all the face says about
    // its extent.
    let (lo, hi) = if whole && lo < hi { (d0.max(lo), d1.min(hi)) } else { (d0, d1) };
    let [lo, hi] = (lo < hi).then_some([lo, hi])?;
    Some(form_heights(f, [lo, hi]).unwrap_or([lo, hi]))
}

/// The heights along the axis of a cylinder or cone face's label (from its frame's origin, as
/// [`frame_axis`] gives them) of the face's NURBS form at `v` = `vs[0]` and `vs[1]`, low to high.
/// The form's `v` runs along the axis, but from its own start and either way along it: a body
/// mirror reflects the form, and the label it comes back with may run the other way from another
/// origin, so the form's `v` read as the label's height puts the wall off the body. `None` without
/// a form, on another label, where the form does not evaluate, or where its points at the two `v`
/// lie at one height (a form with the angle round the axis in `v`): the `v` then stand as read.
fn form_heights(f: &Face, vs: [f64; 2]) -> Option<[f64; 2]> {
    let form = f.nurbs.as_deref()?;
    let (Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. }) = &f.surface else {
        return None;
    };
    let (point, axis) = frame_axis(frame)?;
    // Any angle will do: every point of the form at one `v` is at one height.
    let u = 0.5 * (f.domain[0][0] + f.domain[0][1]);
    let height = |v: f64| {
        let p = solidcraft_kernel::evaluate::surface_at(form, [u, v]).ok()??;
        // A point is a box of no size: both ends of its span are its height.
        let [h, _] = cad_geom::vec_geom::span_along(p, p, point, axis);
        h.is_finite().then_some(h)
    };
    let [a, b] = [height(vs[0])?, height(vs[1])?];
    ((b - a).abs() > NEAR).then_some([a.min(b), a.max(b)])
}

/// Whether two partial walls are two halves of one cylinder: one axis line, one radius, one
/// extent. (A slot whose ends sit closer than [`COAXIAL`] apart also passes, and closes into
/// a round hole: at that stride the slot is a hole anyway.)
fn one_cylinder(a: &Wall, b: &Wall) -> bool {
    #[cfg(test)]
    probe::tick(probe::ONE_CYLINDER);
    if a.axis.dot(b.axis).abs() < PARALLEL || (a.radius - b.radius).abs() > NEAR {
        return false;
    }
    let gap = b.point - a.point;
    let along = gap.dot(a.axis);
    if (gap - a.axis * along).len() > COAXIAL {
        return false;
    }
    let (u0, u1) = if b.axis.dot(a.axis) >= 0.0 { (b.t[0], b.t[1]) } else { (-b.t[1], -b.t[0]) };
    (a.t[0] - (u0 + along)).abs() <= COAXIAL && (a.t[1] - (u1 + along)).abs() <= COAXIAL
}

/// The slot two facing partial walls make: its centre, axis, extent and shape. `None` when
/// they are not one slot.
fn slot_of(a: &Wall, oa: Vec3, b: &Wall, ob: Vec3) -> Option<(Vec3, Vec3, [f64; 2], Slot)> {
    #[cfg(test)]
    probe::tick(probe::SLOT_OF);
    if a.axis.dot(b.axis).abs() < PARALLEL || (a.radius - b.radius).abs() > NEAR {
        return None;
    }
    let gap = b.point - a.point;
    let along = gap.dot(a.axis);
    let across = gap - a.axis * along;
    let dir = across.normalized()?; // halves on one axis are not a slot
    let (u0, u1) = if b.axis.dot(a.axis) >= 0.0 { (b.t[0], b.t[1]) } else { (-b.t[1], -b.t[0]) };
    if (a.t[0] - (u0 + along)).abs() > COAXIAL || (a.t[1] - (u1 + along)).abs() > COAXIAL {
        return None;
    }
    if oa.dot(dir) < 0.9 || ob.dot(dir) > -0.9 {
        return None;
    }
    Some((a.point + across * 0.5, a.axis, a.t, Slot { length: across.len() + 2.0 * a.radius, along: dir }))
}

/// Walls through their cones: a countersink or a chamfer at a wall's end, whose narrow rim is
/// the wall's own circle, extends the wall's extent to the cone's far end.
fn through_cones(walls: &mut [Wall], cones: &[Cone]) {
    for w in walls.iter_mut() {
        for c in cones {
            if w.axis.dot(c.axis).abs() < PARALLEL {
                continue;
            }
            let off = c.point - w.point;
            let along = off.dot(w.axis);
            if (off - w.axis * along).len() > COAXIAL {
                continue;
            }
            let map = |x: f64| (c.point + c.axis * x - w.point).dot(w.axis);
            let (m0, m1) = (map(c.t[0]), map(c.t[1]));
            let (lo, hi) = (m0.min(m1), m0.max(m1));
            let radius_at = |t: f64| {
                let s = (w.point + w.axis * t - c.point).dot(c.axis);
                c.radius_at_origin + s * c.half_angle.det_tan()
            };
            let rim = NEAR.max(w.radius * 2e-3);
            // A countersink or chamfer opens out: the cone's far end is no narrower than its
            // rim at the wall. A cone that narrows away (a drill point) is the bore's own
            // closed end, not an opening.
            if (radius_at(w.t[0]) - w.radius).abs() <= rim
                && radius_at(lo) >= radius_at(w.t[0]) - rim
                && (hi - w.t[0]).abs() <= COAXIAL
                && lo < w.t[0]
            {
                w.t[0] = lo;
                w.faces = union(&w.faces, &[c.face]);
                w.rims = union(&w.rims, &c.rims);
            } else if (radius_at(w.t[1]) - w.radius).abs() <= rim
                && radius_at(hi) >= radius_at(w.t[1]) - rim
                && (lo - w.t[1]).abs() <= COAXIAL
                && hi > w.t[1]
            {
                w.t[1] = hi;
                w.faces = union(&w.faces, &[c.face]);
                w.rims = union(&w.rims, &c.rims);
            }
        }
    }
}

/// The stacks among bodies' bores, and the bores in none. Round holes whose axes sit within
/// `axis_tolerance` of one line form one line of holes; along it, runs of bores whose extents
/// sit within `touching` of each other are stacks, one layer per body's stretch (a counterbore and its
/// through hole are one layer, of their narrowest opening), and a stack needs two bodies. A
/// slot joins the line of any round hole that runs through it; slots that no round hole runs
/// through stack on the axis through the middle of the length they share.
///
/// # Errors
/// [`Refused`] when the pass makes more than [`MAX_CROSSES`] comparisons:
/// there are too many nearly-coaxial holes for one answer, and the caller narrows the call
/// with fewer bodies or diameter ranges.
pub fn stacks(bodies: &[&[Bore]], o: &Options) -> Result<Stacks> {
    let refs: Vec<(usize, usize)> = bodies.iter().enumerate().flat_map(|(b, bs)| (0..bs.len()).map(move |i| (b, i))).collect();
    let bore = |r: usize| -> Option<&Bore> { refs.get(r).and_then(|&(b, i)| bodies.get(b).and_then(|bs| bs.get(i))) };
    let mut crosses: u64 = 0;
    let mut parent: Vec<usize> = (0..refs.len()).collect();
    let (rounds, slots): (Vec<usize>, Vec<usize>) = (0..refs.len()).partition(|&i| bore(i).is_some_and(|b| b.slot.is_none()));
    // Round holes join through buckets of their lines' feet (each line's nearest point to the
    // origin): lines within `axis_tolerance` have feet in the same or a neighbouring bucket,
    // so only those are compared, exactly.
    let cell = o.axis_tolerance.max(1e-9);
    let mut cells: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
    for &r in &rounds {
        if let Some(b) = bore(r)
            && let Some(c) = foot(b, cell)
        {
            cells.entry(c).or_default().push(r);
        }
    }
    for (here, members) in &cells {
        for dx in -1i64..=1 {
            for dy in -1i64..=1 {
                for dz in -1i64..=1 {
                    // A bore far enough out to saturate its bucket has no representable
                    // neighbour past the edge: checked adds skip that cell instead of
                    // overflowing.
                    let (Some(nx), Some(ny), Some(nz)) = (here[0].checked_add(dx), here[1].checked_add(dy), here[2].checked_add(dz)) else {
                        continue;
                    };
                    let Some(others) = cells.get(&[nx, ny, nz]) else {
                        continue;
                    };
                    for &i in members {
                        for &j in others {
                            if i >= j {
                                continue; // each pair once, over both buckets
                            }
                            crosses += 1;
                            if crosses > MAX_CROSSES {
                                return Err(too_many());
                            }
                            let (Some(a), Some(b)) = (bore(i), bore(j)) else {
                                continue;
                            };
                            if parallel(a.axis, b.axis) && apart(a, b) <= o.axis_tolerance {
                                join(&mut parent, i, j);
                            }
                        }
                    }
                }
            }
        }
    }
    // Each line of round holes, and the slots its axis runs through.
    let slot_feet = slot_grid(&slots, bore, o.axis_tolerance, false);
    let mut threaded = vec![false; refs.len()];
    let mut lines: Vec<Line> = Vec::new();
    for members in groups(&mut parent, &rounds) {
        let Some(first) = members.first().and_then(|&i| bore(i)) else {
            continue;
        };
        let (p, axis) = (first.point, canonical(first.axis));
        let mut members = members;
        // Every slot is one comparison for every line, counted whole; only the slots the line
        // can reach (`slot_feet`) are then compared, in the same order, by the same test.
        crosses += slots.len() as u64;
        if crosses > MAX_CROSSES {
            return Err(too_many());
        }
        let reachable = slot_feet.as_ref().and_then(|g| g.near_line(p, axis)).unwrap_or_else(|| slots.clone());
        let taken: Vec<(usize, (f64, f64))> = reachable
            .into_iter()
            .filter_map(|s| bore(s).filter(|sl| line_takes_slot(sl, axis, p, o.axis_tolerance)).map(|sl| (s, extent(sl, p, axis))))
            .collect();
        join_reached_slots(&mut members, &mut threaded, &taken, |m| bore(m).map(|b| extent(b, p, axis)), o.touching);
        lines.push(Line { point: p, axis, members });
    }
    // Slots that no round hole runs through, on one centre line: the axis through the middle
    // of the length they share.
    let free: Vec<usize> = slots.iter().copied().filter(|&s| !threaded.get(s).copied().unwrap_or(true)).collect();
    // Every pair of free slots is one comparison, counted whole; only the pairs whose lines lie
    // close enough (`pair_feet`) are compared, in the same order, by the same test.
    let free_count = free.len() as u64;
    crosses += free_count * free_count.saturating_sub(1) / 2;
    if crosses > MAX_CROSSES {
        return Err(too_many());
    }
    let pair_feet = slot_grid(&free, bore, o.axis_tolerance, true);
    for (k, &i) in free.iter().enumerate() {
        let Some(a) = bore(i) else { continue };
        let later = match pair_feet.as_ref().and_then(|g| g.near_line(a.point, a.axis)) {
            Some(near) => near.into_iter().filter(|&j| j > i).collect(),
            None => free.iter().skip(k + 1).copied().collect::<Vec<usize>>(),
        };
        for j in later {
            if let Some(b) = bore(j)
                && same_slot_line(a, b, o.axis_tolerance)
            {
                join(&mut parent, i, j);
            }
        }
    }
    for members in groups(&mut parent, &free) {
        let Some(first) = members.first().and_then(|&i| bore(i)) else {
            continue;
        };
        let Some(sa) = first.slot else { continue };
        // A chain of slots can run past the end of where it began (slots centred at 0, 5,
        // 10 and 15 mm): every pair meets its neighbour, but no one axis runs through all.
        // Cut the chain into runs that share a centre interval, earliest first, and run
        // each run's axis through the middle of what it shares.
        let mut spans: Vec<(f64, f64, usize)> = members
            .iter()
            .filter_map(|&i| bore(i).map(|h| (i, h)))
            .filter_map(|(i, h)| {
                let s = h.slot?;
                let c = (h.point - first.point).dot(sa.along);
                let half = ((s.length - h.d) / 2.0).max(0.0);
                Some((c, half, i))
            })
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
        let mut run: Vec<usize> = Vec::new();
        let mut lo = f64::NEG_INFINITY;
        let mut hi = f64::INFINITY;
        for (c, half, i) in spans {
            if lo.max(c - half) > hi.min(c + half) && !run.is_empty() {
                let mid = lo / 2.0 + hi / 2.0;
                lines.push(Line { point: first.point + sa.along * mid, axis: canonical(first.axis), members: std::mem::take(&mut run) });
                lo = f64::NEG_INFINITY;
                hi = f64::INFINITY;
            }
            run.push(i);
            lo = lo.max(c - half);
            hi = hi.min(c + half);
        }
        if !run.is_empty() {
            let mid = lo / 2.0 + hi / 2.0;
            lines.push(Line { point: first.point + sa.along * mid, axis: canonical(first.axis), members: run });
        }
    }
    // Along each line, runs of extents that sit within `touching`, one layer per body's
    // stretch: a clevis around its lug gives two layers of one body.
    let mut in_stack = vec![false; refs.len()];
    let mut out = Vec::new();
    for line in &lines {
        let mut pieces: Vec<(f64, f64, usize)> = Vec::new();
        for &m in &line.members {
            if let Some(h) = bore(m) {
                let (t0, t1) = extent(h, line.point, line.axis);
                pieces.push((t0, t1, m));
            }
        }
        pieces.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut runs: Vec<Vec<(f64, f64, usize)>> = Vec::new();
        let mut reach = f64::NEG_INFINITY;
        for piece in pieces {
            match runs.last_mut() {
                Some(run) if piece.0 <= reach + o.touching => {
                    run.push(piece);
                    reach = reach.max(piece.1);
                }
                _ => {
                    runs.push(vec![piece]);
                    reach = piece.1;
                }
            }
        }
        for run in runs {
            let mut layers: Vec<(Layer, Vec<usize>)> = Vec::new();
            for (t0, t1, m) in &run {
                let (Some(h), Some(&(body, _))) = (bore(*m), refs.get(*m)) else {
                    continue;
                };
                let layer = Layer { body, d: h.d, t: [*t0, *t1], slot: h.slot };
                match layers.last_mut() {
                    Some((l, ids)) if l.body == body => {
                        l.t[0] = l.t[0].min(layer.t[0]);
                        l.t[1] = l.t[1].max(layer.t[1]);
                        if layer.d < l.d {
                            l.d = layer.d;
                            l.slot = layer.slot;
                        }
                        ids.push(*m);
                    }
                    _ => layers.push((layer, vec![*m])),
                }
            }
            let distinct: std::collections::BTreeSet<usize> = layers.iter().map(|(l, _)| l.body).collect();
            if distinct.len() < 2 {
                continue;
            }
            let t_start = layers.iter().map(|(l, _)| l.t[0]).fold(f64::INFINITY, f64::min);
            let t_end = layers.iter().map(|(l, _)| l.t[1]).fold(f64::NEG_INFINITY, f64::max);
            for (_, ids) in &layers {
                for i in ids {
                    if let Some(x) = in_stack.get_mut(*i) {
                        *x = true;
                    }
                }
            }
            let layers = layers
                .into_iter()
                .map(|(mut l, _)| {
                    l.t[0] -= t_start;
                    l.t[1] -= t_start;
                    l
                })
                .collect();
            out.push(Stack {
                axis: line.axis,
                start: line.point + line.axis * t_start,
                grip: t_end - t_start,
                end: line.point + line.axis * t_end,
                layers,
            });
        }
    }
    out.sort_by(|a, b| a.start.x.total_cmp(&b.start.x).then(a.start.y.total_cmp(&b.start.y)).then(a.start.z.total_cmp(&b.start.z)));
    let lone = (0..refs.len())
        .filter(|i| !in_stack.get(*i).copied().unwrap_or(true))
        .filter_map(|i| {
            let (body, bore) = refs.get(i).copied()?;
            let h = bodies.get(body)?.get(bore)?;
            // The stack's way round: the largest component negative, so a lone hole
            // reports from its top, and its entry point and depth come with it.
            let axis = canonical(h.axis);
            let t = if axis.dot(h.axis) >= 0.0 { h.t } else { [-h.t[1], -h.t[0]] };
            Some(Lone { body, at: h.point + axis * t[0], axis, d: h.d, depth: t[1] - t[0], slot: h.slot })
        })
        .collect();
    Ok(Stacks { stacks: out, lone })
}

/// The slots `ids` kept by the foot of their axis line, to find those that can lie close to a line
/// (`pairs` false: the line of a round hole, within `tol` across) or to each other (`pairs` true:
/// [`same_slot_line`], within `tol` across and the slots' lengths and `tol` along). A slot's centre
/// is within `tol` plus its half length times its `along` of the line, so its axis line's foot is
/// within that, plus the tilt ([`TILT`] times its distance from the origin) of the line's own
/// foot. `None` (every slot is compared) when there are few, or any value is not finite, too
/// large, or an axis is not a unit vector.
fn slot_grid<'a>(ids: &[usize], bore: impl Fn(usize) -> Option<&'a Bore>, tol: f64, pairs: bool) -> Option<FeetGrid> {
    if ids.len() < SLOT_INDEX_MIN || !(0.0..=COORD_LIMIT).contains(&tol) {
        return None;
    }
    let (mut max_p, mut max_half, mut max_u) = (0.0f64, 0.0f64, 0.0f64);
    for &i in ids {
        let h = bore(i)?;
        let s = h.slot?;
        let sane = h.point.is_finite()
            && h.axis.is_finite()
            && (h.axis.len() - 1.0).abs() <= 1e-6
            && s.along.is_finite()
            && s.along.len() <= 2.0
            && s.length.is_finite()
            && h.d.is_finite()
            && s.length.abs() <= COORD_LIMIT
            && h.d.abs() <= COORD_LIMIT
            && h.point.len() <= COORD_LIMIT;
        if !sane {
            return None;
        }
        max_p = max_p.max(h.point.len());
        max_half = max_half.max(((s.length - h.d) / 2.0).max(0.0));
        max_u = max_u.max(s.along.len());
    }
    let across = if pairs { tol * (1.0 + max_u) + 2.0 * max_u * max_half } else { tol + max_u * max_half };
    let mut grid = FeetGrid::new(2.02 * (across + TILT * max_p) + 1e-3);
    for &i in ids {
        let h = bore(i)?;
        if !grid.insert(i, feet_of(h.point, h.axis)) {
            return None;
        }
    }
    Some(grid)
}

/// A line's foot: its nearest point to the origin, as bucket indices of side `cell`.
fn foot(b: &Bore, cell: f64) -> Option<[i64; 3]> {
    let p = b.point - b.axis * b.point.dot(b.axis);
    p.is_finite().then(|| [bucket(p.x, cell), bucket(p.y, cell), bucket(p.z, cell)])
}

/// The bucket a coordinate falls in. The cast saturates, so a coordinate beyond any bucket
/// only collides with the other coordinates out there, which the exact tests then reject.
fn bucket(x: f64, cell: f64) -> i64 {
    (x / cell).floor() as i64
}

/// Union-find root.
fn find(p: &mut [usize], mut i: usize) -> usize {
    for _ in 0..p.len() {
        match p.get(i) {
            Some(up) if *up != i => i = *up,
            _ => break,
        }
    }
    i
}

fn join(p: &mut [usize], i: usize, j: usize) {
    let (ri, rj) = (find(p, i), find(p, j));
    if let Some(x) = p.get_mut(ri.max(rj)) {
        *x = ri.min(rj);
    }
}

/// The groups of a union-find, each with its members in id order, the groups in root order.
fn groups(parent: &mut [usize], ids: &[usize]) -> Vec<Vec<usize>> {
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &i in ids {
        let root = find(parent, i);
        match by_root.get_mut(&root) {
            Some(g) => g.push(i),
            None => {
                by_root.insert(root, vec![i]);
            }
        }
    }
    by_root.into_values().collect()
}

/// Two axes are parallel, either way round.
fn parallel(a: Vec3, b: Vec3) -> bool {
    a.dot(b).abs() > PARALLEL
}

/// The distance, across `axis`, from the axis line through `p` to a bore's centre line (a
/// point for a round hole, a segment for a slot).
pub(crate) fn offset(p: Vec3, axis: Vec3, h: &Bore) -> f64 {
    let flat = |v: Vec3| v - axis * v.dot(axis);
    let w = flat(h.point - p);
    match h.slot {
        None => w.len(),
        Some(s) => {
            let half = ((s.length - h.d) / 2.0).max(0.0);
            let along = w.dot(s.along);
            let along = if along < -half {
                -half
            } else if along > half {
                half
            } else {
                along
            };
            (w - s.along * along).len()
        }
    }
}

/// A bore's extent along `axis`, measured from `p`: its own extent, turned round when its axis
/// points the other way.
fn extent(h: &Bore, p: Vec3, axis: Vec3) -> (f64, f64) {
    let base = (h.point - p).dot(axis);
    let d = h.axis.dot(axis);
    // A bore's ends land on the line at its own axial step times how much of its axis
    // points along the line's, either way round.
    let (t0, t1) = (h.t[0] * d.abs(), h.t[1] * d.abs());
    if d >= 0.0 { (base + t0, base + t1) } else { (base - t1, base - t0) }
}

/// How far apart two round bores' lines sit over the stretch the bores themselves reach:
/// the perpendicular distance from `a`'s line to `b`'s, at each bore's two ends. Skewed
/// lines drift apart along the axis, so one measurement at a frame origin can read tight
/// while the bores sit apart; exactly parallel lines measure the same at every end.
fn apart(a: &Bore, b: &Bore) -> f64 {
    let (b0, b1) = extent(b, a.point, a.axis);
    let at = |s: f64| {
        let w = a.point + a.axis * s - b.point;
        (w - b.axis * w.dot(b.axis)).len()
    };
    at(a.t[0]).max(at(a.t[1])).max(at(b0)).max(at(b1))
}

/// Whether two bores lie on one line.
pub(crate) fn in_line(a: &Bore, b: &Bore) -> bool {
    parallel(a.axis, b.axis) && apart(a, b) <= COAXIAL
}

/// `bores` with each of `whole` in place of the pieces of it: a bore the faces give only in
/// part (a modelled thread's groove breaks its wall into strips) is given by the caller whole.
/// The round bores of its diameter on its line that meet it are those pieces; their extent
/// and faces join its own.
#[must_use]
pub fn with_whole(mut bores: Vec<Bore>, whole: &[Bore]) -> Vec<Bore> {
    for w in whole {
        let mut w = w.clone();
        bores.retain(|b| {
            if b.slot.is_some() || (b.d - w.d).abs() > NEAR || !in_line(&w, b) {
                return true;
            }
            let (lo, hi) = extent(b, w.point, w.axis);
            if hi < w.t[0] - COAXIAL || lo > w.t[1] + COAXIAL {
                return true;
            }
            w.t = [w.t[0].min(lo), w.t[1].max(hi)];
            w.faces = union(&w.faces, &b.faces);
            false
        });
        bores.push(w);
    }
    bores
}

/// Whether a slot lies along the line through `p` along `axis`: parallel, within `tol` across.
fn line_takes_slot(sl: &Bore, axis: Vec3, p: Vec3, tol: f64) -> bool {
    #[cfg(test)]
    probe::tick(probe::LINE_SLOT);
    parallel(sl.axis, axis) && offset(p, axis, sl) <= tol
}

/// Two slots on one axis line: parallel, the same way across, one centre line, and overlapping.
fn same_slot_line(a: &Bore, b: &Bore, tol: f64) -> bool {
    #[cfg(test)]
    probe::tick(probe::SAME_SLOT_LINE);
    let (Some(sa), Some(sb)) = (a.slot, b.slot) else {
        return false;
    };
    if !parallel(a.axis, b.axis) || sa.along.dot(sb.along).abs() < 1.0 - 1e-4 {
        return false;
    }
    let w = b.point - a.point;
    let flat = w - a.axis * w.dot(a.axis);
    let along = flat.dot(sa.along);
    let across = (flat - sa.along * along).len();
    let (ha, hb) = (((sa.length - a.d) / 2.0).max(0.0), ((sb.length - b.d) / 2.0).max(0.0));
    across <= tol && along.abs() <= ha + hb + tol
}

/// The stack's way along an axis: the largest component negative (−z for a vertical axis), so
/// a stack of plates lying on the XY plane starts at its top.
fn canonical(a: Vec3) -> Vec3 {
    let big = if a.x.abs() >= a.y.abs() && a.x.abs() >= a.z.abs() {
        a.x
    } else if a.y.abs() >= a.z.abs() {
        a.y
    } else {
        a.z
    };
    if big > 0.0 { -a } else { a }
}

/// Adds to a line's `members` the slots of `taken` (the slots its axis runs through, each with
/// its stretch along the line) that a round bore could actually run with, and marks them
/// `threaded`: a slot whose stretch sits within `touching` of a member's (`stretch_of`), or of a
/// slot that joins. A bore far along the axis never reaches a slot's stretch, and a slot held by
/// such a bore would lose the slots it should stack with. A slot under a slot under a round hole
/// joins through the slot between, whichever of the two the call lists first: the members'
/// stretches and the slots' are cut into runs that sit within `touching`, the way a line's
/// pieces are cut into stacks, and a slot joins when its run holds a member. That is one sort,
/// so a long chain of slots costs no more a slot than a short one. The slots join in the order
/// they were given.
fn join_reached_slots(
    members: &mut Vec<usize>,
    threaded: &mut [bool],
    taken: &[(usize, (f64, f64))],
    stretch_of: impl Fn(usize) -> Option<(f64, f64)>,
    touching: f64,
) {
    // Each stretch with the slot it is (its place in `taken`), or none for a member's. A
    // stretch that is not a number is within `touching` of nothing.
    let mut pieces: Vec<(f64, f64, Option<usize>)> = members.iter().filter_map(|&m| stretch_of(m)).map(|(t0, t1)| (t0, t1, None)).collect();
    pieces.extend(taken.iter().enumerate().map(|(k, &(_, (t0, t1)))| (t0, t1, Some(k))));
    pieces.retain(|p| !p.0.is_nan() && !p.1.is_nan());
    pieces.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut joined = vec![false; taken.len()];
    // A run's slots join when a member's stretch was in it.
    let mut close = |run: &mut Vec<usize>, held: bool| {
        for k in run.drain(..) {
            if let Some(j) = joined.get_mut(k) {
                *j = held;
            }
        }
    };
    let mut run: Vec<usize> = Vec::new();
    let mut held = false;
    let mut reach = f64::NEG_INFINITY;
    for (t0, t1, slot) in pieces {
        if t0 <= reach + touching {
            reach = reach.max(t1);
        } else {
            close(&mut run, held);
            held = false;
            reach = t1;
        }
        match slot {
            Some(k) => run.push(k),
            None => held = true,
        }
    }
    close(&mut run, held);
    for (&(s, _), _) in taken.iter().zip(&joined).filter(|&(_, &j)| j) {
        members.push(s);
        if let Some(x) = threaded.get_mut(s) {
            *x = true;
        }
    }
}

/// The refusal for too many comparisons.
fn too_many() -> Refused {
    Refused { operation: OP, reason: "too many nearly-coaxial holes: narrow the call with fewer bodies or diameter ranges" }
}

/// Counts of the expensive comparisons, per thread, for the tests that show the index's gain.
#[cfg(test)]
mod probe {
    use std::cell::Cell;

    pub(super) const ONE_CYLINDER: usize = 0;
    pub(super) const SLOT_OF: usize = 1;
    pub(super) const LINE_SLOT: usize = 2;
    pub(super) const SAME_SLOT_LINE: usize = 3;

    thread_local! {
        static COUNTS: Cell<[u64; 4]> = const { Cell::new([0; 4]) };
    }

    pub(super) fn tick(kind: usize) {
        COUNTS.with(|c| {
            let mut a = c.get();
            if let Some(x) = a.get_mut(kind) {
                *x += 1;
            }
            c.set(a);
        });
    }

    /// The counts since the last call, then zero.
    pub(super) fn take() -> [u64; 4] {
        COUNTS.with(|c| c.replace([0; 4]))
    }
}

/// The implementations before the index, the tests' reference.
#[cfg(test)]
#[path = "hole_stacks_ref.rs"]
mod reference;

#[cfg(test)]
#[path = "hole_stacks_tests.rs"]
mod tests;
