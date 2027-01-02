//! The holes of the final bodies (`inspect.holes`, #23889): where each hole is, which way it
//! runs, how wide and deep it is, whether it goes through, and the counterbore, countersink,
//! thread and feature it comes with, ready for a hole table.
//!
//! The holes are read from the exact faces of the bodies as they are now, after mirrors,
//! patterns and moves, whatever made them (a hole feature, a cut, a combine). Each body's round
//! bores come from the kernel through [`solidcraft_feature_holes::hole_stacks_route::hole_stacks`] (the same reading that
//! finds the holes lining up through touching parts), one body at a time; here the bores that
//! share an axis and meet end to end (a counterbore and the hole under it) are one hole, an end
//! is open or closed by classifying points along the axis just past it (material within a
//! radius or so means a floor, flat, rounded or pointed; a drill point's cone closes it too), a
//! countersink is a coaxial cone found on the body's faces, and the host face's normal is the
//! plane face the hole starts on. Dot products, offsets from a line, cone radii and the angle
//! between directions come from the kernel ([`solidcraft_kernel::affine`] and the measure
//! helpers `angle_between_deg`, `distance_to_line`, `cone_radius`); what stays here is
//! choosing which faces and bores to compare, and bucketing. Nothing here meshes a body.
//! A modeled thread can split a wall into strips. Its surviving flanks identify those strips,
//! and the rim arcs on them give the bore's extent. The wall's face name traces it to its feature.

use cad_geom::det::DetMath;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::bore_start::BoreStarts;
use solidcraft_doc::persistent_name::FaceName;
use solidcraft_doc::{Document, FeatureKind, ModelBody, ModelState, ThreadInfo};
use solidcraft_feature_holes::hole_stacks;
use solidcraft_feature_holes::hole_stacks_api::HoleStacksRefused;
use solidcraft_feature_holes::hole_stacks_data::{Options, Stacks};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::{Body, FaceSurface, Members, PointClass, affine};

use super::CommandSpec;
use crate::params::{bad, num, str_};
use crate::schema::holes::{
    Counterbore, Countersink, DEFAULT_ANGLE_TOLERANCE_DEG, Hole, HoleBolt, HoleGroup, HoleStage, HoleThread, Holes, HolesParams,
    MAX_ANGLE_TOLERANCE_DEG, SourceFeature, Unchecked,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<HolesParams> = TypedContract::new();

/// Most bodies one call looks at.
const MAX_BODIES: usize = 20_000;
/// Most bores one body is read for.
const MAX_BORES: usize = 50_000;
/// Two axes are parallel when their unit vectors' dot is this close to one either way round.
const PARALLEL: f64 = 1.0 - 1e-7;
/// Two bores share an axis when one's entry is this near the other's line, in mm, and meet end to
/// end when their runs are this near, in mm.
const COAXIAL_MM: f64 = 1e-3;
/// How many floors, one within the other, a hole's counterbore is followed out through.
const MAX_FLOORS: usize = 16;
/// A counterbore's wall goes round its hole by more than this, in degrees: half a turn, and room
/// for rounding.
const HALF_TURN_DEG: f64 = 180.01;
/// How near a probe point must lie to a face to be on it, in mm.
const ON_FACE_MM: f64 = 1e-4;
/// The width of the cells bores are bucketed in to find those that share an axis, in mm.
const CELL_MM: f64 = 1.0;
/// A diameter is wider than another by more than this share of it, and a hole's widest part is a
/// counterbore.
const WIDER: f64 = 1e-3;
/// Pieces of one cylinder wall have the same diameter to within this (mm), the precision
/// profiles are grouped by.
const SAME_WALL_MM: f64 = 1e-3;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("inspect.holes", "Inspect Holes", crate::checked!("inspect.holes", holes))
    .icon("measure")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<Holes>)
    .params(
        "body?: name (default every solid body); within?: {min:[x,y,z], max:[x,y,z]} (world mm, as inspect.measure: only the holes whose entry point lies in the box, its boundary included; groups and quantity count those only; outside_within says how many were left out); angle_tolerance_deg?: degrees (default 0.001: a hole whose axis leans more than this from its face's normal is off_normal) \
         → holes: [{body, center (the entry point), axis (unit, into the material), diameter, depth (from the entry, counterbore and countersink included, a drill point's cone not), through, \
         thread?: {designation, hand, class?, modeled} (from a tapped hole or a modeled thread), thread_depth? (mm of the hole's depth the thread covers: a `thread_depth` past the wall counts as the whole wall), clearance?: {size, fit} (the bolt a clearance hole was made for), allowance? (mm, the print allowance its diameter has), counterbore?: {diameter, depth}, countersink?: {diameter, angle_deg}, \
         stages?: [{kind: cylinder|cone, from, to (depths from the entry), diameter (at from), end_diameter? and angle_deg? (a cone's)}] (the whole profile, only when diameter, counterbore and countersink don't describe all of it), \
         source_feature?: {id, name} (the feature the hole's wall traces to), normal_deviation_deg? (axis against the inward normal of the planar face it starts on), off_normal}]; \
         groups: [{diameter, depth, through, thread?, thread_depth?, counterbore?, countersink?, stages?, quantity, holes: [indices into holes]}] (identical specifications and profiles, for a hole table); \
         angle_tolerance_deg; unchecked: [{body, reason}] (mesh bodies). Read from the exact faces of the final bodies (after mirrors, patterns and moves), whatever made the holes; nothing is changed",
    )];

/// One round bore of a body, as the kernel reads it: its entry, axis (oriented the kernel's way,
/// not necessarily into the material), diameter and the run of its wall along the axis.
struct Bore {
    at: Vec3,
    axis: Vec3,
    d: f64,
    depth: f64,
    /// A surviving thread crest face. A midpoint probe can land in a groove.
    crest: Option<usize>,
    /// A modelled thread's faces: its flanks, and the strips and seats beside them.
    thread: Vec<usize>,
}

/// A coaxial-capable cone face of a body.
struct ConeFace {
    face: usize,
    apex: Vec3,
    axis: Vec3,
    half: f64,
}

/// The wide end and crest radius of a cone joined to a modelled bore.
struct ThreadSeat {
    entry: Vec3,
    radius: f64,
}

/// A plane face of a body, with its outward normal.
struct PlaneFace {
    face: usize,
    normal: Vec3,
    point: Vec3,
}

/// The cone and plane faces of a body, read once for all its holes.
struct BodyFaces {
    cones: Vec<ConeFace>,
    thread_seats: HashMap<usize, ThreadSeat>,
    planes: Vec<PlaneFace>,
    /// Every face's box from the kernel, read at the first hole that measures a plane face.
    boxes: OnceCell<Option<Vec<Aabb3>>>,
    /// Exact distances from a point to a plane face, by the face and [`point_key`], measured
    /// ahead in one kernel call ([`BodyFaces::measure_ahead`]).
    measured: HashMap<(usize, [u64; 3]), f64>,
}

impl BodyFaces {
    /// Tells [`host_deviation`] ahead what it is going to ask for at the ends of `open`, since a
    /// call a point made the time grow with the square of the holes on one face (#42840). Where
    /// one plane face alone can be a hole's at an end, and it shares an edge with the hole's wall,
    /// the rim is on it: it is the hole's radius away, with nothing to measure. The others are
    /// measured in one kernel call; what is left out here is measured there.
    fn measure_ahead(&mut self, body: &Body, open: &[OpenRun]) {
        if body.held_body().is_some() {
            return;
        }
        let Ok(record) = body.try_record() else { return };
        let mut meeting: HashSet<(usize, usize)> = HashSet::new();
        for edge in &record.edges {
            for a in &edge.uses {
                meeting.extend(edge.uses.iter().map(|b| (a.face as usize, b.face as usize)));
            }
        }
        let boxes = self.boxes.get_or_init(|| body.face_boxes());
        let mut pairs = Vec::new();
        for hole in open {
            let radius = hole.run.r_lo.max(hole.run.r_hi);
            let reach = radius * 1.001 + 1e-6;
            for (end, out, r) in hole.run.ends() {
                let near: Vec<usize> = self
                    .planes
                    .iter()
                    .filter(|p| cosine(out, p.normal) > 1e-9 && along(p.point, p.normal, end).abs() <= reach)
                    .filter(|p| boxes.as_ref().and_then(|v| v.get(p.face)).is_none_or(|x| !beyond(x, end, reach * 2.0)))
                    .map(|p| p.face)
                    .collect();
                match (near.as_slice(), hole.wall) {
                    (&[face], Some(wall)) if meeting.contains(&(face, wall)) => {
                        self.measured.insert((face, point_key(end)), r);
                    }
                    _ => pairs.extend(near.iter().map(|&face| (face, [end.x, end.y, end.z]))),
                }
            }
        }
        if !pairs.is_empty()
            && let Ok(found) = body.closest_on_faces(&pairs)
        {
            let known = pairs.iter().zip(found).filter_map(|(&(face, p), c)| Some(((face, p.map(f64::to_bits)), c?.distance)));
            self.measured.extend(known);
        }
    }

    fn of(body: &Body) -> Self {
        let mut out =
            BodyFaces { cones: Vec::new(), thread_seats: HashMap::new(), planes: Vec::new(), boxes: OnceCell::new(), measured: HashMap::new() };
        for face in 0..body.face_count() {
            match solidcraft_kernel::face_surface(body, face) {
                Some(FaceSurface::Cone { apex, axis, half_angle }) => out.cones.push(ConeFace { face, apex, axis: axis.vec(), half: half_angle }),
                Some(FaceSurface::Plane { normal, point }) => out.planes.push(PlaneFace { face, normal: normal.vec(), point }),
                _ => {}
            }
        }
        out
    }

    /// The plane face `face`; they are listed in the order of the body's faces.
    fn plane(&self, face: usize) -> Option<&PlaneFace> {
        self.planes.binary_search_by_key(&face, |p| p.face).ok().and_then(|i| self.planes.get(i))
    }
}

/// A hole with the key its group is told by.
struct Found {
    hole: Hole,
    key: String,
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// How far from `origin`, along the unit `dir`, the foot of `p` lies: the kernel's dot product.
fn along(origin: Vec3, dir: Vec3, p: Vec3) -> f64 {
    affine::distance_along(arr(origin), arr(dir), arr(p))
}

/// The cosine of the angle between unit directions `a` and `b`.
fn cosine(a: Vec3, b: Vec3) -> f64 {
    along(Vec3::ZERO, b, a)
}

/// How far `p` lies from the line through `origin` along the unit `dir`.
fn off_line(origin: Vec3, dir: Vec3, p: Vec3) -> f64 {
    solidcraft_kernel::distance_to_line(arr(origin), arr(dir), arr(p))
}

/// Millimetres to a nanometre, with no negative zero: readable output, far finer than any fit.
fn round(x: f64) -> f64 {
    (x * 1e6).round() / 1e6 + 0.0
}

fn round3(v: Vec3) -> [f64; 3] {
    [round(v.x), round(v.y), round(v.z)]
}

/// A length to a micrometre as a whole number: the grain two holes' specifications compare at.
fn micrometres(x: f64) -> i64 {
    (x * 1e3).round() as i64
}

fn component(v: Vec3, k: usize) -> f64 {
    match k {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

fn holes(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.holes";
    let tolerance = match p.get("angle_tolerance_deg") {
        None | Some(Value::Null) => DEFAULT_ANGLE_TOLERANCE_DEG,
        Some(_) => num(p, "angle_tolerance_deg")
            .filter(|x| (0.0..=MAX_ANGLE_TOLERANCE_DEG).contains(x))
            .ok_or_else(|| bad(cmd, format!("`angle_tolerance_deg` must be a number of degrees from 0 to {MAX_ANGLE_TOLERANCE_DEG}")))?,
    };
    let only = match p.get("body") {
        None | Some(Value::Null) => None,
        Some(_) => Some(str_(p, "body").ok_or_else(|| bad(cmd, "`body` must be a body name"))?),
    };
    // The box is read before anything is measured: a malformed one must not become no filter.
    let within = super::inspect::measure_region(p, cmd)?.map(|(bounds, _)| bounds);
    let st = s.world_state()?;
    if let Some(name) = only
        && st.body(name).is_none()
    {
        return Err(bad(cmd, format!("no body `{name}`")));
    }
    if st.bodies.len() > MAX_BODIES && only.is_none() {
        return Err(bad(cmd, format!("at most {MAX_BODIES} bodies (pass `body`)")));
    }
    let mut body_threads: HashMap<&str, Vec<(&ThreadInfo, bool)>> = HashMap::new();
    for t in &st.threads {
        if t.internal {
            body_threads.entry(t.body.as_str()).or_default().push((t, false));
        }
    }
    for t in st.modelled_threads.values().flatten() {
        if t.internal {
            body_threads.entry(t.body.as_str()).or_default().push((t, true));
        }
    }
    let starts = BoreStarts::new(&s.doc, &s.model);
    let mut found = Vec::new();
    let mut unchecked = Vec::new();
    for b in st.bodies.iter().filter(|b| only.is_none_or(|n| b.name == n)) {
        if b.body.is_mesh() {
            unchecked.push(Unchecked { body: b.name.clone(), reason: "mesh body: not checked".into() });
            continue;
        }
        let threads = body_threads.get(b.name.as_str()).map_or(&[][..], Vec::as_slice);
        match body_holes(&s.doc, Some(&starts), b, threads, tolerance) {
            Ok(v) => found.extend(v),
            Err(reason) => unchecked.push(Unchecked { body: b.name.clone(), reason }),
        }
    }
    let mut holes: Vec<Hole> = Vec::new();
    let mut groups: Vec<HoleGroup> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut outside = 0;
    for f in found {
        if within.is_some_and(|b| !b.contains(Vec3::new(f.hole.center[0], f.hole.center[1], f.hole.center[2]))) {
            outside += 1;
            continue;
        }
        let i = holes.len();
        match at.get(&f.key).and_then(|g| groups.get_mut(*g)) {
            Some(g) => {
                g.quantity += 1;
                g.holes.push(i);
            }
            None => {
                at.insert(f.key.clone(), groups.len());
                groups.push(HoleGroup {
                    diameter: f.hole.diameter,
                    depth: f.hole.depth,
                    through: f.hole.through,
                    thread: f.hole.thread.as_ref().map(|t| t.designation.clone()),
                    thread_depth: f.hole.thread_depth,
                    counterbore: f.hole.counterbore.clone(),
                    countersink: f.hole.countersink.clone(),
                    stages: f.hole.stages.clone(),
                    quantity: 1,
                    holes: vec![i],
                });
            }
        }
        holes.push(f.hole);
    }
    serde_json::to_value(Holes { holes, groups, angle_tolerance_deg: tolerance, unchecked, outside_within: within.map(|_| outside) })
        .map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The hole stacks among `bodies` of the state `st`, as the kernel reads them, with the bore of
/// each modelled internal thread whole: its groove leaves the faces only strips of the wall.
pub(super) fn stacks_of(doc: &Document, st: &ModelState, bodies: &[&ModelBody], o: &Options) -> std::result::Result<Stacks, HoleStacksRefused> {
    let whole = whole_bores(doc, st, bodies);
    let solids: Vec<&Body> = bodies.iter().map(|b| &b.body).collect();
    solidcraft_feature_holes::hole_stacks_route::hole_stacks_with(&solids, &whole, o)
}

/// The bores of the modelled internal threads on each of `bodies`, whole.
fn whole_bores(doc: &Document, st: &ModelState, bodies: &[&ModelBody]) -> Vec<Vec<hole_stacks::Bore>> {
    let mut body_threads: HashMap<&str, Vec<(&ThreadInfo, bool)>> = HashMap::new();
    for t in st.modelled_threads.values().flatten().filter(|t| t.internal) {
        body_threads.entry(t.body.as_str()).or_default().push((t, true));
    }
    bodies
        .iter()
        .map(|b| {
            let Some(threads) = body_threads.get(b.name.as_str()) else { return Vec::new() };
            threaded_bores(doc, b, threads, &mut Sources::default())
                .bores
                .into_iter()
                .map(|t| hole_stacks::Bore { point: t.at, axis: t.axis, d: t.d, t: [0.0, t.depth], slot: None, faces: t.thread, rims: Vec::new() })
                .collect()
        })
        .collect()
}

/// The faces of every round hole and slot of `b`, a body of the state `st`, hole by hole
/// ([`solidcraft_feature_holes::hole_faces::hole_faces`]).
pub(super) fn faces_by_hole(doc: &Document, st: &ModelState, b: &ModelBody) -> std::result::Result<Vec<Vec<usize>>, HoleStacksRefused> {
    let mut bores = solidcraft_feature_holes::hole_stacks_route::hole_bores(&b.body)?;
    for whole in whole_bores(doc, st, &[b]) {
        bores = hole_stacks::with_whole(bores, &whole);
    }
    Ok(solidcraft_feature_holes::hole_faces::hole_faces(&b.body, &bores))
}

/// The holes of one body, in coordinate order; the reason when the kernel can't read it.
fn body_holes<'a>(
    doc: &Document,
    starts: Option<&'a BoreStarts<'a>>,
    b: &ModelBody,
    threads: &[(&ThreadInfo, bool)],
    tolerance: f64,
) -> std::result::Result<Vec<Found>, String> {
    let options = Options { touching: 0.05, axis_tolerance: 0.1, slots: false, diameters: Vec::new() };
    let read = solidcraft_feature_holes::hole_stacks_route::hole_stacks(&[&b.body], &options).map_err(|e| e.to_string())?;
    // One body makes no stack: every bore is a lone one.
    let mut sources = Sources { starts, ..Sources::default() };
    let ThreadedBores { mut bores, seats } = threaded_bores(doc, b, threads, &mut sources);
    bores.extend(read.lone.iter().map(|l| Bore { at: l.at, axis: l.axis, d: l.d, depth: l.depth, crest: None, thread: Vec::new() }));
    if bores.is_empty() {
        return Ok(Vec::new());
    }
    if bores.len() > MAX_BORES {
        return Err(format!("more than {MAX_BORES} bores"));
    }
    let mut faces = BodyFaces { thread_seats: seats, ..BodyFaces::of(&b.body) };
    faces.cones.retain(|c| !taper_thread_crest(c, threads));
    let runs: Vec<Run> = coaxial_groups(&bores).iter().filter_map(|members| Run::of(&bores, members)).collect();
    let classes = EndClasses::of(&b.body, &faces, &runs);
    let mut open: Vec<_> = runs
        .iter()
        .filter_map(|run| {
            let [closed_lo, closed_hi] = run.ends().map(|(end, out, r)| closed(&classes, &faces, end, out, r));
            // A closed void has no entry and needs no wall probe.
            (!(closed_lo && closed_hi)).then_some(OpenRun { run, closed_lo, through: !closed_lo && !closed_hi, wall: run.crest })
        })
        .collect();
    find_bore_faces(&b.body, &mut open);
    faces.measure_ahead(&b.body, &open);
    let mut found: Vec<Found> = open.into_iter().map(|hole| one_hole(doc, b, &faces, hole, threads, tolerance, &mut sources)).collect();
    found.sort_by(|a, c| {
        let (p, q) = (a.hole.center, c.hole.center);
        p[0].total_cmp(&q[0]).then(p[1].total_cmp(&q[1])).then(p[2].total_cmp(&q[2]))
    });
    Ok(found)
}

/// Whether cone `c` is the crests of a modelled taper thread (NPT, Rc: 1:16 on the diameter):
/// that cone is the thread, not a countersink of its hole.
fn taper_thread_crest(c: &ConeFace, threads: &[(&ThreadInfo, bool)]) -> bool {
    threads.iter().any(|&(t, modeled)| {
        let axis = t.axis.vec();
        modeled
            && cosine(c.axis, axis).abs() >= PARALLEL
            && off_line(t.axis_point, axis, c.apex) <= COAXIAL_MM
            && solidcraft_doc::read_thread(&t.designation)
                .ok()
                .and_then(|s| s.taper)
                .is_some_and(|taper| (c.half - (taper * 0.5).det_atan()).abs() <= 1e-6)
    })
}

#[derive(Default)]
struct ThreadedBores {
    bores: Vec<Bore>,
    /// Indexed by the cone face that extends the bore.
    seats: HashMap<usize, ThreadSeat>,
}

/// A modeled thread breaks the bore wall into strips. Find the cylindrical strips beside each
/// surviving flank made by the Thread or Hole feature. The record identifies the thread, but
/// its radius predates sizing and its length may cover only part of the hole.
fn threaded_bores(doc: &Document, b: &ModelBody, threads: &[(&ThreadInfo, bool)], sources: &mut Sources<'_>) -> ThreadedBores {
    let mut by_feature: HashMap<u64, Vec<&ThreadInfo>> = HashMap::new();
    for &(t, modeled) in threads {
        if modeled {
            by_feature.entry(t.feature).or_default().push(t);
        }
    }
    if by_feature.is_empty() {
        return ThreadedBores::default();
    }
    let names = sources.names.get_or_insert_with(|| solidcraft_doc::naming::face_names(b));
    // A flank can be one face or a chain of half-turn faces. Walk each connected flank
    // separately so two holes cut by the same feature never share their rims.
    let mut flanks = BTreeMap::new();
    for (face, name) in names.iter().enumerate() {
        // A mirror or pattern owns the copy's thread record. Only the original feature
        // distinguishes a copied thread flank from other freeform faces on that body.
        let Ok(name) = FaceName::parse(name) else { continue };
        let Some(id) = name.feature().map(|f| f.0) else { continue };
        if by_feature.contains_key(&id)
            && (!name.is_copy()
                || name.made_by().and_then(|f| doc.feature(f.0)).is_some_and(|f| {
                    matches!(f.kind, FeatureKind::Thread { modeled: true, .. } | FeatureKind::Hole { modeled: true, thread: Some(_), .. })
                }))
            && solidcraft_kernel::face_surface(&b.body, face).is_none()
        {
            flanks.insert(face, id);
        }
    }
    let mut found = ThreadedBores::default();
    while let Some((first, id)) = flanks.pop_first() {
        let mut pending = vec![first];
        let mut flank = Vec::new();
        let mut neighbours = BTreeSet::new();
        while let Some(face) = pending.pop() {
            flank.push(face);
            for next in solidcraft_kernel::face_neighbours(&b.body, face) {
                if flanks.get(&next) == Some(&id) {
                    flanks.remove(&next);
                    pending.push(next);
                } else {
                    neighbours.insert(next);
                }
            }
        }
        let cylinders: Vec<_> = neighbours
            .into_iter()
            .filter_map(|face| {
                let FaceSurface::Cylinder { origin, axis, radius } = solidcraft_kernel::face_surface(&b.body, face)? else { return None };
                Some((face, origin, axis.vec(), radius))
            })
            .collect();
        if let Some(mut bore) = by_feature.get(&id).into_iter().flatten().find_map(|t| threaded_bore(&b.body, &cylinders, t, &mut found.seats)) {
            bore.thread.extend(flank);
            bore.thread.sort_unstable();
            found.bores.push(bore);
            if found.bores.len() > MAX_BORES {
                break;
            }
        }
    }
    found
}

/// The wide end of the trimmed cone, queried through the kernel API.
/// On a rod the outer boundary is a space curve, so a circular edge can be
/// the inner thread root well inside the seat.
fn cone_end(body: &Body, face: usize, out: Vec3) -> Option<Vec3> {
    let (cone, _) = solidcraft_kernel::cone_face(body, face)?;
    let axis = cone.axis.vec();
    let dist = if cosine(axis, out) > 0.0 { cone.end } else { cone.start };
    Some(cone.axis_point + axis * dist)
}

/// The smaller cylinders beside the flank carry the crests. Their circular rim arcs give
/// the ends of the whole bore, including any unthreaded length. The usual coaxial grouping
/// joins the two flanks and any plain stretch the round-hole reader also found.
fn threaded_bore(body: &Body, neighbours: &[(usize, Vec3, Vec3, f64)], t: &ThreadInfo, seats: &mut HashMap<usize, ThreadSeat>) -> Option<Bore> {
    let axis = t.axis.vec();
    let cylinders: Vec<_> = neighbours
        .iter()
        .filter_map(|&(face, origin, dir, radius)| {
            (cosine(axis, dir).abs() >= PARALLEL && off_line(t.axis_point, axis, origin) <= COAXIAL_MM).then_some((face, radius))
        })
        .collect();
    let &(crest, radius) = cylinders.iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
    let coaxial_rim = |edge| {
        let circle = solidcraft_kernel::edge_circle(body, edge)?;
        (cosine(axis, circle.axis.vec()).abs() >= PARALLEL && off_line(t.axis_point, axis, circle.center) <= COAXIAL_MM).then_some((
            along(t.axis_point, axis, circle.center),
            circle.center,
            edge,
        ))
    };
    let mut rims = cylinders
        .iter()
        .filter(|(_, r)| (*r - radius).abs() <= body.tolerance())
        .flat_map(|(face, _)| solidcraft_kernel::face_edge_indices(body, *face))
        .filter_map(coaxial_rim);
    let first = rims.next()?;
    let (mut low, mut high) = (first, first);
    for rim in rims {
        if rim.0 < low.0 {
            low = rim;
        }
        if rim.0 > high.0 {
            high = rim;
        }
    }
    if high.0 <= low.0 || high.0 <= t.start || low.0 >= t.end {
        return None;
    }
    let mut thread: Vec<usize> = cylinders.iter().map(|(face, _)| *face).collect();
    // Like a plain bore, run through a countersink to its wide rim. The groove
    // can split the cone across its seam and leave just arcs of the shared
    // crest circle. Follow only connected faces opening out from that circle.
    for (end, out) in [(&mut low, -axis), (&mut high, axis)] {
        let (_, center, edge) = *end;
        let mut outer_face = None;
        let mut pending = body.topology().edge_faces(edge);
        let mut seen = BTreeSet::new();
        while let Some(face) = pending.pop() {
            if !seen.insert(face) {
                continue;
            }
            let Some(FaceSurface::Cone { apex, axis: dir, half_angle }) = solidcraft_kernel::face_surface(body, face) else { continue };
            if cosine(dir.vec(), out) < PARALLEL
                || off_line(center, out, apex) > COAXIAL_MM
                || (solidcraft_kernel::cone_radius(along(apex, out, center), half_angle) - radius).abs() > COAXIAL_MM
            {
                continue;
            }
            thread.push(face);
            pending.extend(solidcraft_kernel::face_neighbours(body, face));
            if let Some(outer) = cone_end(body, face, out)
                && along(end.1, out, outer) > 0.0
            {
                end.0 = along(t.axis_point, axis, outer);
                end.1 = outer;
                outer_face = Some(face);
            }
        }
        if let Some(face) = outer_face {
            seats.insert(face, ThreadSeat { entry: end.1, radius });
        }
    }
    // Use the round-hole reader's entry convention even when the thread runs the other way.
    let into = -Vec3::from(affine::canonical_axis_direction(arr(axis)));
    let at = if cosine(into, axis) < 0.0 { high.1 } else { low.1 };
    Some(Bore { at, axis: into, d: radius * 2.0, depth: high.0 - low.0, crest: Some(crest), thread })
}

/// The cell of bore `b`'s line in the plane square to axis `k`, where it crosses: lines that
/// share an axis land in one cell or a neighbour of it.
fn cell(b: &Bore, k: usize) -> (usize, i64, i64) {
    let (i, j) = ((k + 1) % 3, (k + 2) % 3);
    let scale = component(b.at, k) / component(b.axis, k);
    let foot = |m: usize| component(b.at, m) - component(b.axis, m) * scale;
    (k, (foot(i) / CELL_MM).floor() as i64, (foot(j) / CELL_MM).floor() as i64)
}

/// The run of bore `b` along `a`'s axis, from `a`'s entry, low to high.
fn run_on(a: &Bore, b: &Bore) -> [f64; 2] {
    let start = along(a.at, a.axis, b.at);
    if cosine(a.axis, b.axis) >= 0.0 { [start, start + b.depth] } else { [start - b.depth, start] }
}

/// Whether two bores share an axis and meet end to end (or overlap): a counterbore and its hole.
fn joined(a: &Bore, b: &Bore) -> bool {
    if cosine(a.axis, b.axis).abs() < PARALLEL || off_line(a.at, a.axis, b.at) > COAXIAL_MM {
        return false;
    }
    let [lo, hi] = run_on(a, b);
    lo <= a.depth + COAXIAL_MM && hi >= -COAXIAL_MM
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&up) = parent.get(i) {
        if up == i {
            break;
        }
        let grand = parent.get(up).copied().unwrap_or(up);
        if let Some(slot) = parent.get_mut(i) {
            *slot = grand;
        }
        i = grand;
    }
    i
}

/// The bores that make one hole each: those on one axis that meet end to end, by index.
fn coaxial_groups(bores: &[Bore]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..bores.len()).collect();
    let mut cells: HashMap<(usize, i64, i64), Vec<usize>> = HashMap::new();
    for (i, b) in bores.iter().enumerate() {
        let k = (0..3).max_by(|x, y| component(b.axis, *x).abs().total_cmp(&component(b.axis, *y).abs())).unwrap_or(2);
        cells.entry(cell(b, k)).or_default().push(i);
    }
    for (i, a) in bores.iter().enumerate() {
        // Every axis the line could have been bucketed by (a tilt near 45° may have gone either way).
        for k in (0..3).filter(|k| component(a.axis, *k).abs() > 0.05) {
            let (_, ci, cj) = cell(a, k);
            for (di, dj) in (-1..=1).flat_map(|di| (-1..=1).map(move |dj| (di, dj))) {
                for &j in cells.get(&(k, ci + di, cj + dj)).into_iter().flatten() {
                    let Some(b) = bores.get(j).filter(|_| j > i) else { continue };
                    if joined(a, b) {
                        let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                        if let Some(slot) = parent.get_mut(rj.max(ri)) {
                            *slot = ri.min(rj);
                        }
                    }
                }
            }
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut of_root: HashMap<usize, usize> = HashMap::new();
    for i in 0..bores.len() {
        let root = find(&mut parent, i);
        match of_root.get(&root).and_then(|g| groups.get_mut(*g)) {
            Some(members) => members.push(i),
            None => {
                of_root.insert(root, groups.len());
                groups.push(vec![i]);
            }
        }
    }
    groups
}

/// A bore's run along the hole's axis.
struct Segment {
    lo: f64,
    hi: f64,
    d: f64,
    bore: usize,
}

/// The bores of one hole laid along its axis from the first one's entry: their runs, the
/// narrowest, and the hole's two ends with the wall's radius at each.
struct Run<'a> {
    first: &'a Bore,
    narrowest: &'a Bore,
    crest: Option<usize>,
    segments: Vec<Segment>,
    lo: f64,
    hi: f64,
    r_lo: f64,
    r_hi: f64,
}

impl<'a> Run<'a> {
    /// The run of the bores `members`; `None` for no bore.
    fn of(bores: &'a [Bore], members: &[usize]) -> Option<Self> {
        let first = bores.get(*members.first()?)?;
        let segments: Vec<Segment> = members
            .iter()
            .filter_map(|&m| {
                let bore = bores.get(m)?;
                let [lo, hi] = run_on(first, bore);
                Some(Segment { lo, hi, d: bore.d, bore: m })
            })
            .collect();
        let lo = segments.iter().map(|s| s.lo).fold(f64::INFINITY, f64::min);
        let hi = segments.iter().map(|s| s.hi).fold(f64::NEG_INFINITY, f64::max);
        let narrowest = bores.get(segments.iter().min_by(|a, c| a.d.total_cmp(&c.d))?.bore)?;
        // A plain remnant of the same wall can differ by roundoff. Keep the thread and its face.
        let crest = members.iter().filter_map(|&i| bores.get(i)).filter(|b| (b.d - narrowest.d).abs() <= ON_FACE_MM).find_map(|b| b.crest);
        let radius_at = |end: f64, low_end: bool| {
            segments.iter().filter(|s| ((if low_end { s.lo } else { s.hi }) - end).abs() <= COAXIAL_MM).map(|s| s.d * 0.5).fold(0.0, f64::max)
        };
        let (r_lo, r_hi) = (radius_at(lo, true), radius_at(hi, false));
        Some(Run { first, narrowest, crest, segments, lo, hi, r_lo, r_hi })
    }

    /// The low and the high end: where each is, the way out of the material there and the
    /// wall's radius at it.
    fn ends(&self) -> [(Vec3, Vec3, f64); 2] {
        let (at, axis) = (self.first.at, self.first.axis);
        [(at + axis * self.lo, -axis, self.r_lo), (at + axis * self.hi, axis, self.r_hi)]
    }
}

/// A run with at least one open end. A modeled thread already names the bore wall by
/// its crest. The other walls are found together after both ends are classified.
struct OpenRun<'a> {
    run: &'a Run<'a>,
    closed_lo: bool,
    through: bool,
    wall: Option<usize>,
}

/// Probe each narrowest bore halfway down its wall, sharing the kernel's copy of the
/// body across probes (#28862). A failed batch still lets each probe answer on its own.
fn find_bore_faces(body: &Body, open: &mut [OpenRun]) {
    let probes: Vec<_> = open
        .iter()
        .filter(|hole| hole.wall.is_none())
        .map(|hole| {
            let bore = hole.run.narrowest;
            bore.at + bore.axis * (bore.depth * 0.5) + bore.axis.any_perp() * (bore.d * 0.5)
        })
        .collect();
    let faces = bore_faces(body, &probes);
    for (hole, face) in open.iter_mut().filter(|hole| hole.wall.is_none()).zip(faces) {
        hole.wall = face;
    }
}

fn bore_faces(body: &Body, probes: &[Vec3]) -> Vec<Option<usize>> {
    let singles = || {
        probes
            .iter()
            .map(|&p| {
                #[cfg(test)]
                tests::wall_call();
                body.face_at(p, ON_FACE_MM)
            })
            .collect()
    };
    #[cfg(test)]
    if tests::ONE_BY_ONE.get() {
        return singles();
    }
    if probes.len() > 1
        && let Some(faces) = body.try_faces_at(probes, ON_FACE_MM)
    {
        #[cfg(test)]
        tests::wall_call();
        return faces;
    }
    singles()
}

/// A cylindrical step of a hole: its run as depths from the entry, and its diameter.
struct Step {
    from: f64,
    to: f64,
    d: f64,
}

/// A conical step of a hole: the depths of its wide and narrow rims from the entry (the narrow
/// one is nearer the entry when the cone opens towards the far end), their diameters and the
/// included angle in degrees.
struct Taper {
    wide_at: f64,
    narrow_at: f64,
    wide: f64,
    narrow: f64,
    angle: f64,
}

/// Every step of a hole along its axis.
struct Profile {
    steps: Vec<Step>,
    tapers: Vec<Taper>,
}

/// Whether two diameters are the same step: neither is wider by [`WIDER`].
fn same_width(a: f64, b: f64) -> bool {
    (a - b).abs() <= a.min(b) * WIDER + 1e-6
}

impl Profile {
    /// The profile of a hole entered at `entry` going `into` the material, from its walls' runs
    /// `[from, to, diameter]`. Pieces of one wall join. The kernel runs a wall on through a cone
    /// that opens out of its end, so each step's ends are looked at for one and the cone's
    /// length is taken off the step.
    fn of(b: &ModelBody, faces: &BodyFaces, entry: Vec3, into: Vec3, mut runs: Vec<[f64; 3]>) -> Self {
        runs.sort_by(|a, c| a[0].total_cmp(&c[0]).then(a[2].total_cmp(&c[2])).then(a[1].total_cmp(&c[1])));
        let mut steps: Vec<Step> = Vec::new();
        for [from, to, d] in runs {
            match steps.iter_mut().find(|s| (s.d - d).abs() <= SAME_WALL_MM && from <= s.to + COAXIAL_MM && to >= s.from - COAXIAL_MM) {
                Some(s) => {
                    s.to = s.to.max(to);
                    s.d = s.d.min(d);
                }
                None => steps.push(Step { from, to, d }),
            }
        }
        let mut tapers: Vec<Taper> = Vec::new();
        for s in &mut steps {
            let [from, to] = [(s.from, into, 1.0), (s.to, -into, -1.0)].map(|(end, way, sign)| {
                let Some((wide, angle)) = countersink_at(b, faces, entry + into * end, way, s.d * 0.5, true) else { return end };
                let narrow_at = end + sign * (wide - s.d) * 0.5 / (angle.to_radians() * 0.5).det_tan();
                if !tapers.iter().any(|t| (t.wide_at - end).abs() <= COAXIAL_MM && (t.narrow_at - narrow_at).abs() <= COAXIAL_MM) {
                    tapers.push(Taper { wide_at: end, narrow_at, wide, narrow: s.d, angle });
                }
                narrow_at
            });
            (s.from, s.to) = (from, to);
        }
        steps.retain(|s| s.to - s.from > COAXIAL_MM);
        Profile { steps, tapers }
    }

    /// Whether the diameter, counterbore and countersink say all there is of this profile.
    fn described(&self, diameter: f64, counterbore: Option<&Counterbore>, countersink: Option<&Countersink>) -> bool {
        let walls = match self.steps.as_slice() {
            [] => true,
            [only] => same_width(only.d, diameter),
            [head, tail] => {
                counterbore
                    .is_some_and(|c| head.from.abs() <= COAXIAL_MM && (head.to - c.depth).abs() <= COAXIAL_MM && same_width(head.d, c.diameter))
                    && same_width(tail.d, diameter)
            }
            _ => false,
        };
        let cones = match self.tapers.as_slice() {
            [] => true,
            [only] => countersink.is_some_and(|c| (only.wide - c.diameter).abs() <= COAXIAL_MM && (only.angle - c.angle_deg).abs() <= 1e-3),
            _ => false,
        };
        walls && cones
    }

    /// The steps as the reply lists them, from the entry on.
    fn stages(&self) -> Vec<HoleStage> {
        let cylinders = self.steps.iter().map(|s| HoleStage {
            kind: "cylinder".into(),
            from: round(s.from),
            to: round(s.to),
            diameter: round(s.d),
            end_diameter: None,
            angle_deg: None,
        });
        let cones = self.tapers.iter().map(|t| {
            let (wide, narrow) = ((t.wide_at, t.wide), (t.narrow_at, t.narrow));
            let (start, end) = if t.wide_at <= t.narrow_at { (wide, narrow) } else { (narrow, wide) };
            HoleStage {
                kind: "cone".into(),
                from: round(start.0),
                to: round(end.0),
                diameter: round(start.1),
                end_diameter: Some(round(end.1)),
                angle_deg: Some(round(t.angle)),
            }
        });
        let mut out: Vec<HoleStage> = cylinders.chain(cones).collect();
        out.sort_by(|a, c| a.from.total_cmp(&c.from).then(a.to.total_cmp(&c.to)));
        out
    }

    /// What two holes' profiles are compared by: every step, to a micrometre.
    fn key(&self) -> Vec<[i64; 5]> {
        let cylinders = self.steps.iter().map(|s| [0, micrometres(s.from), micrometres(s.to), micrometres(s.d), 0]);
        let cones = self.tapers.iter().map(|t| [1, micrometres(t.wide_at), micrometres(t.narrow_at), micrometres(t.wide), micrometres(t.angle)]);
        let mut out: Vec<[i64; 5]> = cylinders.chain(cones).collect();
        out.sort_unstable();
        out
    }
}

/// The hole an open run of bores makes.
fn one_hole(
    doc: &Document,
    b: &ModelBody,
    faces: &BodyFaces,
    hole: OpenRun,
    threads: &[(&ThreadInfo, bool)],
    tolerance: f64,
    sources: &mut Sources<'_>,
) -> Found {
    let OpenRun { run: laid, closed_lo, through, wall } = hole;
    let Run { first, narrowest, ref segments, lo, hi, r_lo, r_hi, .. } = *laid;
    let axis = first.axis;
    let dmin = narrowest.d;
    let [(end_lo, _, _), (end_hi, _, _)] = laid.ends();
    // The way in: the open end of a blind hole; of a through one, the end with the counterbore or
    // countersink; with one at both ends or neither, the end a Hole feature drilled it from, and
    // the first end of a hole made another way.
    let dressed = |end: Vec3, into: Vec3, r: f64| r * 2.0 > dmin * (1.0 + WIDER) + 1e-6 || countersink_at(b, faces, end, into, r, false).is_some();
    let from_hi = if through {
        let [lo, hi] = [dressed(end_lo, axis, r_lo), dressed(end_hi, -axis, r_hi)];
        if lo == hi {
            wall.zip(sources.starts).and_then(|(face, starts)| starts.into_material(b, face)).is_some_and(|w| cosine(axis, w) < 0.0)
        } else {
            hi
        }
    } else {
        closed_lo
    };
    let (entry, into, entry_r) = if from_hi { (end_hi, -axis, r_hi) } else { (end_lo, axis, r_lo) };
    let run = |s: &Segment| if from_hi { [hi - s.hi, hi - s.lo] } else { [s.lo - lo, s.hi - lo] };
    let wider = |s: &&Segment| s.d > dmin * (1.0 + WIDER) + 1e-6;
    let bored = segments.iter().filter(wider).filter(|s| run(s)[0].abs() <= COAXIAL_MM).max_by(|a, c| a.d.total_cmp(&c.d));
    let counterbore = bored.map(|s| Counterbore { diameter: round(s.d), depth: round(run(s)[1]) });
    // A countersink with head clearance opens out of the floor of its pocket, which reads as a
    // counterbore as wide as the countersink's rim: it is looked for at the floors of the wider
    // parts of the hole too, the nearest the entry first, starting right at that floor.
    let mut floors: Vec<f64> = segments.iter().filter(wider).map(|s| run(s)[1]).collect();
    floors.sort_by(f64::total_cmp);
    let countersink = countersink_at(b, faces, entry, into, entry_r, false)
        .or_else(|| floors.iter().find_map(|&floor| countersink_at(b, faces, entry + into * floor, into, dmin * 0.5, true)))
        .map(|(diameter, angle)| Countersink { diameter: round(diameter), angle_deg: round(angle) });
    // The face the hole starts on reaches out to the widest part at the entry.
    let widest = [entry_r, countersink.as_ref().map_or(0.0, |c| c.diameter * 0.5), counterbore.as_ref().map_or(0.0, |c| c.diameter * 0.5)]
        .into_iter()
        .fold(0.0, f64::max);
    let deviation = host_deviation(b, faces, &sources.floors, entry, into, widest);
    let profile = Profile::of(
        b,
        faces,
        entry,
        into,
        segments
            .iter()
            .map(|s| {
                let [from, to] = run(s);
                [from, to, s.d]
            })
            .collect(),
    );
    let stages = if profile.described(dmin, counterbore.as_ref(), countersink.as_ref()) { Vec::new() } else { profile.stages() };
    let source = wall.and_then(|face| source_of(doc, b, face, sources));
    // The standard is named only while the wall is the one its feature drilled, or a modelled
    // thread's bare bore: one resized later (a Scale) is a plain hole of its size (#36051).
    let as_drilled = source.as_ref().is_some_and(|(_, _, (_, _, drilled))| drilled.is_some_and(|h| h.is_bore(dmin)));
    let (clearance, allowance) = match source.as_ref().map(|(_, _, standard)| standard.clone()) {
        Some((bolt, allowance, _)) if as_drilled => (bolt, allowance),
        _ => (None, None),
    };
    let (source_feature, thread) = match source.map(|(f, t, _)| (f, t.filter(|_| as_drilled))) {
        // A copy a body mirror made keeps the hole's face names, so it traces to the Hole
        // feature, but its thread turns the other way: the hand is the evaluated thread's, the
        // one of the feature's own size on the hole's axis (not a thread on a wider step of it).
        Some((f, Some(mut t))) => {
            let size = solidcraft_doc::read_thread(&t.designation).ok().map(|s| (s.major_diameter, s.pitch));
            if let Some(r) = size.and_then(|size| thread_from_state(threads, entry, into, hi - lo, dmin, Some(size))) {
                t.hand = r.hand;
            }
            (Some(f), Some(t))
        }
        Some((f, None)) => (Some(f), thread_from_state(threads, entry, into, hi - lo, dmin, None)),
        None => (None, thread_from_state(threads, entry, into, hi - lo, dmin, None)),
    };
    let thread_depth = thread.as_ref().and_then(|t| {
        let size = solidcraft_doc::read_thread(&t.designation).ok().map(|s| (s.major_diameter, s.pitch));
        // The record outlives a later cut into its wall: only what is left of the narrowest
        // wall counts.
        let walls: Vec<[f64; 2]> = profile.steps.iter().filter(|s| same_width(s.d, dmin)).map(|s| [s.from, s.to]).collect();
        threaded_depth(threads, &walls, entry, into, hi - lo, dmin, size).map(round)
    });
    let hole = Hole {
        body: b.name.clone(),
        center: round3(entry),
        axis: round3(into),
        diameter: round(dmin),
        depth: round(hi - lo),
        through,
        thread,
        thread_depth,
        clearance,
        allowance,
        counterbore,
        countersink,
        stages,
        source_feature,
        normal_deviation_deg: deviation.map(|d| (d * 1e4).round() / 1e4 + 0.0),
        off_normal: deviation.is_some_and(|d| d > tolerance),
    };
    let key = format!(
        "{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}",
        micrometres(hole.diameter),
        micrometres(hole.depth),
        hole.through,
        hole.thread.as_ref().map(|t| (&t.designation, &t.hand, &t.class)),
        hole.thread_depth.map(micrometres),
        hole.counterbore.as_ref().map(|c| (micrometres(c.diameter), micrometres(c.depth))),
        hole.countersink.as_ref().map(|c| (micrometres(c.diameter), micrometres(c.angle_deg))),
        profile.key(),
    );
    Found { hole, key }
}

/// Whether the end of a hole at `end` (`out` the way out of the material, `radius` the wall's
/// there) is closed: a drill point (a cone on the axis that narrows away from the end and is as
/// wide as the wall at it), or material just past the end, on the axis (a flat floor) or near
/// the wall (a rounded or chamfered floor, which meets the wall's end tangentially). Only a few
/// per cent of a radius past the end is looked at, so another wall in line beyond a gap (a
/// fin, a clevis) never closes a hole; an open end costs two classifications.
fn closed(classes: &EndClasses, faces: &BodyFaces, end: Vec3, out: Vec3, radius: f64) -> bool {
    end_probes(faces, end, out, radius).is_none_or(|[past, beside]| classes.inside(past) || classes.inside(beside))
}

/// The two points [`closed`] classifies past a hole's end, on the axis and near the wall; `None`
/// when a drill point closes the end.
fn end_probes(faces: &BodyFaces, end: Vec3, out: Vec3, radius: f64) -> Option<[Vec3; 2]> {
    let drill_point = faces.cones.iter().any(|c| {
        let apex_out = along(end, out, c.apex);
        cosine(c.axis, out).abs() >= PARALLEL
            && off_line(end, out, c.apex) <= COAXIAL_MM
            && apex_out > 0.0
            && (solidcraft_kernel::cone_radius(apex_out, c.half) - radius).abs() <= 0.02 * radius + 1e-6
    });
    if drill_point {
        return None;
    }
    let step = (radius * 0.05).clamp(1e-3, 0.5);
    let past = end + out * step;
    Some([past, past + out.any_perp() * (radius * 0.98)])
}

/// The classes of the points past every end of a body's holes, from one classification of the
/// body for all of them (#28827): a call a point builds the body's classification again each
/// time, which on a large body costs far more than the point. The batch gives each point the
/// class `classify_point` gives it. A point it has no class for (the batch failed, or another
/// kernel holds the body and answers point by point) is classified on its own, as before, so
/// the answers and the errors read as "not inside" stay the same.
struct EndClasses<'a> {
    body: &'a Body,
    known: HashMap<[u64; 3], PointClass>,
}

impl<'a> EndClasses<'a> {
    fn of(body: &'a Body, faces: &BodyFaces, runs: &[Run]) -> Self {
        let mut known = HashMap::new();
        #[cfg(test)]
        if tests::ONE_BY_ONE.get() {
            return EndClasses { body, known };
        }
        let probes: Vec<Vec3> = runs.iter().flat_map(Run::ends).filter_map(|(end, out, r)| end_probes(faces, end, out, r)).flatten().collect();
        // `classify_point` asks the kernel holding a body first; the batch does not.
        if body.held_body().is_none() && !probes.is_empty() {
            #[cfg(test)]
            tests::batched(&probes);
            if let Ok(classes) = body.classify_points(&probes) {
                known.extend(probes.iter().map(|&p| point_key(p)).zip(classes));
            }
        }
        EndClasses { body, known }
    }

    /// Whether `p` lies in the body's material.
    fn inside(&self, p: Vec3) -> bool {
        let class = match self.known.get(&point_key(p)) {
            Some(&class) => Ok(class),
            None => {
                #[cfg(test)]
                tests::one_point();
                self.body.classify_point(p)
            }
        };
        matches!(class, Ok(PointClass::Inside))
    }
}

/// A point by its coordinates' bits: the probes are computed again the same way to be looked up.
fn point_key(p: Vec3) -> [u64; 3] {
    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
}

/// The countersink or chamfer a hole entered at `entry` (going `into` the material, `radius` the
/// wall's) opens out of, as its diameter at the entry and its included angle in degrees. It is a
/// cone on the hole's axis whose apex lies in the material and which is wider than the wall at the
/// entry. A seat traced from a thread crest is already confirmed at its wide end: probing
/// it could hit the groove instead. Other faces are confirmed by a point halfway down, and with
/// `from_rim` by one just below its rim too: the cone starts at `entry`, not deeper down past
/// another step of the hole that its surface, carried on, would also reach.
fn countersink_at(b: &ModelBody, faces: &BodyFaces, entry: Vec3, into: Vec3, radius: f64, from_rim: bool) -> Option<(f64, f64)> {
    for c in &faces.cones {
        if cosine(c.axis, into).abs() < PARALLEL || off_line(entry, into, c.apex) > COAXIAL_MM {
            continue;
        }
        let apex_in = along(entry, into, c.apex);
        let slope = c.half.det_tan();
        if apex_in <= 0.0 || !(slope > 1e-6) {
            continue;
        }
        let wide = solidcraft_kernel::cone_radius(apex_in, c.half);
        if wide <= radius * (1.0 + WIDER) {
            continue;
        }
        if let Some(seat) = faces.thread_seats.get(&c.face)
            && (seat.radius - radius).abs() <= COAXIAL_MM
            && along(entry, into, seat.entry).abs() <= COAXIAL_MM
            && cosine(c.axis, into) < 0.0
        {
            return Some((wide * 2.0, c.half.to_degrees() * 2.0));
        }
        let length = (wide - radius) / slope;
        let on_cone = |t: f64| {
            let probe = entry + into * (length * t) + into.any_perp() * (wide - (wide - radius) * t);
            b.body.face_and_dist_at(probe, ON_FACE_MM).is_some_and(|(_, face)| face == c.face)
        };
        if on_cone(0.5) && (!from_rim || on_cone(0.02)) {
            return Some((wide * 2.0, c.half.to_degrees() * 2.0));
        }
    }
    None
}

/// The angle in degrees between a hole entered at `entry` going `into` the material and the
/// inward normal of the plane face it starts on: among the plane faces that face the hole and
/// lie within its radius of the entry, the nearest. `None` when there is none (a curved face).
/// The floor of the hole's own counterbore is not that face (#44744) but the plane face the
/// counterbore's wall opens into, where there is one: of several, one square to the hole (a
/// chamfer or a rib beside it is only cut into), else the nearest.
fn host_deviation(b: &ModelBody, faces: &BodyFaces, floors: &OnceCell<Floors>, entry: Vec3, into: Vec3, radius: f64) -> Option<f64> {
    let reach = radius * 1.001 + 1e-6;
    let exact = |p: &PlaneFace| {
        if let Some(&d) = faces.measured.get(&(p.face, point_key(entry))) {
            return d;
        }
        #[cfg(test)]
        EXACT_CALLS.with(|n| n.set(n.get() + 1));
        solidcraft_kernel::point_closest(entry, &b.body, Members::Faces(&[p.face])).ok().flatten().map_or(f64::INFINITY, |d| d.distance)
    };
    // A face whose box lies further than `reach * 2` from the entry is further than that itself,
    // so the filter after the exact distance would drop it: it is not measured (#28826).
    let near = |p: &&PlaneFace| {
        let boxes = faces.boxes.get_or_init(|| b.body.face_boxes());
        boxes.as_ref().and_then(|v| v.get(p.face)).is_none_or(|x| !beyond(x, entry, reach * 2.0))
    };
    // The face must be the hole's own: its plane within the radius, and the face itself (trimmed)
    // not far from the entry, so a plane that merely passes by does not count.
    let (mut face, _) = faces
        .planes
        .iter()
        .filter(|p| cosine(into, p.normal) < -1e-9 && along(p.point, p.normal, entry).abs() <= reach)
        .filter(near)
        .map(|p| (p, exact(p)))
        .filter(|(_, d)| *d <= reach * 2.0)
        .min_by(|(_, a), (_, c)| a.total_cmp(c))?;
    // Out of the counterbore, floor by floor where it has several.
    let floor = face;
    for _ in 0..MAX_FLOORS {
        if cosine(into, face.normal) > -PARALLEL {
            break;
        }
        let around = floors.get_or_init(|| Floors::of(&b.body, faces)).around(face, entry, into);
        let around: Vec<&PlaneFace> = around.iter().filter_map(|f| faces.plane(*f)).filter(|p| cosine(into, p.normal) < -1e-9).collect();
        let square = around.iter().find(|p| cosine(into, p.normal) <= -PARALLEL);
        face = match (square, around.as_slice()) {
            (Some(square), _) => *square,
            (None, []) => break,
            (None, [one]) => *one,
            (None, several) => several.iter().map(|p| (*p, exact(p))).min_by(|(_, a), (_, c)| a.total_cmp(c))?.0,
        };
    }
    // A face square to the hole out there, as the floor is, changes nothing: the floor's answer stays, to the bit.
    if cosine(into, face.normal) <= -PARALLEL {
        face = floor;
    }
    let inward = -face.normal;
    Some(solidcraft_kernel::angle_between_deg(arr(into), arr(inward)))
}

/// A round wall that stands on a plane face, on the side the face looks to.
struct StandingWall {
    /// A point of its axis, which is square to the face.
    origin: Vec3,
    radius: f64,
    /// How far it goes round on the face, in degrees.
    turn: f64,
    /// The other plane faces that share an edge with it.
    around: Vec<usize>,
}

/// The plane faces of a body with round walls standing on them, as a counterbore's stands on its
/// floor. The wall of a boss doesn't stand on the boss's top, nor a bore's on the face it opens in.
#[derive(Default)]
struct Floors(HashMap<usize, Vec<StandingWall>>);

impl Floors {
    fn of(body: &Body, faces: &BodyFaces) -> Self {
        let edges = body.edge_faces_and_points();
        // Each cylinder face's origin, axis, radius and edges.
        let mut walls: BTreeMap<usize, (Vec3, Vec3, f64, Vec<usize>)> = BTreeMap::new();
        let mut other: BTreeSet<usize> = BTreeSet::new();
        for (e, (sides, _)) in edges.iter().enumerate() {
            for face in sides.iter().map(|f| *f as usize) {
                if let Some((_, _, _, own)) = walls.get_mut(&face) {
                    own.push(e);
                } else if faces.plane(face).is_none() && !other.contains(&face) {
                    match solidcraft_kernel::face_surface(body, face) {
                        Some(FaceSurface::Cylinder { origin, axis, radius }) => {
                            walls.insert(face, (origin, axis.vec(), radius, vec![e]));
                        }
                        _ => {
                            other.insert(face);
                        }
                    }
                }
            }
        }
        let mut out = Floors::default();
        for (origin, axis, radius, own) in walls.values() {
            let points = || own.iter().filter_map(|e| edges.get(*e)).flat_map(|(_, points)| points);
            let planes: BTreeSet<usize> = own
                .iter()
                .filter_map(|e| edges.get(*e))
                .flat_map(|(sides, _)| sides)
                .map(|f| *f as usize)
                .filter(|f| faces.plane(*f).is_some())
                .collect();
            for floor in planes.iter().filter_map(|f| faces.plane(*f)).filter(|p| cosine(*axis, p.normal).abs() >= PARALLEL) {
                let above = points().map(|p| along(floor.point, floor.normal, *p));
                let [low, high] = above.fold([0.0_f64; 2], |[low, high], h| [low.min(h), high.max(h)]);
                if low >= -ON_FACE_MM && high > ON_FACE_MM {
                    let around = planes.iter().copied().filter(|f| *f != floor.face).collect();
                    let foot = own.iter().filter_map(|e| edges.get(*e)).filter(|(sides, _)| sides.iter().any(|f| *f as usize == floor.face));
                    let turn = foot.map(|(_, points)| turn_about(*origin, *axis, points)).sum();
                    out.0.entry(floor.face).or_default().push(StandingWall { origin: *origin, radius: *radius, turn, around });
                }
            }
        }
        out
    }

    /// The plane faces that the wall standing on `floor` around the hole entered at `entry` going
    /// `into` the material shares an edge with. It may be in pieces, and goes more than half way
    /// round, as a counterbore's does in a slanted face too: a slot's round end does not.
    fn around(&self, floor: &PlaneFace, entry: Vec3, into: Vec3) -> BTreeSet<usize> {
        let walls: Vec<&StandingWall> =
            self.0.get(&floor.face).into_iter().flatten().filter(|w| off_line(entry, into, w.origin) <= COAXIAL_MM).collect();
        let turn = |r: f64| walls.iter().filter(|w| (w.radius - r).abs() <= COAXIAL_MM).map(|w| w.turn).sum::<f64>();
        walls.iter().filter(|w| turn(w.radius) > HALF_TURN_DEG).flat_map(|w| w.around.iter().copied()).collect()
    }
}

/// How many degrees the points of an arc go round the axis through `origin` along the unit `axis`.
fn turn_about(origin: Vec3, axis: Vec3, points: &[Vec3]) -> f64 {
    let arm = |p: Vec3| arr(p - (origin + axis * along(origin, axis, p)));
    points.windows(2).map(|w| if let [p, q] = w { solidcraft_kernel::angle_between_deg(arm(*p), arm(*q)) } else { 0.0 }).sum()
}

// The exact distances `host_deviation` asks the kernel for, to prove its cost in tests.
#[cfg(test)]
thread_local!(static EXACT_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });

/// Whether `p` lies surely further than `r` from the box `x`: never for an empty box, or a box
/// or point that is not finite.
fn beyond(x: &Aabb3, p: Vec3, r: f64) -> bool {
    !x.is_empty() && x.min.is_finite() && x.max.is_finite() && p.is_finite() && x.distance_to(p) > r
}

/// What [`source_of`] reads once for a body's holes, when the first needs it: the body's face
/// names, the design's parameter values a thread given as a parameter comes to, and where the
/// design's Hole features started their bores.
#[derive(Default)]
struct Sources<'a> {
    starts: Option<&'a BoreStarts<'a>>,
    names: Option<Arc<Vec<String>>>,
    values: Option<BTreeMap<String, solidcraft_doc::expr::Value>>,
    /// For [`host_deviation`]: read at the first plane face square to a hole.
    floors: OnceCell<Floors>,
}

/// What a hole feature keeps of the standard it was made to (#36051): the bolt a clearance hole was
/// made for, the print allowance it is drilled with (mm), and its sizes as drilled, which its walls
/// have while nothing later (a Scale) resized them.
type Standard = (Option<HoleBolt>, Option<f64>, Option<solidcraft_doc::HoleDrilled>);

/// The feature the narrowest bore's wall traces to by its face name, its thread when that is a
/// hole feature that taps it, and the standard a hole feature keeps ([`Standard`]).
fn source_of(doc: &Document, b: &ModelBody, face: usize, sources: &mut Sources<'_>) -> Option<(SourceFeature, Option<HoleThread>, Standard)> {
    let names = sources.names.get_or_insert_with(|| solidcraft_doc::naming::face_names(b));
    let name = FaceName::parse(names.get(face)?).ok()?;
    let id = name.made_by().or_else(|| name.feature())?.0;
    let feature = doc.feature(id)?;
    let thread = match &feature.kind {
        FeatureKind::Hole { thread: Some(source), hand, thread_class, modeled, .. } => {
            // The thread the hole is cut with: a text parameter or expression by the size it comes
            // to now, and left-hand where its designation ends in `LH`, whatever hand is saved.
            let values = sources.values.get_or_insert_with(|| doc.param_values().0);
            let designation = doc.eval_thread_designation(source, values);
            let left = solidcraft_doc::read_thread(&designation).is_ok_and(|t| t.left_hand);
            let hand = match hand {
                _ if left => "left",
                solidcraft_doc::thread_forms::ThreadHand::Right => "right",
                solidcraft_doc::thread_forms::ThreadHand::Left => "left",
                solidcraft_doc::thread_forms::ThreadHand::Both => "both",
            };
            Some(HoleThread { designation, hand: hand.into(), class: thread_class.clone(), modeled: *modeled })
        }
        _ => None,
    };
    let standard = match &feature.kind {
        FeatureKind::Hole { clearance, allowance, .. } => {
            let values = sources.values.get_or_insert_with(|| doc.param_values().0);
            // A tapped hole is the thread's, and one drilled at a diameter of its own is its own:
            // their record of a bolt is none of their standard.
            let bolt = clearance.as_ref().zip(doc.hole_table_bolt(feature, values)).map(|(c, size)| HoleBolt { size, fit: c.fit.clone() });
            let drilled = doc.hole_drilled_with(feature, values);
            let allowance = allowance.as_ref().and(drilled.as_ref()).map(|h| round(h.diameter - h.nominal));
            (bolt, allowance, drilled)
        }
        _ => (None, None, None),
    };
    Some((SourceFeature { id, name: feature.name.clone() }, thread, standard))
}

/// Fallback thread lookup from the evaluated world state's internal thread records (linked bodies,
/// mirrored/patterned bodies, or separate `solid.thread` features whose bore has no local
/// `FeatureKind::Hole` in the active timeline). With `size` (major diameter and pitch, mm), only a
/// thread of that size.
fn thread_from_state(
    threads: &[(&ThreadInfo, bool)],
    entry: Vec3,
    into: Vec3,
    depth: f64,
    diameter: f64,
    size: Option<(f64, f64)>,
) -> Option<HoleThread> {
    let hole_axis = (arr(entry), arr(into), (0.0, depth));
    let (best, modeled) = threads
        .iter()
        // A wider drill can remove a modeled thread while its record stays in the timeline.
        .filter(|(t, modeled)| !*modeled || diameter < t.major_diameter)
        .filter(|(t, _)| size.is_none_or(|(major, pitch)| (t.major_diameter - major).abs() < 1e-6 && (t.pitch - pitch).abs() < 1e-6))
        .filter_map(|&(t, modeled)| {
            let thread_axis = (t.axis_point.into(), t.axis.vec().into(), (t.start, t.end));
            let overlap = solidcraft_kernel::coaxial_overlap(hole_axis, thread_axis, COAXIAL_MM, 1e-3);
            (overlap > 1e-6).then_some((overlap, t, modeled))
        })
        .max_by(|(a, _, _), (b, _, _)| a.total_cmp(b))
        .map(|(_, t, modeled)| (t, modeled))?;
    let hand = match best.hand {
        solidcraft_doc::thread_forms::ThreadHand::Right => "right",
        solidcraft_doc::thread_forms::ThreadHand::Left => "left",
        solidcraft_doc::thread_forms::ThreadHand::Both => "both",
    };
    Some(HoleThread { designation: best.designation.clone(), hand: hand.into(), class: best.class.clone(), modeled })
}

/// How much of a hole's depth the thread records on its axis cover, in mm: each record's stretch
/// cut to `walls` (the runs of the hole's threadable wall, as depths from the entry), stretches
/// that overlap counted once, so a gap between records or walls is left out.
/// With `size` (major diameter and pitch, mm), only threads of that size. `None` with no record.
fn threaded_depth(
    threads: &[(&ThreadInfo, bool)],
    walls: &[[f64; 2]],
    entry: Vec3,
    into: Vec3,
    depth: f64,
    diameter: f64,
    size: Option<(f64, f64)>,
) -> Option<f64> {
    let hole_axis = (arr(entry), arr(into), (0.0, depth));
    let mut runs: Vec<(f64, f64)> = threads
        .iter()
        // As in `thread_from_state`: a wider drill removes a modelled thread, not its record.
        .filter(|(t, modeled)| !*modeled || diameter < t.major_diameter)
        .filter(|(t, _)| size.is_none_or(|(major, pitch)| (t.major_diameter - major).abs() < 1e-6 && (t.pitch - pitch).abs() < 1e-6))
        .filter_map(|&(t, _)| {
            let thread_axis = (t.axis_point.into(), t.axis.vec().into(), (t.start, t.end));
            if !(solidcraft_kernel::coaxial_overlap(hole_axis, thread_axis, COAXIAL_MM, 1e-3) > 1e-6) {
                return None;
            }
            let from = along(entry, into, t.axis_point);
            let way = cosine(t.axis.vec(), into).signum();
            let (a, c) = (from + way * t.start, from + way * t.end);
            Some((a.min(c), a.max(c)))
        })
        .flat_map(|(a, c)| walls.iter().map(move |&[from, to]| (a.max(from), c.min(to))))
        .filter(|(from, to)| to > from)
        .collect();
    runs.sort_by(|a, c| a.0.total_cmp(&c.0));
    let (mut total, mut reached) = (None, 0.0_f64);
    for (from, to) in runs {
        *total.get_or_insert(0.0) += (to - from.max(reached)).max(0.0);
        reached = reached.max(to);
    }
    total
}

/// The ends of a body's holes classified in one batch answer as the calls a point made before
/// (#28827). Here rather than in `tests/unit/cmd/holes_tests.rs`: they switch and count the
/// private classification path.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::cell::{Cell, RefCell};

    use serde_json::{Value, json};

    use super::*;

    thread_local! {
        /// Classify every point on its own, as before the batch: the reference.
        pub(super) static ONE_BY_ONE: Cell<bool> = const { Cell::new(false) };
        /// The classifications of a body asked of the kernel: one a batch, one a point alone.
        static CALLS: Cell<usize> = const { Cell::new(0) };
        /// Successful batched or individual queries for the source faces of the bores.
        static WALL_CALLS: Cell<usize> = const { Cell::new(0) };
        /// The points of the last batch.
        static BATCH: RefCell<Vec<Vec3>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn wall_call() {
        WALL_CALLS.set(WALL_CALLS.get() + 1);
    }

    pub(super) fn batched(points: &[Vec3]) {
        CALLS.set(CALLS.get() + 1);
        BATCH.replace(points.to_vec());
    }

    pub(super) fn one_point() {
        CALLS.set(CALLS.get() + 1);
    }

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    /// `inspect.holes` on `body`, point by point as before or batched: the reply and the
    /// classifications it asked for.
    fn inspect(s: &mut Session, body: &str, one_by_one: bool) -> (String, usize) {
        ONE_BY_ONE.set(one_by_one);
        CALLS.set(0);
        WALL_CALLS.set(0);
        let r = run(s, "inspect.holes", json!({"body": body}));
        ONE_BY_ONE.set(false);
        (r.to_string(), CALLS.get())
    }

    /// The same reply both ways, and every point of the batch has the class `classify_point`
    /// gives it; the classifications asked before and after.
    fn same_both_ways(s: &mut Session, body: &str) -> (usize, usize) {
        let (old, before) = inspect(s, body, true);
        let walls = WALL_CALLS.get();
        let (new, after) = inspect(s, body, false);
        assert_eq!(old, new);
        assert!(walls > 1, "{walls} single bore probes");
        assert_eq!(WALL_CALLS.get(), 1, "one batch for {walls} bore probes");
        let probes = BATCH.take();
        let st = s.model.state();
        let b = &st.body(body).unwrap().body;
        let one: Vec<_> = probes.iter().map(|&p| b.classify_point(p).unwrap()).collect();
        assert_eq!(b.classify_points(&probes).unwrap(), one, "{probes:?}");
        (before, after)
    }

    /// #28862: the face at a tied edge must be the same face as a single pick. A miss
    /// keeps its place, and one invalid probe must not lose the others' answers.
    #[test]
    fn batched_bore_faces_keep_ties_misses_and_individual_answers() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Box"}));
        let state = s.model.state();
        let body = &state.body("Box").unwrap().body;
        let edge = Vec3::new(0.0, 0.0, 5.0);
        let mut probes = [edge, Vec3::new(5.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0), edge];
        let singles = probes.map(|p| body.face_at(p, ON_FACE_MM));
        assert!(singles[0].is_some() && singles[1].is_none() && singles[2].is_some());
        assert_eq!(body.try_faces_at(&probes, ON_FACE_MM).unwrap(), singles);
        probes[1].x = f64::NAN;
        assert!(body.try_faces_at(&probes, ON_FACE_MM).is_none());
        assert_eq!(bore_faces(body, &probes), singles);
    }

    #[test]
    fn batched_hole_ends_answer_as_one_point_at_a_time() {
        // A plate with eight holes of every kind, sized and placed at random (fixed seed).
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
        let mut seed = 28827_u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) % n) as f64
        };
        for (i, (x, y)) in [15.0, 35.0, 55.0, 75.0].into_iter().flat_map(|x| [(x, 15.0), (x, 45.0)]).enumerate() {
            let (at, d, depth) = (json!([x + next(5) - 2.0, y + next(5) - 2.0, 10]), 3.0 + next(4), 3.0 + next(6));
            let mut p = match i % 5 {
                0 => json!({"diameter": d}),
                1 => json!({"diameter": d, "depth": depth}),
                2 => json!({"diameter": d, "depth": depth, "type": "counterbore", "cb_diameter": d + 4.0, "cb_depth": 2}),
                3 => json!({"diameter": d, "type": "countersink", "cs_diameter": d + 3.0, "cs_angle": "90 deg"}),
                _ => json!({"diameter": d, "depth": depth, "type": "drilled", "tip_angle": "118 deg"}),
            };
            p["position"] = at;
            p["name"] = json!(format!("H{i}"));
            run(&mut s, "solid.hole", p);
        }
        let (before, after) = same_both_ways(&mut s, "Plate");
        assert!(before >= 16 && after == 1, "{before} {after}");

        // A tube with a row of radial blind holes.
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 50, "operation": "new", "body_name": "Tube"}));
        run(&mut s, "solid.hole", json!({"position": [20, 0, 10], "direction": [-1, 0, 0], "diameter": 3, "depth": 5, "name": "Radial"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Radial"], "dir1": [0, 0, 1], "count1": 5, "spacing1": 6}));
        let (before, after) = same_both_ways(&mut s, "Tube");
        assert!(before >= 10 && after == 1, "{before} {after}");
    }

    #[test]
    fn a_grid_of_through_holes_classifies_its_ends_in_one_call() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Grid"}));
        run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "diameter": 4, "name": "Hole"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20, "dir2": [0, 1, 0], "count2": 4, "spacing2": 20}),
        );
        // Both ends of each of the 16 holes are open: two points each, where the batch is one call.
        assert_eq!(same_both_ways(&mut s, "Grid"), (64, 1));
    }
}

// In the source file, not in tests/unit: they call the private `host_deviation` and count its
// exact distances, which only a `cfg(test)` build of the library has.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod backing_face_tests {
    //! #28826: `host_deviation` measures only the plane faces whose box comes within reach of the
    //! entry, against the old scan (kept here) that measured every plane face near it.
    use super::*;
    use serde_json::json;

    /// The old `host_deviation`, which measured every candidate face exactly.
    fn old_host_deviation(b: &ModelBody, faces: &BodyFaces, entry: Vec3, into: Vec3, radius: f64) -> Option<f64> {
        let reach = radius * 1.001 + 1e-6;
        let exact = |p: &PlaneFace| {
            EXACT_CALLS.with(|n| n.set(n.get() + 1));
            solidcraft_kernel::point_closest(entry, &b.body, Members::Faces(&[p.face])).ok().flatten().map_or(f64::INFINITY, |d| d.distance)
        };
        let (face, _) = faces
            .planes
            .iter()
            .filter(|p| cosine(into, p.normal) < -1e-9 && along(p.point, p.normal, entry).abs() <= reach)
            .map(|p| (p, exact(p)))
            .filter(|(_, d)| *d <= reach * 2.0)
            .min_by(|(_, a), (_, c)| a.total_cmp(c))?;
        Some(solidcraft_kernel::angle_between_deg(arr(into), arr(-face.normal)))
    }

    /// The exact distances asked for since the last call.
    fn calls() -> u64 {
        EXACT_CALLS.with(|n| n.replace(0))
    }

    fn session(commands: &[(&str, Value)]) -> Session {
        let mut s = Session::default();
        for (id, p) in commands {
            s.execute(id, p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        }
        s
    }

    /// A plate with an `n` × `n` pattern of Ø4 holes under Ø8 counterbores 2 mm deep: every
    /// counterbore floor on one plane, within reach of every entry.
    fn counterbores(n: usize) -> Session {
        let size = n as f64 * 12.0 + 20.0;
        session(&[
            ("solid.box", json!({"length": size, "width": size, "height": 8, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"})),
            ("solid.hole", json!({"position": [10, 10, 8], "diameter": 4, "type": "counterbore", "cb_diameter": 8, "cb_depth": 2, "name": "Hole"})),
            (
                "solid.pattern.rectangular",
                json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": n, "spacing1": 12, "dir2": [0, 1, 0], "count2": n, "spacing2": 12}),
            ),
        ])
    }

    /// Each hole's entry, way in and widest radius at the entry, as `one_hole` hands them over.
    fn hole_probes(found: &[Found]) -> Vec<(Vec3, Vec3, f64)> {
        let half = |d: Option<f64>| d.map_or(0.0, |d| d * 0.5);
        let widest =
            |h: &Hole| (h.diameter * 0.5).max(half(h.counterbore.as_ref().map(|c| c.diameter))).max(half(h.countersink.as_ref().map(|c| c.diameter)));
        found.iter().map(|f| (Vec3::from(f.hole.center), Vec3::from(f.hole.axis), widest(&f.hole))).collect()
    }

    /// Old and new on every probe of every body, the same answer to the bit; the exact distances
    /// each asked for, in total.
    fn compare(s: &Session, probes: impl Fn(&ModelBody, &[Found]) -> Vec<(Vec3, Vec3, f64)>) -> (u64, u64) {
        let st = s.world_state().unwrap();
        let (mut old, mut new) = (0, 0);
        for b in &st.bodies {
            let found = body_holes(&s.doc, None, b, &[], DEFAULT_ANGLE_TOLERANCE_DEG).unwrap();
            let (faces, floors) = (BodyFaces::of(&b.body), OnceCell::new());
            for (entry, into, r) in probes(b, &found) {
                calls();
                let want = old_host_deviation(b, &faces, entry, into, r);
                old += calls();
                let got = host_deviation(b, &faces, &floors, entry, into, r);
                new += calls();
                assert_eq!(got.map(f64::to_bits), want.map(f64::to_bits), "{} {entry:?} {into:?} {r}", b.name);
            }
        }
        (old, new)
    }

    /// #42840: holes on one face are told ahead by the edge each wall shares with it, so none
    /// is measured one by one, and the answer is the one measuring gives.
    #[test]
    fn holes_on_one_face_are_not_measured_one_by_one() {
        let s = session(&[
            ("solid.box", json!({"length": 80, "width": 20, "height": 30, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"})),
            ("solid.hole", json!({"position": [10, 10, 30], "diameter": 4, "extent": "through_all", "name": "Hole"})),
            ("solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 5, "spacing1": 12})),
        ]);
        calls();
        let st = s.world_state().unwrap();
        let found = body_holes(&s.doc, None, &st.bodies[0], &[], DEFAULT_ANGLE_TOLERANCE_DEG).unwrap();
        assert_eq!((found.len(), calls()), (5, 0));
        for f in &found {
            assert_eq!(f.hole.normal_deviation_deg, Some(0.0), "{:?}", f.hole.center);
        }
    }

    #[test]
    fn a_counterbore_pattern_measures_each_holes_own_faces_not_every_floor() {
        let mut s = counterbores(4);
        let (old, new) = compare(&s, |_, found| hole_probes(found));
        eprintln!("16 counterbores: {old} exact distances before, {new} after");
        // The old scan measured the top face and all 16 floors for each hole: 16 * 17. Now the top
        // face, the hole's own floor and the floors of its neighbours along x and y, 12 mm away:
        // a floor's kernel box is grown by a hundredth of its Ø8 rim's length (0.25 mm), which
        // brings it 7.95 mm from the entry, within reach * 2 = 8.008 mm. The diagonal ones, 11.1
        // mm away, are skipped. 16 * 2 + 48 neighbours (24 pairs along a row or column, both ways).
        assert_eq!((old, new), (16 * 17, 16 * 2 + 48));
        let r = s.execute("inspect.holes", &json!({})).unwrap();
        assert!(r["holes"].as_array().is_some_and(|h| h.len() == 16 && h.iter().all(|h| h["normal_deviation_deg"] == 0.0)), "{r}");
    }

    #[test]
    fn random_and_edge_probes_give_the_old_answer_to_the_bit() {
        let mixed = session(&[
            ("solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"})),
            ("solid.hole", json!({"position": [10, 10, 10], "diameter": 6, "name": "Through"})),
            (
                "solid.hole",
                json!({"position": [30, 20, 10], "diameter": 4, "direction": [0.25881904510252074, 0.0, -0.9659258262890683], "name": "Tilted"}),
            ),
            (
                "solid.hole",
                json!({"position": [48, 20, 10], "diameter": 5, "depth": 10, "type": "countersink", "cs_diameter": 10, "cs_angle": "90 deg"}),
            ),
            ("solid.hole", json!({"position": [15, 30, 10], "diameter": 5, "depth": 8, "type": "counterbore", "cb_diameter": 9, "cb_depth": 4})),
        ]);
        let mut seed = 28_826_u64;
        let mut unit = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut random: Vec<(Vec3, f64, f64, f64)> = Vec::new();
        for _ in 0..24 {
            random.push((Vec3::new(unit(), unit(), unit()), unit(), unit(), unit()));
        }
        let probes = |b: &ModelBody, found: &[Found]| {
            let mut out = hole_probes(found);
            // Each hole entered the other way round.
            out.extend(hole_probes(found).into_iter().map(|(e, i, r)| (e, -i, r)));
            // Random entries in and around the body, into it or any way, of any radius.
            let x = b.body.exact_bounds().unwrap().inflated(2.0);
            for &(t, a, c, r) in &random {
                let entry = x.min + Vec3::new(t.x * (x.max.x - x.min.x), t.y * (x.max.y - x.min.y), t.z * (x.max.z - x.min.z));
                let way = if a < 0.5 { Vec3::new(c - 0.5, 0.5 - a, -4.0) } else { Vec3::new(a - 0.75, c - 0.5, r - 0.5) };
                out.push((entry, way.normalized().unwrap_or(Vec3::new(0.0, 0.0, -1.0)), 0.5 + 9.0 * r));
            }
            // A neighbour face's box exactly at `reach * 2` from the first entry, and either side.
            let first = out.first().copied();
            if let (Some((entry, into, _)), Some(boxes)) = (first, b.body.face_boxes()) {
                for x in boxes.iter().filter(|x| !x.contains(entry)) {
                    let r = (x.distance_to(entry) * 0.5 - 1e-6) / 1.001;
                    out.extend([r * (1.0 - 1e-12), r, r * (1.0 + 1e-12)].map(|r| (entry, into, r)));
                }
            }
            // Numbers that are not finite, no length and no radius.
            let (e, i) = out.first().map_or((Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0)), |p| (p.0, p.1));
            let nan = Vec3::new(f64::NAN, 0.0, 0.0);
            let inf = Vec3::new(f64::INFINITY, 0.0, 0.0);
            out.extend([
                (nan, i, 4.0),
                (inf, i, 4.0),
                (e, nan, 4.0),
                (e, Vec3::ZERO, 4.0),
                (e, i, 0.0),
                (e, i, f64::NAN),
                (e, i, 1e300),
                (e, i, f64::INFINITY),
            ]);
            out
        };
        for s in [counterbores(3), mixed] {
            let (old, new) = compare(&s, probes);
            eprintln!("random and edge probes: {old} exact distances before, {new} after");
            assert!(new <= old, "{old} {new}");
        }
    }
}
