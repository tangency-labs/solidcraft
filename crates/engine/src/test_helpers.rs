//! Helpers the engine's tests share (`Folder`, `image_file`, `imported_box`, ...). They use only
//! the engine's public API, so the tests in src/ (as `crate::tests::...`) and the ones in
//! tests/unit/ (the same path there, from tests/integration.rs) build this one file. Each build
//! uses only some of them.
#![allow(dead_code)]

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind, MeshData};

use crate::Session;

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

/// A STEP XML file written by hand: each part by its name, with the file it is in (none: "") and
/// the parts placed in it, each as (part, occurrence, what is in its `Placement`). `unit` is the
/// name of the file's unit of length, `more` what else is in it.
pub(crate) fn step_xml(unit: &str, parts: &[(&str, &str, &[(&str, &str, String)])], more: &str) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <n0:Uos xmlns:n0=\"http://standards.iso.org/iso/ts/10303/-4442/ed-3/tech/xml-schema/domain_model\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n\
         <Header><Name>by hand</Name><OriginatingSystem>a test</OriginatingSystem></Header><DataContainer xsi:type=\"n0:AP242DataContainer\">\n",
    );
    let (prefix, name) = unit.split_once(' ').unwrap_or(("", unit));
    let prefix = if prefix.is_empty() { String::new() } else { format!("<Prefix><ClassString>{prefix}</ClassString></Prefix>") };
    out += &format!(
        "<Unit uid=\"unit\"><Name><ClassString>{name}</ClassString></Name>{prefix}<Quantity><ClassString>length</ClassString></Quantity></Unit>\
         <ExchangeContext uid=\"context\"><DefaultUnit uidRef=\"unit\"/></ExchangeContext>\n"
    );
    for (i, (part, file, placed)) in parts.iter().enumerate() {
        out += &format!(
            "<Part uid=\"p{i}\"><Id id=\"{part}-01\"/><Name><CharacterString>{part}</CharacterString></Name>\
             <Versions><PartVersion uid=\"pv{i}\"><Id id=\"1\"/><Views><PartView uid=\"v{i}\" xsi:type=\"n0:AssemblyDefinition\">"
        );
        if !file.is_empty() {
            out += &format!("<DefiningGeometry uidRef=\"m{i}\"/>");
        }
        for (_, occurrence, _) in parts.iter().flat_map(|(.., placed)| *placed).filter(|(of, ..)| of == part) {
            out += &format!("<Occurrence uid=\"o-{occurrence}\" xsi:type=\"n0:SingleOccurrence\"><Id id=\"{occurrence}\"/></Occurrence>");
        }
        for (_, occurrence, placement) in *placed {
            out += &format!(
                "<ViewOccurrenceRelationship uid=\"u-{occurrence}\" xsi:type=\"n0:NextAssemblyOccurrenceUsage\"><Related uidRef=\"o-{occurrence}\"/>\
                 <Placement>{placement}</Placement></ViewOccurrenceRelationship>"
            );
        }
        out += "</PartView></Views></PartVersion></Versions></Part>\n";
        if !file.is_empty() {
            let (folder, name) = file.rsplit_once('/').unwrap_or(("", file));
            let folder = if folder.is_empty() { String::new() } else { format!("<Source id=\"{folder}\"/>") };
            out += &format!(
                "<RepresentationContext uid=\"c{i}\"><Representations><Representation uid=\"m{i}\" xsi:type=\"n0:ExternalGeometricModel\"><ExternalFile uidRef=\"f{i}\"/>\
                 </Representation></Representations></RepresentationContext>\
                 <File uid=\"f{i}\" xsi:type=\"n0:DigitalFile\"><Locations><ExternalItem uid=\"e{i}\"><Id id=\"{name}\"/>{folder}</ExternalItem></Locations></File>\n"
            );
        }
    }
    out + more + "</DataContainer></n0:Uos>\n"
}

/// A box from the origin, as the STEP file `file` in `dir`.
pub(crate) fn box_file(dir: &std::path::Path, file: &str, size: [f64; 3]) {
    use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

    let body = box_solid(Vec3::ZERO, Vec3::new(size[0], size[1], size[2])).unwrap();
    let name = std::path::Path::new(file).file_stem().unwrap().to_string_lossy().to_string();
    let product = ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.clone(),
        bodies: vec![ExportBody { name, body: &body, color: None }],
        children: Vec::new(),
    };
    let path = dir.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, step_export_products(&[product], 0, &StepHeader::default()).unwrap()).unwrap();
}
