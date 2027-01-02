//! Helpers the engine's tests share (`Folder`, `image_file`, `imported_box`, ...). They use only
//! the engine's public API, so the tests in src/ (as `crate::tests::...`) and the ones in
//! tests/unit/ (the same path there, from tests/integration.rs) build this one file. Each build
//! uses only some of them.
#![allow(dead_code)]

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind, MeshData};

use crate::Session;

/// The chosen-programs list and the made-up slicers are process-wide: tests that set them take
/// turns.
pub(crate) static CHOSEN_PROGRAMS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A folder of the test's own, removed when dropped.
pub(crate) struct Folder(pub std::path::PathBuf);

impl Folder {
    pub(crate) fn new(name: &str) -> Folder {
        let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The folder's real path: macOS's temporary folder is a link (`/var` for `/private/var`), and
        // the app names a file by its real path, so a test compares against that one.
        let dir = dir.canonicalize().unwrap_or(dir);
        Folder(dir)
    }
    pub(crate) fn path(&self, file: &str) -> String {
        self.0.join(file).to_str().unwrap().to_string()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The rebuild of a design saved without a step that failed then and builds now said `said`: that
/// `body` is shown as rebuilt. Undone here, so the saved body shows; Redo shows the rebuilt one.
#[track_caller]
pub(crate) fn rebuilt_then_undone(s: &mut Session, said: &str, body: &str) {
    assert!(said.contains(" failed when this design was saved") && said.contains(&format!("{body} is shown as rebuilt")), "{said}");
    assert!(!said.contains("came out differently") && said.contains("Undo shows"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    s.execute("edit.undo", &json!({})).unwrap();
}

/// Writes `bytes` to an image file for a test and returns its path: an image is given to
/// `canvas.insert` and `canvas.decal` as a file, never as text. The file is named for its bytes, in
/// one folder every test process shares: the same picture is one file however many tests use it,
/// and a test run no longer leaves a folder of its own per test process in the temporary folder.
pub(crate) fn image_file(bytes: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut hasher = std::hash::DefaultHasher::new();
    bytes.hash(&mut hasher);
    let name = format!("{:016x}-{}", hasher.finish(), bytes.len());
    let dir = solidcraft_io::vfs::temp_dir().join("solidcraft-test-images");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.img"));
    let in_place = || std::fs::read(&path).is_ok_and(|kept| kept == bytes);
    if !in_place() {
        // Written beside it and moved into place, so a test in another process reading the same
        // picture never sees half a file; one put in place by another process meanwhile stays. A
        // virus scanner can hold the new file for a moment: a few tries before giving up.
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let part = dir.join(format!("{name}.{}-{n}.part", std::process::id()));
        std::fs::write(&part, bytes).unwrap();
        let mut failed = None;
        for _ in 0..20 {
            failed = match std::fs::rename(&part, &path) {
                Ok(()) => None,
                Err(_) if in_place() => None,
                Err(e) => Some(e),
            };
            if failed.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = std::fs::remove_file(&part);
        if let Some(e) = failed {
            panic!("test image {}: {e}", path.display());
        }
    }
    path.to_string_lossy().into_owned()
}

/// A PNG's width and height (its IHDR).
pub(crate) fn png_size(png: &[u8]) -> (u32, u32) {
    let be = |i: usize| u32::from_be_bytes([png[i], png[i + 1], png[i + 2], png[i + 3]]);
    (be(16), be(20))
}

pub(crate) fn hostile_values() -> Vec<Value> {
    vec![
        Value::Null,
        json!(true),
        json!(-1),
        json!(0),
        json!(1e308),
        json!(-1e308),
        json!(""),
        json!("nope"),
        json!("1/0"),
        json!("((((((((((1"),
        json!("w = 20"),
        json!("w ="),
        json!("= 20"),
        json!("mm = 5"),
        json!("w = w"),
        json!("w == 1/0"),
        // Every value input reads `name = expression` (#4071).
        json!("a = = 3"),
        json!("é = 1e308 * 10"),
        json!(format!("{} = 1", "n".repeat(5000))),
        json!("7.85 g/cm³ * 1 kg^17"),
        json!([]),
        json!([1e308, -1e308]),
        json!([0, 0, 0]),
        json!([[0, 0], [0, 0]]),
        json!(["origin", "origin"]),
        json!({}),
        json!({"x": 1}),
        json!([{"point": [0, 0]}]),
        json!([{"body": "Body1", "index": 999999}]),
    ]
}

/// Shared W23 assembly fixture (#11773): run the same command script for BOM,
/// balloon, drawing-view and table tests. Each `as` name maps to the occurrence
/// returned by that step, so all four suites use one set of names and results.
/// `cfg(test)`, so the package-includes check passes over it: the fixture is outside the crate.
#[cfg(test)]
pub(crate) fn w23_assembly_sheet() -> (Session, std::collections::BTreeMap<String, u64>) {
    let script: Value = serde_json::from_str(include_str!("../../../tests/fixtures/w23-assembly-sheet/assembly.json")).unwrap();
    let mut session = Session::default();
    let results = session.run_script(&script).unwrap();
    let mut occurrences = std::collections::BTreeMap::new();
    for (command, reply) in script["commands"].as_array().unwrap().iter().zip(results.iter()) {
        if let Some(name) = command["as"].as_str() {
            let id = reply["occurrence"].as_u64().unwrap_or_else(|| panic!("assembly step {name} did not return an occurrence"));
            assert!(occurrences.insert(name.to_owned(), id).is_none(), "duplicate assembly fixture name: {name}");
        }
    }
    (session, occurrences)
}

/// A design whose only feature imports a 10 x 20 x 30 mm box as the mesh body `Mesh`. The
/// schema tests (`schema/mesh_tests.rs`) convert it too.
pub(crate) fn imported_box() -> Session {
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "public-safe-box.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: Some([0.2, 0.5, 0.8]),
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    Session::new(doc)
}

/// Inserts a 10 × 20 × 30 mm mesh box as body `name` of the active component, from an STL file.
pub(crate) fn insert_mesh_box(s: &mut Session, name: &str) {
    let dir = std::env::temp_dir().join(format!("solidcraft-insert-mesh-box-{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("box.stl");
    let mut source = Session::default();
    source.execute("solid.box", &serde_json::json!({"length": 10, "width": 20, "height": 30})).unwrap();
    source.execute("file.export", &serde_json::json!({"path": stl.to_string_lossy()})).unwrap();
    let before: std::collections::BTreeSet<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    s.execute("file.insert_mesh", &serde_json::json!({"path": stl.to_string_lossy()})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let made = s.model.state().bodies.iter().find(|b| b.body.is_mesh() && !before.contains(&b.name)).map(|b| b.name.clone()).unwrap();
    if made != name {
        s.execute("body.rename", &serde_json::json!({"body": made, "name": name})).unwrap();
    }
}

/// A closed box with planar grids dense enough to have interior collapsible edges.
pub(crate) fn subdivided_box() -> Session {
    let mut s = imported_box();
    let FeatureKind::MeshImport { meshes, .. } = &mut s.doc_mut().features[0].kind else { panic!("mesh") };
    let mesh = &mut meshes[0];
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    let faces = [
        ([0., 0., 0.], [0., 3., 0.], [3., 0., 0.]),
        ([0., 0., 12.], [3., 0., 0.], [0., 3., 0.]),
        ([0., 0., 0.], [3., 0., 0.], [0., 0., 3.]),
        ([0., 12., 0.], [0., 0., 3.], [3., 0., 0.]),
        ([0., 0., 0.], [0., 0., 3.], [0., 3., 0.]),
        ([12., 0., 0.], [0., 3., 0.], [0., 0., 3.]),
    ];
    for (origin, u, v) in faces {
        let base = (positions.len() / 3) as u32;
        for y in 0..=4 {
            for x in 0..=4 {
                positions.extend((0..3).map(|i| origin[i] + u[i] * f64::from(x) + v[i] * f64::from(y)));
            }
        }
        for y in 0..4 {
            for x in 0..4 {
                let a = base + y * 5 + x;
                triangles.extend([a, a + 1, a + 6, a, a + 6, a + 5]);
            }
        }
    }
    mesh.positions = positions.into();
    mesh.triangles = triangles.into();
    s.refresh();
    s
}

/// A copy of the saved design `path`, written into `dir`, with each feature's result numbers set to
/// this build's. A file another build saved is evaluated again on open; this copy opens the way
/// one this build saved does, so only a salt in a feature's fingerprint rebuilds it. A saved-design
/// test for a salt opens the file as saved and this copy.
pub(crate) fn retagged(path: &std::path::Path, dir: &std::path::Path) -> std::path::PathBuf {
    retagged_but(path, dir, None)
}

/// [`retagged`], with the numbers of the family `kept` left as saved: the copy opens the way one does
/// that was saved by a build which differs from this one in that family alone.
pub(crate) fn retagged_but(path: &std::path::Path, dir: &std::path::Path, kept: Option<&str>) -> std::path::PathBuf {
    use std::io::{Read as _, Write as _};
    let to = dir.join("retagged.sc");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(&to).unwrap());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut cache: Value = serde_json::from_slice(&data).unwrap();
            for feature in cache["model"]["features"].as_array_mut().unwrap() {
                for (family, number) in feature["results"].as_object_mut().unwrap() {
                    if kept == Some(family.as_str()) {
                        continue;
                    }
                    let family = solidcraft_kernel::result_versions::Family::named(family).unwrap();
                    *number = json!(solidcraft_kernel::result_versions::version(family));
                }
            }
            data = serde_json::to_vec(&cache).unwrap();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap();
    to
}

pub(crate) fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// [`run`] for a Move or Scale whose `p` names each body once, with `bodies` then put in its
/// feature's list. The commands refuse a body listed twice (#41338), but a design saved before they
/// did can hold such a list, and is built by it.
pub(crate) fn run_as_saved(s: &mut Session, id: &str, p: Value, bodies: &[&str]) -> Value {
    use solidcraft_doc::{BodyName, FeatureKind};
    let reply = run(s, id, p);
    let feature = reply["feature"].as_u64().unwrap();
    match s.doc_mut().feature_mut(feature).map(|f| &mut f.kind) {
        Some(FeatureKind::Move { bodies: listed, .. } | FeatureKind::Scale { bodies: listed, .. }) => {
            *listed = bodies.iter().map(|b| BodyName((*b).to_string())).collect();
        }
        other => panic!("{id} made {other:?}"),
    }
    s.refresh();
    let error = s.model.result(feature).and_then(|r| r.error.clone());
    assert!(error.is_none(), "{id} with {bodies:?}: {error:?}");
    reply
}

pub(crate) fn volume(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    m["total"]["volume_mm3"].as_f64().unwrap()
}

pub(crate) fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// The volume of `name`, which must be one closed body that the kernel's own check takes.
#[track_caller]
pub(crate) fn sound_volume(s: &Session, name: &str) -> f64 {
    let state = s.world_state().unwrap();
    let body = &state.body(name).unwrap().body;
    assert!(body.validity().is_empty() && !body.is_surface() && body.shell_count() == 1, "{name}: {:?}", body.validity());
    solidcraft_kernel::measure(body).unwrap().volume
}

/// weld.create's parameters for a fillet on a T joint of its own: a base plate and a web standing
/// on it, made here `n` x 100 mm along y from the others, the web's +x side and the base's top
/// picked; `extra` keys are added. A weld needs picks or a path (no symbol-only welds, 18 Dec),
/// so a test that needs a saved weld places it here.
pub(crate) fn tee_weld(s: &mut Session, n: u32, extra: Value) -> Value {
    let (base, web, y) = (format!("Base{n}"), format!("Web{n}"), f64::from(n) * 100.0);
    let corner = y - 20.0;
    s.execute("solid.box", &json!({"length":42,"width":40,"height":8,"corner":[-30,corner,0],"operation":"new","body_name":&base})).unwrap();
    s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,corner,8],"operation":"new","body_name":&web})).unwrap();
    let state = s.model.state();
    // the face hit on the plane `axis` = `at`
    let hit = |name: &str, from: [f64; 3], dir: [f64; 3], axis: usize, at: f64| {
        state.body(name).unwrap().body.face_hits_by_ray(from, dir).unwrap().into_iter().find(|h| (h.point[axis] - at).abs() < 1e-6).unwrap()
    };
    let side = hit(&web, [20.0, y, 20.0], [-1.0, 0.0, 0.0], 0, 4.0);
    let top = hit(&base, [8.0, y, 50.0], [0.0, 0.0, -1.0], 2, 8.0);
    let mut weld = json!({"weld_type":"fillet","picks":{"line":[
        {"face":side.point,"body":web,"index":side.face},
        {"face":top.point,"body":base,"index":top.face}
    ]}});
    if let (Some(weld), Some(extra)) = (weld.as_object_mut(), extra.as_object()) {
        weld.extend(extra.clone());
    }
    weld
}

/// The radii at four angles about the axis of body `B`, `depth` in from `at`.
pub(crate) fn end_radii(s: &Session, at: Vec3, inward: Vec3, depth: f64, internal: bool, max: f64) -> [f64; 4] {
    let state = s.model.state();
    let body = &state.body("B").unwrap().body;
    [0.3, 1.7, 3.5, 5.0].map(|angle| end_radius(body, at, inward, depth, angle, internal, max))
}

/// The radius about the axis through `at` (a point on the axis) of a threaded hole's void
/// (`internal`) or of a shaft, `depth` along `inward` from `at`, along the ray at `angle`: from
/// point classification, the first material going out from the hole's axis, or the first
/// material going in from `max` on a shaft.
fn end_radius(b: &solidcraft_kernel::Body, at: Vec3, inward: Vec3, depth: f64, angle: f64, internal: bool, max: f64) -> f64 {
    let ray = Vec3::new(1.0, 0.0, 0.0) * angle.det_cos() + Vec3::new(0.0, 1.0, 0.0) * angle.det_sin();
    let inside = |r: f64| matches!(b.classify_point(at + inward * depth + ray * r), Ok(solidcraft_kernel::PointClass::Inside));
    let step = 0.05;
    let (mut lo, mut hi) = if internal { (0.0, 0.2) } else { (max + step, max) };
    while !inside(hi) {
        lo = hi;
        hi += if internal { step } else { -step };
        assert!(hi > 0.0 && hi <= max + 1.0, "no material along the ray at depth {depth}");
    }
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        if inside(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}
