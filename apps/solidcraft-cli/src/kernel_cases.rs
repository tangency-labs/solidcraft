//! The kernel regression rig: replay `tests/kernel-cases/<area>/<id>/recipe.json` (an oracle
//! recipe or a command script) and grade the result against the case's own `expected.json`:
//! closed-form numbers where the case has them, and always the invariants (the operation's
//! outcome, one closed valid solid per body, the expected counts). One kernel per run; kernels
//! are never compared with each other. See tests/kernel-cases/README.md.

use cad_geom::det::DetMath;
use cad_geom::expected_measure::{ExpectedMeasure, MEASURE_ACCURACY};
use serde::Deserialize as _;
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;

use crate::oracle::{ABS_FRAC, Checks, REL_TOL, totals, v3};
use crate::{read_json, recipe};

/// The kernel the cases run on: the one `SOLIDCRAFT_KERNEL` names (`cargo xtask kernel-cases
/// --kernel NAME`), else solidcore.
fn kernel() -> String {
    let asked = std::env::var(solidcraft_engine::kernel::held_kernel::KERNEL_ENV).ok();
    asked.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).unwrap_or_else(|| "solidcore".into())
}

/// An error when `SOLIDCRAFT_KERNEL` names a kernel this build has none of: the cases would run
/// on solidcore under that kernel's name. The router's own this build has (solidcore always, the
/// loopback and Open CASCADE with their features: `held_kernel::built_in`) and the kernels this
/// binary is built with ([`crate::compiled_kernels`]) are known.
fn kernel_known() -> Result<(), String> {
    let name = kernel();
    if solidcraft_engine::kernel::held_kernel::built_in(&name) || crate::compiled_kernels().iter().any(|k| k.backend().0 == name) {
        return Ok(());
    }
    Err(format!("kernel-cases: SOLIDCRAFT_KERNEL={name}: this build has no such kernel, so the cases would run on solidcore"))
}

/// How many cases a chain of `base` recipes may go through (a ladder case builds on the one
/// before it, which builds on the one before that).
const MAX_BASE_DEPTH: usize = 32;

/// The case's commands: a script as is, or an oracle recipe translated. In a string, `$CASE` is
/// the case directory (input files such as `input.step`) and `$OUT` a scratch directory for files
/// the case writes (an export), outside the repository. A script with `"base": "<case
/// directory>"` (relative to this case's directory) runs that case's commands first: a ladder
/// case starts from the previous tier's finished part without copying its commands.
fn script(dir: &str, out: &str, recipe: &Value) -> Result<Value, String> {
    script_at(dir, out, recipe, 0)
}

fn script_at(dir: &str, out: &str, recipe: &Value, depth: usize) -> Result<Value, String> {
    let s = if recipe.get("commands").is_some() || recipe.is_array() { recipe.clone() } else { recipe::to_script(recipe)? };
    let text = serde_json::to_string(&s).map_err(|e| e.to_string())?;
    let inner = |p: &str| -> Result<String, String> {
        let j = serde_json::to_string(p).map_err(|e| e.to_string())?;
        Ok(j.get(1..j.len().saturating_sub(1)).unwrap_or("").to_string())
    };
    let own: Value = serde_json::from_str(&text.replace("$CASE", &inner(dir)?).replace("$OUT", &inner(out)?)).map_err(|e| e.to_string())?;
    let Some(base) = recipe.get("base").and_then(Value::as_str) else { return Ok(own) };
    if depth >= MAX_BASE_DEPTH {
        return Err(format!("`base` chain deeper than {MAX_BASE_DEPTH} cases"));
    }
    let base_dir = std::path::Path::new(dir).join(base).to_string_lossy().to_string();
    let base_script = read_json(&format!("{base_dir}/recipe.json"))
        .and_then(|r| script_at(&base_dir, out, &r, depth + 1))
        .map_err(|e| format!("base {base}: {e}"))?;
    let list = |v: &Value| v.get("commands").or(Some(v)).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut commands = list(&base_script);
    commands.extend(list(&own));
    Ok(json!({"commands": commands}))
}

/// One case's scratch folder for its output files (`$OUT`), removed when this is dropped, however
/// the case ends. It lies in a folder shared by the cases of this process, which goes with the
/// last of them.
struct Scratch(std::path::PathBuf);

/// Held while a scratch folder is made or removed, so no case removes the shared folder while
/// another is making its own in it.
static SCRATCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Scratch {
    fn new(area: &str, name: &str) -> Result<Self, String> {
        // `cargo xtask kernel-cases` removes the folder of this name for a process that was killed
        // or crashed (`remove_scratch`).
        Self::new_in(&std::env::temp_dir().join(format!("solidcraft-kernel-cases-{}", std::process::id())), area, name)
    }

    fn new_in(shared: &std::path::Path, area: &str, name: &str) -> Result<Self, String> {
        let d = shared.join(format!("{area}-{name}"));
        let _lock = SCRATCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        Ok(Self(d))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _lock = SCRATCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = std::fs::remove_dir_all(&self.0);
        // Fails while another case's folder is still in it.
        if let Some(shared) = self.0.parent() {
            let _ = std::fs::remove_dir(shared);
        }
    }
}

/// Chord tolerance of the mesh a `watertight` case is checked on (mm).
const MESH_TOL: f64 = 0.01;
/// Chord tolerance of the mesh counted in `mesh` for a case that does not ask for `watertight` and
/// names no `tolerance.mesh_mm` (mm). Two builds are compared on the same tolerance, so it only has
/// to show a mesh opening up or growing many times; 0.01 mm costs a fine thread a second or more.
const TALLY_TOL: f64 = 0.1;

/// The meshes of a case's bodies, summed: how many triangles they have, their open and
/// over-shared edges (as `open_edges` counts them) and how many bodies could not be meshed.
#[derive(Default)]
struct MeshTally {
    triangles: u64,
    open_edges: u64,
    over_shared_edges: u64,
    unmeshed: u64,
}

impl MeshTally {
    fn to_json(&self) -> Value {
        json!({
            "triangles": self.triangles, "open_edges": self.open_edges,
            "over_shared_edges": self.over_shared_edges, "unmeshed": self.unmeshed,
        })
    }
}

/// FNV-1a over the bytes written: a digest that is the same in every build and toolchain, so two
/// builds' results compare.
struct Fnv(u64);

impl Fnv {
    const START: u64 = 0xcbf2_9ce4_8422_2325;

    fn add(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

impl std::io::Write for Fnv {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.add(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Each feature's result, in timeline order, for the result-version check of the speed and quality
/// gate (xtask/src/kernel_perf.rs): its name, its fingerprint (its inputs), its tag (the kernel
/// families it used, with this build's number for each; `null` when not known) and `digest`, a
/// digest of the bodies after it (their records, exactly). Read from the results the commands
/// already computed: nothing is evaluated again. A body shared by several features' states is
/// digested once.
fn feature_results(s: &solidcraft_engine::Session) -> Value {
    let mut bodies: std::collections::HashMap<usize, u64> = std::collections::HashMap::new();
    let features: Vec<Value> = s
        .model
        .results
        .iter()
        .map(|r| {
            let mut h = Fnv(Fnv::START);
            for b in &r.state.bodies {
                let record = b.body.record();
                let one = *bodies.entry(std::ptr::from_ref(record).addr()).or_insert_with(|| {
                    let mut one = Fnv(Fnv::START);
                    one.add(&[u8::from(b.body.is_mesh())]);
                    // A record that does not serialize digests as its kind alone: it still compares.
                    let _ = serde_json::to_writer(&mut one, record);
                    one.0
                });
                h.add(&one.to_le_bytes());
            }
            let tag = r.result_tag().map(|t| t.into_iter().map(|(f, v)| (f.to_string(), json!(v))).collect::<serde_json::Map<_, _>>());
            json!({
                "name": r.name,
                "fingerprint": format!("{:016x}", r.fingerprint()),
                "results": tag,
                "digest": format!("{:016x}", h.0),
            })
        })
        .collect();
    json!(features)
}

/// The profiler is one switch for the whole process. Tests that run in parallel threads take this
/// lock around any use of it (a case's recording here, a `read_session` that must not see it on),
/// so one test never reads the switch while another has it on.
#[cfg(test)]
pub(crate) fn profiler_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The work a case's commands did, as the profiler counted it: `spans`, how many times each span
/// ran (`"<category> <name>"`), and `calls`, those counts summed per category (`solidcore` is
/// every call into the kernel). Unlike a time, a count does not depend on the machine or how busy
/// it is, so two builds' counts compare exactly. `self_ms`, each span's own time (less the spans
/// inside it) in ms: where a slowdown's time went. `None` in a build without the profiler.
fn work(spent: &solidcraft_engine::profile::Report) -> Option<Value> {
    if !spent.compiled {
        return None;
    }
    let mut spans = std::collections::BTreeMap::new();
    let mut self_ms = std::collections::BTreeMap::new();
    let mut calls: std::collections::BTreeMap<&str, u64> = std::collections::BTreeMap::new();
    for r in &spent.rows {
        let name = format!("{} {}", r.category, r.name);
        *self_ms.entry(name.clone()).or_insert(0.0f64) += r.self_time.as_secs_f64() * 1e3;
        *spans.entry(name).or_insert(0u64) += r.count;
        *calls.entry(r.category).or_insert(0) += r.count;
    }
    // A tenth of a millisecond is finer than any run repeats.
    let self_ms: std::collections::BTreeMap<String, f64> = self_ms.into_iter().map(|(k, ms)| (k, (ms * 10.0).round() / 10.0)).collect();
    Some(json!({"calls": calls, "spans": spans, "self_ms": self_ms}))
}

/// A mesh's edges used by one triangle only (open) and by more than two (over-shared). Vertices
/// closer than `weld` (mm) are one vertex: a mesh repeats a vertex for each face, and faces
/// meeting at an edge may place it a rounding error apart.
fn open_edges(positions: &[cad_values::Vec3], triangles: &[[u32; 3]], weld: f64) -> (usize, usize) {
    use std::collections::HashMap;
    let weld = if weld.is_finite() && weld > 0.0 { weld } else { 1e-4 };
    let cell = |p: &cad_values::Vec3| [p.x, p.y, p.z].map(|x| (x / weld).floor() as i64);
    // Union-find over positions, joining each vertex with any within `weld` in the 27 cells round it.
    let mut parent: Vec<usize> = (0..positions.len()).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while let Some(&p) = parent.get(i) {
            if p == i {
                break;
            }
            let gp = parent.get(p).copied().unwrap_or(p);
            if let Some(slot) = parent.get_mut(i) {
                *slot = gp;
            }
            i = p;
        }
        i
    }
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for (i, p) in positions.iter().enumerate() {
        let c = cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(near) = grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) else { continue };
                    for &j in near {
                        if positions.get(j).is_some_and(|q| q.dist(*p) <= weld) {
                            let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                            if let Some(slot) = parent.get_mut(a) {
                                *slot = b;
                            }
                        }
                    }
                }
            }
        }
        grid.entry(c).or_default().push(i);
    }
    let mut uses: HashMap<(usize, usize), usize> = HashMap::new();
    for t in triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (find(&mut parent, a as usize), find(&mut parent, b as usize));
            if a != b {
                *uses.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
    }
    (uses.values().filter(|&&n| n == 1).count(), uses.values().filter(|&&n| n > 2).count())
}

/// An error that means "this kernel can't do it yet", not a wrong answer.
/// Stations along each seam the `continuity` check samples.
const SEAM_SAMPLES: usize = 65;
/// A seam is tangent (G1), and two seams meeting at a vertex turn there, past this angle (°).
const SEAM_ANGLE_DEG: f64 = 1.0;

/// The `continuity` check's measure of `body`: over the tangent seams lying wholly within
/// `within` of `near`, the worst curvature jump (1/mm) at every station and at the stations at
/// least `clear` (mm, along the seam) from each vertex where two of those seams turn (a corner of
/// the patch's boundary, where its neighbours' own G1 seams end and no surface is G2 to both),
/// with how many seams and stations clear there were. An error where the seams can't be measured.
fn curvature_jumps(body: &solidcraft_engine::kernel::Body, near: [f64; 3], within: f64, clear: f64) -> Result<Value, String> {
    use cad_values::Vec3;
    let tol =
        solidcraft_engine::kernel::ContinuityTolerances { gap_mm: 1e-3, angle_deg: SEAM_ANGLE_DEG, curvature_per_mm: 0.0, ..Default::default() };
    let report = solidcraft_engine::kernel::seam_diagnostics(body, &[], SEAM_SAMPLES, tol).map_err(|e| e.to_string())?;
    let at = Vec3::new(near[0], near[1], near[2]);
    let seams: Vec<_> = report
        .seams
        .iter()
        .filter(|s| s.normal_angle_deg.value <= SEAM_ANGLE_DEG && s.points.len() >= 2 && s.points.iter().all(|p| p.dist(at) <= within))
        .collect();
    // Each seam's end directions, pointing into it.
    let ends = |s: &solidcraft_engine::kernel::SeamReport| -> Option<[(Vec3, Vec3); 2]> {
        let (p0, p1) = (*s.points.first()?, *s.points.last()?);
        let (q0, q1) = (*s.points.get(1)?, *s.points.get(s.points.len() - 2)?);
        Some([(p0, (q0 - p0).normalized()?), (p1, (q1 - p1).normalized()?)])
    };
    let all_ends: Vec<(Vec3, Vec3)> = seams.iter().filter_map(|s| ends(s)).flatten().collect();
    let weld = 1e-6 * within.max(1.0);
    let cos = SEAM_ANGLE_DEG.to_radians().det_cos();
    // A vertex turns where another seam leaves it other than straight on.
    let turns = |p: Vec3, d: Vec3| all_ends.iter().any(|(q, e)| q.dist(p) <= weld && (*e - d).len() > 1e-9 && -e.dot(d) < cos);
    let (mut worst, mut worst_clear, mut stations) = (0.0f64, 0.0f64, 0usize);
    for s in &seams {
        let Some(e) = ends(s) else { continue };
        let turning: Vec<Vec3> = e.iter().filter(|(p, d)| turns(*p, *d)).map(|(p, _)| *p).collect();
        // Arc length along the seam to each station, from its start.
        let mut along = vec![0.0f64; s.points.len()];
        for k in 1..s.points.len() {
            along[k] = along[k - 1] + s.points[k].dist(s.points[k - 1]);
        }
        let length = along.last().copied().unwrap_or(0.0);
        for (k, st) in s.stations.iter().enumerate() {
            worst = worst.max(st.curvature_jump_per_mm);
            let a = along.get(k).copied().unwrap_or(0.0);
            let from_turn = turning.iter().map(|p| if p.dist(s.points[0]) <= weld { a } else { length - a }).fold(f64::INFINITY, f64::min);
            if from_turn >= clear {
                worst_clear = worst_clear.max(st.curvature_jump_per_mm);
                stations += 1;
            }
        }
    }
    Ok(json!({"seams": seams.len(), "stations_clear": stations, "worst_per_mm": worst, "worst_clear_per_mm": worst_clear}))
}

/// The seams a `continuity: {order, edges}` check measures on `b`, by edge index, with what
/// each lies between: `blend` (the default), every seam of a face a fillet or chamfer made (a
/// round, a chamfer face or a corner patch) with the faces either side of the edge it replaced,
/// and every seam of a corner patch with the rounds it joins: what the blend is built to meet.
/// Where two rounds meet without a patch, their seam is the input's (tangent only where the
/// rounded edges were) and is not one. `corner`, those of them on a corner patch. A list of
/// points `[[x,y,z], …]`, the edges nearest them, as Continuity Analysis picks them. An error for
/// anything else, or a point near no edge.
fn continuity_seams(b: &solidcraft_engine::doc::ModelBody, edges: &Value) -> Result<Vec<(usize, &'static str)>, String> {
    use solidcraft_engine::doc::naming::BlendSeamKind;
    if let Some(points) = edges.as_array() {
        let picks = points
            .iter()
            .map(|p| v3(p).map(|[x, y, z]| solidcraft_engine::kernel::EdgePick::Point(cad_values::Vec3::new(x, y, z))))
            .collect::<Option<Vec<_>>>()
            .ok_or("continuity `edges` points must each be [x,y,z]")?;
        let picked = solidcraft_engine::kernel::pick_edges(&b.body, &picks).map_err(|e| e.to_string())?;
        return Ok(picked.into_iter().map(|e| (e, "picked")).collect());
    }
    let all = solidcraft_engine::doc::naming::blend_seams(b).into_iter().filter(|s| s.kind == BlendSeamKind::Contact || s.corner);
    let label =
        |s: &solidcraft_engine::doc::naming::BlendSeam| (s.edge, if s.kind == BlendSeamKind::Blend { "with_blends" } else { "with_contact_faces" });
    match edges.as_str().unwrap_or("blend") {
        "blend" => Ok(all.map(|s| label(&s)).collect()),
        "corner" => Ok(all.filter(|s| s.corner).map(|s| label(&s)).collect()),
        other => Err(format!("continuity `edges` must be \"blend\", \"corner\" or a list of points, not {other:?}")),
    }
}

/// The orders a case's `continuity` asks for: `{order, edges, exact}` for its `edges` seams, or
/// `seams: [{order, edges, exact}, ...]`, each read the same way, for seams that reach different
/// orders (`edges` points picking each). Nothing where it asks for no order (the curvature-jump
/// form, or none); an `order` that is not g0…g4 is an error.
fn continuity_wants(cont: &Value) -> Vec<Result<(&Value, solidcraft_engine::kernel::Continuity, bool), String>> {
    fn one(w: &Value) -> Option<Result<(&Value, solidcraft_engine::kernel::Continuity, bool), String>> {
        let order = w.get("order").filter(|o| !o.is_null())?;
        let exact = w["exact"].as_bool().unwrap_or(false);
        Some(
            order
                .as_str()
                .and_then(solidcraft_engine::kernel::Continuity::parse)
                .map(|o| (&w["edges"], o, exact))
                .ok_or_else(|| format!("continuity `order` {order} is not g0…g4")),
        )
    }
    match cont.get("seams").and_then(Value::as_array) {
        Some(seams) => seams.iter().map(|w| one(w).unwrap_or_else(|| Err("a continuity seam with no `order`".to_owned()))).collect(),
        None => one(cont).into_iter().collect(),
    }
}

/// The `continuity: {order, edges}` check of `b`: its `edges` seams measured as Continuity
/// Analysis (`inspect.continuity`) measures them, at its default stations and tolerances, and the
/// lowest order among them with the seam that has it (the worst: of those, the one whose first
/// failing metric is furthest past its tolerance), its faces' names and that metric's worst value.
/// `Ok((report, ok))`, `ok` where every seam meets `want` (`exact`: reaches it and no more).
fn continuity_order(
    b: &solidcraft_engine::doc::ModelBody,
    want: solidcraft_engine::kernel::Continuity,
    edges: &Value,
    exact: bool,
) -> Result<(Value, bool), String> {
    use solidcraft_engine::kernel::{self as k, Continuity};
    let seams = continuity_seams(b, edges)?;
    let selected: Vec<usize> = seams.iter().map(|s| s.0).collect();
    if selected.is_empty() {
        return Ok((json!(format!("{}: no {edges} seams", b.name)), false));
    }
    let tol = k::ContinuityTolerances::default();
    let report = k::seam_diagnostics(&b.body, &selected, k::DEFAULT_SAMPLES, tol).map_err(|e| e.to_string())?;
    let limits = [tol.gap_mm, tol.angle_deg, tol.curvature_per_mm, tol.curvature_change_per_mm2, tol.curvature_change_rate_per_mm3];
    let metric = ["gap_mm", "normal_angle_deg", "curvature_jump_per_mm", "curvature_change_jump_per_mm2", "curvature_change_rate_jump_per_mm3"];
    // The metric a seam of this order fails first (none past G4), and how far past its tolerance.
    let first_failing = |s: &k::SeamReport| -> Option<(usize, f64, k::SeamWorst)> {
        let i = s.order.map_or(0, |o| o.order() + 1);
        let w = [s.gap_mm, s.normal_angle_deg, s.curvature_jump_per_mm, s.curvature_change_jump_per_mm2, s.curvature_change_rate_jump_per_mm3];
        let (worst, limit) = (*w.get(i)?, *limits.get(i)?);
        Some((i, if limit > 0.0 { worst.value / limit } else { f64::INFINITY }, worst))
    };
    let worst = report.seams.iter().min_by(|a, b| {
        a.order.cmp(&b.order).then_with(|| {
            let past = |s: &k::SeamReport| first_failing(s).map_or(0.0, |(_, r, _)| r);
            past(b).total_cmp(&past(a))
        })
    });
    let edge_names = solidcraft_engine::doc::naming::edge_names(b);
    let order_word = |o: Option<Continuity>| o.map_or("none (the faces do not meet)", Continuity::as_str);
    // How many seams reach each order, by what the blend meets there.
    let kind = |edge: usize| seams.iter().find(|s| s.0 == edge).map_or("picked", |s| s.1);
    let mut orders = json!({});
    for s in &report.seams {
        let n = &mut orders[kind(s.edge)][order_word(s.order)];
        *n = json!(n.as_u64().unwrap_or(0) + 1);
    }
    let mut got = json!({
        "body": b.name, "edges": if edges.is_array() { "picked" } else { edges.as_str().unwrap_or("blend") }, "seams": report.seams.len(), "unmeasured": report.unmeasured, "orders": orders,
    });
    if let Some(s) = worst {
        got["order"] = json!(order_word(s.order));
        got["worst_edge"] = json!({"edge": s.edge, "faces": edge_names.get(s.edge), "meets": kind(s.edge)});
        if let Some((i, _, w)) = first_failing(s) {
            got["worst_edge"]["next_order_metric"] =
                json!({"metric": metric.get(i), "value": w.value, "tolerance": limits.get(i), "at": w.at, "edge_fraction": w.edge_fraction});
        }
    }
    let ok = report.unmeasured == 0
        && !report.seams.is_empty()
        && report.seams.iter().all(|s| s.order.is_some_and(|o| if exact { o == want } else { o >= want }));
    Ok((got, ok))
}

/// Where `got` differs from `want`, a part of it: every key of a `want` object in `got` and
/// matching, an array element by element and as long, a whole number exactly, any other number
/// within `rel` of it (relative, at least 1 absolute), anything else equal. `None` where it
/// matches; else the path to the first difference with both values.
fn json_mismatch(got: &Value, want: &Value, rel: f64, abs: f64, path: &str) -> Option<String> {
    let differ = || Some(format!("{path}: got {got}, want {want}"));
    match (got, want) {
        (_, Value::Object(w)) => {
            let Value::Object(g) = got else { return differ() };
            w.iter().find_map(|(k, wv)| match g.get(k) {
                Some(gv) => json_mismatch(gv, wv, rel, abs, &format!("{path}.{k}")),
                None => Some(format!("{path}.{k}: missing, want {wv}")),
            })
        }
        (_, Value::Array(w)) => {
            let Value::Array(g) = got else { return differ() };
            if g.len() != w.len() {
                return Some(format!("{path}: {} items, want {}", g.len(), w.len()));
            }
            g.iter().zip(w).enumerate().find_map(|(i, (gv, wv))| json_mismatch(gv, wv, rel, abs, &format!("{path}[{i}]")))
        }
        (_, Value::Number(w)) if w.is_i64() || w.is_u64() => (got.as_f64() != w.as_f64()).then(differ).flatten(),
        (_, Value::Number(w)) => {
            let (g, w) = (got.as_f64(), w.as_f64().unwrap_or(f64::NAN));
            (!g.is_some_and(|g| g.is_finite() && (g - w).abs() <= (rel * w.abs().max(1.0)).max(abs))).then(differ).flatten()
        }
        _ => (got != want).then(differ).flatten(),
    }
}

/// The rows of a CSV text (RFC 4180: quoted fields may hold commas, quotes and line breaks) as
/// objects keyed by the header row; a field that reads as a number is one.
fn csv_rows(text: &str) -> Vec<Value> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let (mut row, mut field, mut quoted, mut chars) = (Vec::new(), String::new(), false, text.chars().peekable());
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            ('"', _) => quoted = !quoted,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\r', false) => {}
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut row));
            }
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        records.push(row);
    }
    let Some((head, rows)) = records.split_first() else { return Vec::new() };
    rows.iter()
        .map(|r| {
            let cell = |v: &String| v.parse::<f64>().ok().filter(|x| x.is_finite()).map_or_else(|| json!(v), |x| json!(x));
            Value::Object(head.iter().cloned().zip(r.iter().map(cell)).collect())
        })
        .collect()
}

/// Per layer of a DXF text's ENTITIES section, how many of each entity it has and the total
/// length of its curves (`length_mm`: lines, arcs, circles, ellipses and polylines; a spline makes
/// the layer's length null, as not measured): `{layer: {"LINE": n, …, "length_mm": l}}`.
fn dxf_layers(text: &str) -> Value {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter_map(|p| Some((*p.first()?, *p.get(1)?))).collect();
    let start = pairs.windows(2).position(|w| w[0] == ("0", "SECTION") && w[1] == ("2", "ENTITIES")).map_or(pairs.len(), |i| i + 2);
    let mut layers = serde_json::Map::new();
    let mut i = start;
    while let Some(&(code, kind)) = pairs.get(i) {
        if code != "0" || kind == "ENDSEC" {
            break;
        }
        let end = pairs.get(i + 1..).and_then(|r| r.iter().position(|p| p.0 == "0")).map_or(pairs.len(), |k| i + 1 + k);
        let group = pairs.get(i + 1..end).unwrap_or(&[]);
        let num = |c: &str| group.iter().find(|p| p.0 == c).and_then(|p| p.1.parse::<f64>().ok()).unwrap_or(0.0);
        let all = |c: &str| group.iter().filter(|p| p.0 == c).filter_map(|p| p.1.parse::<f64>().ok()).collect::<Vec<_>>();
        let layer = group.iter().find(|p| p.0 == "8").map_or("0", |p| p.1);
        let length = match kind {
            "LINE" => Some((num("11") - num("10")).det_hypot(num("21") - num("20"))),
            "CIRCLE" => Some(std::f64::consts::TAU * num("40")),
            "ARC" => Some(num("40") * (num("51") - num("50")).rem_euclid(360.0).to_radians()),
            "LWPOLYLINE" => {
                let mut pts: Vec<(f64, f64)> = all("10").into_iter().zip(all("20")).collect();
                if (num("70") as i64) & 1 == 1
                    && let Some(&p) = pts.first()
                {
                    pts.push(p);
                }
                Some(pts.windows(2).map(|w| (w[1].0 - w[0].0).det_hypot(w[1].1 - w[0].1)).sum())
            }
            "ELLIPSE" => {
                // Arc length of c + cos t·major + sin t·ratio·minor, t from 41 to 42, by Simpson's rule.
                let (a, b) = (num("11").det_hypot(num("21")), num("11").det_hypot(num("21")) * num("40"));
                let (t0, t1) = (num("41"), num("42"));
                let sweep = if t1 > t0 { t1 - t0 } else { t1 - t0 + std::f64::consts::TAU };
                let n = 4096;
                let speed = |t: f64| (a * t.det_sin()).det_hypot(b * t.det_cos());
                let h = sweep / n as f64;
                let weight = |k: usize| match k {
                    0 => 1.0,
                    k if k == n => 1.0,
                    k if k % 2 == 1 => 4.0,
                    _ => 2.0,
                };
                let sum: f64 = (0..=n).map(|k| speed(t0 + k as f64 * h) * weight(k)).sum();
                Some(sum * h / 3.0)
            }
            _ => None,
        };
        let entry = layers.entry(layer.to_string()).or_insert_with(|| json!({"length_mm": 0.0}));
        entry[kind] = json!(entry[kind].as_u64().unwrap_or(0) + 1);
        entry["length_mm"] = match (entry["length_mm"].as_f64(), length) {
            (Some(l), Some(more)) => json!(l + more),
            _ => Value::Null,
        };
        i = end;
    }
    Value::Object(layers)
}

/// The `files` check of the files a case wrote to `$OUT` (`out`): each `{path, json | csv | dxf}`
/// read and matched as [`json_mismatch`] does: `json` against the file's JSON, `csv` against its
/// rows ([`csv_rows`]), `dxf` against its layers ([`dxf_layers`]), a count there exact or an
/// inclusive range `[min, max]`. And the `results` check of the commands' own answers: each
/// `{step, pointer?, json, rel?, abs_mm?}`, the answer of the `step`th command (from 1, base
/// commands included), or its part at the JSON `pointer` (RFC 6901), matched against `json`,
/// a number within the entry's `rel` (or the case's) or its `abs_mm`.
fn output_checks(c: &mut Checks, want: &Value, out: &str, results: &[Value], rel: f64) {
    for f in want["files"].as_array().into_iter().flatten() {
        let path = f["path"].as_str().unwrap_or_default();
        let what = format!("file {path}");
        let text = match std::fs::read_to_string(std::path::Path::new(out).join(path)) {
            Ok(t) => t,
            Err(e) => {
                c.push(&what, json!(e.to_string()), json!("written"), false);
                continue;
            }
        };
        let (got, wanted) = if let Some(w) = f.get("json") {
            (serde_json::from_str::<Value>(&text).unwrap_or_else(|e| json!(format!("not JSON: {e}"))), w.clone())
        } else if let Some(w) = f.get("csv") {
            (Value::Array(csv_rows(&text)), w.clone())
        } else if let Some(w) = f.get("dxf") {
            let layers = dxf_layers(&text);
            // A count given as a range is in it: compare the count itself with the range's bounds.
            let mut w = w.clone();
            let mut ranged = Vec::new();
            for (layer, kinds) in w.as_object_mut().into_iter().flatten() {
                for (kind, n) in kinds.as_object_mut().into_iter().flatten() {
                    if let Some([lo, hi]) = n.as_array().and_then(|r| <[Value; 2]>::try_from(r.clone()).ok()) {
                        let g = layers[layer.as_str()][kind.as_str()].as_u64().unwrap_or(0);
                        ranged.push((format!("{layer}.{kind}"), g, lo.clone(), hi.clone()));
                        *n = json!(g);
                    }
                }
            }
            for (k, g, lo, hi) in ranged {
                let ok = lo.as_u64().is_some_and(|lo| g >= lo) && hi.as_u64().is_some_and(|hi| g <= hi);
                c.push(&format!("{what} {k}"), json!(g), json!([lo, hi]), ok);
            }
            // An entity the case names but the layer lacks counts 0.
            let mut got = layers;
            for (layer, kinds) in w.as_object().into_iter().flatten() {
                for kind in kinds.as_object().into_iter().flatten().map(|(k, _)| k) {
                    if got[layer.as_str()].get(kind.as_str()).is_none() && kind != "length_mm" {
                        got[layer.as_str()][kind.as_str()] = json!(0);
                    }
                }
            }
            (got, w)
        } else {
            c.push(&what, json!(f), json!("json, csv or dxf"), false);
            continue;
        };
        let miss = json_mismatch(&got, &wanted, rel, 0.0, "");
        c.push(&what, json!(miss.clone().unwrap_or_else(|| "matches".into())), wanted, miss.is_none());
    }
    for r in want["results"].as_array().into_iter().flatten() {
        let step = r["step"].as_u64().unwrap_or(0);
        let pointer = r["pointer"].as_str().unwrap_or("");
        let what = format!("result of step {step}{pointer}");
        let (rel, abs) = (r["rel"].as_f64().unwrap_or(rel), r["abs_mm"].as_f64().unwrap_or(0.0));
        let got = step.checked_sub(1).and_then(|i| results.get(i as usize));
        let miss = match got.map(|g| g.pointer(pointer)) {
            Some(Some(g)) => json_mismatch(g, &r["json"], rel, abs, ""),
            Some(None) => Some(format!("no {pointer} in step {step}'s answer")),
            None => Some(format!("no step {step} of {}", results.len())),
        };
        c.push(&what, json!(miss.clone().unwrap_or_else(|| "matches".into())), r["json"].clone(), miss.is_none());
    }
}

/// The word a `surface_types` check names a face's surface by, as the record holds it: an
/// analytic kind, `ball_patch` (a corner's patch on a sphere), `bspline` (a B-spline or NURBS
/// surface), `revolution` (a revolved curve) or `blend` (a round by its definition, on its net).
fn surface_word(s: &solidcraft_engine::kernel::api::record::brep::Surface) -> &'static str {
    use solidcraft_engine::kernel::api::record::brep::Surface as S;
    match s {
        S::Plane { .. } | S::PlaneThrough { .. } => "plane",
        S::Cylinder { .. } => "cylinder",
        S::Cone { .. } => "cone",
        S::Sphere { .. } => "sphere",
        S::BallPatch { .. } => "ball_patch",
        S::Torus { .. } => "torus",
        S::Spline { .. } | S::RationalSpline { .. } => "bspline",
        S::PlacedRevolution { .. } => "revolution",
        S::Blend { .. } => "blend",
        S::Sweep { .. } => "sweep",
    }
}

/// A B-spline face's two directions as `[degree, spans]` (spans: the distinct knot intervals of
/// the modelled range), the lower first, so a surface parameterised the other way round reads the
/// same. `None` for a surface that is not a B-spline. A blend face is read on its net, its NURBS
/// form.
fn spline_shape(s: &solidcraft_engine::kernel::api::record::brep::Surface) -> Option<[[u64; 2]; 2]> {
    use solidcraft_engine::kernel::api::record::brep::Surface as S;
    let (u, v, nu, nv) = match s {
        S::Spline { u_knots, v_knots, points } => (u_knots, v_knots, points.len(), points.first().map_or(0, Vec::len)),
        S::RationalSpline { u_knots, v_knots, homogeneous } => (u_knots, v_knots, homogeneous.len(), homogeneous.first().map_or(0, Vec::len)),
        _ => return None,
    };
    let dir = |k: &[f64], n: usize| -> Option<[u64; 2]> {
        let p = k.len().checked_sub(n + 1)?;
        let inner = k.get(p..=n)?;
        let spans = inner.windows(2).filter(|w| w[1] > w[0]).count();
        Some([p as u64, spans as u64])
    };
    let (a, b) = (dir(u, nu)?, dir(v, nv)?);
    Some(if a <= b { [a, b] } else { [b, a] })
}

/// The `splines` check: every B-spline face of the bodies matches one entry of `want` and every
/// entry one face (`{degree: [p, q], spans?: [m, n]}`, in either order of directions; without
/// `spans` only the degrees are graded). `Ok(got)` with what the faces are, `ok` when they match.
fn splines_match(faces: &[[[u64; 2]; 2]], want: &Value) -> Result<(Value, bool), String> {
    let list = want.as_array().ok_or("`splines` must be a list of {degree: [p, q], spans?: [m, n]}")?;
    let pair = |v: &Value| -> Option<[u64; 2]> { Some([v.get(0)?.as_u64()?, v.get(1)?.as_u64()?]) };
    let mut left: Vec<[[u64; 2]; 2]> = faces.to_vec();
    let mut ok = true;
    for w in list {
        let degree = w.get("degree").and_then(pair).ok_or("each `splines` entry needs `degree: [p, q]`")?;
        let spans = match w.get("spans").filter(|s| !s.is_null()) {
            Some(s) => Some(pair(s).ok_or("`spans` must be [m, n]")?),
            None => None,
        };
        let fits = |f: &[[u64; 2]; 2]| {
            let mine = |d: [u64; 2], s: Option<[u64; 2]>| f[0][0] == d[0] && f[1][0] == d[1] && s.is_none_or(|s| f[0][1] == s[0] && f[1][1] == s[1]);
            mine(degree, spans) || mine([degree[1], degree[0]], spans.map(|s| [s[1], s[0]]))
        };
        match left.iter().position(fits) {
            Some(i) => {
                left.remove(i);
            }
            None => ok = false,
        }
    }
    let got: Vec<Value> = faces.iter().map(|f| json!({"degree": [f[0][0], f[1][0]], "spans": [f[0][1], f[1][1]]})).collect();
    Ok((json!(got), ok && left.is_empty()))
}

/// Largest sine of the angle between a construction's direction (an axis's, a plane's normal)
/// and the case's: either way along it.
const CONSTRUCT_DIR_TOL: f64 = 1e-6;

/// The `construction` check: each named construction plane, axis or point, as the timeline
/// evaluated it, is the case's: a point within `tol` (mm); an axis whose direction is parallel to
/// `dir` (either way) and whose line passes within `tol` of `through`; a plane whose normal is
/// parallel to `normal` (either way) and which passes within `tol` of `through`. An axis or plane
/// is graded as the line or plane it is, never by the origin it happens to keep.
fn check_construction(s: &solidcraft_engine::Session, want: &Value, tol: f64, c: &mut Checks) {
    use cad_values::Vec3;
    use solidcraft_engine::view::{construction_axes, construction_planes, construction_points};
    let Some(named) = want.as_object() else {
        c.push("construction", json!("`construction` must map names to {point} | {axis} | {plane}"), json!("an object"), false);
        return;
    };
    let vec = |v: &Value| v3(v).map(Vec3::from);
    let parallel = |a: Vec3, b: Vec3| a.normalized().zip(b.normalized()).is_some_and(|(a, b)| a.cross(b).len() <= CONSTRUCT_DIR_TOL);
    for (name, w) in named {
        let what = format!("construction {name}");
        let (got, ok) = if let Some(p) = w.get("point").and_then(vec) {
            match construction_points(s).into_iter().find(|x| &x.1 == name) {
                Some((_, _, q)) => (json!({"point": q}), q.dist(p) <= tol),
                None => (json!("no such construction point"), false),
            }
        } else if let Some((through, dir)) = w.get("axis").and_then(|a| vec(&a["through"]).zip(vec(&a["dir"]))) {
            match construction_axes(s).into_iter().find(|x| &x.1 == name) {
                Some((_, _, o, d)) => {
                    let off = d.normalized().map(|u| (through - o) - u * (through - o).dot(u)).map_or(f64::INFINITY, Vec3::len);
                    (json!({"axis": {"origin": o, "dir": d, "through_off_mm": off}}), parallel(d, dir) && off <= tol)
                }
                None => (json!("no such construction axis"), false),
            }
        } else if let Some((through, normal)) = w.get("plane").and_then(|p| vec(&p["through"]).zip(vec(&p["normal"]))) {
            match construction_planes(s).into_iter().find(|x| &x.1 == name) {
                Some((_, _, pl)) => {
                    let n = pl.normal();
                    let off = n.normalized().map_or(f64::INFINITY, |u| (through - pl.origin).dot(u).abs());
                    (json!({"plane": {"origin": pl.origin, "normal": n, "through_off_mm": off}}), parallel(n, normal) && off <= tol)
                }
                None => (json!("no such construction plane"), false),
            }
        } else {
            (json!("give {point: [x,y,z]}, {axis: {through, dir}} or {plane: {through, normal}}"), false)
        };
        c.push(&what, got, w.clone(), ok);
    }
}

fn unsupported(e: &str) -> bool {
    e.contains("not supported yet") || solidcraft_engine::kernel::blend_too_large(e)
}

/// A panic caught by the engine or the kernel guard.
fn crashed(e: &str) -> bool {
    e.contains("internal error") || e.contains("panicked")
}

fn case_name(dir: &str) -> (String, String) {
    let p = std::path::Path::new(dir);
    let name = |q: Option<&std::path::Path>| q.and_then(|q| q.file_name()).map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    (name(p.parent()), name(Some(p)))
}

/// The area a polygon of `[x, y]` points encloses (shoelace), unsigned.
fn polygon_area(points: &Value) -> f64 {
    let pts: Vec<(f64, f64)> = points.as_array().into_iter().flatten().filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?))).collect();
    pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.0
}

/// The `flat_pattern` check, against the script's last `sheet.flat_pattern` result: `size_mm`
/// ([w, h] of the outline), `area_mm2` (the outline loops' area less the cut-outs') and
/// `bend_lines` ([[x, y], [x, y]] each, the bends' centre lines in flat coordinates, every one
/// matched to its own one of the result's, either way round, and as many of them).
fn flat_pattern_checks(c: &mut Checks, want: &Value, results: &[Value], rel: f64, abs: f64) {
    let Some(got) = results.iter().rev().find(|r| r.get("flat_size_mm").is_some()) else {
        c.push("flat_pattern", json!("no sheet.flat_pattern result"), want.clone(), false);
        return;
    };
    if let Some(w) = want.get("size_mm").and_then(Value::as_array) {
        let g = &got["flat_size_mm"];
        let ok = w.len() == 2
            && (0..2).all(|k| match (g.get(k).and_then(Value::as_f64), w.get(k).and_then(Value::as_f64)) {
                (Some(g), Some(w)) => (g - w).abs() <= abs,
                _ => false,
            });
        c.push("flat_pattern.size_mm", json!([g.get(0), g.get(1)]), json!(w), ok);
    }
    if let Some(w) = want.get("area_mm2").and_then(Value::as_f64) {
        let loops = |k: &str| got[k].as_array().into_iter().flatten().map(polygon_area).sum::<f64>();
        c.rel("flat_pattern.area_mm2", loops("outline") - loops("cutouts"), Some(w), rel);
    }
    if let Some(w) = want.get("bend_lines").and_then(Value::as_array) {
        let line = |v: &Value| -> Option<[f64; 4]> {
            let (a, b) = (v.get(0)?, v.get(1)?);
            Some([a.get(0)?.as_f64()?, a.get(1)?.as_f64()?, b.get(0)?.as_f64()?, b.get(1)?.as_f64()?])
        };
        let mut left: Vec<[f64; 4]> = got["bends"].as_array().into_iter().flatten().filter_map(|b| line(&json!([b["start"], b["end"]]))).collect();
        let got_lines = json!(left.iter().map(|l| [[l[0], l[1]], [l[2], l[3]]]).collect::<Vec<_>>());
        let near = |p: [f64; 4], q: [f64; 4]| (0..4).all(|k| (p[k] - q[k]).abs() <= abs);
        let mut ok = left.len() == w.len();
        for l in w.iter().map(line) {
            let found = l.and_then(|l| left.iter().position(|g| near(*g, l) || near(*g, [l[2], l[3], l[0], l[1]])));
            match found {
                Some(i) => {
                    left.swap_remove(i);
                }
                None => ok = false,
            }
        }
        c.push("flat_pattern.bend_lines", got_lines, json!(w), ok);
    }
}

/// [`check_case_in`], and with `export` the case's corpus entry written under it
/// ([`crate::kernel_cases_export`]).
fn check_case(
    dir: &str,
    dumps: Option<&std::path::Path>,
    validation: solidcraft_engine::kernel::Validation,
    export: Option<&std::path::Path>,
) -> Value {
    let mut capture = export.map(|_| crate::kernel_cases_export::Capture::default());
    let out = check_case_in(dir, dumps, validation, capture.as_mut());
    if let (Some(root), Some(capture)) = (export, capture)
        && let Err(e) = crate::kernel_cases_export::write(root, dir, &out, capture)
    {
        let mut out = out;
        out["export_error"] = json!(e);
        return out;
    }
    out
}

/// One case run and graded. With `capture`, the kernel operations its commands make are traced
/// and kept there with the bodies the case ends with.
fn check_case_in(
    dir: &str,
    dumps: Option<&std::path::Path>,
    validation: solidcraft_engine::kernel::Validation,
    mut capture: Option<&mut crate::kernel_cases_export::Capture>,
) -> Value {
    let (area, name) = case_name(dir);
    let mut out = json!({"case": name, "area": area, "kernel": kernel()});
    let want = match read_json(&format!("{dir}/expected.json")) {
        Ok(w) => w,
        Err(e) => {
            out["status"] = json!("fail");
            out["error"] = json!(format!("expected.json: {e}"));
            return out;
        }
    };
    out["sources"] = want["sources"].clone();
    // A capability SolidCraft doesn't have yet (no command or parameter for it): recorded as a
    // case so the gap is visible, never run against a stand-in.
    if let Some(missing) = want["missing"].as_str() {
        out["status"] = json!("unsupported");
        out["error"] = json!(missing);
        return out;
    }
    let scratch = match Scratch::new(&area, &name) {
        Ok(o) => o,
        Err(e) => {
            out["status"] = json!("fail");
            out["error"] = json!(e);
            return out;
        }
    };
    let scratch_dir = scratch.0.to_string_lossy().to_string();
    let commands = match read_json(&format!("{dir}/recipe.json")).and_then(|r| script(dir, &scratch_dir, &r)) {
        Ok(s) => s,
        Err(e) => {
            out["status"] = json!("fail");
            out["error"] = json!(format!("recipe.json: {e}"));
            return out;
        }
    };
    // `refused`: only a clean refusal is right; `solid_or_refused`: a clean refusal, or a result
    // graded as usual (where the geometry has no manifold answer, such as bodies touching along a
    // curve only).
    let outcome = want["outcome"].as_str().unwrap_or("solid");
    let refused = outcome == "refused";
    let may_refuse = refused || outcome == "solid_or_refused";
    // The kernel calls that fail in this case leave their inputs in its own folder.
    if let Some(root) = dumps {
        let folder = root.join(format!("{area}-{name}"));
        if let Err(e) = std::fs::create_dir_all(&folder) {
            out["status"] = json!("fail");
            out["error"] = json!(format!("--dumps: {}: {e}", folder.display()));
            return out;
        }
        solidcraft_engine::kernel::smlib_dump_dir(Some(&folder));
    }
    let mut s = solidcraft_engine::Session::default();
    s.set_validation(validation);
    // The commands' work as the profiler counts it (see `work`); recording costs one span per
    // kernel call, well under the run's timing noise.
    #[cfg(test)]
    let profiler = profiler_lock();
    let recording = solidcraft_engine::profile::enabled();
    solidcraft_engine::profile::set_enabled(true);
    let mark = solidcraft_engine::profile::mark();
    // The fallbacks counted before this case: the process counts across every case it runs.
    let fell_before: std::collections::BTreeMap<String, u64> = solidcraft_engine::kernel::held_kernel::fallbacks().into_iter().collect();
    #[cfg(feature = "solidcore-attempts")]
    let _ = solidcraft_engine::kernel::blend_attempts_jsonl();
    let clock = std::time::Instant::now();
    if capture.is_some() {
        solidcraft_engine::kernel::smlib_trace::start();
    }
    let ran = s.run_script(&commands);
    // The trace ends with the commands: grading reads the bodies through the kernel too.
    if let Some(c) = &mut capture {
        c.events = solidcraft_engine::kernel::smlib_trace::finish();
        c.ran = Some(match &ran {
            Ok(_) => s.world_state().map(|w| w.bodies.iter().map(|b| (b.name.clone(), b.body.record().clone())).collect()).map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        });
    }
    // The commands' own time, without process start or grading: the ladder's timing golden.
    out["seconds"] = json!(clock.elapsed().as_secs_f64());
    // The construction paths the commands' blends tried, each with its time and outcome
    // (`solidcore::attempts`, feature `solidcore-attempts`); grading's own blends are not counted.
    #[cfg(feature = "solidcore-attempts")]
    {
        let tried: Vec<Value> = solidcraft_engine::kernel::blend_attempts_jsonl().lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        if !tried.is_empty() {
            out["attempts"] = json!(tried);
        }
    }
    // On another kernel, what of the commands' work fell back to solidcore, by kind (the rig's
    // `--strict` grades on it); nothing on solidcore.
    let fallbacks: std::collections::BTreeMap<String, u64> = solidcraft_engine::kernel::held_kernel::fallbacks()
        .into_iter()
        .filter_map(|(what, n)| {
            let own = n.saturating_sub(fell_before.get(&what).copied().unwrap_or(0));
            (own > 0).then_some((what, own))
        })
        .collect();
    if !fallbacks.is_empty() {
        out["fallbacks"] = json!(fallbacks);
    }
    // Grading is not the commands' work: recording stops here unless it was on before the case.
    let spent = mark.report();
    solidcraft_engine::profile::set_enabled(recording);
    #[cfg(test)]
    drop(profiler);
    if let Some(w) = work(&spent) {
        out["work"] = w;
    }
    let answers = match (ran, may_refuse) {
        (Err(e), _) if crashed(&e.to_string()) => {
            out["status"] = json!("crash");
            out["error"] = json!(e.to_string());
            return out;
        }
        (Err(e), true) => {
            // The right answer is a clean refusal, for the reason the case gives: a `refused`
            // case names it (`refusal`, a part of the message), so a failure for another reason
            // (an SMLib status) is not taken for it.
            let e = e.to_string();
            out["refused_with"] = json!(e);
            match want["refusal"].as_str() {
                Some(why) if !e.contains(why) => {
                    out["status"] = json!("fail");
                    out["error"] = json!(format!("refused, but not because {why:?}: {e}"));
                }
                None if refused => {
                    out["status"] = json!("fail");
                    out["error"] = json!(format!("refused ({e}), but expected.json gives no `refusal`: the reason it must be refused for"));
                }
                _ => out["status"] = json!("pass"),
            }
            return out;
        }
        (Err(e), false) => {
            let e = e.to_string();
            out["status"] = json!(if unsupported(&e) { "unsupported" } else { "fail" });
            out["error"] = json!(e);
            return out;
        }
        (Ok(_), true) if refused => {
            out["status"] = json!("fail");
            out["error"] = json!("succeeded where the case expects a refusal");
            return out;
        }
        (Ok(r), _) => r,
    };

    // Every body in the world, imported components included.
    let world = match s.world_state() {
        Ok(w) => w,
        Err(e) => {
            out["status"] = json!("fail");
            out["error"] = json!(e.to_string());
            return out;
        }
    };
    out["features"] = feature_results(&s);
    // This build's number for every family, which a saved tag's numbers are held against.
    out["result_versions"] = solidcraft_engine::kernel::result_versions::RESULT_VERSIONS
        .iter()
        .map(|(f, v)| (f.name().to_string(), json!(v)))
        .collect::<serde_json::Map<_, _>>()
        .into();
    let mut bodies = Vec::new();
    let mut c = Checks { list: Vec::new(), pass: true };
    let want_valid = want["valid"].as_bool().unwrap_or(true);
    // Shells: the total where the case gives it (a body with a void, or several lumps in one
    // body), else one per body.
    let want_shells = want["shells"].as_u64();
    let mut shells = 0u64;
    let mut mesh_tally = MeshTally::default();
    // What the faces lie on and the edges only one face uses, over every body, as the records
    // hold them: for `surface_types`, `splines` and `boundary_edges`.
    let (mut kinds, mut spline_faces, mut boundary) = (std::collections::BTreeSet::new(), Vec::new(), 0u64);
    // The largest edge or vertex tolerance the results carry (mm): the gap their kernel had to
    // declare, the comparison table's accuracy measure (`docs/design/kernel-layer.md` §8).
    let mut worst_tolerance = 0.0f64;
    // The largest gap the shared check measures in the results (mm), whatever they declare: the
    // table's measured accuracy. `None` once a result cannot be measured.
    let mut worst_gap = Some(0.0f64);
    for b in &world.bodies {
        let record = b.body.record();
        let declared = record.edges.iter().map(|e| e.tolerance).chain(record.vertices.iter().map(|v| v.tolerance));
        worst_tolerance = declared.filter(|t| t.is_finite()).fold(worst_tolerance, f64::max);
        if !b.body.is_mesh() {
            worst_gap = match solidcraft_engine::kernel::largest_gap(&b.body) {
                Ok(gap) => worst_gap.map(|w| gap.map_or(w, |g| if g.is_nan() { f64::INFINITY } else { w.max(g) })),
                Err(_) => None,
            };
        }
        for f in &record.faces {
            kinds.insert(surface_word(&f.surface));
            // A blend's or a sweep's net is its NURBS form: the spline check reads its degrees there.
            let net = match &f.surface {
                solidcraft_engine::kernel::api::record::brep::Surface::Blend { .. }
                | solidcraft_engine::kernel::api::record::brep::Surface::Sweep { .. } => f.nurbs.as_deref(),
                _ => None,
            };
            spline_faces.extend(spline_shape(net.unwrap_or(&f.surface)));
        }
        boundary += record.edges.iter().filter(|e| e.uses.len() == 1).count() as u64;
    }
    for b in &world.bodies {
        let m = match solidcraft_engine::kernel::measure(&b.body) {
            Ok(m) => m,
            Err(e) => {
                c.push("measure", json!(format!("{}: {e}", b.name)), json!("measurable"), false);
                continue;
            }
        };
        bodies.push(json!({
            "volume_mm3": m.volume, "area_mm2": m.area, "center_of_mass": m.centroid,
            "bbox": {"min": m.bbox.min, "max": m.bbox.max},
            "faces": m.merged.faces, "edges": m.merged.edges, "vertices": m.merged.vertices,
        }));
        shells += m.shells as u64;
        // Every body's mesh, graded by `watertight` where the case asks and always counted in
        // `mesh`: how dense the output is and whether it is closed, which a comparison of two
        // builds reads (a mesh that turns 15 times denser or opens up is a regression, #25995).
        // One mesh serves both, at the case's tolerance, else the watertight check's, else a
        // coarser one that is enough to compare.
        let default_tol = if want["watertight"].as_bool() == Some(true) { MESH_TOL } else { TALLY_TOL };
        let tol = want["tolerance"]["mesh_mm"].as_f64().unwrap_or(default_tol);
        let meshed = b.body.mesh(&solidcraft_engine::kernel::MeshTolerance::chord(tol)).map(|mesh| {
            let (open, over) = open_edges(&mesh.positions, &mesh.triangles, want["tolerance"]["weld_mm"].as_f64().unwrap_or(1e-4));
            (mesh.triangles.len(), open, over)
        });
        match &meshed {
            Ok((triangles, open, over)) => {
                mesh_tally.triangles += *triangles as u64;
                mesh_tally.open_edges += *open as u64;
                mesh_tally.over_shared_edges += *over as u64;
            }
            Err(_) => mesh_tally.unmeshed += 1,
        }
        if want["watertight"].as_bool() == Some(true) {
            let (open, over) = match meshed {
                Ok((_, open, over)) => (open, over),
                Err(e) => {
                    c.push("watertight", json!(format!("{}: {e}", b.name)), json!("no open edges"), false);
                    continue;
                }
            };
            c.push(
                "watertight",
                json!(format!("{}: {open} open, {over} over-shared mesh edges", b.name)),
                json!("no open edges"),
                open == 0 && over == 0,
            );
        }
        // The order every blend seam reaches, as Continuity Analysis measures it.
        for wanted in continuity_wants(&want["continuity"]) {
            match wanted {
                Ok((edges, o, exact)) => {
                    let which = if edges.is_array() { "picked" } else { edges.as_str().unwrap_or("blend") };
                    let need = format!("{} {} at every {which} seam", if exact { "exactly" } else { ">=" }, o.as_str());
                    match continuity_order(b, o, edges, exact) {
                        Ok((got, ok)) => c.push("continuity_order", got, json!(need), ok),
                        Err(e) => c.push("continuity_order", json!(format!("{}: {e}", b.name)), json!(need), false),
                    }
                }
                Err(e) => c.push("continuity_order", json!(e), json!("an order"), false),
            }
        }
        // Curvature continuity across the seams round a point: the worst jump clear of the
        // seams' turns must be within the case's bound.
        if let Some(cont) = want.get("continuity").filter(|c| !c.is_null() && c.get("order").is_none() && c.get("seams").is_none()) {
            let (near, within, clear, bound) =
                (v3(&cont["near"]), cont["within_mm"].as_f64(), cont["clear_mm"].as_f64(), cont["curvature_jump_per_mm"].as_f64());
            match (near, within, clear, bound) {
                (Some(near), Some(within), Some(clear), Some(bound)) => match curvature_jumps(&b.body, near, within, clear) {
                    Ok(got) => {
                        let ok = got["seams"].as_u64().unwrap_or(0) > 0
                            && got["stations_clear"].as_u64().unwrap_or(0) > 0
                            && got["worst_clear_per_mm"].as_f64().is_some_and(|w| w <= bound);
                        c.push("curvature_jump", got, json!({"worst_clear_per_mm": format!("<= {bound}")}), ok);
                    }
                    Err(e) => c.push("curvature_jump", json!(format!("{}: {e}", b.name)), json!("measurable"), false),
                },
                _ => c.push("curvature_jump", json!("continuity needs near, within_mm, clear_mm and curvature_jump_per_mm"), json!("a bound"), false),
            }
        }
        if want_valid {
            // Closed shells, and every validity check this build has.
            if want_shells.is_none() {
                c.push("shells", json!(format!("{}: {}", b.name, m.shells)), json!(1), m.shells == 1);
            }
            let v = solidcraft_engine::kernel::validity(&b.body);
            c.push("record_valid", json!(v.record.clone().err().unwrap_or_else(|| "ok".into())), json!("ok"), v.record.is_ok());
            match &v.smlib {
                Some(solidcraft_engine::kernel::SmlibCheck::Valid) => c.push("smlib_check", json!("ok"), json!("ok"), true),
                Some(solidcraft_engine::kernel::SmlibCheck::Invalid(e)) => c.push("smlib_check", json!(e), json!("ok"), false),
                // No verdict: the record can't be built in SMLib yet. Shown, not graded.
                Some(solidcraft_engine::kernel::SmlibCheck::NotSupported(e)) => {
                    c.push("smlib_check", json!(format!("no verdict: {e}")), json!("ok"), true)
                }
                None => {}
            }
        }
    }
    let got = totals(&json!({"bodies": bodies}));
    let (edges, vertices): (u64, u64) =
        bodies.iter().fold((0, 0), |(e, v), b| (e + b["edges"].as_u64().unwrap_or(0), v + b["vertices"].as_u64().unwrap_or(0)));
    // What the kernel made, graded or not: the ladder's golden records it per kernel.
    out["measured"] = json!({
        "body_count": got.body_count, "faces": got.faces, "edges": edges, "vertices": vertices,
        "volume_mm3": got.volume, "area_mm2": got.area,
    });
    out["mesh"] = mesh_tally.to_json();
    let has = |k: &str| want.get(k).is_some_and(|v| !v.is_null());
    let rel = want["tolerance"]["rel"].as_f64().unwrap_or(REL_TOL);
    let diag = |b: ([f64; 3], [f64; 3])| ((b.1[0] - b.0[0]).det_powi(2) + (b.1[1] - b.0[1]).det_powi(2) + (b.1[2] - b.0[2]).det_powi(2)).sqrt();
    let want_bbox = v3(&want["bbox"]["min"]).zip(v3(&want["bbox"]["max"]));
    let abs = want["tolerance"]["abs_mm"].as_f64().unwrap_or_else(|| ABS_FRAC * want_bbox.map(diag).unwrap_or_else(|| diag(got.bbox)).max(1.0));
    // A count is exact, or an inclusive range `[min, max]` where the geometry only bounds it.
    let count = |c: &mut Checks, k: &str, g: u64| {
        if has(k) {
            let ok = match want[k].as_array() {
                Some(r) => r.first().and_then(Value::as_u64).is_some_and(|lo| g >= lo) && r.get(1).and_then(Value::as_u64).is_some_and(|hi| g <= hi),
                None => want[k].as_u64() == Some(g),
            };
            c.push(k, json!(g), want[k].clone(), ok);
        }
    };
    count(&mut c, "body_count", got.body_count as u64);
    count(&mut c, "shells", shells);
    count(&mut c, "faces", got.faces);
    count(&mut c, "edges", edges);
    count(&mut c, "vertices", vertices);
    // A measure is a value within `rel`, or an inclusive range `[min, max]` where analysis only
    // bounds it (a cut removes at most its tool's volume): solidcore's replay grades by the same rule.
    let measure = |c: &mut Checks, k: &str, g: f64| {
        if has(k) {
            c.push(k, json!(g), want[k].clone(), meets(&want[k], g, rel));
        }
    };
    measure(&mut c, "volume_mm3", got.volume);
    measure(&mut c, "area_mm2", got.area);
    if has("center_of_mass") {
        c.vec("center_of_mass", got.com, v3(&want["center_of_mass"]), abs);
    }
    if has("bbox") {
        c.vec("bbox.min", got.bbox.0, want_bbox.map(|b| b.0), abs);
        c.vec("bbox.max", got.bbox.1, want_bbox.map(|b| b.1), abs);
    }
    output_checks(&mut c, &want, &scratch_dir, &answers, rel);
    count(&mut c, "boundary_edges", boundary);
    if has("surface_types") {
        // The set of surface kinds the faces lie on, exactly: none missing, none extra.
        let want_kinds: std::collections::BTreeSet<&str> = want["surface_types"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let ok = want_kinds == kinds.iter().copied().collect();
        c.push("surface_types", json!(kinds), want["surface_types"].clone(), ok);
    }
    if has("splines") {
        match splines_match(&spline_faces, &want["splines"]) {
            Ok((got, ok)) => c.push("splines", got, want["splines"].clone(), ok),
            Err(e) => c.push("splines", json!(e), want["splines"].clone(), false),
        }
    }
    // With no body and no `bbox` the diagonal is not finite: positions then take ABS_FRAC of 1 mm.
    let pos_tol = if abs.is_finite() { abs } else { ABS_FRAC };
    if has("construction") {
        check_construction(&s, &want["construction"], pos_tol, &mut c);
    }
    if has("flat_pattern") {
        flat_pattern_checks(&mut c, &want["flat_pattern"], &answers, rel, abs);
    }
    out["status"] = json!(if c.pass { "pass" } else { "fail" });
    out["checks"] = json!(c.list);
    out["worst_tolerance"] = json!(worst_tolerance);
    out["worst_gap"] = json!(worst_gap);
    out
}

fn report(args: &[String], results: &[Value]) {
    if args.iter().any(|a| a == "--json") {
        println!("{}", serde_json::to_string_pretty(&Value::Array(results.to_vec())).unwrap_or_default());
        return;
    }
    for r in results {
        println!("{}", report_line(r));
    }
}

/// One case's line of the plain-text report: its status, area, case and kernel, its error, an
/// export that was asked for and not written (#21933), and the checks that failed.
fn report_line(r: &Value) -> String {
    let detail: Vec<String> = r["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| !c["ok"].as_bool().unwrap_or(false))
        .map(|c| format!("{} got {} want {}", c["check"].as_str().unwrap_or(""), c["got"], c["want"]))
        .collect();
    let err = r["error"].as_str().map(|e| format!(" ({e})")).unwrap_or_default();
    let export = r["export_error"].as_str().map(|e| format!(" (not exported: {e})")).unwrap_or_default();
    format!(
        "{} {}/{} [{}]{err}{export}{}",
        r["status"].as_str().unwrap_or("?").to_uppercase(),
        r["area"].as_str().unwrap_or(""),
        r["case"].as_str().unwrap_or(""),
        r["kernel"].as_str().unwrap_or(""),
        if detail.is_empty() { String::new() } else { format!(": {}", detail.join("; ")) }
    )
}

/// What makes `run` fail: the cases that failed or crashed, and the cases whose asked-for export
/// was not written (#21933), so a script that exports cases notices the missing file.
fn failures(results: &[Value]) -> Option<String> {
    let bad = results.iter().filter(|r| matches!(r["status"].as_str(), Some("fail" | "crash"))).count();
    let unexported = results.iter().filter(|r| r.get("export_error").is_some()).count();
    match (bad, unexported) {
        (0, 0) => None,
        (bad, 0) => Some(format!("{bad} kernel case(s) failed")),
        (0, n) => Some(format!("{n} kernel case(s) not exported")),
        (bad, n) => Some(format!("{bad} kernel case(s) failed; {n} not exported")),
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    kernel_known()?;
    let dirs: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if dirs.is_empty() {
        return Err("kernel-cases: give one or more case directories (each with recipe.json and expected.json)".into());
    }
    // `--dumps=DIR`: each case's failing SMLib calls leave their inputs in DIR/<area>-<case>.
    let dumps = args.iter().find_map(|a| a.strip_prefix("--dumps=")).map(std::path::PathBuf::from);
    if dumps.as_ref().is_some_and(|d| d.as_os_str().is_empty()) {
        return Err("kernel-cases: --dumps= needs a folder".into());
    }
    // `--validation=MODE`: the cases' features are checked under MODE (each_step, each_feature,
    // off; default each_feature, the app's default).
    let validation = match args.iter().find_map(|a| a.strip_prefix("--validation=")) {
        Some(m) => solidcraft_engine::kernel::Validation::parse(m)
            .ok_or_else(|| format!("kernel-cases: --validation= must be each_step, each_feature or off, not `{m}`"))?,
        None => solidcraft_engine::kernel::Validation::default(),
    };
    // `--certify=off`: the cases' designs are built as a design with "Certify geometry" off is
    // (sampled bounds), for comparing the two; default on, every proof (the rig's own mode).
    match args.iter().find_map(|a| a.strip_prefix("--certify=")) {
        None | Some("on") => {}
        Some("off") => solidcraft_engine::kernel::rigor::follow_designs(),
        Some(m) => return Err(format!("kernel-cases: --certify= must be on or off, not `{m}`")),
    }
    // `--export=DIR`: each case's kernel operations, their input records and its expected values
    // go to DIR/<area>/<case>.json, the corpus for solidcore's rig.
    let export = args.iter().find_map(|a| a.strip_prefix("--export=")).map(std::path::PathBuf::from);
    if export.as_ref().is_some_and(|d| d.as_os_str().is_empty()) {
        return Err("kernel-cases: --export= needs a folder".into());
    }
    let results: Vec<Value> = dirs.iter().map(|d| check_case(d, dumps.as_deref(), validation, export.as_deref())).collect();
    if dumps.is_some() {
        solidcraft_engine::kernel::smlib_dump_dir(None);
    }
    report(args, &results);
    failures(&results).map_or(Ok(()), Err)
}

/// `g`, measured at SolidCraft's accuracy ([`MEASURE_ACCURACY`]), meets the case's expected
/// measure `want` at the relative tolerance `rel`: a value within `rel`, or the inclusive range
/// `[min, max]` ([`ExpectedMeasure::admits`], the rule solidcore's replay of the corpus grades
/// by). A `want` that is neither, such as a list without both ends, holds nothing.
fn meets(want: &Value, g: f64, rel: f64) -> bool {
    ExpectedMeasure::deserialize(want).is_ok_and(|w| w.admits(g, rel, MEASURE_ACCURACY))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    fn case_dir(root: &std::path::Path, name: &str, recipe: &Value) -> String {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("recipe.json"), recipe.to_string()).unwrap();
        d.to_string_lossy().to_string()
    }

    /// The work is counted per span and per category from the profiler's rows, every row once,
    /// and a build without the profiler reports none rather than zeros.
    #[test]
    fn work_counts_each_span_and_sums_them_per_category() {
        use solidcraft_engine::profile::{Report, Row};
        let row = |category, name, count| Row { category, name, count, self_time: std::time::Duration::from_micros(1234 * count), ..Row::default() };
        let spent = Report {
            compiled: true,
            rows: vec![
                row("solidcore", "smlib_boolean", 3),
                row("kernel", "boolean", 3),
                row("solidcore", "check", 2),
                row("command", "solid.box", 1),
            ],
            ..Report::default()
        };
        let w = work(&spent).unwrap();
        // Own time per span, to a tenth of a millisecond: 3 × 1.234 ms.
        assert_eq!(w["self_ms"]["solidcore smlib_boolean"], 3.7);
        assert_eq!(w["self_ms"]["command solid.box"], 1.2);
        assert_eq!(w["calls"], json!({"command": 1, "kernel": 3, "solidcore": 5}));
        assert_eq!(w["spans"]["solidcore smlib_boolean"], 3);
        assert_eq!(w["spans"]["solidcore check"], 2);
        assert_eq!(w["spans"].as_object().map(|o| o.len()), Some(4));
        assert!(work(&Report::default()).is_none());
    }

    /// A case's mesh counts sum over its bodies; a body that can't be meshed is counted apart.
    #[test]
    fn the_mesh_tally_reports_every_count() {
        let t = MeshTally { triangles: 120, open_edges: 2, over_shared_edges: 1, unmeshed: 1 };
        assert_eq!(t.to_json(), json!({"triangles": 120, "open_edges": 2, "over_shared_edges": 1, "unmeshed": 1}));
    }

    /// A case run through the rig carries its work and its mesh: a closed box makes 12 triangles
    /// (two per side) with no open edge, and its commands call into the kernel.
    #[test]
    fn a_case_reports_its_work_and_mesh() {
        solidcraft_engine_app::install();
        let root = std::env::temp_dir().join(format!("kc-work-{}", std::process::id()));
        let dir = case_dir(
            &root,
            "box",
            &json!({"commands": [{"command": "solid.box", "params": {"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}}]}),
        );
        std::fs::write(format!("{dir}/expected.json"), json!({"source": "analytic", "volume_mm3": 1000.0, "faces": 6}).to_string()).unwrap();
        let r = check_case(&dir, None, solidcraft_engine::kernel::Validation::default(), None);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(r["status"], "pass", "{r}");
        assert_eq!(r["mesh"]["triangles"], 12, "{r}");
        assert_eq!((&r["mesh"]["open_edges"], &r["mesh"]["over_shared_edges"], &r["mesh"]["unmeshed"]), (&json!(0), &json!(0), &json!(0)));
        // Other tests run cases at the same time and switch the process-wide profiler too, so only
        // the shape is checked here; the rig runs one case per process.
        if solidcraft_engine::profile::COMPILED {
            assert!(r["work"]["calls"].is_object() && r["work"]["spans"].is_object(), "{r}");
        }
    }

    /// The mesh counted for a case is at the case's own tolerance when it names one, at the
    /// watertight check's when it asks for one (one mesh serves both), and coarser otherwise, so
    /// counting costs little: the same cylinder gives fewer triangles without `watertight`.
    #[test]
    fn the_counted_mesh_is_coarse_unless_the_case_asks() {
        solidcraft_engine_app::install();
        let root = std::env::temp_dir().join(format!("kc-tally-{}", std::process::id()));
        let triangles = |name: &str, want: Value| {
            let dir = case_dir(
                &root,
                name,
                &json!({"commands": [{"command": "solid.cylinder", "params": {"base": [0, 0, 0], "radius": 20, "height": 10}}]}),
            );
            std::fs::write(format!("{dir}/expected.json"), want.to_string()).unwrap();
            let r = check_case(&dir, None, solidcraft_engine::kernel::Validation::default(), None);
            assert_eq!(r["mesh"]["open_edges"], 0, "{r}");
            r["mesh"]["triangles"].as_u64().unwrap()
        };
        let coarse = triangles("coarse", json!({"source": "analytic", "faces": 3}));
        let watertight = triangles("watertight", json!({"source": "analytic", "faces": 3, "watertight": true}));
        let named = triangles("named", json!({"source": "analytic", "faces": 3, "tolerance": {"mesh_mm": 0.1}}));
        let _ = std::fs::remove_dir_all(&root);
        assert!(coarse < watertight, "{coarse} vs {watertight}");
        assert_eq!(named, coarse, "0.1 mm named is the default's 0.1 mm");
    }

    #[test]
    fn base_commands_run_first_through_the_chain() {
        let root = std::env::temp_dir().join(format!("kernel-cases-base-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        case_dir(&root, "a", &json!({"commands": [{"command": "a", "params": {"file": "$OUT/a.step"}}]}));
        case_dir(&root, "b", &json!({"base": "../a", "commands": [{"command": "b"}]}));
        let c = case_dir(&root, "c", &json!({"base": "../b", "commands": [{"command": "c", "params": {"file": "$CASE/x"}}]}));
        let r = read_json(&format!("{c}/recipe.json")).unwrap();
        let s = script(&c, "/scratch", &r).unwrap();
        let ids: Vec<&str> = s["commands"].as_array().unwrap().iter().map(|c| c["command"].as_str().unwrap()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert_eq!(s["commands"][2]["params"]["file"], json!(format!("{c}/x")));
        // `$OUT` is the running case's scratch directory, in its bases too.
        assert_eq!(s["commands"][0]["params"]["file"], json!("/scratch/a.step"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A bicubic face of 4 × 3 spans and a bilinear one of one span: degrees and spans graded in
    /// either order of directions, spans only where given, and every face must be accounted for.
    #[test]
    fn splines_match_degrees_and_spans_in_either_order() {
        use solidcraft_engine::kernel::api::record::brep::Surface;
        let knots = |p: usize, spans: usize| -> Vec<f64> {
            let mut k = vec![0.0; p + 1];
            k.extend((1..spans).map(|i| i as f64));
            k.extend(vec![spans as f64; p + 1]);
            k
        };
        let face = |pu: usize, su: usize, pv: usize, sv: usize| Surface::Spline {
            u_knots: knots(pu, su),
            v_knots: knots(pv, sv),
            points: vec![vec![[0.0; 3]; pv + sv]; pu + su],
        };
        let faces: Vec<_> = [face(3, 4, 3, 3), face(1, 1, 1, 1)].iter().filter_map(spline_shape).collect();
        assert_eq!(faces[0], [[3, 3], [3, 4]]);
        let ok = |w: Value| splines_match(&faces, &w).unwrap().1;
        assert!(ok(json!([{"degree": [1, 1], "spans": [1, 1]}, {"degree": [3, 3], "spans": [4, 3]}])));
        assert!(ok(json!([{"degree": [3, 3]}, {"degree": [1, 1]}])));
        assert!(!ok(json!([{"degree": [3, 3], "spans": [4, 4]}, {"degree": [1, 1]}])), "wrong spans");
        assert!(!ok(json!([{"degree": [3, 3]}])), "a face left over");
        assert!(!ok(json!([{"degree": [3, 3]}, {"degree": [1, 1]}, {"degree": [1, 1]}])), "an entry with no face");
        assert!(splines_match(&faces, &json!([{"spans": [1, 1]}])).is_err());
        assert_eq!(spline_shape(&Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] }), None);
        assert_eq!(surface_word(&face(1, 1, 1, 1)), "bspline");
    }

    /// #21933: a case whose asked-for export was not written says so on its plain-text line and
    /// fails the run, though the case itself passed; a passing case that was exported does not.
    #[test]
    fn an_export_not_written_is_reported_and_fails_the_run() {
        let passed = json!({"status": "pass", "area": "", "case": "cases/5024", "kernel": "solidcore", "checks": []});
        let mut unexported = passed.clone();
        unexported["export_error"] = json!("cases/5024: not under tests/kernel-cases");
        assert_eq!(report_line(&passed), "PASS /cases/5024 [solidcore]");
        assert_eq!(report_line(&unexported), "PASS /cases/5024 [solidcore] (not exported: cases/5024: not under tests/kernel-cases)");
        assert_eq!(failures(std::slice::from_ref(&passed)), None);
        assert_eq!(failures(&[passed.clone(), unexported.clone()]).as_deref(), Some("1 kernel case(s) not exported"));
        let mut failed = passed;
        failed["status"] = json!("fail");
        assert_eq!(failures(&[failed.clone()]).as_deref(), Some("1 kernel case(s) failed"));
        assert_eq!(failures(&[failed, unexported]).as_deref(), Some("1 kernel case(s) failed; 1 not exported"));
    }

    /// A case's `$OUT` folder is gone once the case is graded, passed or failed, or could not be
    /// read. The box is read back from the file it wrote there, so the folder was used.
    #[test]
    fn a_case_leaves_no_scratch_folder() {
        let root = std::env::temp_dir().join(format!("solidcraft-kernel-cases-test-scratch-{}", std::process::id()));
        let recipe = json!({"commands": [
            {"command": "solid.box", "params": {"corner": [5, -10, 0], "length": 30, "width": 20, "height": 10, "body_name": "Block"}},
            {"command": "file.export_obj", "params": {"path": "$OUT/scratch-box.obj"}},
            {"command": "file.new", "params": {"name": "Reimported"}},
            {"command": "file.insert_mesh", "params": {"path": "$OUT/scratch-box.obj"}},
            {"command": "component.activate", "params": {"component": "scratch-box"}},
            {"command": "mesh.convert", "params": {"body": "Block"}},
        ]});
        let run = |name: &str, recipe: &Value, faces: u32| {
            let dir = case_dir(&root, name, recipe);
            std::fs::write(format!("{dir}/expected.json"), json!({"source": "analytic", "volume_mm3": 6000.0, "faces": faces}).to_string()).unwrap();
            let r = check_case(&dir, None, solidcraft_engine::kernel::Validation::default(), None);
            let (area, case) = case_name(&dir);
            let left = std::env::temp_dir().join(format!("solidcraft-kernel-cases-{}", std::process::id())).join(format!("{area}-{case}"));
            (r, left.exists())
        };
        let passed = run("passed", &recipe, 6);
        let failed = run("failed", &recipe, 7);
        let unread = run("unread", &json!({"base": "../no-such-case"}), 6);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(passed.0["status"], "pass", "{}", passed.0);
        assert_eq!(failed.0["status"], "fail", "{}", failed.0);
        assert!(unread.0["error"].as_str().is_some_and(|e| e.starts_with("recipe.json: ")), "{}", unread.0);
        assert_eq!((passed.1, failed.1, unread.1), (false, false, false));
    }

    /// Cases side by side: each removes its own folder only, and the last one the shared folder.
    #[test]
    fn the_shared_scratch_folder_goes_with_its_last_case() {
        let shared = std::env::temp_dir().join(format!("solidcraft-kernel-cases-test-shared-{}", std::process::id()));
        let a = Scratch::new_in(&shared, "area", "a").unwrap();
        let b = Scratch::new_in(&shared, "area", "b").unwrap();
        std::fs::write(a.0.join("a.obj"), "a").unwrap();
        std::fs::write(b.0.join("b.obj"), "b").unwrap();
        let of_a = a.0.clone();
        drop(a);
        assert!(!of_a.exists());
        assert!(b.0.join("b.obj").exists());
        drop(b);
        assert!(!shared.exists());
    }

    #[test]
    fn a_measure_range_holds_its_ends_and_nothing_outside() {
        let r = json!([22500.0, 24000.0]);
        assert!(meets(&r, 22500.0, 0.0) && meets(&r, 24000.0, 0.0) && meets(&r, 23000.0, 0.0));
        assert!(!meets(&r, 22499.9, REL_TOL) && !meets(&r, 24000.1, REL_TOL), "a range is not widened");
        assert!(!meets(&json!([1.0]), 1.0, REL_TOL), "one end is no range");
        assert!(!meets(&json!([1.0, 2.0, 3.0]), 1.5, REL_TOL), "three ends are no range");
        // a value is met within `rel` of its size: 5600 mm² takes 5594.4 to 5605.6, not 5520
        assert!(meets(&json!(5600.0), 5605.6, REL_TOL) && !meets(&json!(5600.0), 5520.0, REL_TOL));
        assert!(!meets(&json!("5600"), 5600.0, REL_TOL), "a string is no measure");
    }

    #[test]
    fn json_parts_match_within_tolerance_and_whole_numbers_exactly() {
        let got = json!({"bends": [{"angle_deg": 90.00001, "direction": "up", "count": 3}], "extra": 1});
        assert_eq!(json_mismatch(&got, &json!({"bends": [{"angle_deg": 90.0, "direction": "up"}]}), 1e-3, 0.0, ""), None);
        assert!(json_mismatch(&got, &json!({"bends": [{"count": 4}]}), 1e-3, 0.0, "").is_some_and(|m| m.contains(".bends[0].count")));
        assert!(json_mismatch(&got, &json!({"bends": []}), 1e-3, 0.0, "").is_some_and(|m| m.contains("1 items, want 0")));
        assert!(json_mismatch(&got, &json!({"missing": 1}), 1e-3, 0.0, "").is_some_and(|m| m.contains("missing")));
        assert!(json_mismatch(&got, &json!({"bends": [{"direction": "down"}]}), 1e-3, 0.0, "").is_some());
    }

    #[test]
    fn csv_rows_are_keyed_by_the_header_and_read_quoted_fields() {
        let rows = csv_rows("body,angle_deg,note\r\n\"a, \"\"b\"\"\",90.5,x\r\n\"c\",180,\r\n");
        assert_eq!(rows, vec![json!({"body": "a, \"b\"", "angle_deg": 90.5, "note": "x"}), json!({"body": "c", "angle_deg": 180.0, "note": ""})]);
    }

    #[test]
    fn dxf_layers_count_entities_and_measure_their_length() {
        let pair = |c: &str, v: &str| format!("{c}\n{v}\n");
        let mut t = String::new();
        // A circle in the BLOCKS section is not an entity of the drawing.
        for (c, v) in [("0", "SECTION"), ("2", "BLOCKS"), ("0", "CIRCLE"), ("8", "CUT"), ("40", "9"), ("0", "ENDSEC")] {
            t += &pair(c, v);
        }
        t += &pair("0", "SECTION");
        t += &pair("2", "ENTITIES");
        for e in [
            vec![("0", "LINE"), ("8", "OUTLINE"), ("10", "0"), ("20", "0"), ("11", "3"), ("21", "4")],
            vec![("0", "ARC"), ("8", "OUTLINE"), ("10", "0"), ("20", "0"), ("40", "2"), ("50", "270"), ("51", "0")],
            vec![("0", "CIRCLE"), ("8", "CUT"), ("10", "5"), ("20", "5"), ("40", "1")],
            vec![("0", "LWPOLYLINE"), ("8", "BEND_UP"), ("90", "2"), ("70", "128"), ("10", "0"), ("20", "1"), ("10", "10"), ("20", "1")],
            vec![
                ("0", "ELLIPSE"),
                ("8", "CUT"),
                ("10", "0"),
                ("20", "0"),
                ("11", "10"),
                ("21", "0"),
                ("40", "1"),
                ("41", "0"),
                ("42", "6.283185307179586"),
            ],
        ] {
            for (c, v) in e {
                t += &pair(c, v);
            }
        }
        t += &pair("0", "ENDSEC");
        t += &pair("0", "EOF");
        let l = dxf_layers(&t);
        assert_eq!(l["OUTLINE"]["LINE"], 1);
        assert_eq!(l["OUTLINE"]["ARC"], 1);
        assert!((l["OUTLINE"]["length_mm"].as_f64().unwrap() - (5.0 + PI)).abs() < 1e-9, "{l}");
        assert_eq!(l["CUT"]["CIRCLE"], 1);
        assert_eq!(l["CUT"]["ELLIPSE"], 1);
        // A circle of radius 1 and an ellipse of ratio 1 (a circle of radius 10).
        assert!((l["CUT"]["length_mm"].as_f64().unwrap() - 22.0 * PI).abs() < 1e-6, "{l}");
        assert!((l["BEND_UP"]["length_mm"].as_f64().unwrap() - 10.0).abs() < 1e-9, "{l}");
    }

    #[test]
    fn output_checks_read_the_files_and_answers_a_case_names() {
        let out = std::env::temp_dir().join(format!("kernel-cases-files-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("t.json"), r#"{"bends": [{"angle_deg": 90}]}"#).unwrap();
        std::fs::write(out.join("t.csv"), "bend,angle_deg\r\n1,90\r\n").unwrap();
        std::fs::write(out.join("t.dxf"), "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nOUTLINE\n10\n0\n20\n0\n11\n1\n21\n0\n0\nENDSEC\n").unwrap();
        let dir = out.to_string_lossy().to_string();
        let run = |want: Value| {
            let mut c = Checks { list: Vec::new(), pass: true };
            output_checks(&mut c, &want, &dir, &[json!({"count": 3})], 1e-3);
            c.pass
        };
        assert!(run(json!({"files": [{"path": "t.json", "json": {"bends": [{"angle_deg": 90.0}]}}]})));
        assert!(run(json!({"files": [{"path": "t.csv", "csv": [{"bend": 1, "angle_deg": 90.0}]}]})));
        assert!(run(json!({"files": [{"path": "t.dxf", "dxf": {"OUTLINE": {"LINE": [1, 8], "ARC": 0, "length_mm": 1.0}}}]})));
        assert!(!run(json!({"files": [{"path": "t.dxf", "dxf": {"OUTLINE": {"LINE": [2, 8]}}}]})));
        assert!(!run(json!({"files": [{"path": "t.dxf", "dxf": {"CUT": {"CIRCLE": 1}}}]})));
        assert!(!run(json!({"files": [{"path": "none.json", "json": {}}]})));
        assert!(run(json!({"results": [{"step": 1, "json": {"count": 3}}]})));
        assert!(!run(json!({"results": [{"step": 2, "json": {}}]})));
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn construction_is_graded_as_the_point_line_or_plane_it_is() {
        let mut s = solidcraft_engine_app::session();
        let script = json!({"commands": [
            {"command": "construct.point.three_planes", "params": {"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}},
            {"command": "construct.axis.two_planes", "params": {"a": "XZ", "b": "YZ", "name": "Spine"}},
            {"command": "construct.plane.offset", "params": {"base": "XY", "offset": "5 mm", "name": "Shelf"}},
        ]});
        s.run_script(&script).unwrap();
        let grade = |want: Value| {
            let mut c = Checks { list: Vec::new(), pass: true };
            check_construction(&s, &want, 1e-3, &mut c);
            c.pass
        };
        // An axis is its line, either way along it, through any point of it; a plane likewise.
        assert!(grade(json!({
            "Pin": {"point": [0, 0, 0]},
            "Spine": {"axis": {"through": [0, 0, 40], "dir": [0, 0, -1]}},
            "Shelf": {"plane": {"through": [7, -3, 5], "normal": [0, 0, 2]}},
        })));
        assert!(!grade(json!({"Pin": {"point": [0, 0, 0.01]}})));
        assert!(!grade(json!({"Spine": {"axis": {"through": [0.01, 0, 0], "dir": [0, 0, 1]}}})));
        assert!(!grade(json!({"Spine": {"axis": {"through": [0, 0, 0], "dir": [0, 0.01, 1]}}})));
        assert!(!grade(json!({"Shelf": {"plane": {"through": [0, 0, 5.01], "normal": [0, 0, 1]}}})));
        assert!(!grade(json!({"Shelf": {"plane": {"through": [0, 0, 5], "normal": [1, 0, 0]}}})));
        // A name the timeline has not got, or of another kind, fails.
        assert!(!grade(json!({"Pin": {"plane": {"through": [0, 0, 0], "normal": [0, 0, 1]}}})));
        assert!(!grade(json!({"Nothing": {"point": [0, 0, 0]}})));
        assert!(!grade(json!({"Pin": {"centre": [0, 0, 0]}})));
    }

    #[test]
    fn results_are_read_from_each_commands_reply() {
        let replies = [json!({"center": [1.0, 2.0, 3.0], "volume": 24000.0}), json!({"summary": {"worst": "g1"}, "count": 1})];
        let grade = |results: Value| {
            let mut c = Checks { list: Vec::new(), pass: true };
            output_checks(&mut c, &json!({ "results": results }), "", &replies, 1e-3);
            c.pass
        };
        assert!(grade(json!([
            {"step": 1, "pointer": "/center", "json": [1.0, 2.0, 3.0]},
            {"step": 1, "pointer": "/volume", "json": 24010.0},
            {"step": 2, "pointer": "/summary/worst", "json": "g1"},
            {"step": 2, "json": {"count": 1}},
        ])));
        assert!(!grade(json!([{"step": 1, "pointer": "/volume", "json": 24100.0}])));
        assert!(grade(json!([{"step": 1, "pointer": "/volume", "json": 24100.0, "rel": 0.01}])));
        assert!(!grade(json!([{"step": 1, "pointer": "/center", "json": [1.0, 2.0, 3.01]}])));
        assert!(grade(json!([{"step": 1, "pointer": "/center", "json": [1.0, 2.0, 3.01], "abs_mm": 0.02}])));
        assert!(!grade(json!([{"step": 2, "pointer": "/summary/worst", "json": "g2"}])));
        // A whole number is exact: a count.
        assert!(!grade(json!([{"step": 2, "pointer": "/count", "json": 2}])));
        // A step or a part that is not there fails, as does an entry without a step.
        assert!(!grade(json!([{"step": 3, "pointer": "/count", "json": 1}])));
        assert!(!grade(json!([{"step": 2, "pointer": "/missing", "json": null}])));
        assert!(!grade(json!([{"pointer": "/count", "json": 1}])));
    }

    #[test]
    fn a_base_cycle_is_an_error_not_a_hang() {
        let root = std::env::temp_dir().join(format!("kernel-cases-cycle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let a = case_dir(&root, "a", &json!({"base": "../a", "commands": []}));
        let r = read_json(&format!("{a}/recipe.json")).unwrap();
        assert!(script(&a, "/scratch", &r).unwrap_err().contains("deeper than"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `continuity` asks for one order at every seam it picks, or per seam (`seams`), each entry
    /// read as the one-order form; the curvature-jump form asks for none.
    #[test]
    fn continuity_asks_for_one_order_or_one_per_seam() {
        use solidcraft_engine::kernel::Continuity;
        let read = |c: Value| {
            continuity_wants(&c).into_iter().map(|w| w.map(|(e, o, x)| (e.clone(), o, x))).collect::<Vec<Result<(Value, Continuity, bool), String>>>()
        };
        let g2 = Continuity::parse("g2").unwrap();
        let g3 = Continuity::parse("g3").unwrap();
        assert_eq!(read(json!({"order": "g2", "exact": true})), vec![Ok((Value::Null, g2, true))]);
        let (p, q) = (json!([[30.0, 31.3, 10.0]]), json!([[30.0, 29.4, 12.7]]));
        assert_eq!(
            read(json!({"seams": [{"order": "g2", "exact": true, "edges": p}, {"order": "g3", "edges": q}]})),
            vec![Ok((p.clone(), g2, true)), Ok((q, g3, false))]
        );
        assert!(read(json!({"near": [0.0, 0.0, 0.0], "within_mm": 1.0})).is_empty());
        assert!(read(Value::Null).is_empty());
        assert!(read(json!({"order": "g9"}))[0].is_err());
        assert!(read(json!({"seams": [{"edges": p}]}))[0].is_err(), "a seam must say its order");
    }

    /// The flat pattern is graded on the last `sheet.flat_pattern` result: its size, its outline's
    /// area less the cut-outs', and its bend lines matched either way round, one for one.
    #[test]
    fn flat_pattern_grades_size_area_and_bend_lines() {
        let flat = json!({"flat_size_mm": [10.0, 4.0, 2.0],
            "outline": [[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [0.0, 4.0]]], "cutouts": [[[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]]],
            "bends": [{"start": [5.0, 0.0], "end": [5.0, 4.0]}]});
        let results = [json!({"volume_mm3": 1.0}), flat];
        let grade = |want: Value| {
            let mut c = Checks { list: Vec::new(), pass: true };
            flat_pattern_checks(&mut c, &want, &results, 1e-3, 1e-3);
            c.pass
        };
        assert!(grade(json!({"size_mm": [10.0, 4.0], "area_mm2": 39.0, "bend_lines": [[[5.0, 4.0], [5.0, 0.0]]]})));
        assert!(!grade(json!({"area_mm2": 40.0})), "the cut-out is not material");
        assert!(!grade(json!({"size_mm": [10.0, 5.0]})));
        assert!(!grade(json!({"bend_lines": [[[5.0, 0.0], [5.0, 4.0]], [[5.0, 0.0], [5.0, 4.0]]]})), "one bend line matches one only");
        assert!(!grade(json!({"bend_lines": [[[6.0, 0.0], [6.0, 4.0]]]})));
        let mut c = Checks { list: Vec::new(), pass: true };
        flat_pattern_checks(&mut c, &json!({"area_mm2": 1.0}), &results[..1], 1e-3, 1e-3);
        assert!(!c.pass, "no flat pattern was made");
    }
}
