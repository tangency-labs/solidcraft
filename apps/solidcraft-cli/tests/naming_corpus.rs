//! Every design of the corpus loads, two builds of it name its faces and edges alike, and a
//! name it stores that no longer finds its face or edge fails its feature. The stored names are
//! the fillet and chamfer edges, the faces a feature picks, the face a sketch sits on and the
//! sheet metal edges; one that finds nothing (`gone`, a sketch's face `lost`) must leave its
//! feature failed (it asks for the reference to be picked again, never takes another face or
//! edge), and a design that no longer loads fails the test. A build's names are each face's and
//! edge's name with where it is (its area and centre, its length and middle); the second build
//! must give the same, and its stored names must find the same faces and edges.
//!
//! Every design saved as JSON, opened and saved again, is also the same bytes, so a design kept in
//! Git changes only where the design changed (#626). A design that holds binary data saves only as
//! a container and is left out of that check.
//!
//! Face and edge indices are left out: they are the kernel's order, which a rebuild need not
//! keep (a fillet's or a boolean's faces come out in another order from one build to the next).
//! How many faces a body has and what each is called is the kernel's business, not this test's.
//!
//! The corpus is the action matrix's (the old design files in `tests/corpus`, the examples, the
//! demo and typical designs in `tests/action_matrix/designs`, the reference recipes), the sample
//! designs, the engine's design fixtures and the older designs kept by the hole matrix, taper
//! and projection tests.
// The checks shared by the sample and the whole corpus print what they report and skip;
// clippy.toml `allow-print-in-tests` covers only #[test] functions.
#![allow(clippy::print_stderr)]

#[path = "support/cli.rs"]
mod cli_support;

use solidcraft_engine::geom::prelude::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::{FaceAttachmentStatus, Feature, FeatureKind, ModelBody, ModelState, PlaneRef, naming};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// Where a design comes from.
enum Source {
    File(PathBuf),
    Sample(fn() -> Value),
}

/// Every design of the corpus: (`<group>/<design>`, where it comes from).
fn designs() -> Vec<(String, Source)> {
    let root = root();
    let mut out = Vec::new();
    let mut add = |prefix: &str, dir: PathBuf, ext: &str| {
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == ext)).collect();
        v.sort();
        for p in v {
            let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
            out.push((format!("{prefix}/{stem}"), Source::File(p)));
        }
    };
    add("corpus", root.join("apps/solidcraft-cli/tests/corpus"), "solidcraft");
    add("examples", root.join("examples"), "json");
    add("examples", root.join("examples/acceptance"), "json");
    add("regressions", root.join("examples/regressions"), "json");
    add("demo", root.join("examples/demo"), "json");
    add("typical", root.join("tests/action_matrix/designs"), "json");
    add("demo", root.join("tests/action_matrix/designs"), solidcraft_engine::io::DESIGN_EXT);
    add("fixtures", root.join("crates/engine/src/tests/fixtures"), solidcraft_engine::io::DESIGN_EXT);
    add("hole_matrix", root.join("tests/hole_matrix/old-0.9"), "json");
    add("taper", root.join("tests/taper/before-1014"), "json");
    add("projection", root.join("tests/projection/before-1508"), "json");
    let mut cases: Vec<PathBuf> =
        std::fs::read_dir(root.join("tests/oracle")).unwrap().flatten().map(|e| e.path()).filter(|p| p.join("recipe.json").is_file()).collect();
    cases.sort();
    for c in cases {
        out.push((format!("oracle/{}", c.file_name().unwrap_or_default().to_string_lossy()), Source::File(c.join("recipe.json"))));
    }
    for sample in solidcraft_engine::sample::samples() {
        let stem: String = sample.name.to_lowercase().split_whitespace().collect::<Vec<_>>().join("-");
        out.push((format!("samples/{stem}"), Source::Sample(sample.script)));
    }
    out
}

/// Builds a design. A design file (also a design saved as JSON) is opened, and a script is run. A
/// `.sc` file (or one of an older extension) is opened whether it holds a container or JSON.
fn load(source: &Source) -> Result<Session, String> {
    let mut s = crate::cli_support::session();
    let script = match source {
        Source::Sample(script) => script(),
        Source::File(path) if solidcraft_engine::io::is_design_container_path(path) => {
            let copy = if without_model_cache() { without_cache(path)? } else { None };
            let path = copy.as_deref().unwrap_or(path);
            s.execute("doc.open", &json!({"path": path.to_string_lossy()})).map_err(|e| e.to_string())?;
            return Ok(s);
        }
        Source::File(path) if path.file_name().is_some_and(|n| n == "recipe.json") => {
            let out = crate::cli_support::command().arg("recipe").arg(path).output().map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(format!("recipe: {}", String::from_utf8_lossy(&out.stderr).trim()));
            }
            serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?
        }
        Source::File(path) => {
            let v: Value = serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            if v.get("features").is_some() {
                s.execute("doc.open", &json!({"path": path.to_string_lossy()})).map_err(|e| e.to_string())?;
                return Ok(s);
            }
            match v.get("steps").and_then(Value::as_array) {
                // The demo's steps: an MCP `execute` each.
                Some(steps) => {
                    json!({"commands": steps.iter().map(|st| json!({"command": st["command"], "params": st["params"]})).collect::<Vec<_>>()})
                }
                None => v,
            }
        }
    };
    s.run_script(&script).map_err(|e| e.to_string())?;
    if s.active_sketch.is_some() {
        let _ = s.execute("sketch.finish", &json!({}));
    }
    Ok(s)
}

/// Whether design files are opened without their model cache: when comparing with another
/// kernel (`NAMING_CORPUS_KERNEL`, and its run on the kernel, which this test starts with
/// `NAMING_CORPUS_WITHOUT_MODEL_CACHE`). A file's cache is taken only by the kernel route that
/// wrote it (#31679, `native_cache` standing): opened on solidcore, a cache an older build wrote
/// on solidcore stands and the open keeps the bodies it saved where the rebuild differs (appended
/// "Saved Model" features), while on another kernel the same file is built from its history. Both
/// sides build from history instead, so the comparison is of the kernels' builds.
fn without_model_cache() -> bool {
    std::env::var_os("NAMING_CORPUS_KERNEL").is_some_and(|k| !k.is_empty()) || std::env::var_os("NAMING_CORPUS_WITHOUT_MODEL_CACHE").is_some()
}

/// Where this run keeps the design files it copies without their model cache.
fn copies_dir() -> PathBuf {
    std::env::temp_dir().join(format!("naming-corpus-without-cache-{}", std::process::id()))
}

/// A copy of the design container at `path` without its model cache (its `cache/` parts), under
/// [`copies_dir`] with the same file name, or `None` when it has no cache (also a design file
/// that holds JSON, not a container).
fn without_cache(path: &Path) -> Result<Option<PathBuf>, String> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !solidcraft_engine::io::is_design_container(&bytes) {
        return Ok(None);
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).map_err(|e| format!("{}: {e}", path.display()))?;
    if !archive.file_names().any(|name| name.is_ok_and(|name| name.starts_with("cache/"))) {
        return Ok(None);
    }
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let part = archive.by_index_raw(i).map_err(|e| format!("{}: {e}", path.display()))?;
        let cache = part.name().map_err(|e| format!("{}: {e}", path.display()))?.starts_with("cache/");
        if !cache {
            out.raw_copy_file(part).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    let copy = out.finish().map_err(|e| format!("{}: {e}", path.display()))?.into_inner();
    // A folder for each copy: the file keeps its name, and two builds of one design never share a file.
    let dir = copies_dir().join(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed).to_string());
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let to = dir.join(path.file_name().unwrap_or_default());
    std::fs::write(&to, copy).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(Some(to))
}

/// What decides a name beyond its text: `[geometric]` when it was worked out from geometry, not
/// exact history.
fn flags(list: &[(bool, &str)]) -> String {
    let set: Vec<&str> = list.iter().filter(|(on, _)| *on).map(|(_, f)| *f).collect();
    if set.is_empty() { String::new() } else { format!(" [{}]", set.join(", ")) }
}

/// Where each named face and edge of a body is, by name, sorted: a face's area and centre, an
/// edge's length and middle, from the body's mesh. Two builds that name their faces alike give
/// the same list.
fn placed_names(b: &ModelBody) -> Vec<(String, [f64; 4])> {
    if b.body.is_mesh() {
        return Vec::new();
    }
    let m = b.mesh();
    let faces = naming::face_names(b);
    let mut sums = vec![[0.0f64; 4]; faces.len()];
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        let [p, q, r] = t.map(|i| m.positions.get(i as usize).copied().unwrap_or(Vec3::ZERO));
        let area = (q - p).cross(r - p).len() / 2.0;
        let c = (p + q + r) / 3.0;
        if let Some(s) = sums.get_mut(*f as usize) {
            *s = [s[0] + area, s[1] + area * c.x, s[2] + area * c.y, s[3] + area * c.z];
        }
    }
    let mut out: Vec<(String, [f64; 4])> = faces
        .iter()
        .zip(&sums)
        .map(|(n, s)| {
            let a = s[0].max(1e-300);
            (format!("{} face {n}", b.name), [s[0], s[1] / a, s[2] / a, s[3] / a])
        })
        .collect();
    for (n, line) in naming::edge_names(b).iter().zip(&m.edges) {
        let length: f64 = line.windows(2).map(|w| w[1].dist(w[0])).sum();
        let mid = line.iter().fold(Vec3::ZERO, |acc, p| acc + *p) / (line.len().max(1) as f64);
        out.push((format!("{} edge {n}", b.name), [length, mid.x, mid.y, mid.z]));
    }
    out.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.partial_cmp(&y.1).unwrap_or(std::cmp::Ordering::Equal)));
    out
}

fn face_label(st: &ModelState, body: usize, face: usize) -> String {
    match st.bodies.get(body) {
        Some(b) => format!("{} face {}", b.name, naming::face_names(b).get(face).map(String::as_str).unwrap_or("?")),
        None => format!("body #{body} face #{face}"),
    }
}

/// The body the edge `name`, picked at `p`, of a fillet or chamfer is on. One fillet can round edges
/// of several bodies, so each edge is looked for on its own, as the feature does: on the body it
/// names, else on the one body where the name finds an edge, or where it finds one at the pick
/// when several bodies have the name. Where no body has it, the body nearest the pick, on which it
/// is then reported as gone.
fn blend_edge_body<'a>(st: &'a ModelState, body: &Option<solidcraft_engine::doc::BodyName>, name: &str, p: Vec3) -> Option<&'a ModelBody> {
    if body.is_none() {
        let hits: Vec<(&ModelBody, bool)> = st
            .bodies
            .iter()
            .filter(|b| !b.body.is_mesh())
            .filter_map(|b| naming::locate_edge(b, name, p).ok().map(|hit| (b, hit.on_point)))
            .collect();
        let at_pick: Vec<&ModelBody> = hits.iter().filter(|(_, on)| *on).map(|(b, _)| *b).collect();
        match (hits.as_slice(), at_pick.as_slice()) {
            ([(b, _)], _) => return Some(b),
            (_, [b]) => return Some(b),
            // The feature takes none of them: it asks for the edge to be picked again.
            ([_, ..], _) => return None,
            ([], _) => {}
        }
    }
    solidcraft_engine::doc::blend_target(st, body, &[p]).ok().and_then(|i| st.bodies.get(i))
}

/// Every name feature `f` stores, with what it finds in the model before it, as a feature
/// rebuilding finds it, and whether it finds anything.
fn record_refs(out: &mut Vec<(String, bool)>, s: &Session, f: &Feature) {
    let doc = &*s.doc;
    let who = format!("ref {} ({})", f.name, f.id);
    let before = s.model.state_before(f.id);
    // Faces a feature picks by point and stores by name (shell, draft, hole, …).
    let explicit_emboss = matches!(&f.kind, FeatureKind::Emboss { face: Some(_), .. });
    if f.face_names.iter().any(|n| !n.is_empty()) {
        let fst = solidcraft_engine::doc::face_point_state(doc, &before, &f.kind, f.component).unwrap();
        let points = f.kind.face_points();
        let saved = points.len();
        for (k, (p, n)) in points.into_iter().zip(&f.face_names).enumerate() {
            if n.is_empty() {
                continue;
            }
            let (found, ok) = if explicit_emboss {
                ("not checked (a cylindrical emboss finds its face on its own body)".to_string(), true)
            } else {
                match naming::locate_face_on_body(&fst, f.kind.face_body(), n, p) {
                    Some(hit) => (format!("{}{}", face_label(&fst, hit.body, hit.face), flags(&[(!hit.verified, "geometric")])), true),
                    // Delete Face then takes the one face its saved point lies on (#14206).
                    None => match solidcraft_engine::doc::deleted_face_at_point(&fst, &f.kind, p) {
                        Some((body, face)) => (format!("{} [by its point]", face_label(&fst, body, face)), true),
                        None => ("gone".into(), false),
                    },
                }
            };
            out.push((format!("{who} face {k} `{n}` -> {found}"), ok));
        }
        // A deleted face's name with no point saved beside it finds nothing.
        if matches!(f.kind, FeatureKind::DeleteFace { .. }) {
            for (k, n) in f.face_names.iter().enumerate().skip(saved).filter(|(_, n)| !n.is_empty()) {
                out.push((format!("{who} face {k} `{n}` -> gone"), false));
            }
        }
    }
    // Edges a feature picks by point and stores by name.
    if f.edge_names.iter().any(|n| !n.is_empty()) {
        // A fillet or chamfer reads a name `locate_edge` doesn't find in more ways (a wall that took
        // another name since, #37119). Only an edge the pick lies on counts here: one that merely
        // took the lost edge's place is still reported as gone.
        let as_blended = |b: &ModelBody, k: usize| match &f.kind {
            FeatureKind::Fillet { edges, .. } | FeatureKind::Chamfer { edges, .. } => {
                solidcraft_engine::doc::blend_edge_by_name(b, f, edges, k).filter(|hit| hit.on_point)
            }
            _ => None,
        };
        let edge = |out: &mut Vec<(String, bool)>, b: &ModelBody, k: usize, n: &str, p: Vec3| {
            let (found, ok) = match naming::locate_edge(b, n, p).or_else(|e| as_blended(b, k).ok_or(e)) {
                Ok(hit) => (
                    format!(
                        "{} edge {}{}",
                        b.name,
                        naming::edge_names(b).get(hit.edge).map(String::as_str).unwrap_or("?"),
                        flags(&[(!hit.verified, "geometric")])
                    ),
                    true,
                ),
                Err(e) => (format!("gone ({e})"), false),
            };
            out.push((format!("{who} edge {k} `{n}` -> {found}"), ok));
        };
        let named = |k: usize| f.edge_names.get(k).filter(|n| !n.is_empty());
        match &f.kind {
            FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } => {
                let pts: Vec<Vec3> = solidcraft_engine::doc::plain(edges);
                for (k, p) in pts.iter().enumerate() {
                    let Some(n) = named(k) else { continue };
                    match blend_edge_body(&before, body, n, *p) {
                        Some(b) => edge(out, b, k, n, *p),
                        None => out.push((format!("{who} edge {k} `{n}` -> no body to round"), false)),
                    }
                }
            }
            FeatureKind::SheetConvert { body, bends, .. } => match before.body(body) {
                Some(b) => {
                    for (k, p) in solidcraft_engine::doc::plain::<Vec3, _>(bends).iter().enumerate() {
                        if let Some(n) = named(k) {
                            edge(out, b, k, n, *p);
                        }
                    }
                }
                None => out.push((format!("{who} bends: body `{body}` gone"), false)),
            },
            // Sheet metal edges are named as every body's edges are, by the model's name
            // (`<face A>|<face B>`, #7990). A name is found on a sheet when the edge it finds on
            // the sheet's body is a free edge of the sheet, as the feature finds it.
            FeatureKind::SheetFlange { .. } | FeatureKind::SheetHem { .. } => {
                let pts: Vec<Vec3> = match &f.kind {
                    FeatureKind::SheetFlange { edges, .. } => edges.iter().map(|e| e.point.0).collect(),
                    FeatureKind::SheetHem { edges, .. } => solidcraft_engine::doc::plain(edges),
                    _ => Vec::new(),
                };
                let finds = |sh: &solidcraft_engine::doc::SurfaceSheet, n: &str, p: Vec3| {
                    let hit = before.body(&sh.body).and_then(|b| naming::locate_edge(b, n, p).ok());
                    hit.is_some_and(|hit| matches!(sh.free_edge_at(hit.point), Ok(Some(_))))
                };
                for (k, p) in pts.iter().enumerate() {
                    let Some(n) = named(k) else { continue };
                    let on: Vec<&str> = before.surface_sheets.iter().filter(|sh| finds(sh, n.as_str(), *p)).map(|sh| sh.body.as_str()).collect();
                    let found = if on.is_empty() { "gone".to_string() } else { format!("sheet edge on {}", on.join(", ")) };
                    out.push((format!("{who} sheet edge {k} `{n}` -> {found}"), !on.is_empty()));
                }
            }
            other => {
                for (k, n) in f.edge_names.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
                    out.push((format!("{who} edge {k} `{n}` -> not checked ({})", other.type_name()), true));
                }
            }
        }
    }
    // The face a sketch sits on.
    if let FeatureKind::Sketch { plane: PlaneRef::Face { name, anchor, at, .. }, .. } = &f.kind {
        let mut ok = true;
        let status = match doc.sketch_face_attachment(f.id, &s.model) {
            FaceAttachmentStatus::Healthy { target, .. } => {
                let faces = match before.body(&target.body) {
                    Some(b) => match doc.anchored_face_indices(&before, b, &target) {
                        Ok((indices, note)) => {
                            let names = naming::face_names(b);
                            let mut list: Vec<&str> = indices.iter().map(|i| names.get(*i).map(String::as_str).unwrap_or("?")).collect();
                            list.sort();
                            format!("{} faces {}{}", b.name, list.join(", "), flags(&[(note.is_some(), "changed cap")]))
                        }
                        Err(e) => {
                            ok = false;
                            format!("no faces ({e})")
                        }
                    },
                    None => {
                        ok = false;
                        format!("body `{}` gone", target.body)
                    }
                };
                format!("healthy: {faces}")
            }
            FaceAttachmentStatus::Lost { message, .. } => {
                ok = false;
                format!("lost: {message}")
            }
            FaceAttachmentStatus::Legacy { .. } => match name {
                // The face its name finds, as the sketch finds it.
                Some(n) => {
                    let fst = solidcraft_engine::doc::state_in_frame(doc, &before, f.component).unwrap();
                    match naming::locate_face(&fst, n, *at) {
                        Some(hit) => format!("by name: {}{}", face_label(&fst, hit.body, hit.face), flags(&[(!hit.verified, "geometric")])),
                        None => {
                            ok = false;
                            "by name: gone".into()
                        }
                    }
                }
                None => "by its pick".into(),
            },
            FaceAttachmentStatus::Fixed { .. } => "fixed".into(),
        };
        let stored = match (anchor, name) {
            (Some(a), _) => {
                let kind =
                    a.target.certificate.as_ref().and_then(|c| serde_json::to_value(c).ok()).and_then(|v| v["kind"].as_str().map(String::from));
                format!("`{}` on {} ({})", a.target.name, a.target.body, kind.unwrap_or_else(|| "no certificate".into()))
            }
            (None, Some(n)) => format!("`{n}`"),
            (None, None) => "by its pick".into(),
        };
        out.push((format!("{who} plane {stored} -> {status}"), ok));
    }
}

/// A build of a design: where its faces and edges are by name, and what every name it stores
/// finds.
struct Build {
    names: Vec<(String, [f64; 4])>,
    refs: Vec<(String, bool)>,
    /// A pick on every face and edge, for another kernel's build to look up ([`Picks::Make`]).
    picks: Vec<Pick>,
    /// The faces and edges no pick could be made on, with why: the comparison has to name them.
    unpicked: Vec<String>,
    /// What each of those picks finds in this build, in their order.
    found: Vec<Found>,
    /// Whether the design, saved as JSON, opened and saved again, is the same bytes.
    saves_alike: Result<(), String>,
}

/// Save the design as JSON, open the file and save it again. The two files must be the same
/// bytes. When they are not, or a step fails, this says what went wrong in a whole sentence.
fn saves_alike(s: &Session) -> Result<(), String> {
    if !s.doc.binary_data().is_empty() {
        return Ok(());
    }
    let saved = solidcraft_engine::io::write_design(&s.doc).map_err(|e| format!("it does not save as JSON ({e})"))?;
    let opened = solidcraft_engine::io::read_design(&saved).map_err(|e| format!("the JSON it saves does not open again ({e})"))?;
    let again = solidcraft_engine::io::write_design(&opened).map_err(|e| format!("opened again, it does not save ({e})"))?;
    if again == saved {
        return Ok(());
    }
    let (first, second) = (String::from_utf8_lossy(&saved), String::from_utf8_lossy(&again));
    let line = first.lines().zip(second.lines()).position(|(a, b)| a != b).unwrap_or_else(|| first.lines().count().min(second.lines().count()));
    let at = |text: &str| text.lines().nth(line).unwrap_or("(no line)").trim().to_string();
    Err(format!(
        "saved as JSON, opened and saved again, it is not the same bytes (line {} was `{}` and is `{}`)",
        line + 1,
        at(first.as_ref()),
        at(second.as_ref())
    ))
}

/// A pick on a face or edge as a feature saves it, and what was picked.
#[derive(Clone, Debug)]
struct Pick {
    body: String,
    /// A face, else an edge.
    face: bool,
    name: String,
    at: Vec3,
    /// What was picked ([`face_shape`], [`edge_shape`]); `None` where the kernel can't measure it.
    shape: Option<Shape>,
}

/// A face's area, centre, the length of its border and the largest tolerance of its border's edges,
/// or an edge's length, centre, 0 and 0, from the kernel's own measures: two kernels mesh one face
/// differently.
type Shape = [f64; 6];

/// What the app's own look-up finds for a pick.
#[derive(Clone, Debug)]
enum Found {
    Nothing(String),
    /// Its label, what it is, and whether the pick's point lies on it.
    Entity {
        label: String,
        shape: Option<Shape>,
        on_point: bool,
    },
}

/// What a build does about picks.
enum Picks {
    None,
    /// Make one on every face and edge, and look it up in the same build.
    Make,
    /// Look these up.
    Find(Vec<Pick>),
}

/// The measures of face `face`. Its border leaves out an edge with the face on both sides: a seam
/// is no border, and where it runs is the kernel's choice.
fn face_shape(b: &ModelBody, face: usize) -> Option<Shape> {
    let (area, c) = b.body.face_centroid(face).ok().flatten()?;
    let topology = b.body.topology();
    let (mut border, mut tolerance) = (0.0, 0.0f64);
    for e in 0..b.body.edge_count() {
        let sides = topology.edge_uses(e).map_or(0, |uses| uses.filter(|u| u.face as usize == face).count());
        if sides == 1 {
            border += b.exact_edge_measure(e)?.1;
            tolerance = tolerance.max(b.body.edge_tolerance(e).unwrap_or(0.0));
        }
    }
    Some([area, c.x, c.y, c.z, border, tolerance])
}

fn edge_shape(b: &ModelBody, edge: usize) -> Option<Shape> {
    b.exact_edge_measure(edge).map(|(c, length)| [length, c.x, c.y, c.z, 0.0, 0.0])
}

/// Whether two shapes are one: each measure apart by no more than 1e-6 of its own size (of 1 mm at
/// least), so a large area does not widen what its centre may differ by. With `open`, a face may
/// differ by what its body leaves open besides: an edge may lie off the face by its tolerance, so kernels that cut
/// the same face there have areas apart by a strip that wide along the border, and centres apart by
/// what the strip weighs at most a border's half away.
fn same_shape(a: &Shape, b: &Shape, open: bool) -> bool {
    let near = |x: f64, y: f64, size: f64, more: f64| (x - y).abs() <= 1e-6 * size.max(1.0) + more;
    let far = a[1..4].iter().chain(&b[1..4]).fold(0.0f64, |s, v| s.max(v.abs()));
    let strip = if open { a[4] * a[5].max(b[5]) } else { 0.0 };
    let centre = if strip > 0.0 { strip / a[0].max(f64::MIN_POSITIVE) * a[4] / 2.0 } else { 0.0 };
    near(a[0], b[0], a[0], strip) && near(a[4], b[4], a[4], 0.0) && (1..4).all(|i| near(a[i], b[i], far.max(a[4]), centre))
}

/// A pick on every face and edge of the bodies of `st`, at a point on it, and those the kernel
/// gives no such point for, with why.
fn make_picks(st: &ModelState) -> (Vec<Pick>, Vec<String>) {
    let (mut out, mut unpicked) = (Vec::new(), Vec::new());
    for b in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let mut pick = |face: bool, name: &str, at: Result<Vec3, String>, shape: Option<Shape>| match at {
            Ok(at) => out.push(Pick { body: b.name.to_string(), face, name: name.to_owned(), at, shape }),
            Err(why) => unpicked.push(format!("{} {} {name}: {why}", b.name, if face { "face" } else { "edge" })),
        };
        for (i, name) in naming::face_names(b).iter().enumerate() {
            pick(true, name, b.body.point_inside_face(i).map_err(|e| e.to_string()), face_shape(b, i));
        }
        for (i, name) in naming::edge_names(b).iter().enumerate() {
            let at =
                solidcraft_kernel::edge_middle(&b.body, i).map_err(|e| e.to_string()).and_then(|at| at.ok_or_else(|| "it has no middle".to_owned()));
            pick(false, name, at, edge_shape(b, i));
        }
    }
    (out, unpicked)
}

/// What `pick` finds in `st`, by the look-up a feature uses for the name and point it saved.
/// `edge_names`: the names of each body's edges.
fn look_up(st: &ModelState, edge_names: &[Vec<String>], pick: &Pick) -> Found {
    if pick.face {
        let Some(hit) = naming::locate_face_on_body(st, Some(&pick.body), &pick.name, pick.at) else {
            return Found::Nothing("gone".to_owned());
        };
        let shape = st.bodies.get(hit.body).and_then(|b| face_shape(b, hit.face));
        return Found::Entity { label: face_label(st, hit.body, hit.face), shape, on_point: hit.on_point };
    }
    let Some((b, names)) = st.bodies.iter().zip(edge_names).find(|(b, _)| b.name.as_str() == pick.body) else {
        return Found::Nothing(format!("no body `{}`", pick.body));
    };
    match naming::locate_edge(b, &pick.name, pick.at) {
        Ok(hit) => {
            let label = format!("{} edge {}", b.name, names.get(hit.edge).map_or("?", String::as_str));
            Found::Entity { label, shape: edge_shape(b, hit.edge), on_point: hit.on_point }
        }
        Err(e) => Found::Nothing(e),
    }
}

/// How what a pick finds on another kernel stands to what was picked on solidcore.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Same,
    /// The same only because the edges of its border may lie off it ([`same_shape`]'s `open`):
    /// counted by itself, so that a growing number is seen.
    SameWithinTolerance,
    /// It finds nothing: the feature asks for it to be picked again.
    Nothing,
    /// Another face or edge, or one that can't be measured: no message says so. One of another
    /// shape counts here under the same name too, and where the pick lies on it.
    Another,
    /// On solidcore the pick doesn't find what was picked either, or that can't be measured there.
    NotJudged,
    /// No pick could be made on it ([`Build::unpicked`]).
    NotTried,
}

impl Outcome {
    fn words(self) -> &'static str {
        match self {
            Outcome::Same => "the same",
            Outcome::SameWithinTolerance => "the same only within its edges' tolerance",
            Outcome::Nothing => "nothing",
            Outcome::Another => "another one",
            Outcome::NotJudged => "not judged",
            Outcome::NotTried => "not tried",
        }
    }
}

/// What `pick` finds (`here` on solidcore, `there` on the other kernel).
fn outcome(pick: &Pick, here: &Found, there: &Found) -> Outcome {
    let Some(picked) = &pick.shape else { return Outcome::NotJudged };
    if !matches!(here, Found::Entity { shape: Some(s), .. } if same_shape(picked, s, true)) {
        return Outcome::NotJudged;
    }
    match there {
        Found::Nothing(_) => Outcome::Nothing,
        Found::Entity { shape: Some(s), .. } if same_shape(picked, s, false) => Outcome::Same,
        Found::Entity { shape: Some(s), .. } if same_shape(picked, s, true) => Outcome::SameWithinTolerance,
        Found::Entity { .. } => Outcome::Another,
    }
}

/// `pick` of design `design` as a line of the file `NAMING_CORPUS_PICKS` names.
fn pick_line(design: &str, pick: &Pick) -> String {
    json!([design, pick.body, pick.face, pick.name, [pick.at.x, pick.at.y, pick.at.z]]).to_string()
}

/// The design and pick of a [`pick_line`]. What was picked stays with the run that made it, which
/// judges.
fn pick_from(line: &str) -> Result<(String, Pick), String> {
    let (design, body, face, name, at): (String, String, bool, String, [f64; 3]) =
        serde_json::from_str(line).map_err(|e| format!("NAMING_CORPUS_PICKS: {e}: {line}"))?;
    Ok((design, Pick { body, face, name, at: at.into(), shape: None }))
}

/// The picks of `NAMING_CORPUS_PICKS=<file>` by design, for this run to look up; `None` without it.
fn picks_to_find() -> Option<BTreeMap<String, Vec<Pick>>> {
    let path = std::env::var_os("NAMING_CORPUS_PICKS")?;
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("NAMING_CORPUS_PICKS: {}: {e}", Path::new(&path).display()));
    let mut out: BTreeMap<String, Vec<Pick>> = BTreeMap::new();
    for line in text.lines() {
        let (design, pick) = pick_from(line).unwrap_or_else(|e| panic!("{e}"));
        out.entry(design).or_default().push(pick);
    }
    Some(out)
}

/// What a pick found, as the end of a dump line.
fn found_text(found: &Found) -> String {
    match found {
        Found::Nothing(why) => json!([why]).to_string(),
        Found::Entity { label, shape, on_point } => json!([label, shape, on_point]).to_string(),
    }
}

/// What [`found_text`] wrote.
fn found_from(text: &str) -> Option<Found> {
    if let Ok((label, shape, on_point)) = serde_json::from_str(text) {
        return Some(Found::Entity { label, shape, on_point });
    }
    serde_json::from_str(text).ok().map(|(why,): (String,)| Found::Nothing(why))
}

/// What the picks of design `name` find on another kernel (`there`, one for each pick) against
/// what was picked on solidcore: how many of each outcome, and a line for each that isn't the same.
fn judge_picks(name: &str, ours: &Build, there: &[Found]) -> (BTreeMap<Outcome, usize>, Vec<String>) {
    let mut counts = BTreeMap::new();
    let mut lines = Vec::new();
    let said = |found: &Found| match found {
        Found::Nothing(why) => why.clone(),
        Found::Entity { label, shape, on_point } => format!("{label} {shape:?}{}", if *on_point { ", which the pick lies on" } else { "" }),
    };
    let missing = Found::Nothing("not looked up".to_owned());
    for (k, (pick, here)) in ours.picks.iter().zip(&ours.found).enumerate() {
        let there = there.get(k).unwrap_or(&missing);
        let how = outcome(pick, here, there);
        *counts.entry(how).or_insert(0) += 1;
        if how != Outcome::Same {
            let kind = if pick.face { "face" } else { "edge" };
            let on_solidcore = if how == Outcome::NotJudged { format!("; on solidcore: {}", said(here)) } else { String::new() };
            let (body, picked, shape) = (&pick.body, &pick.name, &pick.shape);
            lines.push(format!("{name}: a pick on {body} {kind} {picked} {shape:?} finds {}: {}{on_solidcore}", how.words(), said(there)));
        }
    }
    for what in &ours.unpicked {
        *counts.entry(Outcome::NotTried).or_insert(0) += 1;
        lines.push(format!("{name}: no pick on {what}"));
    }
    (counts, lines)
}

/// The dump lines of design `name`'s first build ([`dump`]): each face's and edge's name with
/// where it is, then what each stored name finds, then what each pick of `NAMING_CORPUS_PICKS`
/// finds; one line saying why when it does not load.
fn dump_lines(name: &str, got: &Result<(Build, Build), String>) -> Vec<String> {
    match got {
        Ok((first, _)) => {
            let names = first.names.iter().map(|(n, at)| format!("{name}\t{n}\t{at:?}"));
            let refs = first.refs.iter().map(|(r, ok)| format!("{name}\tref\t{r}\t{ok}"));
            // What solidcore's own picks find stays with their run, which judges by it.
            let found = first.found.iter().filter(|_| first.picks.is_empty()).map(|f| format!("{name}\tpick\t{}", found_text(f)));
            names.chain(refs).chain(found).collect()
        }
        Err(e) => vec![format!("{name}\tdoes not load\t{e}")],
    }
}

/// With `NAMING_CORPUS_DUMP=<file>`, every design's first build written to that file
/// ([`dump_lines`]), one per line in the corpus's order. Two runs (say on solidcore and with
/// `SOLIDCRAFT_KERNEL=loopback`) compare with `diff`, or in one run with `NAMING_CORPUS_KERNEL`.
/// An error that says where the dump could not be written.
fn dump(results: &[(String, Result<(Build, Build), String>)]) -> Result<(), String> {
    let Some(path) = std::env::var_os("NAMING_CORPUS_DUMP") else { return Ok(()) };
    let mut out = String::new();
    for (name, got) in results {
        for line in dump_lines(name, got) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    std::fs::write(&path, out).map_err(|e| format!("NAMING_CORPUS_DUMP: could not write {}: {e}", Path::new(&path).display()))
}

/// How one design builds on another kernel against solidcore (`NAMING_CORPUS_KERNEL`,
/// `docs/design/kernel-layer.md` §8 "One comparison table").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Compared {
    /// Every name, where its face or edge is, and what every stored name finds, the same.
    Identical,
    /// Only names worked out from geometry (`[geometric]`) find something else.
    OnlyUnverifiedDiffer,
    /// A name, a place, or a stored name found from exact history differs.
    VerifiedDiffer,
    /// Names, places and stored names are the same, but a pick finds something else ([`judge_picks`]).
    PicksDiffer,
    /// It does not load on the other kernel (where it does on solidcore).
    FailsToBuild,
    /// It loads on neither kernel, for reasons put differently.
    FailsOnBoth,
}

impl Compared {
    fn words(self) -> &'static str {
        match self {
            Compared::Identical => "identical",
            Compared::OnlyUnverifiedDiffer => "only unverified names differ",
            Compared::VerifiedDiffer => "verified names differ",
            Compared::PicksDiffer => "names alike, picks find something else",
            Compared::FailsToBuild => "fails to build",
            Compared::FailsOnBoth => "fails to build on both, differently",
        }
    }
}

/// Whether two dump lines ([`dump_lines`]) say the same: the same text, or the same face or edge
/// name at one place ([`same_place`]). Kernels compare no closer than two builds on one kernel
/// do ([`differences`]).
fn alike(a: &str, b: &str) -> bool {
    fn place(line: &str) -> Option<(&str, [f64; 4])> {
        let (head, at) = line.rsplit_once('\t')?;
        let at: Vec<f64> = at.strip_prefix('[')?.strip_suffix(']')?.split(", ").map(|x| x.parse().ok()).collect::<Option<_>>()?;
        Some((head, at.try_into().ok()?))
    }
    a == b || matches!((place(a), place(b)), (Some((n, x)), Some((m, y))) if n == m && same_place(&x, &y))
}

/// Design `name` on another kernel (`other`, its dump lines) against solidcore (`ours`): how it
/// compares, with the lines that differ (solidcore's `-`, the other kernel's `+`, at most 40).
/// A face or edge counts as where solidcore has it within the mesh's rounding ([`alike`]).
fn compare(ours: &[String], other: &[String]) -> (Compared, Vec<String>) {
    let fails = |lines: &[String]| lines.iter().any(|l| l.split('\t').nth(1) == Some("does not load"));
    let mut apart: Vec<String> = ours.iter().filter(|l| !other.iter().any(|o| alike(l, o))).map(|l| format!("- {l}")).collect();
    apart.extend(other.iter().filter(|l| !ours.iter().any(|o| alike(l, o))).map(|l| format!("+ {l}")));
    let how = if fails(other) && !fails(ours) {
        Compared::FailsToBuild
    } else if apart.is_empty() && ours.len() == other.len() {
        Compared::Identical
    } else if fails(other) && fails(ours) {
        Compared::FailsOnBoth
    } else if !apart.is_empty() && apart.iter().all(|l| l.contains("\tref\t") && l.contains("[geometric]")) {
        Compared::OnlyUnverifiedDiffer
    } else {
        Compared::VerifiedDiffer
    };
    apart.truncate(40);
    (how, apart)
}

/// A face or edge another kernel places where solidcore does, to the mesh's last bits, compares
/// identical, as two builds on solidcore do; one placed elsewhere, or under another name, does not.
#[test]
fn kernels_compare_places_to_the_meshs_rounding() {
    let lines = |name: &str, at: &str| vec![format!("d\tBody1 (1) edge {name}\t{at}"), "d\tref\tF (1): F1:top\ttrue".to_owned()];
    // fixtures/t4812-spline-cut-sliver-rim-round's edge, as two runs on solidcore placed it.
    let (a, b) = (
        "[21.212188115677257, -50.68410665063372, 32.61898752997683, 14.77572830453223]",
        "[21.212188115677257, -50.68410665063372, 32.61898752997683, 14.775728304532226]",
    );
    assert_eq!(compare(&lines("F7:blend", a), &lines("F7:blend", b)), (Compared::Identical, Vec::new()));
    let moved = "[21.212188115677257, -50.68410665063372, 32.61898752997683, 14.8]";
    assert_eq!(compare(&lines("F7:blend", a), &lines("F7:blend", moved)).0, Compared::VerifiedDiffer);
    assert_eq!(compare(&lines("F7:blend", a), &lines("F8:blend", a)).0, Compared::VerifiedDiffer);
    let mut refs = lines("F7:blend", a);
    refs[1] = "d\tref\tF (1): F1:top\tfalse".to_owned();
    assert_eq!(compare(&lines("F7:blend", a), &refs).0, Compared::VerifiedDiffer);
}

/// fixtures/t4812-spline-cut-sliver-rim-round, built five times side by side in one process,
/// places every face and edge alike to the bit: each face's area and centre, each edge's length
/// and middle. Its feature checks run beside its evaluation and share one memo of the
/// neighbourhoods they found clean (solidcore's check memo). A check that skipped a
/// neighbourhood another check had found clean before writing to it left its body without the
/// tolerances that check's trims had raised, so the fillets after the cut came out with other
/// last bits from one build to the next.
#[test]
fn t4812_builds_side_by_side_place_alike_to_the_bit() {
    let name = "fixtures/t4812-spline-cut-sliver-rim-round";
    let (_, source) = designs().into_iter().find(|(n, _)| n == name).expect("t4812 is in the corpus");
    let places = || -> Vec<(String, [u64; 4])> {
        let s = load(&source).unwrap_or_else(|e| panic!("{name} does not load: {e}"));
        build(s, &Picks::None).names.iter().map(|(n, at)| (n.clone(), at.map(f64::to_bits))).collect()
    };
    let builds: Vec<Vec<(String, [u64; 4])>> = std::thread::scope(|scope| {
        let builds: Vec<_> =
            (0..5).map(|_| std::thread::Builder::new().stack_size(8 << 20).spawn_scoped(scope, places).expect("a thread for a build")).collect();
        builds.into_iter().map(|b| b.join().expect("a build of t4812")).collect()
    });
    assert!(!builds[0].is_empty(), "{name} places no face or edge");
    for (i, b) in builds.iter().enumerate().skip(1) {
        let apart: Vec<String> = builds[0]
            .iter()
            .zip(b)
            .filter(|(x, y)| x != y)
            .take(8)
            .map(|((n, x), (_, y))| format!("{n}: {:?} then {:?}", x.map(f64::from_bits), y.map(f64::from_bits)))
            .collect();
        assert!(
            b.len() == builds[0].len() && apart.is_empty(),
            "build {i} of {name} placed its faces and edges otherwise than the first:\n{}",
            apart.join("\n")
        );
    }
}

/// A plate with a boss of radius `r` at x = `x` and, with `second`, one of radius 3 at x = 30.
fn plate_with_bosses(x: f64, r: f64, second: bool) -> Session {
    let mut s = crate::cli_support::session();
    let mut run = |command: &str, params: Value| {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    };
    run("solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0], "operation": "new_body"}));
    run("solid.cylinder", json!({"radius": r, "height": 4, "base": [x, 10, 5], "operation": "join"}));
    if second {
        run("solid.cylinder", json!({"radius": 3, "height": 4, "base": [30, 10, 5], "operation": "join"}));
    }
    s
}

/// A pick saved on one build and looked up on another: the same on an equal build; another one
/// where a boss's top has its name but is larger, and where it has its name but is elsewhere; and
/// nothing where the boss isn't there. The app takes the two in the middle without a message, so
/// the comparison has to tell them.
#[test]
fn a_pick_that_finds_something_else_on_another_build_is_told() {
    let mut ours = build(plate_with_bosses(10.0, 3.0, true), &Picks::Make);
    let entities = ours.names.len();
    assert_eq!((ours.picks.len(), ours.unpicked.len()), (entities, 0), "a pick on every face and edge");
    let top = |name: &str| ours.picks.iter().position(|p| p.face && p.name == name).unwrap_or_else(|| panic!("no pick on {name}"));
    let area = ours.picks[top("F2:top")].shape.expect("a flat top is measured")[0];
    assert!((area - 9.0 * std::f64::consts::PI).abs() < 1e-6, "a top of radius 3 has 9π mm², not {area}");
    let on = |x: f64, r: f64, second: bool| -> Vec<Outcome> {
        // Through the texts the two runs exchange.
        let picks: Vec<Pick> = ours.picks.iter().map(|p| pick_from(&pick_line("d", p)).expect("a pick reads back").1).collect();
        let theirs = build(plate_with_bosses(x, r, second), &Picks::Find(picks));
        let there: Vec<Found> = theirs.found.iter().map(|f| found_from(&found_text(f)).expect("what a pick found reads back")).collect();
        assert_eq!(there.len(), ours.picks.len());
        ours.picks.iter().zip(&ours.found).zip(&there).map(|((p, here), there)| outcome(p, here, there)).collect()
    };
    let same = on(10.0, 3.0, true);
    assert!(!same.is_empty() && same.iter().all(|o| *o == Outcome::Same), "{same:?}");
    assert_eq!(on(10.0, 4.0, true)[top("F2:top")], Outcome::Another);
    assert_eq!(on(20.0, 3.0, true)[top("F2:top")], Outcome::Another);
    let without = on(10.0, 3.0, false);
    assert_eq!((without[top("F3:top")], without[top("F2:top")]), (Outcome::Nothing, Outcome::Same));
    // A face no pick could be made on is counted and named, not left out.
    ours.unpicked.push("P face F9:top: no point".to_owned());
    let (counts, lines) = judge_picks("d", &ours, &ours.found);
    assert_eq!((counts.get(&Outcome::Same), counts.get(&Outcome::NotTried)), (Some(&entities), Some(&1)));
    assert_eq!(lines, ["d: no pick on P face F9:top: no point"]);
}

/// A face of 10 × 10 whose edges may lie 0.0001 mm off it is the same with 0.003 mm² more, which is
/// less than the strip of 0.004 along its border, and another with 0.005 more, with a border 0.001
/// longer, or where its edges leave nothing open.
#[test]
fn a_face_may_differ_by_what_its_edges_leave_open_and_no_more() {
    let face = |area: f64, border: f64, tolerance: f64| [area, 0.0, 0.0, 0.0, border, tolerance];
    let picked = face(100.0, 40.0, 1e-4);
    let how = |picked: Shape, found: Shape| {
        let pick = Pick { body: "B".into(), face: true, name: "F1:top".into(), at: Vec3::ZERO, shape: Some(picked) };
        let entity = |shape: Shape| Found::Entity { label: "B face F1:top".into(), shape: Some(shape), on_point: true };
        outcome(&pick, &entity(picked), &entity(found))
    };
    assert_eq!(how(picked, picked), Outcome::Same);
    assert_eq!(how(picked, face(100.003, 40.0, 1e-4)), Outcome::SameWithinTolerance);
    assert_eq!(how(picked, face(100.005, 40.0, 1e-4)), Outcome::Another);
    assert_eq!(how(picked, face(100.0, 40.001, 1e-4)), Outcome::Another);
    assert_eq!(how(face(100.0, 40.0, 0.0), face(100.003, 40.0, 0.0)), Outcome::Another);
}

/// With `NAMING_CORPUS_KERNEL=<name>`: the corpus built again with `SOLIDCRAFT_KERNEL=<name>` (a
/// run of this test in a child process, so nothing a build caches crosses between the kernels),
/// and each design's first build there compared with solidcore's here ([`compare`]). The report:
/// a count of each outcome, then every design that is not identical with its differences, then what
/// a pick on each face and edge of solidcore's bodies, saved with its name and a point, finds on
/// the kernel: the same (those that are so only within their edges' tolerance counted apart),
/// nothing (the app then asks), or another one (it says nothing).
/// Written to `NAMING_CORPUS_KERNEL_REPORT=<file>` when given, else given back to print. `None`
/// without `NAMING_CORPUS_KERNEL`; with `NAMING_CORPUS_KERNEL_STRICT=1`, an error for any design
/// that is not identical (the report written or printed first).
fn kernel_report(results: &[(String, Result<(Build, Build), String>)]) -> Option<(Option<String>, Result<(), String>)> {
    let kernel = std::env::var("NAMING_CORPUS_KERNEL").ok().filter(|k| !k.trim().is_empty())?;
    let kernel = kernel.trim();
    // `NAMING_CORPUS_KERNEL_ROUTE=fillet=<name>`: only the operations the route names on the
    // kernel (`SOLIDCRAFT_KERNEL_ROUTE`), every other one on solidcore; several routes apart
    // (`fillet=<name>;boolean=<name>`) are a run each, all against this one solidcore build.
    let routes: Vec<Option<String>> = match std::env::var("NAMING_CORPUS_KERNEL_ROUTE") {
        Ok(spec) if !spec.trim().is_empty() => spec.split(';').map(str::trim).filter(|r| !r.is_empty()).map(|r| Some(r.to_owned())).collect(),
        _ => vec![None],
    };
    let mut reports = Vec::new();
    let mut off_on = Vec::new();
    let verdict = routes.iter().try_for_each(|route| {
        let on = match route {
            Some(route) => format!("{kernel} (route {route})"),
            None => kernel.to_owned(),
        };
        let (report, off) = kernel_run(results, kernel, route.as_deref(), &on)?;
        reports.push(report);
        if off > 0 {
            off_on.push(format!("{off} on {on}"));
        }
        Ok::<(), String>(())
    });
    let report = reports.join("\n");
    let mut printed = None;
    let verdict = verdict.and_then(|()| {
        match std::env::var_os("NAMING_CORPUS_KERNEL_REPORT") {
            Some(path) => std::fs::write(&path, &report)
                .map_err(|e| format!("NAMING_CORPUS_KERNEL_REPORT: could not write {}: {e}", Path::new(&path).display()))?,
            None => printed = Some(report),
        }
        let strict = std::env::var("NAMING_CORPUS_KERNEL_STRICT").is_ok_and(|v| v.trim() == "1");
        if strict && !off_on.is_empty() {
            return Err(format!("NAMING_CORPUS_KERNEL_STRICT: design(s) not identical: {}", off_on.join(", ")));
        }
        Ok(())
    });
    Some((printed, verdict))
}

/// One run of [`kernel_report`]: the corpus built again in a child process on `kernel` (or, with
/// `route`, with only the operations it names on the kernel), compared with `results`. The report
/// (`on` naming the run) and how many designs were not identical.
fn kernel_run(results: &[(String, Result<(Build, Build), String>)], kernel: &str, route: Option<&str>, on: &str) -> Result<(String, usize), String> {
    let dir = std::env::temp_dir().join(format!("naming-corpus-{}-{kernel}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("NAMING_CORPUS_KERNEL: {}: {e}", dir.display()))?;
    let other_dump = dir.join("dump.txt");
    let exe = std::env::current_exe().map_err(|e| format!("NAMING_CORPUS_KERNEL: this test's binary: {e}"))?;
    let picks_file = dir.join("picks.txt");
    let picks: String = results
        .iter()
        .filter_map(|(name, got)| Some((name, got.as_ref().ok()?)))
        .flat_map(|(name, (first, _))| first.picks.iter().map(move |p| pick_line(name, p) + "\n"))
        .collect();
    std::fs::write(&picks_file, picks).map_err(|e| format!("NAMING_CORPUS_KERNEL: {}: {e}", picks_file.display()))?;
    let mut child = Command::new(exe);
    child
        .args(["corpus_designs_name_alike_every_build_and_fail_where_a_reference_is_gone", "--exact", "--nocapture"])
        .env_remove("NAMING_CORPUS_KERNEL")
        .env_remove("NAMING_CORPUS_KERNEL_REPORT")
        .env_remove("NAMING_CORPUS_KERNEL_STRICT")
        .env_remove("NAMING_CORPUS_KERNEL_ROUTE")
        .env("NAMING_CORPUS_DUMP", &other_dump)
        .env("NAMING_CORPUS_PICKS", &picks_file)
        // Its designs open without their model cache, as they do here ([`without_model_cache`]).
        .env("NAMING_CORPUS_WITHOUT_MODEL_CACHE", "1");
    // With a route, solidcore makes every body the route does not send to the kernel, and the
    // kernel takes only the operations the route names (importing their operands).
    match route {
        Some(route) => child.env_remove("SOLIDCRAFT_KERNEL").env("SOLIDCRAFT_KERNEL_ROUTE", route),
        None => child.env("SOLIDCRAFT_KERNEL", kernel),
    };
    let run = child.output().map_err(|e| format!("NAMING_CORPUS_KERNEL: the run on {on} did not start: {e}"))?;
    let text = std::fs::read_to_string(&other_dump)
        .map_err(|e| format!("NAMING_CORPUS_KERNEL: the run on {on} wrote no dump ({e}); it said:\n{}", String::from_utf8_lossy(&run.stderr)))?;
    let _ = std::fs::remove_file(&other_dump);
    let _ = std::fs::remove_file(&picks_file);
    let _ = std::fs::remove_dir(&dir);
    let mut theirs: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut found: BTreeMap<&str, Vec<Found>> = BTreeMap::new();
    for line in text.lines() {
        let design = line.split('\t').next().unwrap_or_default();
        match line.strip_prefix(design).and_then(|l| l.strip_prefix("\tpick\t")) {
            Some(f) => found.entry(design).or_default().push(found_from(f).ok_or_else(|| format!("NAMING_CORPUS_KERNEL: not a pick: {line}"))?),
            None => theirs.entry(design).or_default().push(line.to_string()),
        }
    }
    let mut counts = BTreeMap::new();
    let mut pick_counts: BTreeMap<Outcome, usize> = BTreeMap::new();
    let mut pick_lines = String::new();
    let mut details = String::new();
    for (name, got) in results {
        let (mut how, apart) = compare(&dump_lines(name, got), theirs.get(name.as_str()).map(Vec::as_slice).unwrap_or_default());
        // A design that does not load there is counted as such: its picks were not looked up.
        if let Ok((first, _)) = got
            && how != Compared::FailsToBuild
        {
            let (outcomes, lines) = judge_picks(name, first, found.get(name.as_str()).map(Vec::as_slice).unwrap_or_default());
            if how == Compared::Identical
                && outcomes.keys().any(|o| !matches!(o, Outcome::Same | Outcome::SameWithinTolerance | Outcome::NotJudged | Outcome::NotTried))
            {
                how = Compared::PicksDiffer;
            }
            for (o, n) in outcomes {
                *pick_counts.entry(o).or_insert(0) += n;
            }
            for line in lines {
                pick_lines.push_str(&line);
                pick_lines.push('\n');
            }
        }
        *counts.entry(how).or_insert(0usize) += 1;
        if how != Compared::Identical {
            details.push_str(&format!("{name}: {}\n  {}\n", how.words(), apart.join("\n  ")));
        }
    }
    let summary: Vec<String> = counts.iter().map(|(how, n)| format!("{n} {}", how.words())).collect();
    // What the run on the kernel fell back to solidcore for, by kind, as it counted them: the
    // operations it has yet to take.
    let said = String::from_utf8_lossy(&run.stderr);
    let fell: Vec<&str> = said
        .lines()
        .skip_while(|l| !(l.starts_with("kernel ") && l.contains("fallback(s) to solidcore")))
        .take_while(|l| l.starts_with("kernel ") || l.starts_with("  "))
        .collect();
    let fell = if fell.is_empty() { String::new() } else { format!("{}\n", fell.join("\n")) };
    let outcomes: Vec<String> = pick_counts.iter().map(|(o, n)| format!("{n} {}", o.words())).collect();
    let picks = format!("picks made on solidcore find on {on}: {}\n{pick_lines}", outcomes.join(", "));
    let report = format!("naming corpus on {on} against solidcore, {} designs: {}\n{details}{picks}{fell}", results.len(), summary.join(", "));
    Ok((report, results.len() - counts.get(&Compared::Identical).copied().unwrap_or(0)))
}

/// When another kernel held bodies in this run (`SOLIDCRAFT_KERNEL=loopback`, say), where their
/// records were still read: the lines that make the record of a held body, most first. `None`
/// when no record of a held body was read.
fn record_reads_report() -> Option<String> {
    let reads = solidcraft_kernel::record_reads();
    if reads.reads == 0 {
        return None;
    }
    let mut sites = reads.sites;
    sites.sort_by(|a, b| b.conversions.cmp(&a.conversions).then(b.reads.cmp(&a.reads)));
    let mut out = format!("records of held bodies: {} made, {} reads", reads.conversions, reads.reads);
    for s in sites.iter().take(60) {
        out.push_str(&format!("\n  {:>8} made {:>10} reads  {}:{}", s.conversions, s.reads, s.file, s.line));
    }
    Some(out)
}

/// The build of `s`: its names, what `picks` find and how it saves, as the design was opened, then
/// what its stored names find. A design saved rolled back is rolled to its end for those: the steps after the
/// marker are not built where it was saved, and their names must find their faces and edges once
/// they are.
fn build(mut s: Session, picks: &Picks) -> Build {
    let (picks, unpicked, found) = {
        let st = s.model.state();
        let find = |picks: &[Pick]| -> Vec<Found> {
            let edge_names: Vec<Vec<String>> = st.bodies.iter().map(naming::edge_names).collect();
            picks.iter().map(|p| look_up(&st, &edge_names, p)).collect()
        };
        match picks {
            Picks::None => (Vec::new(), Vec::new(), Vec::new()),
            Picks::Make => {
                let (made, unpicked) = make_picks(&st);
                let found = find(&made);
                (made, unpicked, found)
            }
            Picks::Find(picks) => (Vec::new(), Vec::new(), find(picks)),
        }
    };
    let names = s.model.state().bodies.iter().flat_map(placed_names).collect();
    let saves_alike = saves_alike(&s);
    let mut refs = Vec::new();
    if s.doc.marker.is_some()
        && let Err(e) = s.execute("timeline.roll_to_end", &json!({}))
    {
        refs.push((format!("the design does not roll to its end: {e}"), false));
    }
    let s = &s;
    for f in s.doc.features.iter().filter(|f| !f.suppressed) {
        let from = refs.len();
        record_refs(&mut refs, s, f);
        // A name that finds nothing is sound when its feature fails: it asks for the reference
        // to be picked again.
        if s.model.result(f.id).is_some_and(|r| r.error.is_some()) {
            refs.iter_mut().skip(from).for_each(|(_, ok)| *ok = true);
        }
    }
    Build { names, refs, picks, unpicked, found, saves_alike }
}

/// Where two builds name their faces and edges apart (at most `cap` of them): a name only one
/// has, or a face or edge of that name somewhere else (1e-6 of its size, to the mesh's rounding).
fn differences(a: &Build, b: &Build, cap: usize) -> Vec<String> {
    let mut out = Vec::new();
    if a.names.len() != b.names.len() {
        out.push(format!("{} named faces and edges, then {}", a.names.len(), b.names.len()));
    }
    for ((n, x), (m, y)) in a.names.iter().zip(&b.names) {
        if n != m || !same_place(x, y) {
            out.push(format!("{n} at {x:?}, then {m} at {y:?}"));
        }
    }
    for ((r, _), (q, _)) in a.refs.iter().zip(&b.refs) {
        if r != q {
            out.push(format!("{r}, then {q}"));
        }
    }
    if a.refs.len() != b.refs.len() {
        out.push(format!("{} stored names, then {}", a.refs.len(), b.refs.len()));
    }
    out.truncate(cap);
    out
}

/// Whether two places of a face or edge ([`placed_names`]) are one: apart by no more than 1e-6 of
/// its size, to the mesh's rounding. Two builds of a design need not repeat a mesh's last bits
/// (fixtures/t4812-spline-cut-sliver-rim-round does not, on solidcore, from one run to the next).
fn same_place(x: &[f64; 4], y: &[f64; 4]) -> bool {
    let scale = x.iter().chain(y).fold(1.0f64, |s, v| s.max(v.abs()));
    x.iter().zip(y).all(|(p, q)| (p - q).abs() <= 1e-6 * scale)
}

/// Designs whose names differ from one build to the next today: (design, why). Their
/// differences are printed, not failed on, until the cause is fixed; a stored name that finds
/// nothing still fails.
const UNSTABLE: [(&str, &str); 1] = [(
    "regressions/closed_sweep_torus_cut",
    "the halves of each swept wall lie level along every axis, so which is `#1` and which `#2` follows the order the kernel gives the faces in, which changes from one build to the next",
)];

/// What fails today, one design and one problem a line: (design, how its problem starts, why). It is
/// printed, not failed on. Any other problem fails the test, of these designs too, and so does a
/// line here whose problem is gone. It is kept here and not in `tests/KNOWN_FAILING_TESTS`, which
/// lists whole tests: there, one design that fails hid every design that failed after it.
const KNOWN: [(&str, &str, &str); 3] = [
    (
        "fixtures/fillet-closed-spline-corner-0.77.0",
        "stored names that find nothing, in features that build:\n  ref Fillet1 (3) edge 0 `F2:side:s1#1|F2:side:s1#2` -> gone",
        "#45052: the spline's wall was cut in strips then, and the names of the two beside the corner are gone; the round finds the corner by its place and says so, which this lookup by name doesn't",
    ),
    (
        "regressions/ball_pieces_joined_without_a_volume",
        "does not load: step 19 (solid.combine): ",
        "#38714: two parts of a ball whose join came out as a body without a volume; the join is refused now, and its own test takes the whole ball or the refusal",
    ),
    (
        "regressions/fuzz_seed_158_shell",
        "does not load: step 8 (solid.shell): ",
        "#24551: two cylinders cross under the open face, and the gap in the offset's loops there cannot be bridged (solidcore#3454); never built",
    ),
];

/// Of `problems` (design, what is wrong), those `known` does not list, then the lines of `known`
/// whose design is one of `designs` but whose problem is gone.
fn not_known(problems: &[(String, String)], designs: &[&str], known: &[(&str, &str, &str)]) -> Vec<String> {
    let is = |(design, starts, _): &(&str, &str, &str), (name, what): &(String, String)| design == name && what.starts_with(starts);
    let new = problems.iter().filter(|p| !known.iter().any(|k| is(k, p))).map(|(name, what)| format!("{name}: {what}"));
    let gone = known
        .iter()
        .filter(|k| designs.contains(&k.0) && !problems.iter().any(|p| is(k, p)))
        .map(|(design, starts, _)| format!("{design}: KNOWN lists a problem it no longer has, remove it: {starts}"));
    new.chain(gone).collect()
}

/// Of the names that find nothing, only a Delete Face's whose saved point lies on one face counts
/// as found, as the feature finds it (#14206, #41683). One whose point lies on no face or on an
/// edge between two, one with no point, and another feature's are each still gone.
#[test]
fn only_a_deleted_face_is_found_by_its_point() {
    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let on_the_round = Vec3::new(35.0 + h, 15.0, 15.0 + h);
    let refs = |command: &str, params: Value, change: &dyn Fn(&mut Feature)| {
        let mut s = crate::cli_support::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20, "body_name": "B"})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[40, 15, 20]], "radius": 5})).unwrap();
        s.execute(command, &params).unwrap();
        let mut f = s.doc.features.last().unwrap().clone();
        assert!(!f.face_names[0].is_empty(), "{command} saves its face's name");
        f.face_names[0] = "F99:side:l9".into();
        change(&mut f);
        let mut out = Vec::new();
        record_refs(&mut out, &s, &f);
        out
    };
    let delete = |change: &dyn Fn(&mut Feature)| refs("face.delete", json!({"faces": [[on_the_round.x, on_the_round.y, on_the_round.z]]}), change);
    let moved = |p: Vec3| {
        delete(&move |f| {
            for q in f.kind.face_points_mut() {
                *q = p;
            }
        })
    };
    let found = |out: &[(String, bool)]| out.iter().map(|(_, ok)| *ok).collect::<Vec<_>>();

    let by_point = delete(&|_| {});
    assert_eq!(found(&by_point), [true], "{by_point:?}");
    assert!(by_point[0].0.contains("B face F2:blend") && by_point[0].0.ends_with("[by its point]"), "{by_point:?}");
    let in_the_air = moved(Vec3::new(20.0, 15.0, 60.0));
    assert_eq!(found(&in_the_air), [false], "{in_the_air:?}");
    let on_an_edge = moved(Vec3::new(35.0, 15.0, 20.0));
    assert_eq!(found(&on_an_edge), [false], "{on_an_edge:?}");
    let no_point = delete(&|f| f.face_names.push("F98:side:l9".into()));
    assert_eq!(found(&no_point), [true, false], "{no_point:?}");
    // A Shell's open face, its point on the top and nowhere else.
    let shell = refs("solid.shell", json!({"faces": [[10, 15, 20]], "thickness": 2}), &|_| {});
    assert_eq!(found(&shell), [false], "{shell:?}");
}

/// A problem [`KNOWN`] lists hides neither another design's problem nor another one of its own
/// design, and a line whose problem is gone is reported.
#[test]
fn a_known_problem_hides_no_other() {
    let known = [("a", "does not load: step 8", "why")];
    let p = |name: &str, what: &str| (name.to_owned(), what.to_owned());
    let listed = p("a", "does not load: step 8 (solid.shell): refused");
    assert!(not_known(std::slice::from_ref(&listed), &["a", "b"], &known).is_empty());
    assert_eq!(not_known(&[listed.clone(), p("b", "does not load: step 8")], &["a", "b"], &known), ["b: does not load: step 8"]);
    assert_eq!(not_known(&[listed, p("a", "two builds name it apart")], &["a"], &known), ["a: two builds name it apart"]);
    let gone = not_known(&[p("a", "does not load: step 2")], &["a"], &known);
    assert!(gone.len() == 2 && gone[0] == "a: does not load: step 2" && gone[1].contains("remove it"), "{gone:?}");
    // A run without the design (the sample) says nothing of it.
    assert!(not_known(&[], &["b"], &known).is_empty());
}

/// The designs that take longest to build, heaviest first, with one build's time (ci profile,
/// `load` and `build` of this test with one worker, 2026-11-21). Each of the 38 designs that took
/// over 5 s in a full parallel run was timed this way, and the list keeps the 23 that took over
/// 3.5 s. The slowest design left off took 2.9 s. The test hands them out first, and each design's
/// two builds go to two workers, so a heavy design is never built twice in a row on one worker
/// while the rest wait. Only the order of the work depends on this list. A stale entry makes the
/// test slower, never wrong. Re-measure when a design here gets much faster, or one not listed
/// takes over 5 s.
const HEAVIEST: [&str; 23] = [
    "oracle/81-fillet-spline-radius",                  // 29.6 s
    "regressions/fins_joined_into_their_hub",          // 24.8 s
    "oracle/83-boundary-loop-thicken",                 // 17.4 s
    "regressions/round_pieces_swept_under_a_degree",   // 15.9 s
    "fixtures/revolve-360-cut",                        // 12.1 s
    "demo/enclosure_steps",                            // 11.0 s
    "regressions/battery_case_pleats",                 // 10.4 s
    "regressions/fuzz_seed_141_boolean_cut",           // 8.7 s
    "fixtures/battery-tpu-case-v2",                    // 8.2 s
    "examples/sensor_enclosure",                       // 7.4 s
    "regressions/closed_sweep_torus_cut",              // 7.3 s
    "demo/pi-case-0.8",                                // 6.8 s
    "oracle/35-fillet-curved-curved",                  // 6.6 s
    "regressions/oblique_cuts_through_chamfered_ring", // 6.2 s
    "oracle/47-draft-curved-pocket",                   // 5.9 s
    "oracle/59-enclosure-base",                        // 5.5 s
    "fixtures/battery-tpu-case",                       // 5.0 s
    "demo/pi-case",                                    // 4.9 s
    "oracle/41-tube-radial-holes",                     // 4.6 s
    "typical/filleted-shelled-box",                    // 4.1 s
    "regressions/front_triangle_hull_triangle",        // 3.9 s
    "oracle/42-overlapping-patterns",                  // 3.9 s
    "oracle/60-pipe-flange",                           // 3.7 s
];

/// The designs every merge checks: the full corpus (about 230 designs, over two minutes on a CI
/// runner) runs nightly (`.config/nextest.toml`). One or two of each kind of stored name and of
/// each way a design is read: fillet and chamfer edges, split pieces, faces a shell, hole, lip or
/// boss picks, sketches on faces (projected, stacked), sheet metal flanges and hems, patterns, a
/// revolve, files from before 0.9 and 1.0, a design container, a reference recipe and the samples.
const SAMPLE: [&str; 13] = [
    "corpus/naming-split-pieces",
    "corpus/m0-box-fillet-hole",
    "corpus/m0-revolve-primitives",
    "corpus/issue-489-stacked-join",
    "corpus/modern-path-pattern",
    "hole_matrix/mirror_bottom_blind",
    "taper/two_tapered_bosses_filleted",
    "projection/engraved_face_sketched",
    "fixtures/shell-outer-sketch-timeline",
    "typical/filleted-shelled-box",
    "oracle/73-sm-hem",
    "samples/sheet-metal-bracket",
    "samples/plastic-enclosure",
];

/// A sample of the corpus ([`SAMPLE`]), checked as the whole corpus is.
#[test]
fn a_sample_of_the_corpus_names_alike_every_build_and_fails_where_a_reference_is_gone() {
    let designs: Vec<(String, Source)> = designs().into_iter().filter(|(name, _)| SAMPLE.contains(&name.as_str())).collect();
    let found: Vec<&str> = designs.iter().map(|(name, _)| name.as_str()).collect();
    for name in SAMPLE {
        assert!(found.contains(&name), "SAMPLE lists `{name}`, which is not in the corpus any more");
    }
    check(designs, false);
}

/// The designs of `corpus` whose files `paths` lists (from the repository's root, separated by
/// spaces). A listed file that is not there is passed over: the change deleted it. One that is
/// there but that the corpus does not read is an error.
fn only_listed(corpus: Vec<(String, Source)>, paths: &str) -> Vec<(String, Source)> {
    let root = root();
    let mut listed: Vec<PathBuf> = paths.split_whitespace().map(|p| root.join(p)).filter(|p| p.exists()).collect();
    let found: Vec<(String, Source)> = corpus
        .into_iter()
        .filter(|(_, source)| match source {
            Source::File(path) => listed.iter().position(|p| p == path).map(|i| listed.swap_remove(i)).is_some(),
            Source::Sample(_) => false,
        })
        .collect();
    assert!(listed.is_empty(), "NAMING_CORPUS_DESIGNS lists files the corpus does not read: {listed:?}");
    found
}

/// A list of design files picks those designs and no others, and a deleted one is passed over.
#[test]
fn a_list_of_files_picks_their_designs() {
    let names = |paths: &str| only_listed(designs(), paths).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    assert_eq!(
        names("tests/oracle/73-sm-hem/recipe.json examples/deleted.json examples/acceptance/sensor_enclosure.json "),
        ["examples/sensor_enclosure", "oracle/73-sm-hem"]
    );
    assert!(names("examples/deleted.json").is_empty());
    assert!(std::panic::catch_unwind(|| names("Cargo.toml")).is_err(), "a file the corpus does not read is an error");
}

/// The whole corpus. Nightly (`.config/nextest.toml`) and in a merge batch that changes an example
/// design or this file (`naming_corpus_paths` in `.github/workflows/ci.yml`); every merge checks
/// [`SAMPLE`]. A pull request that adds or changes designs checks those alone:
/// `NAMING_CORPUS_DESIGNS` lists their files (`naming_design_paths` there).
#[test]
fn corpus_designs_name_alike_every_build_and_fail_where_a_reference_is_gone() {
    let designs = designs();
    for heavy in HEAVIEST {
        assert!(designs.iter().any(|(name, _)| name == heavy), "HEAVIEST lists `{heavy}`, which is not in the corpus any more");
    }
    match std::env::var("NAMING_CORPUS_DESIGNS") {
        Ok(paths) if !paths.trim().is_empty() => {
            let designs = only_listed(designs, &paths);
            eprintln!("NAMING_CORPUS_DESIGNS: {} design(s) checked", designs.len());
            check(designs, true);
        }
        _ => check(designs, true),
    }
}

/// Every design of `designs` loads, two builds name it alike and its stored names find what they
/// name. With `compared` (the whole corpus, or the designs `NAMING_CORPUS_DESIGNS` lists) it also
/// writes `NAMING_CORPUS_DUMP` and compares with `NAMING_CORPUS_KERNEL`.
fn check(designs: Vec<(String, Source)>, compared: bool) {
    // Comparing with another kernel (`NAMING_CORPUS_KERNEL`), this run is the reference: solidcore.
    let asked = std::env::var("SOLIDCRAFT_KERNEL").unwrap_or_default();
    assert!(
        std::env::var_os("NAMING_CORPUS_KERNEL").is_none() || ["", "solidcore"].contains(&asked.trim()),
        "NAMING_CORPUS_KERNEL compares with solidcore: unset SOLIDCRAFT_KERNEL (it is `{asked}`)"
    );
    // The kernel `SOLIDCRAFT_KERNEL` names, as the CLI registers it (none by default, and none for
    // the loopback, which the router handles itself, unless `SOLIDCRAFT_LOOPBACK_OPERATIONS=1`
    // registers its operations).
    let registered = solidcraft_cli::install_kernel();
    // Every design is built twice, as two jobs: (design, which build). The heaviest go first.
    let rank = |name: &str| HEAVIEST.iter().position(|h| *h == name).unwrap_or(HEAVIEST.len());
    let mut jobs: Vec<(usize, usize)> = (0..designs.len()).flat_map(|d| [(d, 0), (d, 1)]).collect();
    jobs.sort_by_key(|&(d, build)| (rank(&designs[d].0), d, build));
    let to_find = if compared { picks_to_find() } else { None };
    let make = compared && std::env::var_os("NAMING_CORPUS_KERNEL").is_some_and(|k| !k.is_empty());
    // For the first build alone: the second only shows that a build repeats.
    let picks = |d: usize, which: usize| match &to_find {
        Some(all) if which == 0 => Picks::Find(all.get(&designs[d].0).cloned().unwrap_or_default()),
        None if which == 0 && make => Picks::Make,
        _ => Picks::None,
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let builds = std::sync::Mutex::new(BTreeMap::new());
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(jobs.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(&(d, which)) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let got = load(&designs[d].1).map(|s| build(s, &picks(d, which)));
                    builds.lock().unwrap_or_else(|e| e.into_inner()).insert((d, which), got);
                }
            });
        }
    });
    let _ = std::fs::remove_dir_all(copies_dir());
    let mut builds = builds.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut results: Vec<(String, Result<(Build, Build), String>)> = designs
        .iter()
        .enumerate()
        .map(|(d, (name, _))| {
            let first = builds.remove(&(d, 0)).unwrap();
            let second = builds.remove(&(d, 1)).unwrap();
            (name.clone(), first.and_then(|first| Ok((first, second?))))
        })
        .collect();
    results.sort_by(|a, b| a.0.cmp(&b.0));
    if let Err(e) = if compared { dump(&results) } else { Ok(()) } {
        eprintln!("{e}");
    }
    if let Some(report) = record_reads_report() {
        eprintln!("{report}");
    }
    // What fell back to solidcore with a kernel registered, by kind: the operations it has yet to
    // take.
    if let Some(kernel) = registered {
        let fallbacks = solidcraft_kernel::held_kernel::fallbacks();
        eprintln!("kernel {kernel}: {} fallback(s) to solidcore", fallbacks.iter().map(|(_, n)| n).sum::<u64>());
        for (what, n) in &fallbacks {
            eprintln!("  {n:>6}  {what}");
        }
        // Per operation, what the kernel made of what it was asked, and the operands it imported
        // (a route of single operations) with the time that took.
        for ((op, by), c) in solidcraft_kernel::held_kernel::counts() {
            eprintln!(
                "  {op} on {by}: {} made, {} declined, {} failed ({} refused by solidcore too), {} on operands not its own, {} imported in {:.3} s",
                c.made,
                c.declined,
                c.failed,
                c.refused_too,
                c.not_held,
                c.imported,
                std::time::Duration::from_nanos(c.import_nanos).as_secs_f64()
            );
        }
    }
    let mut problems = Vec::new();
    if let Some((report, verdict)) = if compared { kernel_report(&results) } else { None } {
        if let Some(report) = report {
            eprintln!("{report}");
        }
        if let Err(e) = verdict {
            problems.push(e);
        }
    }
    let mut of_designs: Vec<(String, String)> = Vec::new();
    for (name, got) in &results {
        let mut wrong = |what: String| of_designs.push((name.clone(), what));
        let (first, second) = match got {
            Ok(builds) => builds,
            Err(e) => {
                wrong(format!("does not load: {e}"));
                continue;
            }
        };
        // Both builds save, open and save again. One problem is enough, from either of them.
        if let Some(e) = first.saves_alike.as_ref().err().or(second.saves_alike.as_ref().err()) {
            wrong(e.clone());
        }
        let lost: Vec<&str> = first.refs.iter().filter(|(_, ok)| !ok).map(|(r, _)| r.as_str()).collect();
        if !lost.is_empty() {
            wrong(format!("stored names that find nothing, in features that build:\n  {}", lost.join("\n  ")));
        }
        let apart = differences(first, second, 40);
        if !apart.is_empty() {
            match UNSTABLE.iter().find(|(design, _)| design == name) {
                Some((_, why)) => eprintln!("{name} (not checked: {why}):\n  {}", apart.join("\n  ")),
                None => wrong(format!("two builds name it apart (first, then second):\n  {}", apart.join("\n  "))),
            }
        }
    }
    for (name, what) in &of_designs {
        if let Some((_, _, why)) = KNOWN.iter().find(|(design, starts, _)| design == name && what.starts_with(starts)) {
            eprintln!("{name} (known, {why}): {what}");
        }
    }
    let checked: Vec<&str> = results.iter().map(|(name, _)| name.as_str()).collect();
    problems.extend(not_known(&of_designs, &checked, &KNOWN));
    assert!(problems.is_empty(), "{} problem(s) in {} design(s) of the corpus:\n{}", problems.len(), results.len(), problems.join("\n"));
}
