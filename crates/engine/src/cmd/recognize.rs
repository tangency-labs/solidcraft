//! `inspect.recognize` (#3237): the ordinary editable features an imported body's shape already
//! has, read from its exact faces. It offers holes — a plain, drilled, counterbored or
//! countersunk hole becomes a `solid.hole` candidate — and constant-radius fillets: a straight
//! round between two tangent planes becomes a `solid.fillet` candidate with the face it replaces
//! and the exact parameters that rebuild it.
//!
//! The hole reading is `inspect.holes`' own: [`body_holes`] finds the holes, their entries,
//! axes, diameters, depths and recesses. This module adds what a feature needs and `inspect.holes`
//! does not report: the body faces that make each bore (from the kernel's
//! [`hole_bores`](solidcraft_feature_holes::hole_stacks_route::hole_bores), the same reader that
//! gives the bores their walls and cones), the floor's shape (a flat bottom or a drill point's
//! cone), and the parameter expressions `solid.hole` takes. A round is read from the faces: a
//! cylinder tangent to exactly two planes along straight lines, whose sharp edge is where the
//! planes meet. Nothing is meshed and nothing is changed.
//!
//! A candidate is offered only when the shape can be rebuilt by one feature. A modeled thread
//! splits the wall into strips and is left in `skipped`; so is a floor that is neither flat nor a
//! drill point, a round that blends into a curved face (another round, a torus or a corner
//! blend), and a round between parallel planes. The reply says why, so the agent can fall back
//! to `inspect.holes`, a `face.delete`/`solid.thread` edit, or a model change.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value;
use solidcraft_doc::ThreadInfo;
use solidcraft_feature_holes::hole_stacks::Bore;
use solidcraft_feature_holes::hole_stacks_route::hole_bores;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::query::Query as KernelQuery;
use solidcraft_kernel::{Body, FaceSurface, affine, face_edge_indices};

use super::CommandSpec;
use super::holes::{ExactHole, body_holes};
use crate::params::{bad, str_, string_list};
use crate::schema::holes::{DEFAULT_ANGLE_TOLERANCE_DEG, Hole, HoleThread, Unchecked};
use crate::schema::recognize::{
    Candidate, DEFAULT_LIMIT, FeatureSpec, FilletSpec, HoleSpec, MAX_CANDIDATES, MAX_LIMIT, Recognize, RecognizeGroup, RecognizeParams, Skipped,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<RecognizeParams> = TypedContract::new();

/// Most bodies one call looks at, as `inspect.holes`.
const MAX_BODIES: usize = 20_000;
/// Two axes are parallel when their unit vectors' dot is this close to one either way round.
const PARALLEL: f64 = 1.0 - 1e-7;
/// Two bores share an axis when one's point is this near the other's line, in mm.
const COAXIAL_MM: f64 = 1e-3;
/// How near a probe point must lie to a face to be on it, in mm.
const ON_FACE_MM: f64 = 1e-4;
/// Two unit directions count as parallel when the cosine of their angle is this close to ±1.
const ALONG: f64 = 1.0 - 1e-6;
/// Two unit normals count as the same at a smooth edge when their dot is this close to ±1.
const SMOOTH: f64 = 1.0 - 1e-6;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("inspect.recognize", "Recognize Features", crate::checked!("inspect.recognize", recognize))
    .icon("measure")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<Recognize>)
    .params(
        "body?: name (default every solid body); kinds?: [hole, fillet] (default both); \
         limit?: integer (default 1000, at most 10000); offset?: integer (default 0) \
         → candidates: [{id, kind: hole | fillet, body, faces (the final body's faces to replace, named as model.faces names them), \
         spec (the exact solid.hole parameters, or for a fillet radius and the edge reference point; lengths in mm, angles in degrees), \
         hole? (as inspect.holes, for a hole), warnings?}]; groups: [{spec, quantity, candidates: [ids]}]; skipped: [{kind, body, center, \
         diameter, faces, reason}] (holes and rounds read but not offered: a modeled thread, a floor that is neither flat nor a drill \
         point, a round that joins a curved face or parallel planes); unchecked: [{body, reason}] (mesh bodies); total, offset, limit. \
         Reads the exact faces of the final bodies; changes nothing. To apply a candidate: face.delete its faces with heal and grow, then \
         solid.hole with `spec` (targets: [body]) or solid.fillet with `spec.radius` on `spec.edge`",
    )];

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// How far from `origin`, along the unit `dir`, the foot of `p` lies.
fn along(origin: Vec3, dir: Vec3, p: Vec3) -> f64 {
    solidcraft_kernel::affine::distance_along(arr(origin), arr(dir), arr(p))
}

/// The cosine of the angle between unit directions `a` and `b`.
fn cosine(a: Vec3, b: Vec3) -> f64 {
    along(Vec3::ZERO, b, a)
}

/// How far `p` lies from the line through `origin` along the unit `dir`.
fn off_line(origin: Vec3, dir: Vec3, p: Vec3) -> f64 {
    solidcraft_kernel::distance_to_line(arr(origin), arr(dir), arr(p))
}

fn trimmed(x: f64, decimals: usize) -> String {
    let x = if x == 0.0 { 0.0 } else { x };
    let s = match decimals {
        9 => format!("{x:.9}"),
        _ => format!("{x:.6}"),
    };
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.into() }
}

/// A length as an explicit millimetre expression.
fn length(x: f64) -> String {
    format!("{} mm", trimmed(x, 9))
}

/// An angle as an explicit degree expression.
fn angle(x: f64) -> String {
    format!("{} deg", trimmed(x, 6))
}

/// A 64-bit FNV-1a digest of `parts`, stable across runs and platforms.
fn digest(parts: &[u64]) -> String {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for &part in parts {
        for b in part.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn bits(x: f64) -> u64 {
    x.to_bits()
}

fn name_bits(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn hole_digest(body: &str, exact: &ExactHole, hole: &Hole, spec: &HoleSpec) -> String {
    let mut parts = vec![name_bits(body)];
    for v in [exact.entry, exact.axis] {
        parts.extend([bits(v.x), bits(v.y), bits(v.z)]);
    }
    parts.extend([bits(exact.diameter), bits(exact.depth), u64::from(exact.through), u64::from(exact.exit_recess)]);
    for seat in [exact.counterbore, exact.countersink] {
        match seat {
            Some((a, b)) => parts.extend([bits(a), bits(b), 1]),
            None => parts.extend([0, 0, 0]),
        }
    }
    if let Some(t) = &hole.thread {
        parts.extend([name_bits(&t.designation), name_bits(t.class.as_deref().unwrap_or("")), name_bits(&t.hand)]);
    }
    let spec = serde_json::to_string(spec).unwrap_or_default();
    parts.extend([name_bits(&spec), spec.len() as u64]);
    digest(&parts)
}

fn fillet_digest(body: &str, radius: f64, edge: [f64; 3]) -> String {
    let mut parts = vec![name_bits(body), bits(radius)];
    parts.extend(edge.map(bits));
    digest(&parts)
}

fn vec3(v: [f64; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// The floor of a blind hole, as far as one hole feature can rebuild it.
#[derive(Clone, Copy)]
enum Floor {
    /// A flat bottom.
    Flat,
    /// A drill point's cone: its face and its included angle in degrees.
    Tip { face: usize, angle: f64 },
    /// Neither, so no `solid.hole` shape makes it (a rounded or otherwise shaped floor).
    Unknown,
}

/// `body` from either command's params.
pub(super) fn only_body<'a>(cmd: &str, p: &'a Value) -> Result<Option<&'a str>> {
    match p.get("body") {
        None | Some(Value::Null) => Ok(None),
        Some(_) => str_(p, "body").map(Some).ok_or_else(|| bad(cmd, "`body` must be a body name")),
    }
}

/// Which kinds one call recognizes.
#[derive(Clone, Copy)]
pub(super) struct Kinds {
    pub(super) hole: bool,
    pub(super) fillet: bool,
}

/// `kinds` for both commands: `hole` and `fillet` (none given means both).
pub(super) fn check_kinds(cmd: &str, p: &Value) -> Result<Kinds> {
    let list = string_list(cmd, p, "kinds")?;
    let mut kinds = Kinds { hole: false, fillet: false };
    let mut asked = false;
    for raw in &list {
        let kind = raw.trim().to_ascii_lowercase();
        if kind.is_empty() {
            return Err(bad(cmd, "`kinds` entries must not be blank: use `hole` or `fillet`"));
        }
        asked = true;
        match kind.as_str() {
            "hole" | "holes" => kinds.hole = true,
            "fillet" | "fillets" => kinds.fillet = true,
            other => return Err(bad(cmd, format!("unknown kind `{other}`: use `hole` or `fillet`"))),
        }
    }
    if !asked {
        return Ok(Kinds { hole: true, fillet: true });
    }
    Ok(kinds)
}

/// What the final bodies offer, before paging or applying.
pub(super) struct Offer {
    pub(super) candidates: Vec<Candidate>,
    pub(super) skipped: Vec<Skipped>,
    pub(super) unchecked: Vec<Unchecked>,
}

fn recognize(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.recognize";
    let only = only_body(cmd, p)?;
    let kinds = check_kinds(cmd, p)?;
    let limit = match p.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .ok_or_else(|| bad(cmd, format!("`limit` must be an integer from 1 to {MAX_LIMIT}")))?,
    };
    let offset = match p.get("offset") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, "`offset` must be a non-negative integer"))?,
    };
    let Offer { candidates, skipped, unchecked } = offers(s, only, kinds, cmd)?;
    let total = candidates.len();
    let mut groups: Vec<RecognizeGroup> = Vec::new();
    let mut group_at: HashMap<String, usize> = HashMap::new();
    for c in &candidates {
        // A group is the shape a hole table lists: the same feature shape anywhere on the body.
        let shape = match &c.spec {
            FeatureSpec::Hole(spec) => FeatureSpec::Hole(Box::new(HoleSpec { position: std::array::from_fn(|_| String::new()), ..(**spec).clone() })),
            FeatureSpec::Fillet(spec) => FeatureSpec::Fillet(FilletSpec { edge: [0.0; 3], ..spec.clone() }),
        };
        let key = serde_json::to_string(&shape).unwrap_or_default();
        match group_at.get(&key).and_then(|i| groups.get_mut(*i)) {
            Some(g) => {
                g.quantity += 1;
                g.candidates.push(c.id.clone());
            }
            None => {
                group_at.insert(key, groups.len());
                groups.push(RecognizeGroup { spec: c.spec.clone(), quantity: 1, candidates: vec![c.id.clone()] });
            }
        }
    }
    let page = candidates.into_iter().skip(offset).take(limit).collect();
    serde_json::to_value(Recognize { candidates: page, groups, skipped, unchecked, total, offset, limit })
        .map_err(|e| EngineError::Other(e.to_string()))
}

/// Add `c` to `candidates`, refusing before the list would pass [`MAX_CANDIDATES`].
fn push_candidate(candidates: &mut Vec<Candidate>, c: Candidate, cmd: &str) -> Result<()> {
    if candidates.len() >= MAX_CANDIDATES {
        return Err(bad(cmd, format!("more than {MAX_CANDIDATES} candidates: pass `body` or inspect the bodies one at a time")));
    }
    candidates.push(c);
    Ok(())
}

/// Every feature the final bodies offer, body by body: each body's holes, then its fillets,
/// each kind in coordinate order.
pub(super) fn offers(s: &Session, only: Option<&str>, kinds: Kinds, cmd: &str) -> Result<Offer> {
    let st = s.model.state();
    if let Some(name) = only
        && st.body(name).is_none()
    {
        return Err(bad(cmd, format!("no body `{name}`")));
    }
    if st.bodies.len() > MAX_BODIES && only.is_none() {
        return Err(bad(cmd, format!("at most {MAX_BODIES} bodies (pass `body`)")));
    }
    // The internal thread records `inspect.holes` reads, gathered once for every body.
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
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut skipped: Vec<Skipped> = Vec::new();
    let mut unchecked: Vec<Unchecked> = Vec::new();
    for b in st.bodies.iter().filter(|b| only.is_none_or(|n| b.name == n)) {
        if b.body.is_mesh() {
            unchecked.push(Unchecked { body: b.name.clone(), reason: "mesh body: not checked".into() });
            continue;
        }
        let names = solidcraft_doc::naming::face_names(b);
        if kinds.hole {
            let threads = body_threads.get(b.name.as_str()).map_or(&[][..], Vec::as_slice);
            let found = match body_holes(&s.doc, b, threads, DEFAULT_ANGLE_TOLERANCE_DEG) {
                Ok(v) => v,
                Err(reason) => {
                    unchecked.push(Unchecked { body: b.name.clone(), reason });
                    Vec::new()
                }
            };
            let bores = hole_bores(&b.body).map_err(|e| e.to_string());
            let mut offered = 0usize;
            for f in found {
                let hole = f.hole;
                let exact = f.exact;
                if hole.thread.as_ref().is_some_and(|t| t.modeled) {
                    skipped.push(Skipped {
                        kind: "hole".into(),
                        body: b.name.clone(),
                        center: hole.center,
                        diameter: hole.diameter,
                        faces: Vec::new(),
                        reason: "modeled thread: the wall is cut into strips, which one Hole feature cannot rebuild".into(),
                    });
                    continue;
                }
                let mut faces = faces_of(bores.as_deref().unwrap_or(&[]), &names, &exact);
                if exact.exit_recess {
                    skipped.push(Skipped {
                        kind: "hole".into(),
                        body: b.name.clone(),
                        center: hole.center,
                        diameter: hole.diameter,
                        faces,
                        reason:
                            "the hole has a counterbore or countersink at its far end too: one Hole feature with the entry recess does not rebuild it"
                                .into(),
                    });
                    continue;
                }
                let floor = if exact.through { Floor::Flat } else { floor_kind(&b.body, &exact) };
                // A drill point's cone meets the wall smoothly, so `face.delete` will not grow to it
                // (it would have to guess whether the cone is a round); the hole owns it, so name it.
                if let Floor::Tip { face, .. } = floor
                    && let Some(name) = names.get(face)
                    && !name.is_empty()
                    && !faces.contains(name)
                {
                    faces.push(name.clone());
                }
                if faces.is_empty() {
                    let reason = match &bores {
                        Ok(_) => "no round wall faces found (a modeled thread or a split wall may hide them)".to_string(),
                        Err(why) => format!("the kernel could not read the body's bores: {why}"),
                    };
                    skipped.push(Skipped { kind: "hole".into(), body: b.name.clone(), center: hole.center, diameter: hole.diameter, faces, reason });
                    continue;
                }
                if exact.depth <= 0.0 && !exact.through {
                    skipped.push(Skipped {
                        kind: "hole".into(),
                        body: b.name.clone(),
                        center: hole.center,
                        diameter: hole.diameter,
                        faces,
                        reason: "the hole has no depth".into(),
                    });
                    continue;
                }
                let spec = match spec_of(&exact, hole.thread.as_ref(), &floor) {
                    Ok(spec) => spec,
                    Err(reason) => {
                        skipped.push(Skipped {
                            kind: "hole".into(),
                            body: b.name.clone(),
                            center: hole.center,
                            diameter: hole.diameter,
                            faces,
                            reason,
                        });
                        continue;
                    }
                };
                let mut warnings = Vec::new();
                if hole.off_normal {
                    warnings.push(format!(
                        "the axis is {} deg off the entry face's normal; the hole drills along its explicit direction",
                        hole.normal_deviation_deg.unwrap_or(0.0)
                    ));
                }
                let digest = hole_digest(&b.name, &exact, &hole, &spec);
                offered += 1;
                push_candidate(
                    &mut candidates,
                    Candidate {
                        id: format!("hole:{}:{}-{}", b.name, offered, digest),
                        kind: "hole".into(),
                        body: b.name.clone(),
                        faces,
                        spec: FeatureSpec::Hole(Box::new(spec)),
                        hole: Some(hole),
                        warnings,
                    },
                    cmd,
                )?;
            }
        }
        if kinds.fillet {
            let mut found: Vec<([f64; 3], Vec<String>, f64)> = Vec::new();
            for r in rounds(&b.body, &names) {
                match r.verdict {
                    RoundVerdict::Offer { radius, edge } => found.push((edge, r.faces, radius)),
                    RoundVerdict::Skip(reason) => skipped.push(Skipped {
                        kind: "fillet".into(),
                        body: b.name.clone(),
                        center: r.center,
                        diameter: r.diameter,
                        faces: r.faces,
                        reason,
                    }),
                }
            }
            found.sort_by(|a, b| cmp_point(a.0, b.0));
            for (i, (edge, faces, radius)) in found.into_iter().enumerate() {
                let digest = fillet_digest(&b.name, radius, edge);
                push_candidate(
                    &mut candidates,
                    Candidate {
                        id: format!("fillet:{}:{}-{}", b.name, i + 1, digest),
                        kind: "fillet".into(),
                        body: b.name.clone(),
                        faces,
                        spec: FeatureSpec::Fillet(FilletSpec { radius: length(radius), edge }),
                        hole: None,
                        warnings: Vec::new(),
                    },
                    cmd,
                )?;
            }
        }
    }
    Ok(Offer { candidates, skipped, unchecked })
}

/// The faces of `body` that make `hole`'s bore: the walls of the bores on its axis that meet its
/// run, and the cones (countersink, chamfer) the reader gave with them. A flat blind floor is not
/// listed; `face.delete` grows to it. A drill point's cone is listed by the caller.
fn faces_of(bores: &[Bore], names: &[String], hole: &ExactHole) -> Vec<String> {
    let axis = hole.axis;
    let center = hole.entry;
    let reach = hole.depth + COAXIAL_MM + 1e-6;
    let mut faces = BTreeSet::new();
    for bore in bores {
        if bore.slot.is_some() {
            continue;
        }
        let c = cosine(bore.axis, axis);
        if c.abs() < PARALLEL || off_line(center, axis, bore.point) > COAXIAL_MM {
            continue;
        }
        let s = along(center, axis, bore.point);
        let (t0, t1) = (bore.t[0].min(bore.t[1]), bore.t[0].max(bore.t[1]));
        let (lo, hi) = if c >= 0.0 { (s + t0, s + t1) } else { (s - t1, s - t0) };
        if hi < -COAXIAL_MM || lo > reach {
            continue;
        }
        faces.extend(bore.faces.iter().copied());
    }
    faces.into_iter().filter_map(|i| names.get(i)).filter(|n| !n.is_empty()).cloned().collect()
}

/// The floor of a blind hole: flat when a plane face of the right normal is there at the wall's
/// end, else a drill point's cone, else something no one hole feature makes.
fn floor_kind(body: &Body, hole: &ExactHole) -> Floor {
    let axis = hole.axis;
    let bottom = affine::point_along(arr(hole.entry), arr(axis), hole.depth);
    let radius = hole.diameter * 0.5;
    if radius > 0.0
        && let Some(perp) = affine::any_perpendicular(arr(axis))
    {
        // A point on the flat floor, inside the wall's radius: on the face only when the floor
        // really is that plane. A drill point's cone leaves it in air; a rounded floor misses it.
        let probe = vec3(affine::point_along(bottom, perp, radius * 0.5));
        if let Some((_, face)) = body.face_and_dist_at(probe, ON_FACE_MM)
            && let Some(FaceSurface::Plane { normal, .. }) = solidcraft_kernel::face_surface(body, face)
            && cosine(normal.vec(), axis).abs() >= PARALLEL
        {
            return Floor::Flat;
        }
    }
    match tip_angle(body, vec3(bottom), axis, radius) {
        Some((face, angle)) => Floor::Tip { face, angle },
        None => Floor::Unknown,
    }
}

/// The drill point at `bottom`: its face and included angle, when a coaxial cone as wide as the
/// wall stands there with its apex past the end — `inspect.holes`' own test for a closed end.
fn tip_angle(body: &Body, bottom: Vec3, axis: Vec3, radius: f64) -> Option<(usize, f64)> {
    for face in 0..body.face_count() {
        let Some(FaceSurface::Cone { apex, axis: cone_axis, half_angle }) = solidcraft_kernel::face_surface(body, face) else {
            continue;
        };
        let cone_axis = cone_axis.vec();
        if cosine(cone_axis, axis).abs() < PARALLEL || off_line(bottom, axis, apex) > COAXIAL_MM {
            continue;
        }
        let apex_out = along(bottom, axis, apex);
        if apex_out <= 0.0 {
            continue;
        }
        if (solidcraft_kernel::cone_radius(apex_out, half_angle) - radius).abs() <= 0.02 * radius + 1e-6 {
            return Some((face, (affine::cone_included_angle_deg(half_angle) * 1e4).round() / 1e4 + 0.0));
        }
    }
    None
}

/// The `solid.hole` parameters that rebuild `hole` with the floor `floor`; the reason when one
/// hole feature cannot make it.
fn spec_of(hole: &ExactHole, thread: Option<&HoleThread>, floor: &Floor) -> std::result::Result<HoleSpec, String> {
    let mut spec = HoleSpec {
        position: [length(hole.entry.x), length(hole.entry.y), length(hole.entry.z)],
        direction: arr(hole.axis),
        diameter: length(hole.diameter),
        depth: (!hole.through).then(|| length(hole.depth)),
        hole_type: None,
        tip_angle: None,
        cb_diameter: None,
        cb_depth: None,
        cs_diameter: None,
        cs_angle: None,
        head_clearance: None,
        thread: None,
        thread_class: None,
        hand: None,
    };
    let tip = match floor {
        Floor::Flat => None,
        Floor::Tip { angle, .. } => Some(*angle),
        Floor::Unknown => return Err("the floor is neither a flat bottom nor a drill point: one Hole feature cannot make it".into()),
    };
    match (hole.counterbore, hole.countersink) {
        // A cylindrical pocket above a cone is exactly a countersink's head clearance.
        (Some((cb_diameter, cb_depth)), Some((cs_diameter, cs_angle))) if (cb_diameter - cs_diameter).abs() <= 1e-3 && cb_depth > 0.0 => {
            spec.hole_type = Some("countersink".into());
            spec.cs_diameter = Some(length(cs_diameter));
            spec.cs_angle = Some(angle(cs_angle));
            spec.head_clearance = Some(length(cb_depth));
            spec.tip_angle = tip.map(angle);
        }
        (Some(_), Some(_)) => {
            return Err("a counterbore with a narrower countersink floor needs two hole features, not one".into());
        }
        (Some((cb_diameter, cb_depth)), None) => {
            spec.hole_type = Some("counterbore".into());
            spec.cb_diameter = Some(length(cb_diameter));
            spec.cb_depth = Some(length(cb_depth));
            spec.tip_angle = tip.map(angle);
        }
        (None, Some((cs_diameter, cs_angle))) => {
            spec.hole_type = Some("countersink".into());
            spec.cs_diameter = Some(length(cs_diameter));
            spec.cs_angle = Some(angle(cs_angle));
            spec.tip_angle = tip.map(angle);
        }
        (None, None) => {
            if let Some(t) = tip {
                spec.hole_type = Some("drilled".into());
                spec.tip_angle = Some(angle(t));
            }
        }
    }
    if let Some(thread) = thread {
        if thread.modeled {
            return Err("modeled thread: one Hole feature cannot rebuild the cut groove".into());
        }
        if thread.hand == "both" {
            return Err("a both-hand thread cannot be rebuilt by one Hole feature".into());
        }
        spec.thread = Some(thread.designation.clone());
        spec.thread_class = thread.class.clone().filter(|c| !c.is_empty());
        if thread.hand == "left" {
            spec.hand = Some("left".into());
        }
    }
    Ok(spec)
}

/// `v` scaled to the unit length, or `None` when it has none.
fn unit(v: Vec3) -> Option<Vec3> {
    affine::unit_direction(arr(v)).map(vec3)
}

/// The point at the middle of edge `e`'s parameter span.
fn edge_mid(q: &KernelQuery, e: usize) -> Option<Vec3> {
    let [t0, t1] = q.edge_interval(e)?;
    let (p, _) = q.edge_at(e, (t0 + t1) * 0.5)?;
    Some(p)
}

/// The ends and unit direction of edge `e` when it is a straight line with a length.
fn line_edge(q: &KernelQuery, e: usize) -> Option<(Vec3, Vec3, Vec3)> {
    if !q.edge_is_line(e) {
        return None;
    }
    let [t0, t1] = q.edge_interval(e)?;
    let (p0, _) = q.edge_at(e, t0)?;
    let (p1, _) = q.edge_at(e, t1)?;
    Some((p0, p1, unit(p1 - p0)?))
}

/// The faces edge `edge` bounds other than `face`, each once.
fn others(q: &KernelQuery, edge: usize, face: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for f in q.edge_faces(edge) {
        if f != face && !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// The unit normal of `surface` at `p`, from the kernel's own surface arithmetic.
fn surface_normal(surface: FaceSurface, p: Vec3) -> Option<Vec3> {
    let (_, n) = solidcraft_kernel::datum::surface_foot_and_normal(surface, p).ok()?;
    unit(n)
}

/// Whether faces `a` and `b` meet smoothly along `edge`: their normals agree at the edge's middle.
fn smooth_across(q: &KernelQuery, edge: usize, a: FaceSurface, b: FaceSurface) -> bool {
    let Some(mid) = edge_mid(q, edge) else { return false };
    match (surface_normal(a, mid), surface_normal(b, mid)) {
        (Some(na), Some(nb)) => cosine(na, nb).abs() >= SMOOTH,
        _ => false,
    }
}

/// Whether face `face` of a torus or sphere meets some neighbour smoothly: how a blend is told
/// from a modelled bar or ball.
fn smooth_neighbour(body: &Body, q: &KernelQuery, face: usize, surface: FaceSurface) -> bool {
    for e in face_edge_indices(body, face) {
        let Some(mid) = edge_mid(q, e) else { continue };
        let Some(nf) = surface_normal(surface, mid) else { continue };
        for g in others(q, e, face) {
            let Some(gs) = solidcraft_kernel::face_surface(body, g) else { continue };
            if surface_normal(gs, mid).is_some_and(|ng| cosine(nf, ng).abs() >= SMOOTH) {
                return true;
            }
        }
    }
    false
}

fn cmp_point(a: [f64; 3], b: [f64; 3]) -> std::cmp::Ordering {
    a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])).then_with(|| a[2].total_cmp(&b[2]))
}

/// One round found on a body: a cylinder face (or faces split from one) and its verdict.
struct Round {
    faces: Vec<String>,
    center: [f64; 3],
    diameter: f64,
    verdict: RoundVerdict,
}

enum RoundVerdict {
    /// A round between two planes that `solid.fillet` rebuilds from `edge` and `radius`.
    Offer { radius: f64, edge: [f64; 3] },
    /// A round read but not offered, with why.
    Skip(String),
}

/// One cylinder face of a body and its surface.
struct CylFace {
    face: usize,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
}

/// A tangent plane a round joins: its normal, offset and the axial range it contacts.
struct Contact {
    normal: Vec3,
    offset: f64,
    lo: f64,
    hi: f64,
}

/// The rounds a body has, offered or skipped: cylinders tangent to two planes along straight
/// lines (one round may be split into several faces), and tori and spheres that blend into a
/// neighbour. A plain cylinder (a hole wall, a boss) is not a round and is left out.
fn rounds(body: &Body, names: &[String]) -> Vec<Round> {
    let n = body.face_count();
    let q = KernelQuery::of(body);
    let mut cyls: Vec<CylFace> = Vec::new();
    let mut cyl_at: HashMap<usize, usize> = HashMap::new();
    for face in 0..n {
        if let Some(FaceSurface::Cylinder { origin, axis, radius }) = solidcraft_kernel::face_surface(body, face)
            && radius > 0.0
            && let Some(axis) = unit(axis.vec())
        {
            cyl_at.insert(face, cyls.len());
            cyls.push(CylFace { face, origin, axis, radius });
        }
    }
    // One round split into several faces is still one cylinder: join faces on the same surface
    // that share a smooth edge.
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut parent: Vec<usize> = (0..cyls.len()).collect();
    for i in 0..cyls.len() {
        let (face, origin, axis, radius) = (cyls[i].face, cyls[i].origin, cyls[i].axis, cyls[i].radius);
        let Some(surface) = solidcraft_kernel::face_surface(body, face) else { continue };
        for e in face_edge_indices(body, face) {
            for g in others(&q, e, face) {
                let Some(&j) = cyl_at.get(&g) else { continue };
                let other = &cyls[j];
                if (radius - other.radius).abs() > 1e-4 * radius.max(1.0)
                    || cosine(axis, other.axis).abs() < ALONG
                    || off_line(origin, axis, other.origin) > COAXIAL_MM
                {
                    continue;
                }
                let Some(other_surface) = solidcraft_kernel::face_surface(body, g) else { continue };
                if smooth_across(&q, e, surface, other_surface) {
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    if a != b {
                        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                        parent[hi] = lo;
                    }
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..cyls.len() {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut out: Vec<Round> = Vec::new();
    for members in groups.into_values() {
        let first = &cyls[members[0]];
        let axis = first.axis;
        let member_faces: Vec<usize> = members.iter().map(|&i| cyls[i].face).collect();
        let mut contacts: BTreeMap<usize, Contact> = BTreeMap::new();
        let mut curved: BTreeSet<usize> = BTreeSet::new();
        let mut bad_plane = false;
        for &i in &members {
            let c = &cyls[i];
            let Some(surface) = solidcraft_kernel::face_surface(body, c.face) else { continue };
            for e in face_edge_indices(body, c.face) {
                let Some(mid) = edge_mid(&q, e) else { continue };
                let line = line_edge(&q, e);
                for g in others(&q, e, c.face) {
                    if member_faces.contains(&g) {
                        continue;
                    }
                    let Some(gs) = solidcraft_kernel::face_surface(body, g) else { continue };
                    let (Some(nc), Some(ng)) = (surface_normal(surface, mid), surface_normal(gs, mid)) else { continue };
                    if cosine(nc, ng).abs() < SMOOTH {
                        continue;
                    }
                    match gs {
                        FaceSurface::Plane { normal, point } => {
                            let n = normal.vec();
                            let offset = along(Vec3::ZERO, n, point);
                            let straight = line.and_then(|(p0, p1, dir)| {
                                (cosine(dir, c.axis).abs() >= ALONG
                                    && cosine(n, c.axis).abs() <= 1e-6
                                    && (affine::distance_along(arr(point), arr(n), arr(c.origin)).abs() - c.radius).abs() <= ON_FACE_MM)
                                    .then_some((p0, p1))
                            });
                            let Some((p0, p1)) = straight else {
                                bad_plane = true;
                                continue;
                            };
                            let (a, b) = (along(c.origin, c.axis, p0), along(c.origin, c.axis, p1));
                            let entry = contacts.entry(g).or_insert(Contact { normal: n, offset, lo: a.min(b), hi: a.max(b) });
                            entry.lo = entry.lo.min(a.min(b));
                            entry.hi = entry.hi.max(a.max(b));
                        }
                        _ => {
                            curved.insert(g);
                        }
                    }
                }
            }
        }
        let (lo, hi) = contacts.values().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), c| (lo.min(c.lo), hi.max(c.hi)));
        let mid = if lo.is_finite() && hi.is_finite() && hi >= lo { 0.5 * (lo + hi) } else { 0.0 };
        let center = affine::point_along(arr(first.origin), arr(axis), mid);
        let diameter = 2.0 * first.radius;
        let mut faces: Vec<String> = member_faces.iter().filter_map(|&f| names.get(f)).filter(|n| !n.is_empty()).cloned().collect();
        faces.sort();
        faces.dedup();
        // A cylinder wall that merely meets a blend at one end is not itself a round; a round
        // touches planes, or curves on both sides.
        let round_like = !contacts.is_empty() || curved.len() >= 2;
        let verdict = if !round_like {
            continue;
        } else if !curved.is_empty() {
            RoundVerdict::Skip("the round blends into another curved face: only a round between two planes is offered".into())
        } else if bad_plane {
            RoundVerdict::Skip("the round joins a face that is not a tangent plane".into())
        } else if contacts.len() != 2 {
            RoundVerdict::Skip(format!("the round joins {} faces; only a round between two planes is offered", contacts.len()))
        } else {
            let cs: Vec<&Contact> = contacts.values().collect();
            let (a, b) = (cs[0], cs[1]);
            let dot = cosine(a.normal, b.normal);
            let den = 1.0 - dot * dot;
            let overlap = (a.lo.max(b.lo), a.hi.min(b.hi));
            if faces.is_empty() {
                RoundVerdict::Skip("the round has no face name in the final body".into())
            } else if den <= 1e-9 {
                RoundVerdict::Skip("the round joins two parallel faces, which no single edge makes".into())
            } else if overlap.1 - overlap.0 <= COAXIAL_MM {
                RoundVerdict::Skip("the round has no length where both planes meet".into())
            } else {
                match affine::planes_intersection_point(arr(a.normal), a.offset, arr(b.normal), b.offset) {
                    Some(q0) => {
                        let on_axis = affine::point_along(arr(first.origin), arr(axis), 0.5 * (overlap.0 + overlap.1));
                        let shift = affine::distance_along(q0, arr(axis), on_axis);
                        RoundVerdict::Offer { radius: first.radius, edge: affine::point_along(q0, arr(axis), shift) }
                    }
                    None => RoundVerdict::Skip("the round joins two parallel faces, which no single edge makes".into()),
                }
            }
        };
        out.push(Round { faces, center, diameter, verdict });
    }
    for face in 0..n {
        let Some(surface) = solidcraft_kernel::face_surface(body, face) else { continue };
        let (center, diameter, reason) = match surface {
            FaceSurface::Torus { center, minor, .. } => (arr(center), 2.0 * minor, "a round along a curved edge (a torus) is not offered yet"),
            FaceSurface::Sphere { center, radius } => (arr(center), 2.0 * radius, "a corner blend (a sphere) is not offered yet"),
            _ => continue,
        };
        if !smooth_neighbour(body, &q, face, surface) {
            continue;
        }
        out.push(Round {
            faces: names.get(face).filter(|n| !n.is_empty()).cloned().into_iter().collect(),
            center,
            diameter,
            verdict: RoundVerdict::Skip(reason.into()),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(i: usize) -> Candidate {
        Candidate {
            id: format!("hole:Body:{i}"),
            kind: "hole".into(),
            body: "Body".into(),
            faces: Vec::new(),
            spec: FeatureSpec::Fillet(FilletSpec { radius: "1 mm".into(), edge: [0.0; 3] }),
            hole: None,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn candidates_are_capped_while_they_are_added() {
        let mut list = Vec::new();
        for i in 0..MAX_CANDIDATES {
            push_candidate(&mut list, candidate(i), "inspect.recognize").unwrap_or_else(|e| panic!("candidate {i}: {e}"));
        }
        assert_eq!(list.len(), MAX_CANDIDATES);
        assert!(push_candidate(&mut list, candidate(MAX_CANDIDATES), "inspect.recognize").is_err(), "one past the cap is refused");
        assert_eq!(list.len(), MAX_CANDIDATES, "the refused candidate is not added");
    }
}
