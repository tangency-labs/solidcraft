//! OpenUSD through the commands: `file.export` writes `.usda`, `.usdc`, `.usd` and `.usdz`, and
//! `file.insert_mesh` and `doc.open` read them back as mesh bodies in a component named after the
//! file, the prim tree as nested components. Expected boxes are those the design's own
//! dimensions give; nothing is taken from SolidCraft's output.

use cad_geom::det::DetMath;
use solidcraft_derive::json;

use super::run;
use crate::*;

/// A test's temporary directory, removed when dropped, so a failed assertion cleans up too.
struct TempDir(std::path::PathBuf);

impl AsRef<std::path::Path> for TempDir {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl std::ops::Deref for TempDir {
    type Target = std::path::Path;

    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(tag: &str) -> TempDir {
    let dir = std::env::temp_dir().join(format!("solidcraft-usd-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

/// The members of a `.usdz` package, by name.
fn usdz_members(bytes: &[u8]) -> std::collections::BTreeMap<String, Vec<u8>> {
    use std::io::Read as _;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a .usdz package is a ZIP archive");
    let mut members = std::collections::BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        members.insert(name, data);
    }
    members
}

/// Image `bytes` in a file of their own in the caller's directory, as `canvas.decal` and
/// `canvas.insert` take an image.
fn picture_file(dir: &std::path::Path, bytes: &[u8]) -> String {
    let path = dir.join("picture.png");
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// World bounding boxes of every shown body, rounded to 0.01 mm (USD mesh points are single
/// precision), sorted.
fn shown_boxes(s: &Session) -> Vec<[i64; 6]> {
    let mut out: Vec<[i64; 6]> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let bb = solidcraft_kernel::measure(&b.body).unwrap().bbox;
            [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z].map(|v| (v * 100.0).round() as i64)
        })
        .collect();
    out.sort();
    out
}

fn mm(b: [f64; 6]) -> [i64; 6] {
    b.map(|v| (v * 100.0).round() as i64)
}

/// A loose 10 mm cube, and a `Bracket` component (a 20 × 20 × 10 mm base and a 10 × 10 × 10 mm
/// block on it) placed twice, the second copy 40 mm along Y.
fn bracket() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-30, 0, 0], "body_name": "Loose"}));
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [5, 5, 10], "operation": "new", "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Bracket", "translate": [0, 40, 0]}));
    s
}

fn bracket_boxes() -> Vec<[i64; 6]> {
    let mut want = vec![
        mm([-30.0, 0.0, 0.0, -20.0, 10.0, 10.0]),
        mm([0.0, 0.0, 0.0, 20.0, 20.0, 10.0]),
        mm([0.0, 40.0, 0.0, 20.0, 60.0, 10.0]),
        mm([5.0, 5.0, 10.0, 15.0, 15.0, 20.0]),
        mm([5.0, 45.0, 10.0, 15.0, 55.0, 20.0]),
    ];
    want.sort();
    want
}

/// Each encoding exports and reads back with every body where the design places it; the bracket
/// placed twice comes back as one component placed twice, its bodies built once.
#[test]
fn an_assembly_exports_to_openusd_and_reads_back_in_place() {
    let dir = temp_dir("round");
    let mut s = bracket();
    assert_eq!(shown_boxes(&s), bracket_boxes());
    for file in ["bracket.usda", "bracket.usdc", "bracket.usd", "bracket.usdz"] {
        let path = dir.join(file).to_string_lossy().to_string();
        let out = run(&mut s, "file.export", json!({"path": path}));
        assert_eq!(out["format"], "Usd", "{out}");
        assert!(out["bytes"].as_u64().unwrap() > 0);
        assert!(out.get("warnings").is_none_or(|w| w.as_array().is_some_and(Vec::is_empty)), "{file}: {out}");

        let mut back = Session::default();
        let r = run(&mut back, "file.insert_mesh", json!({"path": path}));
        assert_eq!(r["component_name"], "bracket", "{file}: {r}");
        // The file says Z is up, so nothing is turned.
        assert!(r.get("stand_up").is_none(), "{file}: {r}");
        assert_eq!(shown_boxes(&back), bracket_boxes(), "{file}");
        let bracket = back.doc.components.iter().find(|c| c.name.starts_with("Bracket")).map(|c| c.id);
        let bracket =
            bracket.unwrap_or_else(|| panic!("{file}: no Bracket in {:?}", back.doc.components.iter().map(|c| &c.name).collect::<Vec<_>>()));
        assert_eq!(back.doc.occurrences.iter().filter(|o| o.component == bracket).count(), 2, "{file}");
        assert_eq!(back.model.state().bodies.len(), 3, "{file}: Loose, Base and Block, each built once");

        // Opened by itself, the file is a new design holding that component.
        let mut opened = Session::default();
        let r = run(&mut opened, "doc.open", json!({"path": path}));
        assert_eq!(r["component_name"], "bracket", "{file}: {r}");
        assert_eq!(shown_boxes(&opened), bracket_boxes(), "{file}");
    }
    // `format` may say OpenUSD, or the encoding the extension picks, but not another encoding.
    let path = dir.join("named.usdc").to_string_lossy().to_string();
    for f in ["usd", "usdc", "USDC"] {
        assert_eq!(run(&mut s, "file.export", json!({"path": path, "format": f}))["format"], "Usd", "{f}");
    }
    let e = s.execute("file.export", &json!({"path": path, "format": "usda"})).unwrap_err().to_string();
    assert!(e.contains("disagrees with the path's extension"), "{e}");
    // A format SolidCraft writes itself, named, is written whatever the extension, as it always
    // was; another format cadmpeg writes is not written under an OpenUSD name.
    let stl = dir.join("named-stl.usda").to_string_lossy().to_string();
    assert_eq!(run(&mut s, "file.export", json!({"path": stl, "format": "stl"}))["format"], "StlBinary");
    assert!(!std::fs::read(&stl).unwrap().starts_with(b"#usda"));
    let rhino = dir.join("named-rhino.usda").to_string_lossy().to_string();
    let e = s.execute("file.export", &json!({"path": rhino, "format": "3dm"})).unwrap_err().to_string();
    assert!(e.contains("disagrees with the path's extension"), "{e}");
    assert!(!std::path::Path::new(&rhino).exists());
    // Chosen bodies only.
    let path = dir.join("loose.usda").to_string_lossy().to_string();
    run(&mut s, "file.export", json!({"path": path, "bodies": ["Loose"]}));
    let mut back = Session::default();
    run(&mut back, "file.insert_mesh", json!({"path": path}));
    assert_eq!(shown_boxes(&back), vec![mm([-30.0, 0.0, 0.0, -20.0, 10.0, 10.0])]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A layer that says Y is up stands up by default, `up: z` keeps its axes, and a unit is refused
/// (the file states its own).
#[test]
fn a_y_up_layer_stands_up_unless_told_otherwise() {
    let dir = temp_dir("up");
    let path = dir.join("tet.usda");
    std::fs::write(
        &path,
        "#usda 1.0\n(\n    metersPerUnit = 0.001\n    upAxis = \"Y\"\n)\ndef Mesh \"Tet\"\n{\n    int[] faceVertexCounts = [3, 3, 3, 3]\n    \
         int[] faceVertexIndices = [0, 2, 1, 0, 1, 3, 1, 2, 3, 2, 0, 3]\n    point3f[] points = [(0, 0, 0), (10, 0, 0), (0, 20, 0), (0, 0, 30)]\n}\n",
    )
    .unwrap();
    let path = path.to_string_lossy().to_string();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_mesh", json!({"path": path}));
    assert!(r["stand_up"].as_u64().is_some(), "{r}");
    // A quarter turn about X: file Y (0..20) is up, file Z (0..30) is toward -Y.
    assert_eq!(shown_boxes(&s), vec![mm([0.0, -30.0, 0.0, 10.0, 0.0, 20.0])]);
    let mut kept = Session::default();
    let r = run(&mut kept, "file.insert_mesh", json!({"path": path, "up": "z"}));
    assert!(r.get("stand_up").is_none(), "{r}");
    assert_eq!(shown_boxes(&kept), vec![mm([0.0, 0.0, 0.0, 10.0, 20.0, 30.0])]);
    let e = Session::default().execute("file.insert_mesh", &json!({"path": path, "units": "cm"})).unwrap_err().to_string();
    assert!(e.contains("OpenUSD file states its own"), "{e}");
    let broken = dir.join("broken.usdz").to_string_lossy().to_string();
    std::fs::write(&broken, b"PK\x03\x04 not a package").unwrap();
    let e = Session::default().execute("file.insert_mesh", &json!({"path": broken})).unwrap_err().to_string();
    assert!(e.contains("broken.usdz"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every shown body's volume, rounded to 0.001 mm³, sorted, and whether any is a mesh.
fn volumes(s: &Session) -> (Vec<i64>, bool) {
    let state = s.world_state().unwrap();
    let mut v: Vec<i64> = state.bodies.iter().map(|b| (solidcraft_kernel::measure(&b.body).unwrap().volume * 1000.0).round() as i64).collect();
    v.sort();
    (v, state.bodies.iter().any(|b| b.body.is_mesh()))
}

/// With `geometry: "exact"`, the bracket comes back from each encoding as B-rep bodies, not
/// meshes: each where the design places it, with the volumes the design's dimensions give (the
/// loose cube 1000 mm³, the base 4000 and the block 1000 at each of the bracket's two
/// placements), the bracket one component placed twice. Without it, the same file still comes in
/// as meshes.
#[test]
fn exact_geometry_reads_an_assembly_back_as_brep() {
    let dir = temp_dir("exact");
    let mut s = bracket();
    for file in ["bracket.usda", "bracket.usdz"] {
        let path = dir.join(file).to_string_lossy().to_string();
        run(&mut s, "file.export", json!({"path": path}));

        let mut back = Session::default();
        let r = run(&mut back, "file.insert_mesh", json!({"path": path, "geometry": "exact"}));
        assert_eq!(r["geometry"], "exact", "{file}: {r}");
        assert_eq!(r["component_name"], "bracket", "{file}: {r}");
        assert!(r.get("stand_up").is_none(), "{file}: the file says Z is up: {r}");
        assert_eq!(shown_boxes(&back), bracket_boxes(), "{file}");
        let (v, mesh) = volumes(&back);
        assert!(!mesh, "{file}: every body is a B-rep");
        assert_eq!(v, vec![1_000_000, 1_000_000, 1_000_000, 4_000_000, 4_000_000], "{file}");
        let feature = back.doc.features.iter().find(|f| f.id == r["feature"].as_u64().unwrap()).unwrap();
        assert!(matches!(&feature.kind, solidcraft_doc::FeatureKind::Import { records: Some(_), .. }), "{file}");
        let bracket = back.doc.components.iter().find(|c| c.name.starts_with("Bracket")).map(|c| c.id);
        let bracket =
            bracket.unwrap_or_else(|| panic!("{file}: no Bracket in {:?}", back.doc.components.iter().map(|c| &c.name).collect::<Vec<_>>()));
        assert_eq!(back.doc.occurrences.iter().filter(|o| o.component == bracket).count(), 2, "{file}");

        let mut opened = Session::default();
        let r = run(&mut opened, "doc.open", json!({"path": path, "geometry": "EXACT"}));
        assert_eq!(r["component_name"], "bracket", "{file}: {r}");
        assert_eq!(shown_boxes(&opened), bracket_boxes(), "{file}");
        assert!(!volumes(&opened).1, "{file}");

        // The default is the mesh import, as before.
        let mut meshes = Session::default();
        let r = run(&mut meshes, "file.insert_mesh", json!({"path": path, "geometry": "meshes"}));
        assert!(r.get("geometry").is_none(), "{file}: {r}");
        assert!(volumes(&meshes).1, "{file}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stage that says Y is up stands up by default with `geometry: "exact"` too, and `up: z` keeps
/// its axes: the 10 × 20 × 30 mm box, turned a quarter about X, has its file Y (0..20) up and its
/// file Z (0..30) toward -Y. `geometry` is refused for another kind of file, an unknown choice is
/// refused, and so is a crease angle with exact geometry. `units` is refused for an OpenUSD file on
/// either route, `doc.open`'s exact one too, as the stage states its own.
#[test]
fn exact_geometry_stands_a_y_up_stage_up() {
    let dir = temp_dir("exact-up");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    let z_up = dir.join("box.usda").to_string_lossy().to_string();
    run(&mut s, "file.export", json!({"path": z_up}));
    let text = std::fs::read_to_string(&z_up).unwrap();
    assert!(text.contains("upAxis = \"Z\""));
    let path = dir.join("y_up.usda").to_string_lossy().to_string();
    std::fs::write(&path, text.replace("upAxis = \"Z\"", "upAxis = \"Y\"")).unwrap();

    let mut stood = Session::default();
    let r = run(&mut stood, "file.insert_mesh", json!({"path": path, "geometry": "exact"}));
    assert!(r["stand_up"].as_u64().is_some(), "{r}");
    assert_eq!(shown_boxes(&stood), vec![mm([0.0, -30.0, 0.0, 10.0, 0.0, 20.0])]);
    assert_eq!(volumes(&stood), (vec![6_000_000], false));
    let mut kept = Session::default();
    let r = run(&mut kept, "file.insert_mesh", json!({"path": path, "geometry": "exact", "up": "z"}));
    assert!(r.get("stand_up").is_none(), "{r}");
    assert_eq!(shown_boxes(&kept), vec![mm([0.0, 0.0, 0.0, 10.0, 20.0, 30.0])]);

    let mut opened = Session::default();
    let r = run(&mut opened, "doc.open", json!({"path": path, "geometry": "exact"}));
    assert!(r["stand_up"].as_u64().is_some(), "{r}");
    assert_eq!(shown_boxes(&opened), vec![mm([0.0, -30.0, 0.0, 10.0, 0.0, 20.0])]);

    let stl = dir.join("part.stl").to_string_lossy().to_string();
    run(&mut s, "file.export", json!({"path": stl}));
    for (cmd, p, why) in [
        ("file.insert_mesh", json!({"path": stl, "geometry": "exact"}), "OpenUSD files only"),
        ("doc.open", json!({"path": stl, "geometry": "exact"}), "OpenUSD files only"),
        ("file.insert_mesh", json!({"path": path, "geometry": "nurbs"}), "`geometry` must be"),
        ("file.insert_mesh", json!({"path": path, "geometry": "exact", "crease_angle_degrees": 30}), "crease_angle_degrees"),
        ("file.insert_mesh", json!({"path": path, "geometry": "exact", "units": "cm"}), "states its own"),
        ("doc.open", json!({"path": path, "geometry": "exact", "units": "cm"}), "states its own"),
        ("doc.open", json!({"path": path, "units": "cm"}), "states its own"),
    ] {
        let e = Session::default().execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains(why), "{cmd} {p}: {e}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The points of every `Mesh` prim of a text layer.
fn mesh_points(text: &str) -> usize {
    // A long array goes on over several lines, up to its closing bracket.
    text.split("point3f[] points = [").skip(1).map(|rest| rest.split(']').next().unwrap_or("").matches('(').count()).sum()
}

/// `quality` is the export's Mesh quality, as for STL: a finer one writes more points for a
/// cylinder, whose round faces are what it refines.
#[test]
fn mesh_quality_changes_the_points_written() {
    let dir = temp_dir("quality");
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "body_name": "Disc"}));
    let mut points = Vec::new();
    for quality in ["standard", "fine"] {
        let path = dir.join(format!("{quality}.usda")).to_string_lossy().to_string();
        let out = run(&mut s, "file.export", json!({"path": path, "quality": quality}));
        assert_eq!(out["format"], "Usd", "{out}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("def BrepArray"), "the exact shape goes with the mesh:\n{text}");
        points.push(mesh_points(&text));
    }
    assert!(points[0] > 0 && points[1] > points[0], "fine writes more points than standard: {points:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A mesh body (an inserted STL) has no exact shape: it is written as its mesh alone, and reads
/// back as the same box.
#[test]
fn a_mesh_body_exports_as_a_mesh() {
    let dir = temp_dir("meshbody");
    let stl = dir.join("cube.stl").to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    run(&mut s, "file.save_mesh", json!({"path": stl}));
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": stl}));
    assert!(s.world_state().unwrap().bodies.iter().all(|b| b.body.is_mesh()));
    let path = dir.join("cube.usda").to_string_lossy().to_string();
    let out = run(&mut s, "file.export", json!({"path": path}));
    assert!(out.get("warnings").is_none_or(|w| w.as_array().is_some_and(Vec::is_empty)), "{out}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("def Mesh") && !text.contains("def BrepArray"), "{text}");
    let mut back = Session::default();
    run(&mut back, "file.insert_mesh", json!({"path": path}));
    assert_eq!(shown_boxes(&back), vec![mm([0.0, 0.0, 0.0, 10.0, 20.0, 30.0])]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A placement that mirrors (not a rigid one) is not written as one: every body is written where
/// the design shows it, with a warning naming the occurrence, and reads back there.
#[test]
fn a_mirroring_placement_writes_the_bodies_where_they_are_shown() {
    let dir = temp_dir("mirror");
    let mut s = bracket();
    let o = s.doc_mut().occurrences.iter_mut().find(|o| o.name.starts_with("Bracket")).unwrap();
    o.transform[0][0] = -1.0;
    let name = o.name.clone();
    let shown = shown_boxes(&s);
    assert_ne!(shown, bracket_boxes(), "the mirror moves the first bracket");
    let path = dir.join("mirror.usda").to_string_lossy().to_string();
    let out = run(&mut s, "file.export", json!({"path": path}));
    assert!(out["warnings"].to_string().contains(&name), "{out}");
    let mut back = Session::default();
    run(&mut back, "file.insert_mesh", json!({"path": path}));
    assert_eq!(shown_boxes(&back), shown);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A component moved and not captured yet is written where the design shows it, in the
/// assembly as when the bodies are chosen by name.
#[test]
fn an_uncaptured_move_is_written_where_it_is_shown() {
    let dir = temp_dir("moved");
    let mut s = bracket();
    let o = s.doc.occurrences.iter().find(|o| o.name.starts_with("Bracket")).unwrap();
    let mut moved = o.transform;
    moved[3][0] += 25.0;
    s.pending_moves.insert(o.id, moved);
    let shown = shown_boxes(&s);
    assert_ne!(shown, bracket_boxes(), "the move shows");
    let path = dir.join("moved.usda").to_string_lossy().to_string();
    let out = run(&mut s, "file.export", json!({"path": path}));
    assert!(out.get("warnings").is_none_or(|w| w.as_array().is_some_and(Vec::is_empty)), "{out}");
    let mut back = Session::default();
    run(&mut back, "file.insert_mesh", json!({"path": path}));
    assert_eq!(shown_boxes(&back), shown);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The text of the `Xform` prim named `name` in `text`: from its `def` to its closing brace.
fn prim<'a>(text: &'a str, name: &str) -> &'a str {
    let start = text.find(&format!("def Xform \"{name}\"")).unwrap_or_else(|| panic!("no {name} prim:\n{text}"));
    let mut depth = 0usize;
    for (i, c) in text[start..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth == 1 => return &text[start..=start + i],
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    panic!("{name}'s prim does not close:\n{text}")
}

/// A body the view hides is written invisible. A body a render setup gives optics is written,
/// with a warning naming the body, the setup and what the file leaves out.
#[test]
fn hidden_bodies_are_invisible_and_render_setup_optics_warn() {
    let dir = temp_dir("view");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 3, "body_name": "Glass"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 3, "corner": [20, 0, 0], "operation": "new", "body_name": "Shelf"}));
    run(
        &mut s,
        "render.settings.set",
        json!({"name": "Studio", "set": {"width": 4, "height": 4, "job": {"method": "cpu_raytrace", "options": {"lights": [],
               "environment": {"color": [1, 1, 1], "intensity": 1}, "progressive": {"samples_per_pixel": 1, "seed": 1}}}}}),
    );
    let revision = s.revision;
    run(
        &mut s,
        "render.optics.bind",
        json!({"name": "Studio", "body_index": 0, "body_name": "Glass", "expected_revision": revision,
               "optics": {"ior": 1.5, "absorption_per_mm": [0.0, 0.0, 0.0], "boundary": "closed_mesh"}}),
    );
    run(&mut s, "browser.visibility", json!({"items": ["Shelf"], "visible": false}));
    let path = dir.join("view.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy()}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap();
    assert!(
        warnings.iter().any(|w| w.starts_with("Glass: render setup `Studio` gives it optics, which OpenUSD export does not write yet")),
        "{warnings:?}"
    );
    let text = std::fs::read_to_string(&path).unwrap();
    let invisible = "token visibility = \"invisible\"";
    assert_eq!(text.matches(invisible).count(), 1, "{text}");
    assert!(prim(&text, "Shelf").contains(invisible), "the Shelf prim holds it:\n{text}");
    assert!(!prim(&text, "Glass").contains(invisible), "Glass stays shown:\n{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The value of the attribute that `line` (such as `float physics:mass =`) starts, in `text`
/// after `from`.
fn value_after(text: &str, from: usize, line: &str) -> Vec<f64> {
    let rest = &text[from..];
    let at = rest.find(line).unwrap_or_else(|| panic!("no `{line}` after {from}:\n{text}"));
    let value = rest[at + line.len()..].lines().next().unwrap_or_default();
    value.split(['(', ')', ',']).filter_map(|v| v.trim().parse().ok()).collect()
}

/// With `physics`, a jointed placement moved without capturing the move is written where its
/// joints place it, as URDF export writes it, with URDF's warning, so its joint's frames meet as a
/// simulator starts: the file is the one written before the move.
#[test]
fn a_physics_export_writes_jointed_parts_where_their_joints_place_them() {
    let dir = temp_dir("physics-moved");
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = s.doc.occurrence_of(s.doc.find_component("A").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "revolute", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "name": "Hinge"}));
    let before = dir.join("before.usda");
    run(&mut s, "file.export", json!({"path": before.to_string_lossy(), "physics": true}));
    let b = s.doc.occurrence_of(s.doc.find_component("B").unwrap()).unwrap();
    let (id, name) = (b.id, b.name.clone());
    let mut moved = b.transform;
    moved[3][0] += 20.0;
    s.pending_moves.insert(id, moved);
    let after = dir.join("after.usda");
    let reply = run(&mut s, "file.export", json!({"path": after.to_string_lossy(), "physics": true}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(
        warnings.iter().any(|w| w == &format!("`{name}` was moved but the move is not captured: exported where its joints place it")),
        "{warnings:?}"
    );
    assert_eq!(std::fs::read_to_string(&after).unwrap(), std::fs::read_to_string(&before).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `physics`, an export of chosen bodies writes no physics, so a jointed placement moved
/// without capturing the move is written where the design shows it, as without `physics`, and
/// nothing says it was exported where its joints place it.
#[test]
fn a_physics_export_of_chosen_bodies_writes_them_where_they_are_shown() {
    let dir = temp_dir("physics-chosen");
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = s.doc.occurrence_of(s.doc.find_component("A").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "revolute", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "name": "Hinge"}));
    let b = s.doc.occurrence_of(s.doc.find_component("B").unwrap()).unwrap();
    let id = b.id;
    let mut moved = b.transform;
    moved[3][0] += 20.0;
    s.pending_moves.insert(id, moved);
    let world = s.world_state().unwrap();
    let body = world.bodies.iter().find(|b| solidcraft_kernel::measure(&b.body).unwrap().bbox.min.x > 15.0).expect("the moved body").name.clone();
    let export = |s: &mut Session, name: &str, physics: bool| {
        let path = dir.join(name);
        let reply = run(s, "file.export", json!({"path": path.to_string_lossy(), "bodies": [body.clone()], "physics": physics}));
        let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
        (std::fs::read_to_string(&path).unwrap(), warnings)
    };
    let (with, warnings) = export(&mut s, "with.usda", true);
    assert!(!warnings.iter().any(|w| w.contains("exported where its joints place it")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("no physics is written")), "{warnings:?}");
    let (without, _) = export(&mut s, "without.usda", false);
    assert_eq!(with, without);
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `physics`, the joints, the grounded placement and each component's mass are written as
/// OpenUSD physics: a revolute joint with its limits in degrees, the grounded placement fixed to
/// the world, and a 10 mm cube's mass, centre and inertia from its density. A joint with no
/// OpenUSD form is left out with a warning. Without `physics`, none of it is written.
#[test]
fn physics_writes_joints_grounding_and_mass() {
    let dir = temp_dir("physics");
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20), ("C", 40)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = s.doc.occurrence_of(s.doc.find_component("A").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "limits": [[-0.5, 1.0]], "name": "Hinge"}),
    );
    run(&mut s, "joint.create", json!({"type": "pin_slot", "a": {"face": [25, 5, 10]}, "b": {"face": [45, 5, 0]}, "name": "Slot"}));
    let path = dir.join("physics.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap();
    assert!(warnings.iter().any(|w| w.starts_with("joint `Slot`: a PinSlot joint has no OpenUSD physics form")), "{warnings:?}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("def PhysicsRevoluteJoint").count(), 1, "{text}");
    assert_eq!(text.matches("def PhysicsFixedJoint").count(), 1, "the grounded A:\n{text}");
    // The grounded A roots the articulation of A and B, jointed by the hinge; C's joint has no
    // OpenUSD form, so C is in none.
    let a_prim = text.find("\"A_1\"").unwrap_or_else(|| panic!("no A_1 prim:\n{text}"));
    let a_head = &text[a_prim..a_prim + text[a_prim..].find('{').unwrap_or(0)];
    assert!(a_head.contains("PhysicsArticulationRootAPI"), "{text}");
    assert_eq!(text.matches("PhysicsArticulationRootAPI").count(), 1, "{text}");
    let hinge = text.find("def PhysicsRevoluteJoint").unwrap();
    let lower = value_after(&text, hinge, "float physics:lowerLimit = ");
    let upper = value_after(&text, hinge, "float physics:upperLimit = ");
    // `joint.create` takes the limits in degrees, as written.
    let saved = s.doc.assembly.joints.iter().find(|j| j.name == "Hinge").unwrap().limits[0].unwrap();
    assert!((saved.0.to_degrees() + 0.5).abs() < 1e-9 && (saved.1.to_degrees() - 1.0).abs() < 1e-9, "{saved:?}");
    assert!((lower[0] + 0.5).abs() < 1e-4 && (upper[0] - 1.0).abs() < 1e-4, "{lower:?} {upper:?}");
    // B: a 10 mm cube (1 cm³) of its material's density (g/cm³), centred at (25, 5, 5) mm in its
    // frame; about its centre each moment is m a² / 6. The stage is in kg and metres.
    let body = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == s.doc.find_component("B").unwrap()).unwrap().name.clone();
    let mass = s.doc.density(&body) * 1e-3;
    let b = text.find("\"B").unwrap_or_else(|| panic!("no B prim:\n{text}"));
    let got = value_after(&text, b, "float physics:mass = ");
    assert!((got[0] - mass).abs() < 1e-6 * mass.max(1.0), "{got:?} is not {mass}");
    let com = value_after(&text, b, "point3f physics:centerOfMass = ");
    assert_eq!(com.len(), 3, "{com:?}");
    for (g, w) in com.iter().zip([0.025, 0.005, 0.005]) {
        assert!((g - w).abs() < 1e-6, "{com:?}");
    }
    let inertia = value_after(&text, b, "float3 physics:diagonalInertia = ");
    assert_eq!(inertia.len(), 3, "{inertia:?}");
    let moment = mass * 0.01 * 0.01 / 6.0;
    for g in &inertia {
        assert!((g - moment).abs() < 1e-3 * moment, "{inertia:?} is not {moment} each");
    }

    let plain = dir.join("plain.usda");
    run(&mut s, "file.export", json!({"path": plain.to_string_lossy()}));
    let text = std::fs::read_to_string(&plain).unwrap();
    assert!(!text.contains("Physics"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `physics`, gears and a rack couple their joints as PhysX does: G1 (radius 10) meshing G2
/// (radius 20) turns it half as far the other way, a PhysX gear joint of ratio 0.5 from G1's
/// hinge to G2's; a 10 mm pinion moves its rack 10 mm per radian, 0.1 rad/mm, which the stage
/// writes in degrees per metre. An internal gear turns its mate the same way: G3 (radius 15)
/// inside G2 turns 20/15 as far the same way, which CADIR states as the signed ratio 4/3 (cadmpeg
/// 0.7.0) and PhysX as gearRatio −4/3.
#[test]
fn physics_writes_gears_and_racks_as_couplings() {
    let dir = temp_dir("gears");
    let mut s = Session::default();
    let part = |s: &mut Session, name: &str, solid: &str, p: Value| {
        run(s, "component.activate", json!({"component": "root"}));
        run(s, "component.create", json!({"name": name, "grounded": false}));
        run(s, solid, p);
    };
    part(&mut s, "Base", "solid.box", json!({"length": 120, "width": 60, "height": 10, "corner": [-30, -30, -20]}));
    for (name, x, r) in [("G1", 0, 10), ("G2", 30, 20), ("G3", 65, 15)] {
        part(&mut s, name, "solid.cylinder", json!({"base": [x, 0, 0], "axis": [0, 0, 1], "radius": r, "height": 5}));
    }
    part(&mut s, "Rack", "solid.box", json!({"length": 40, "width": 4, "height": 4, "corner": [-20, -14, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = s.doc.occurrence_of(s.doc.find_component("Base").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let pin = |s: &mut Session, kind: &str, name: &str, b: &str, p: [f64; 3], z: [f64; 3]| {
        let at = |o: &str| json!({"occurrence": o, "point": p, "z": z});
        run(s, "joint.create", json!({"type": kind, "a": at("Base"), "b": at(b), "flip": true, "name": name}));
    };
    pin(&mut s, "revolute", "H1", "G1", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    pin(&mut s, "revolute", "H2", "G2", [30.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    pin(&mut s, "revolute", "H3", "G3", [65.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    pin(&mut s, "slider", "Rail", "Rack", [0.0, -10.0, 0.0], [1.0, 0.0, 0.0]);
    run(&mut s, "joint.gear", json!({"a": "H1", "b": "H2", "ra": 10, "rb": 20}));
    run(&mut s, "joint.rack_pinion", json!({"a": "H1", "b": "Rail", "radius": 10}));
    run(&mut s, "joint.gear", json!({"a": "H2", "b": "H3", "ra": 20, "rb": 15, "internal": true}));
    let path = dir.join("gears.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(!warnings.iter().any(|w| w.starts_with("motion link")), "{warnings:?}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("def PhysxPhysicsGearJoint").count(), 2, "{text}");
    assert_eq!(text.matches("def PhysxPhysicsRackAndPinionJoint").count(), 1, "{text}");
    // Each coupled joint: the revolute or prismatic joint whose prim the relationship names,
    // found by the part its B side moves.
    let target = |at: usize, rel: &str| -> String {
        let rest = &text[at..];
        let line = rest[rest.find(rel).unwrap_or_else(|| panic!("no {rel}:\n{text}"))..].lines().next().unwrap();
        line[line.find('<').unwrap() + 1..line.find('>').unwrap()].to_string()
    };
    let moves = |joint: &str| -> String {
        let name = joint.rsplit('/').next().unwrap();
        let at = text.find(&format!("\"{name}\"")).unwrap_or_else(|| panic!("no {joint}:\n{text}"));
        target(at, "rel physics:body1 = ")
    };
    // Each coupling is named after the joints it couples.
    assert!(text.contains("def PhysxPhysicsGearJoint \"H1_H2\""), "{text}");
    assert!(text.contains("def PhysxPhysicsRackAndPinionJoint \"H1_Rail\""), "{text}");
    let gear = text.find("def PhysxPhysicsGearJoint \"H1_H2\"").unwrap();
    assert!((value_after(&text, gear, "float physics:gearRatio = ")[0] - 0.5).abs() < 1e-6, "{text}");
    assert!(moves(&target(gear, "rel physics:hinge0 = ")).ends_with("/G1_1"), "{text}");
    assert!(moves(&target(gear, "rel physics:hinge1 = ")).ends_with("/G2_1"), "{text}");
    let internal = text.find("def PhysxPhysicsGearJoint \"H2_H3\"").unwrap_or_else(|| panic!("no internal gear:\n{text}"));
    assert!((value_after(&text, internal, "float physics:gearRatio = ")[0] + 4.0 / 3.0).abs() < 1e-6, "{text}");
    assert!(moves(&target(internal, "rel physics:hinge0 = ")).ends_with("/G2_1"), "{text}");
    assert!(moves(&target(internal, "rel physics:hinge1 = ")).ends_with("/G3_1"), "{text}");
    let rack = text.find("def PhysxPhysicsRackAndPinionJoint").unwrap();
    let ratio = 0.1 * 1000.0 * 180.0 / std::f64::consts::PI;
    assert!((value_after(&text, rack, "float physics:ratio = ")[0] - ratio).abs() < 1e-3, "{text}");
    assert!(moves(&target(rack, "rel physics:hinge = ")).ends_with("/G1_1"), "{text}");
    assert!(moves(&target(rack, "rel physics:prismatic = ")).ends_with("/Rack_1"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A leg as a simulator needs it: a grounded base, a hinge K1 with limits, K2 turning with it the
/// same way (internal gears of equal radii, a rolling joint's second half), T1 turning against it
/// (external gears, a pantograph) and T2 following T1 the same way (a chain of links).
fn coupled_leg(s: &mut Session) {
    let part = |s: &mut Session, name: &str, x: f64| {
        run(s, "component.activate", json!({"component": "root"}));
        run(s, "component.create", json!({"name": name, "grounded": false}));
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    };
    for (name, x) in [("Base", 0.0), ("K1", 20.0), ("K2", 40.0), ("T1", 60.0), ("T2", 80.0)] {
        part(s, name, x);
    }
    run(s, "component.activate", json!({"component": "root"}));
    let base = s.doc.occurrence_of(s.doc.find_component("Base").unwrap()).unwrap().id;
    run(s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let hinge = |s: &mut Session, name: &str, a: &str, b: &str, x: f64, limits: Value| {
        let at = |o: &str| json!({"occurrence": o, "point": [x, 5.0, 5.0], "z": [0.0, 1.0, 0.0]});
        run(s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true, "name": name, "limits": limits}));
    };
    hinge(s, "J_K1", "Base", "K1", 15.0, json!([[-30.0, 60.0]]));
    hinge(s, "J_K2", "K1", "K2", 35.0, Value::Null);
    hinge(s, "J_T1", "Base", "T1", 55.0, Value::Null);
    hinge(s, "J_T2", "T1", "T2", 75.0, Value::Null);
    run(s, "joint.gear", json!({"a": "J_K1", "b": "J_K2", "ra": 5, "rb": 5, "internal": true}));
    run(s, "joint.gear", json!({"a": "J_K1", "b": "J_T1", "ra": 5, "rb": 5}));
    run(s, "joint.gear", json!({"a": "J_T1", "b": "J_T2", "ra": 5, "rb": 5, "internal": true}));
}

/// The block of the prim `def <kind> "<name>"` in `text`: its head and its braces, balanced, so
/// no sibling's lines are read as its own.
fn prim_block<'t>(text: &'t str, kind: &str, name: &str) -> &'t str {
    let head = format!("def {kind} \"{name}\"");
    let at = text.find(&head).unwrap_or_else(|| panic!("no {head}:\n{text}"));
    let rest = &text[at..];
    let open = rest.find('{').unwrap_or_else(|| panic!("{head} has no body:\n{text}"));
    let mut depth = 0usize;
    for (i, c) in rest[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &rest[..open + i + 1];
                }
            }
            _ => {}
        }
    }
    panic!("{head}'s braces do not close:\n{text}")
}

/// With `couplings: mimic`, each motion link is a mimic constraint on its follower joint, inside
/// the articulation, not a PhysX gear joint beside it: the follower's value is ratio × the leader's,
/// so PhysX's `gearing` is −ratio. Its signs are the MJCF export's (`polycoef`'s linear term is
/// the ratio). A chain is composed down to its first driver: T2 follows K1 through T1, turning
/// against it. Each follower without limits gets its leader's range through the coupling, widened
/// by `follower_margin`. Same-sense gears are kept, with no warning. Each mimic is also Newton's
/// (`NewtonMimicAPI`: coef1 is the ratio, the leader its relationship), with MuJoCo's stiff
/// equality parameters.
#[test]
fn physics_writes_motion_links_as_mimics_with_follower_limits() {
    let dir = temp_dir("mimic");
    let mut s = Session::default();
    coupled_leg(&mut s);
    let path = dir.join("leg.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "couplings": "mimic", "follower_margin": 2}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(!warnings.iter().any(|w| w.contains("motion link") || w.contains("PhysX")), "{warnings:?}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("GearJoint"), "{text}");
    assert_eq!(text.matches("PhysxMimicJointAPI:rotZ").count(), 3, "{text}");
    let mjcf = solidcraft_io::mjcf(&s.doc, &s.doc.painted(&s.model.state()), "leg").unwrap().xml;
    for (follower, leader, ratio) in [("J_K2", "J_K1", 1.0), ("J_T1", "J_K1", -1.0), ("J_T2", "J_K1", -1.0)] {
        let joint = prim_block(&text, "PhysicsRevoluteJoint", follower);
        let gearing = value_after(joint, 0, "float physxMimicJoint:rotZ:gearing = ");
        assert!((gearing[0] + ratio).abs() < 1e-6, "{follower}: {joint}");
        let reference = joint.lines().find(|l| l.contains("rel physxMimicJoint:rotZ:referenceJoint")).unwrap_or_else(|| panic!("{joint}"));
        assert!(reference.contains(&format!("/{leader}>")), "{reference}");
        assert!(joint.contains("uniform token physxMimicJoint:rotZ:referenceJointAxis = \"rotZ\""), "{joint}");
        assert!(joint.contains("\"NewtonMimicAPI\"") && joint.contains("\"MjcEqualityJointAPI\""), "{follower}: {joint}");
        let coef1 = value_after(joint, 0, "float newton:mimicCoef1 = ");
        assert!((coef1[0] - ratio).abs() < 1e-6, "{follower}: {joint}");
        assert!(value_after(joint, 0, "float newton:mimicCoef0 = ")[0].abs() < 1e-9, "{follower}: {joint}");
        let newton_leader = joint.lines().find(|l| l.contains("rel newton:mimicJoint")).unwrap_or_else(|| panic!("{joint}"));
        assert!(newton_leader.contains(&format!("/{leader}>")), "{newton_leader}");
        assert!(joint.contains("uniform double[] mjc:solref = [0.005, 1]"), "{follower}: {joint}");
        assert!(joint.contains("uniform double[] mjc:solimp = [0.9999, 0.9999, 0.001, 0.5, 2]"), "{follower}: {joint}");
        // The leader's −30..60 through the ratio, 2° wider each way.
        let (lo, hi) = if ratio > 0.0 { (-32.0, 62.0) } else { (-62.0, 32.0) };
        let (lower, upper) = (value_after(joint, 0, "float physics:lowerLimit = "), value_after(joint, 0, "float physics:upperLimit = "));
        assert!((lower[0] - lo).abs() < 1e-4 && (upper[0] - hi).abs() < 1e-4, "{follower}: {lower:?} {upper:?}");
        // MJCF's equality for the direct links: the same sign.
        if follower != "J_T2" {
            let line = mjcf.lines().find(|l| l.contains(&format!("joint1=\"{follower}\""))).unwrap_or_else(|| panic!("{mjcf}"));
            let coef: Vec<f64> =
                line.split("polycoef=\"").nth(1).unwrap().split('"').next().unwrap().split(' ').map(|v| v.parse().unwrap()).collect();
            assert_eq!(coef[1].signum(), ratio, "{line}");
        }
    }
    // By default, PhysX gear joints as before.
    let joints = dir.join("joints.usda");
    run(&mut s, "file.export", json!({"path": joints.to_string_lossy(), "physics": true}));
    let text = std::fs::read_to_string(&joints).unwrap();
    assert_eq!(text.matches("def PhysxPhysicsGearJoint").count(), 3, "{text}");
    assert!(!text.contains("PhysxMimicJointAPI"), "{text}");
}

/// PhysX applies a mimic only between two joints of one articulation: a gear between hinges of
/// two separately grounded assemblies is written as a PhysX gear joint beside them instead, with
/// a warning, while the links inside one articulation stay mimics.
#[test]
fn a_link_between_two_articulations_is_a_gear_joint() {
    let dir = temp_dir("mimic-apart");
    let mut s = Session::default();
    coupled_leg(&mut s);
    for (name, x) in [("Base2", 0.0), ("P2", 20.0)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 40.0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = s.doc.occurrence_of(s.doc.find_component("Base2").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let at = |o: &str| json!({"occurrence": o, "point": [15.0, 45.0, 5.0], "z": [0.0, 1.0, 0.0]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at("Base2"), "b": at("P2"), "flip": true, "name": "J_P2"}));
    run(&mut s, "joint.gear", json!({"a": "J_K1", "b": "J_P2", "ra": 5, "rb": 5}));
    let path = dir.join("apart.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "couplings": "mimic"}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(warnings.iter().any(|w| w.contains("`J_P2`") && w.contains("not in one articulation")), "{warnings:?}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("def PhysxPhysicsGearJoint").count(), 1, "{text}");
    assert!(!prim_block(&text, "PhysicsRevoluteJoint", "J_P2").contains("PhysxMimicJointAPI"), "{text}");
    assert_eq!(text.matches("PhysxMimicJointAPI:rotZ\"").count(), 3, "{text}");
}

/// A slider follows a revolute driver, and a revolute joint a slider driver, through racks: each
/// mimic is PhysX's `rotZ` instance with a `rotZ` reference axis (the only tokens PhysX takes,
/// whatever the joint), its gearing the rack's millimetres per radian or radians per millimetre.
#[test]
fn slider_mimics_use_physx_rot_tokens() {
    let dir = temp_dir("mimic-slider");
    let mut s = Session::default();
    let part = |s: &mut Session, name: &str, x: f64| {
        run(s, "component.activate", json!({"component": "root"}));
        run(s, "component.create", json!({"name": name, "grounded": false}));
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    };
    for (name, x) in [("Base", 0.0), ("Pinion", 20.0), ("Rack", 40.0), ("Rail", 60.0), ("Wheel", 80.0)] {
        part(&mut s, name, x);
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = s.doc.occurrence_of(s.doc.find_component("Base").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let pin = |s: &mut Session, kind: &str, name: &str, b: &str, x: f64, z: [f64; 3], limits: Value| {
        let at = |o: &str| json!({"occurrence": o, "point": [x, 5.0, 5.0], "z": z});
        run(s, "joint.create", json!({"type": kind, "a": at("Base"), "b": at(b), "flip": true, "name": name, "limits": limits}));
    };
    pin(&mut s, "revolute", "Turn", "Pinion", 25.0, [0.0, 1.0, 0.0], json!([[-30.0, 30.0]]));
    pin(&mut s, "slider", "Slide", "Rack", 45.0, [1.0, 0.0, 0.0], Value::Null);
    pin(&mut s, "slider", "Push", "Rail", 65.0, [1.0, 0.0, 0.0], json!([[-5.0, 5.0]]));
    pin(&mut s, "revolute", "Spin", "Wheel", 85.0, [0.0, 1.0, 0.0], Value::Null);
    run(&mut s, "joint.rack_pinion", json!({"a": "Turn", "b": "Slide", "radius": 10}));
    run(&mut s, "joint.rack_pinion", json!({"a": "Push", "b": "Spin", "radius": 10}));
    let path = dir.join("racks.usda");
    run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "couplings": "mimic"}));
    let text = std::fs::read_to_string(&path).unwrap();
    for (follower, kind) in [("Slide", "PhysicsPrismaticJoint"), ("Spin", "PhysicsRevoluteJoint")] {
        let joint = prim_block(&text, kind, follower);
        assert!(joint.contains("\"PhysxMimicJointAPI:rotZ\""), "{joint}");
        assert!(joint.contains("uniform token physxMimicJoint:rotZ:referenceJointAxis = \"rotZ\""), "{joint}");
        assert!(!joint.contains("trans"), "{joint}");
        assert!(joint.contains("physxMimicJoint:rotZ:gearing"), "{joint}");
    }
    assert!(!text.contains("GearJoint") && !text.contains("RackAndPinionJoint"), "{text}");
}

/// A screw between a revolute joint and a slider whose turning driver has no limits gets no mimic:
/// it is written as PhysX's rack and pinion of the same travel per turn, with a warning, rather
/// than left out.
#[test]
fn a_screw_with_an_unlimited_driver_is_a_rack_and_pinion_joint() {
    let dir = temp_dir("mimic-screw");
    let mut s = Session::default();
    for (name, x) in [("Base", 0.0), ("Spindle", 20.0), ("Nut", 40.0)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = s.doc.occurrence_of(s.doc.find_component("Base").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let pin = |s: &mut Session, kind: &str, name: &str, b: &str, x: f64| {
        let at = |o: &str| json!({"occurrence": o, "point": [x, 5.0, 5.0], "z": [1.0, 0.0, 0.0]});
        run(s, "joint.create", json!({"type": kind, "a": at("Base"), "b": at(b), "flip": true, "name": name}));
    };
    pin(&mut s, "revolute", "Turn", "Spindle", 25.0);
    pin(&mut s, "slider", "Feed", "Nut", 45.0);
    run(&mut s, "joint.screw", json!({"a": "Turn", "b": "Feed", "pitch": 2}));
    let path = dir.join("screw.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "couplings": "mimic"}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(warnings.iter().any(|w| w.contains("`Feed`") && w.contains("has no limits")), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.contains("left out")), "{warnings:?}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("def PhysxPhysicsRackAndPinionJoint").count(), 1, "{text}");
    assert!(!text.contains("PhysxMimicJointAPI"), "{text}");
    // 2 mm a turn is 2/(2π) mm per radian: the rack's ratio is the pinion's radians per mm, which
    // the stage writes in degrees per metre.
    let rack = text.find("def PhysxPhysicsRackAndPinionJoint").unwrap();
    let want = std::f64::consts::TAU / 2.0 * 1000.0 * 180.0 / std::f64::consts::PI;
    assert!((value_after(&text, rack, "float physics:ratio = ")[0].abs() - want).abs() < 1e-3 * want, "{text}");
    // The breakdown says the link drives the slider, as the file holds it; with coupling joints asked for
    // the file has no form of a screw, and nothing drives it there.
    assert_eq!(joint_report(&reply, "Feed")["values"][0]["inputs"], json!(["motion_link"]), "{reply}");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "couplings": "joints"}));
    assert!(reply["warnings"].to_string().contains("a screw has no OpenUSD physics form"), "{reply}");
    let feed = joint_report(&reply, "Feed");
    assert!(feed["state"] == "written" && feed["values"][0].get("inputs").is_none(), "{feed}");
}

/// A chain of links stops at its farthest written driver: with K1 suppressed, T2 follows T1 (the
/// link between them) rather than being left free. A driver with no limits gets no mimic, which
/// PhysX would not apply: its link is a PhysX gear joint, with a warning naming it.
#[test]
fn mimics_stop_at_a_written_driver_and_need_a_limited_one() {
    let dir = temp_dir("mimic-chain");
    let mut s = Session::default();
    coupled_leg(&mut s);
    run(&mut s, "joint.limits", json!({"joint": "J_T1", "index": 0, "min": -40, "max": 40}));
    run(&mut s, "joint.edit", json!({"joint": "J_K1", "suppressed": true}));
    let path = dir.join("chain.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "couplings": "mimic"}));
    let text = std::fs::read_to_string(&path).unwrap();
    let t2 = prim_block(&text, "PhysicsRevoluteJoint", "J_T2");
    let reference = t2.lines().find(|l| l.contains("rel physxMimicJoint:rotZ:referenceJoint")).unwrap_or_else(|| panic!("{t2}"));
    assert!(reference.contains("/J_T1>"), "{reference}");
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(!warnings.iter().any(|w| w.contains("`J_T2`")), "{warnings:?}");
    // With K1 back but unlimited, K2 and T1 follow an unlimited driver: gear joints, with warnings.
    run(&mut s, "joint.edit", json!({"joint": "J_K1", "suppressed": false}));
    run(&mut s, "joint.limits", json!({"joint": "J_K1", "index": 0}));
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "couplings": "mimic"}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    for follower in ["J_K2", "J_T1", "J_T2"] {
        assert!(warnings.iter().any(|w| w.contains(&format!("`{follower}`")) && w.contains("has no limits")), "{follower}: {warnings:?}");
    }
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("PhysxMimicJointAPI"), "{text}");
    assert_eq!(text.matches("def PhysxPhysicsGearJoint").count(), 3, "{text}");
}

/// A robot for a simulator: `floating_base` leaves the grounded base free (no fixed joint to the
/// world) and keeps the articulation rooted there; `physics_scene: false` leaves the scene out;
/// `name` names the root prim and `link_names: component` names each part placed once after its
/// component. The joints keep their names.
#[test]
fn physics_for_a_simulator_floats_names_and_leaves_the_scene_out() {
    let dir = temp_dir("float");
    let mut s = Session::default();
    coupled_leg(&mut s);
    let path = dir.join("leg.usda");
    let options = json!({"path": path.to_string_lossy(), "physics": true, "purpose": "distribution", "physics_scene": false, "floating_base": true, "name": "bird", "link_names": "component"});
    run(&mut s, "file.export", options);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("PhysicsFixedJoint"), "{text}");
    assert!(!text.contains("PhysicsScene"), "{text}");
    assert!(text.contains("def Xform \"bird\""), "{text}");
    for part in ["Base", "K1", "K2", "T1", "T2"] {
        assert!(text.contains(&format!("\"{part}\"")) && !text.contains(&format!("\"{part}_1\"")), "{part}:\n{text}");
    }
    assert!(text.contains("def PhysicsRevoluteJoint \"J_K1\""), "{text}");
    let base = text.find("\"Base\"").unwrap();
    assert!(text[base..base + text[base..].find('{').unwrap()].contains("PhysicsArticulationRootAPI"), "{text}");
    assert_eq!(text.matches("PhysicsArticulationRootAPI").count(), 1, "{text}");
    // A scene is written unless asked not to, for either purpose.
    for (options, scene) in [(json!({"purpose": "interchange"}), true), (json!({"purpose": "distribution"}), true)] {
        let mut p = json!({"path": path.to_string_lossy(), "physics": true});
        p.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
        run(&mut s, "file.export", p);
        assert_eq!(std::fs::read_to_string(&path).unwrap().contains("def PhysicsScene"), scene);
    }
    // The physics options need `physics`, and OpenUSD.
    let e = s.execute("file.export", &json!({"path": path.to_string_lossy(), "floating_base": true})).unwrap_err().to_string();
    assert!(e.contains("physics: true"), "{e}");
    let stl = dir.join("leg.stl");
    let e = s.execute("file.export", &json!({"path": stl.to_string_lossy(), "couplings": "mimic"})).unwrap_err().to_string();
    assert!(e.contains("for OpenUSD"), "{e}");
}

/// The body of component `name` in `s`'s model.
fn body_of(s: &Session, name: &str) -> String {
    let c = s.doc.find_component(name).unwrap();
    s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == c).unwrap().name.clone()
}

/// What a simulator needs of a servo joint and the links: `joint.dynamics`' position drive
/// (stiffness, damping and target, its force limited by the effort) is a `UsdPhysics` angular
/// drive, per degree as USD's angular drives are; its armature and speed limit are
/// `PhysxJointAPI`'s (the speed in degrees per second) and its friction torque
/// `PhysxJointAxisAPI`'s static and dynamic friction effort; Newton's `NewtonJointAPI` carries the
/// armature, passive damping, friction and speed limit too (per degree, as Newton's angular
/// attributes are), since Newton reads its own; `self_collision: false` turns the
/// articulation's self-collision off; and each body collides as `body.collision` says: `auto`
/// as its mesh's convex hull, `box` and `sphere` as its bounding shapes, `none` not at all. MJCF
/// writes the armature too.
#[test]
fn physics_writes_drives_joint_dynamics_self_collision_and_colliders() {
    let dir = temp_dir("drives");
    let mut s = Session::default();
    coupled_leg(&mut s);
    let dynamics = json!({
        "joint": "J_K1", "effort": 0.5, "velocity": 6.0, "friction": 0.01, "armature": 2e-5, "damping": 0.02,
        "drive_stiffness": 3.0, "drive_damping": 0.05, "drive_target": 0.1,
    });
    let reply = run(&mut s, "joint.dynamics", dynamics);
    assert_eq!(reply["drive"], json!({"stiffness": 3.0, "damping": 0.05, "target": 0.1}), "{reply}");
    assert_eq!(reply["armature"], json!(2e-5), "{reply}");
    let e = s.execute("joint.dynamics", &json!({"joint": "J_K1", "drive_damping": 1.0})).unwrap_err().to_string();
    assert!(e.contains("drive_stiffness"), "{e}");
    // `joint.list` reports them back.
    let listed = run(&mut s, "joint.list", json!({}));
    let k1 = listed["joints"].as_array().unwrap().iter().find(|j| j["name"] == "J_K1").unwrap().clone();
    assert_eq!(k1["values"][0]["dynamics"]["armature"], json!(2e-5), "{k1}");
    assert_eq!(k1["values"][0]["dynamics"]["drive"], json!({"stiffness": 3.0, "damping": 0.05, "target": 0.1}), "{k1}");
    for (part, shape) in [("Base", "box"), ("K2", "none"), ("T1", "sphere")] {
        let body = body_of(&s, part);
        run(&mut s, "body.collision", json!({"body": body, "shape": shape}));
    }
    let path = dir.join("leg.usda");
    run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "self_collision": false}));
    let text = std::fs::read_to_string(&path).unwrap();
    let joint = prim_block(&text, "PhysicsRevoluteJoint", "J_K1");
    assert!(joint.contains("PhysicsDriveAPI:angular") && joint.contains("PhysxJointAPI") && joint.contains("PhysxJointAxisAPI:angular"), "{joint}");
    assert!(joint.contains("\"NewtonJointAPI\""), "{joint}");
    // The saved friction is a torque, never PhysX's friction coefficient.
    assert!(!joint.contains("jointFriction"), "{joint}");
    let per_degree = std::f64::consts::PI / 180.0;
    for (line, want) in [
        ("float drive:angular:physics:stiffness = ", 3.0 * per_degree),
        ("float drive:angular:physics:damping = ", 0.05 * per_degree),
        ("float drive:angular:physics:maxForce = ", 0.5),
        ("float drive:angular:physics:targetPosition = ", 0.1 / per_degree),
        ("float physxJoint:armature = ", 2e-5),
        ("float physxJointAxis:angular:staticFrictionEffort = ", 0.01),
        ("float physxJointAxis:angular:dynamicFrictionEffort = ", 0.01),
        ("float physxJoint:maxJointVelocity = ", 6.0 / per_degree),
        ("float newton:armature = ", 2e-5),
        ("float newton:damping = ", 0.02 * per_degree),
        ("float newton:friction = ", 0.01),
        ("float newton:velocityLimit = ", 6.0 / per_degree),
    ] {
        let got = value_after(joint, 0, line);
        assert!((got[0] - want).abs() <= 1e-5 * want.abs(), "{line}{got:?}, not {want}:\n{joint}");
    }
    // The other joints have no drive.
    assert_eq!(text.matches("PhysicsDriveAPI").count(), 1, "{text}");
    assert_eq!(text.matches("physxArticulation:enabledSelfCollisions = 0").count(), 1, "{text}");
    // Base a box, K1 and T2 hulls, T1 a sphere, K2 nothing.
    assert_eq!(text.matches("PhysicsCollisionAPI").count(), 4, "{text}");
    assert_eq!(text.matches("physics:approximation = \"boundingCube\"").count(), 1, "{text}");
    assert_eq!(text.matches("physics:approximation = \"boundingSphere\"").count(), 1, "{text}");
    assert_eq!(text.matches("physics:approximation = \"convexHull\"").count(), 2, "{text}");
    // Without `physics`, no collider.
    let plain = dir.join("plain.usda");
    run(&mut s, "file.export", json!({"path": plain.to_string_lossy()}));
    assert!(!std::fs::read_to_string(&plain).unwrap().contains("PhysicsCollisionAPI"));
    let mjcf = solidcraft_io::mjcf(&s.doc, &s.doc.painted(&s.model.state()), "leg").unwrap().xml;
    let line = mjcf.lines().find(|l| l.contains("<joint name=\"J_K1\"")).unwrap_or_else(|| panic!("{mjcf}"));
    assert!(line.contains("armature=\"2e-5\""), "{line}");
}

/// The hinge of issue #44183: a grounded support and a box hinged to it at the origin about +Z by
/// `Hinge`, and a second box hinged about +X at (0, 0, 200) mm by `Turned`. With `box_first` the
/// first box is its joint's parent.
fn hinged_boxes(box_first: bool) -> Session {
    let mut s = Session::default();
    for (name, grounded, size, corner) in [("Support", true, [20, 20, 20], [-10, -10, -40]), ("Box", false, [120, 12, 12], [0, -6, -6])] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": grounded}));
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Box", "translate": [0, 0, 200]}));
    let side = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]});
    let (a, b) = if box_first { ("Box:1", "Support") } else { ("Support", "Box:1") };
    run(&mut s, "joint.create", json!({"type": "revolute", "name": "Hinge", "flip": true, "a": side(a), "b": side(b)}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Turned", "flip": true,
               "a": {"occurrence": "Support", "point": [0, 0, 200], "z": [1, 0, 0], "x": [0, 1, 0]},
               "b": {"occurrence": "Box:2", "point": [0, 0, 200], "z": [0, 0, 1], "x": [1, 0, 0]}}),
    );
    for joint in ["Hinge", "Turned"] {
        run(
            &mut s,
            "joint.dynamics",
            json!({"joint": joint, "damping": 0.001, "friction": 0.01, "armature": 0.00003, "velocity": 12, "effort": 0.15}),
        );
    }
    s
}

/// The breakdown of joint `name` in an export's reply.
fn joint_report(reply: &Value, name: &str) -> Value {
    let joints = reply["joint_settings"]["joints"].as_array().unwrap_or_else(|| panic!("{reply}"));
    joints.iter().find(|j| j["name"] == name).unwrap_or_else(|| panic!("no {name}: {reply}")).clone()
}

/// The setting `name` of the one value of a joint's breakdown.
fn joint_setting(joint: &Value, name: &str) -> Value {
    let settings = joint["values"][0]["settings"].as_array().unwrap_or_else(|| panic!("{joint}"));
    settings.iter().find(|s| s["setting"] == name).unwrap_or_else(|| panic!("no {name}: {joint}")).clone()
}

/// Issue #44183: the reply says which attributes hold each saved setting, and that they are
/// written, not used. The effort limit is not in the file: OpenUSD holds one on a position drive
/// only. Without `read_back` nothing is said to be read, and asking for it writes the same bytes.
#[test]
fn a_physics_export_says_which_joint_settings_it_wrote() {
    let dir = temp_dir("joint-settings");
    let mut s = hinged_boxes(false);
    let path = dir.join("written.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
    let report = &reply["joint_settings"];
    assert_eq!(
        (report["of"].as_str(), report["file"].as_str(), report["collision"].as_str()),
        (Some("openusd_export"), Some("written"), Some("written"))
    );
    let hinge = joint_report(&reply, "Hinge");
    assert_eq!(hinge["state"], "written", "{hinge}");
    assert!(hinge.get("read_back").is_none() && !hinge.to_string().contains("read_back"), "{hinge}");
    for (name, saved, unit, attributes) in [
        ("damping", 0.001, "N·m·s/rad", vec!["newton:damping"]),
        (
            "friction",
            0.01,
            "N·m",
            vec!["newton:friction", "physxJointAxis:angular:dynamicFrictionEffort", "physxJointAxis:angular:staticFrictionEffort"],
        ),
        ("armature", 0.00003, "kg·m²", vec!["newton:armature", "physxJoint:armature"]),
        ("speed_limit", 12.0, "rad/s", vec!["newton:velocityLimit", "physxJoint:maxJointVelocity"]),
    ] {
        let got = joint_setting(&hinge, name);
        assert_eq!(
            (got["role"].as_str(), got["source"].as_str(), got["unit"].as_str()),
            (Some("written"), Some("joint_dynamics"), Some(unit)),
            "{got}"
        );
        assert_eq!((got["saved"].as_f64(), got["effective"].as_f64()), (Some(saved), Some(saved)), "{got}");
        let mut names: Vec<&str> = got["attributes"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
        names.sort_unstable();
        assert_eq!(names, attributes, "{got}");
    }
    let effort = joint_setting(&hinge, "effort_limit");
    assert!(
        effort["role"] == "left_out" && effort.get("effective").is_none() && effort["note"].as_str().unwrap().contains("position drive"),
        "{effort}"
    );
    // The file, by its own text: 0.001 N·m·s/rad is 0.001 · π/180 per degree, 12 rad/s is 687.5494 deg/s.
    let text = std::fs::read_to_string(&path).unwrap();
    let block = prim_block(&text, "PhysicsRevoluteJoint", "Hinge");
    assert!((value_after(block, 0, "float newton:damping = ")[0] - 0.000017453292).abs() < 1e-11, "{block}");
    assert!((value_after(block, 0, "float newton:velocityLimit = ")[0] - 687.5494).abs() < 1e-4, "{block}");
    assert!(!block.contains("maxForce"), "{block}");

    let again = dir.join("read.usda");
    let reply = run(&mut s, "file.export", json!({"path": again.to_string_lossy(), "physics": true, "read_back": true}));
    assert_eq!(reply["joint_settings"]["file"], "read_back");
    assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&path).unwrap());

    // A position drive carries the effort limit with it.
    run(&mut s, "joint.dynamics", json!({"joint": "Hinge", "effort": 0.15, "drive_stiffness": 2.0, "drive_damping": 0.1, "drive_target": 0.5}));
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "read_back": true}));
    let hinge = joint_report(&reply, "Hinge");
    assert_eq!(hinge["values"][0]["inputs"], json!(["position_drive"]), "{hinge}");
    for (name, attribute, want) in [
        ("effort_limit", "drive:angular:physics:maxForce", 0.15),
        ("drive_stiffness", "drive:angular:physics:stiffness", 2.0),
        ("drive_damping", "drive:angular:physics:damping", 0.1),
        ("drive_target", "drive:angular:physics:targetPosition", 0.5),
    ] {
        let got = joint_setting(&hinge, name);
        assert_eq!((got["role"].as_str(), got["effective"].as_f64()), (Some("written"), Some(want)), "{got}");
        let held = &got["attributes"][0];
        assert_eq!((held["name"].as_str(), held["read_back"].as_str()), (Some(attribute), Some("same")), "{got}");
        assert!((held["found"].as_f64().unwrap() - want).abs() < 1e-6 * want, "{got}");
    }

    // Only a physics export has it, and only it takes `read_back`.
    let plain = run(&mut s, "file.export", json!({"path": path.to_string_lossy()}));
    assert!(plain.get("joint_settings").is_none(), "{plain}");
    let e = s.execute("file.export", &json!({"path": path.to_string_lossy(), "read_back": true})).unwrap_err().to_string();
    assert!(e.contains("`read_back`") && e.contains("physics: true"), "{e}");
}

/// The quaternion `w, x, y, z` as the direction it turns +Z to.
fn turned_z(q: &[f64]) -> [f64; 3] {
    let (w, x, y, z) = (q[0], q[1], q[2], q[3]);
    [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)]
}

/// The file read again holds 12 rad/s and 0.001 N·m·s/rad in every encoding, for the second,
/// turned box too, and says the same axis for a growing value as the design, whichever side is the
/// parent. Of the text file the axis is also worked out here from its own numbers: OpenUSD's value
/// moves body1 against body0 about the joint's z.
#[test]
fn a_physics_file_read_again_holds_the_joint_settings_and_the_sign_of_the_motion() {
    let dir = temp_dir("read-back");
    for box_first in [false, true] {
        let mut s = hinged_boxes(box_first);
        for ext in ["usda", "usdc", "usdz"] {
            let path = dir.join(format!("boxes-{box_first}.{ext}"));
            let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "read_back": true}));
            for (name, part, axis) in
                [("Hinge", "Box:1", if box_first { [0.0, 0.0, -1.0] } else { [0.0, 0.0, 1.0] }), ("Turned", "Box:2", [1.0, 0.0, 0.0])]
            {
                let joint = joint_report(&reply, name);
                let parent = name == "Hinge" && box_first;
                let read = &joint["read_back"];
                assert_eq!((read["prim"].as_str(), read["sides"].as_str()), (Some(name), Some("same")), "{ext}: {joint}");
                let parts = if parent { json!([part, "Support:1"]) } else { json!(["Support:1", part]) };
                assert_eq!(read["parts"], parts, "{ext}: {joint}");
                for positive in [&joint["values"][0]["positive"], &read["positive"]] {
                    assert_eq!(positive["moves"], if parent { "parent" } else { "child" }, "{ext}: {joint}");
                    for (i, want) in axis.iter().enumerate() {
                        assert!((positive["axis"][i].as_f64().unwrap() - want).abs() < 1e-6, "{ext}: {joint}");
                    }
                }
                for (setting, want) in [("speed_limit", 12.0), ("damping", 0.001), ("friction", 0.01), ("armature", 0.00003)] {
                    for a in joint_setting(&joint, setting)["attributes"].as_array().unwrap() {
                        assert!(a["read_back"] == "same" && (a["found"].as_f64().unwrap() - want).abs() < 1e-6 * want, "{ext}: {a}");
                    }
                }
                if ext != "usda" {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let block = prim_block(&text, "PhysicsRevoluteJoint", name);
                let target = |rel: &str| block.lines().find(|l| l.contains(rel)).unwrap_or_else(|| panic!("no {rel}:\n{block}")).to_string();
                let prim = part.replace(':', "_");
                assert!(target(if parent { "physics:body0" } else { "physics:body1" }).contains(&prim), "{block}");
                assert!(block.contains("physics:axis = \"Z\""), "{block}");
                // body0's frame in the world: only the first box is ever body0 here, and neither it
                // nor the support is turned.
                let z = turned_z(&value_after(block, 0, "quatf physics:localRot0 = "));
                let sign = if parent { -1.0 } else { 1.0 };
                for i in 0..3 {
                    assert!((z[i] * sign - axis[i]).abs() < 1e-6, "{z:?}:\n{block}");
                }
            }
        }
    }
}

/// A file changed after it was written: each value that is gone or another is named on its own,
/// the rest are the same, and a joint whose parts changed places counts the other way.
#[test]
fn a_changed_physics_file_names_each_missing_and_different_value() {
    let s = hinged_boxes(false);
    let (state, world) = (s.model.state(), s.world_state().unwrap());
    let options = solidcraft_io::CadmpegOptions { physics: true, ..Default::default() };
    let written =
        solidcraft_io::cadmpeg_export(&s.doc, &state, &world, &[], &options, "boxes.usda", Default::default(), solidcraft_io::Format::USD).unwrap();
    let text = String::from_utf8(written.bytes).unwrap();
    let report = |text: &str| {
        let read = solidcraft_io::read_usd_joints(text.as_bytes(), "boxes.usda").unwrap();
        let read = solidcraft_io::match_joints(&written.joints, read);
        let file = crate::cmd::joint_settings::InFile::new(&s.doc, &written.joints, Some(&read), false);
        json!({"joint_settings": crate::cmd::joint_settings::report(&s.doc, &state, &file)})
    };
    let states = |joint: &Value| -> std::collections::BTreeMap<String, String> {
        ["damping", "friction", "armature", "speed_limit"]
            .iter()
            .flat_map(|name| joint_setting(joint, name)["attributes"].as_array().unwrap().clone())
            .map(|a| (a["name"].as_str().unwrap().to_string(), a["read_back"].as_str().unwrap().to_string()))
            .collect()
    };
    let block = prim_block(&text, "PhysicsRevoluteJoint", "Hinge");
    let line = |name: &str| block.lines().find(|l| l.contains(name)).unwrap_or_else(|| panic!("no {name}:\n{block}"));

    // Every attribute the saved settings are held in, each with `other` or, of those not in it, `rest`.
    let every = |other: &[(&str, &str)], rest: &str| -> std::collections::BTreeMap<String, String> {
        [
            "newton:armature",
            "newton:damping",
            "newton:friction",
            "newton:velocityLimit",
            "physxJoint:armature",
            "physxJoint:maxJointVelocity",
            "physxJointAxis:angular:dynamicFrictionEffort",
            "physxJointAxis:angular:staticFrictionEffort",
        ]
        .into_iter()
        .map(|name| (name.to_string(), other.iter().find(|(of, _)| *of == name).map_or(rest, |(_, state)| *state).to_string()))
        .collect()
    };

    let changed =
        block.replace(line("newton:damping"), "").replace(line("physxJoint:maxJointVelocity"), "float physxJoint:maxJointVelocity = 57.29578");
    let reply = report(&text.replace(block, &changed));
    let hinge = joint_report(&reply, "Hinge");
    assert_eq!(states(&hinge), every(&[("newton:damping", "missing"), ("physxJoint:maxJointVelocity", "different")], "same"), "{hinge}");
    let speed = joint_setting(&hinge, "speed_limit");
    let found = speed["attributes"].as_array().unwrap().iter().find(|a| a["read_back"] == "different").unwrap()["found"].as_f64().unwrap();
    assert!((found - 1.0).abs() < 1e-6, "57.29578 deg/s is 1 rad/s: {speed}");
    assert_eq!(states(&joint_report(&reply, "Turned")), every(&[], "same"), "{reply}");

    let mut swapped = block.to_string();
    for name in ["body", "localPos", "localRot"] {
        let (zero, one) = (format!("physics:{name}0"), format!("physics:{name}1"));
        swapped = swapped.replace(&zero, "\u{1}").replace(&one, &zero).replace('\u{1}', &one);
    }
    let hinge = joint_report(&report(&text.replace(block, &swapped)), "Hinge");
    assert_eq!(hinge["read_back"]["sides"], "swapped", "{hinge}");
    assert_eq!(
        (hinge["read_back"]["positive"]["axis"][2].as_f64(), hinge["read_back"]["positive"]["moves"].as_str()),
        (Some(-1.0), Some("parent")),
        "{hinge}"
    );
    // One of the frames turned about its own axis as well: neither the same nor only swapped, and the
    // support, now body1, is still what stays put.
    let twisted = swapped
        .replace(swapped.lines().find(|l| l.contains("physics:localRot1")).unwrap(), "quatf physics:localRot1 = (0.70710678, 0, 0, 0.70710678)");
    let hinge = joint_report(&report(&text.replace(block, &twisted)), "Hinge");
    let read = &hinge["read_back"];
    assert_eq!((read["sides"].as_str(), read["parts"].clone()), (Some("different"), json!(["Box:1", "Support:1"])), "{hinge}");
    assert_eq!((read["positive"]["axis"][2].as_f64(), read["positive"]["moves"].as_str()), (Some(-1.0), Some("parent")), "{hinge}");
    // On a part the design's joint is not on, what stays put is not known, and nothing is said of it.
    let body = line("physics:body1");
    let elsewhere = block.replace(body, &body.replace("Box_1", "Box_2"));
    assert_ne!(elsewhere, block);
    let hinge = joint_report(&report(&text.replace(block, &elsewhere)), "Hinge");
    let read = &hinge["read_back"];
    assert_eq!((read["sides"].as_str(), read["parts"].clone()), (Some("different"), json!(["Support:1", "Box:2"])), "{hinge}");
    assert!(read.get("positive").is_none(), "{hinge}");

    let reply = report(&text.replace(block, ""));
    let hinge = joint_report(&reply, "Hinge");
    assert_eq!(hinge["read_back"], json!({"sides": "missing"}), "{hinge}");
    assert_eq!(states(&hinge), every(&[], "missing"), "{hinge}");
}

/// A joint 100 m from the design's origin whose axis the file has another way is not the same: how far
/// it is away loosens the comparison of its place, not of its direction.
#[test]
fn a_turned_axis_far_from_the_origin_is_another_one() {
    let s = hinged_boxes(false);
    let (state, world) = (s.model.state(), s.world_state().unwrap());
    let options = solidcraft_io::CadmpegOptions { physics: true, ..Default::default() };
    let mut written =
        solidcraft_io::cadmpeg_export(&s.doc, &state, &world, &[], &options, "boxes.usda", Default::default(), solidcraft_io::Format::USD).unwrap();
    for side in written.joints.iter_mut().flat_map(|j| &mut j.file.sides) {
        side.as_mut().unwrap().frame[3][0] += 100_000.0;
    }
    let sides = |change: &dyn Fn(&mut solidcraft_doc::Mat)| {
        let mut read: Vec<_> = written.joints.iter().map(|j| Some(j.file.clone())).collect();
        change(&mut read[0].as_mut().unwrap().sides[1].as_mut().unwrap().frame);
        let file = crate::cmd::joint_settings::InFile::new(&s.doc, &written.joints, Some(&read), false);
        let report = json!({"joint_settings": crate::cmd::joint_settings::report(&s.doc, &state, &file)});
        joint_report(&report, "Hinge")["read_back"]["sides"].as_str().unwrap().to_string()
    };
    assert_eq!(sides(&|_| {}), "same");
    // As far as single precision may put a place 100 m away: within 1 mm.
    assert_eq!(sides(&|frame| frame[3][1] += 0.01), "same");
    assert_eq!(sides(&|frame| frame[3][1] += 10.0), "different");
    // x to y and y to -x: a quarter turn about z.
    assert_eq!(sides(&|frame| (frame[0], frame[1]) = (frame[1], frame[0].map(|c| -c))), "different");
}

/// A cylindrical joint's file holds the range of its turn and of its slide, each on its own value,
/// and the export says no more that they are left out; its dynamics are.
#[test]
fn a_cylindrical_joints_two_ranges_are_in_the_file() {
    let dir = temp_dir("cylindrical-limits");
    let mut s = Session::default();
    for (name, grounded, x) in [("Base", true, 0.0), ("Rod", false, 20.0)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": grounded}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = |o: &str| json!({"occurrence": o, "point": [15.0, 5.0, 5.0], "z": [0.0, 1.0, 0.0]});
    run(&mut s, "joint.create", json!({"type": "cylindrical", "a": at("Base"), "b": at("Rod"), "flip": true, "name": "J_Rod"}));
    run(&mut s, "joint.limits", json!({"joint": "J_Rod", "index": 0, "min": -30, "max": 60}));
    run(&mut s, "joint.limits", json!({"joint": "J_Rod", "index": 1, "min": -5, "max": 20}));
    run(&mut s, "joint.dynamics", json!({"joint": "J_Rod", "index": 0, "damping": 0.5}));
    let path = dir.join("rod.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "read_back": true}));
    let rod = joint_report(&reply, "J_Rod");
    assert_eq!(rod["read_back"]["sides"], "same", "{rod}");
    let text = std::fs::read_to_string(&path).unwrap();
    let block = prim_block(&text, "PhysicsJoint", "J_Rod");
    // The file is in metres and degrees.
    for (index, setting, attribute, want, unit, in_file) in [
        (0, "lower_limit", "limit:rotZ:physics:low", -30.0, "deg", -30.0),
        (0, "upper_limit", "limit:rotZ:physics:high", 60.0, "deg", 60.0),
        (1, "lower_limit", "limit:transZ:physics:low", -5.0, "mm", -0.005),
        (1, "upper_limit", "limit:transZ:physics:high", 20.0, "mm", 0.02),
    ] {
        let settings = rod["values"][index]["settings"].as_array().unwrap();
        let got = settings.iter().find(|s| s["setting"] == setting).unwrap_or_else(|| panic!("no {setting} of {index}: {rod}"));
        assert_eq!(
            (got["role"].as_str(), got["source"].as_str(), got["unit"].as_str()),
            (Some("written"), Some("joint_limits"), Some(unit)),
            "{got}"
        );
        assert!((got["effective"].as_f64().unwrap() - want).abs() < 1e-9, "{got}");
        let attributes = got["attributes"].as_array().unwrap();
        assert_eq!(attributes.len(), 1, "{got}");
        assert_eq!((attributes[0]["name"].as_str(), attributes[0]["read_back"].as_str()), (Some(attribute), Some("same")), "{got}");
        let held = value_after(block, 0, &format!("float {attribute} = "))[0];
        assert!((held - in_file).abs() < 1e-6, "{attribute} = {held}:\n{block}");
    }
    let damping = rod["values"][0]["settings"].as_array().unwrap().iter().find(|s| s["setting"] == "damping").unwrap();
    assert_eq!(damping["role"], "left_out", "{damping}");
    let warnings = reply["warnings"].to_string();
    assert!(warnings.contains("`J_Rod`") && warnings.contains("without dynamics") && !warnings.contains("limits are left out"), "{warnings}");
}

/// What a rigid joint in the file holds to the grounded support stays put with it. With a floating base,
/// or with that joint left out, nothing holds it.
#[test]
fn a_part_held_to_a_grounded_one_stays_put_in_the_file() {
    let dir = temp_dir("held-to-ground");
    let mut s = Session::default();
    for (name, grounded, x) in [("Support", true, 0.0), ("Bracket", false, 20.0), ("Arm", false, 40.0)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": grounded}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    for (kind, name, a, b, x) in [("rigid", "Held", "Bracket", "Support", 15.0), ("revolute", "Hinge", "Bracket", "Arm", 35.0)] {
        let at = |o: &str| json!({"occurrence": o, "point": [x, 5.0, 5.0], "z": [0.0, 1.0, 0.0]});
        run(&mut s, "joint.create", json!({"type": kind, "a": at(a), "b": at(b), "flip": true, "name": name}));
    }
    let path = dir.join("held.usda");
    let hinge = |s: &mut Session, floating: bool| {
        let options = json!({"path": path.to_string_lossy(), "physics": true, "read_back": true, "floating_base": floating});
        let hinge = joint_report(&run(s, "file.export", options), "Hinge");
        let moves = hinge["values"][0]["positive"]["moves"].as_str().unwrap().to_string();
        assert_eq!(hinge["read_back"]["positive"]["moves"], moves.as_str(), "{hinge}");
        (hinge["parent"]["fixed"].as_bool().unwrap(), hinge["child"]["fixed"].as_bool().unwrap(), moves)
    };
    assert_eq!(hinge(&mut s, false), (true, false, "child".to_string()));
    assert_eq!(hinge(&mut s, true), (false, false, "child_against_parent".to_string()));
    run(&mut s, "joint.edit", json!({"joint": "Held", "suppressed": true}));
    assert_eq!(hinge(&mut s, false), (false, false, "child_against_parent".to_string()));
    // A rigid group holds them as that joint did.
    run(&mut s, "joint.rigid_group", json!({"occurrences": ["Support", "Bracket"]}));
    assert_eq!(hinge(&mut s, false), (true, false, "child".to_string()));
}

/// A follower that saves no limits takes its leader's range through the coupling (K1's −30..60
/// turned about by equal external gears is −60..30 for T1): the limits are written, and are said to
/// come from the motion link and not from the joint.
#[test]
fn limits_taken_from_a_leader_are_said_to_be() {
    let dir = temp_dir("follower-settings");
    let mut s = Session::default();
    coupled_leg(&mut s);
    let path = dir.join("leg.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true, "couplings": "mimic", "read_back": true}));
    let follower = joint_report(&reply, "J_T1");
    assert_eq!(follower["values"][0]["inputs"], json!(["motion_link"]), "{follower}");
    for (name, want) in [("lower_limit", -60.0), ("upper_limit", 30.0)] {
        let limit = joint_setting(&follower, name);
        assert_eq!(
            (limit["role"].as_str(), limit["source"].as_str(), limit["unit"].as_str()),
            (Some("written"), Some("motion_link"), Some("deg")),
            "{limit}"
        );
        assert!((limit["effective"].as_f64().unwrap() - want).abs() < 1e-9 && limit.get("saved").is_none(), "{limit}");
        assert!(limit["note"].as_str().unwrap().contains("`J_K1`") && limit["attributes"][0]["read_back"] == "same", "{limit}");
        assert!(follower["values"][0]["not_saved"].as_array().unwrap().contains(&json!(name)), "{follower}");
    }
    let leader = joint_setting(&joint_report(&reply, "J_K1"), "upper_limit");
    assert_eq!((leader["source"].as_str(), leader.get("note")), (Some("joint_limits"), None), "{leader}");

    run(&mut s, "joint.edit", json!({"joint": "J_T2", "suppressed": true}));
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
    let off = joint_report(&reply, "J_T2");
    assert!(off["state"] == "left_out" && off["reason"].as_str().unwrap().contains("suppressed"), "{off}");
}

/// `material.contact` gives a material, built-in or the design's, its friction and restitution;
/// an OpenUSD physics export writes it once as a physics material bound to the colliders of the
/// bodies made of it (`material:binding:physics`). Bodies of other materials get none. Out of
/// range numbers are refused, and `clear` takes it off.
#[test]
fn physics_writes_a_materials_contact_as_a_physics_material() {
    let dir = temp_dir("contact");
    let mut s = Session::default();
    coupled_leg(&mut s);
    let reply = run(&mut s, "material.contact", json!({"material": "steel", "static_friction": 0.8, "dynamic_friction": 0.6, "restitution": 0.1}));
    assert_eq!(reply["material"], "Steel", "{reply}");
    for part in ["K1", "T1"] {
        let body = body_of(&s, part);
        run(&mut s, "material.assign", json!({"bodies": [body], "material": "Steel"}));
    }
    for bad in [
        json!({"material": "Steel", "static_friction": -1, "dynamic_friction": 0.5}),
        json!({"material": "Steel", "static_friction": 1}),
        json!({"material": "Nothing", "clear": true}),
    ] {
        assert!(s.execute("material.contact", &bad).is_err(), "{bad}");
    }
    let path = dir.join("leg.usda");
    run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("\"PhysicsMaterialAPI\"").count(), 1, "{text}");
    // The physics material's prim, wherever the looks put theirs.
    let at = text.find("\"PhysicsMaterialAPI\"").unwrap();
    for (line, want) in [("float physics:staticFriction = ", 0.8), ("float physics:dynamicFriction = ", 0.6), ("float physics:restitution = ", 0.1)] {
        assert!((value_after(&text, at, line)[0] - want).abs() < 1e-6, "{text}");
    }
    assert_eq!(text.matches("rel material:binding:physics").count(), 2, "{text}");
    // A design material deleted takes its contact properties with it.
    run(&mut s, "material.create", json!({"name": "Grip", "density_g_cm3": 1.2}));
    run(&mut s, "material.contact", json!({"material": "Grip", "static_friction": 1.0, "dynamic_friction": 0.8}));
    run(&mut s, "material.delete", json!({"material": "Grip"}));
    run(&mut s, "material.create", json!({"name": "grip", "density_g_cm3": 1.2}));
    assert!(!s.doc.material_contacts.keys().any(|n| n.eq_ignore_ascii_case("grip")), "{:?}", s.doc.material_contacts);
    run(&mut s, "material.contact", json!({"material": "Steel", "clear": true}));
    run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
    assert!(!std::fs::read_to_string(&path).unwrap().contains("PhysicsMaterialAPI"));
}

/// The last four numbers of the first `xformOp:transform` after `from` in `text`: its translation (m).
fn translation_after(text: &str, from: usize) -> [f64; 3] {
    let m = value_after(text, from, "matrix4d xformOp:transform = ");
    assert_eq!(m.len(), 16, "{m:?}");
    [m[12], m[13], m[14]]
}

/// `base_frame` names a joint origin on a part: that part's link is written about the origin's
/// point with its own axes, its part placed back from it inside, so nothing moves in the world.
/// The link's centre of mass and its joints' frames are written about the point: here the base's
/// 10 mm cube centred at (5, 5, 5) mm, and the point at (5, 5, 12) mm.
#[test]
fn physics_writes_a_link_about_its_base_frame() {
    let dir = temp_dir("base-frame");
    let mut s = Session::default();
    coupled_leg(&mut s);
    run(&mut s, "joint.origin", json!({"occurrence": "Base", "point": [5, 5, 12], "z": [0, 0, 1], "name": "IMU"}));
    let export = |s: &mut Session, name: &str, base_frame: Value| {
        let path = dir.join(name);
        let options = json!({"path": path.to_string_lossy(), "physics": true, "link_names": "component", "base_frame": base_frame});
        run(s, "file.export", options);
        std::fs::read_to_string(&path).unwrap()
    };
    let plain = export(&mut s, "plain.usda", Value::Null);
    let moved = export(&mut s, "moved.usda", json!("IMU"));
    let base = moved.find("\"Base\"").unwrap_or_else(|| panic!("{moved}"));
    let near = |got: [f64; 3], want: [f64; 3]| got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9);
    let at = translation_after(&moved, base);
    assert!(near(at, [0.005, 0.005, 0.012]), "{at:?}\n{moved}");
    // The part inside, placed back from the point.
    let inside = moved[base..].find("matrix4d xformOp:transform").unwrap() + base + 10;
    let back = translation_after(&moved, inside);
    assert!(near(back, [-0.005, -0.005, -0.012]), "{back:?}\n{moved}");
    let com = value_after(&moved, base, "point3f physics:centerOfMass = ");
    assert!(near([com[0], com[1], com[2]], [0.0, 0.0, -0.007]), "{com:?}");
    // J_K1's side on the base: its position about the point is the plain file's less the point.
    let side = |text: &str| -> [f64; 3] {
        let joint = prim_block(text, "PhysicsRevoluteJoint", "J_K1");
        let on_base = joint.lines().position(|l| l.contains("rel physics:body") && l.contains("/Base>")).unwrap_or_else(|| panic!("{joint}"));
        let which = joint.lines().nth(on_base).unwrap().split("physics:body").nth(1).unwrap().chars().next().unwrap();
        let p = value_after(joint, 0, &format!("point3f physics:localPos{which} = "));
        [p[0], p[1], p[2]]
    };
    let (was, now) = (side(&plain), side(&moved));
    assert!(near(now, [was[0] - 0.005, was[1] - 0.005, was[2] - 0.012]), "{was:?} {now:?}");
    // Refused: a name no origin has; a name two origins have in other letter cases; an origin on
    // a part that holds parts of its own.
    let refused = |s: &mut Session, name: &str| {
        let p = json!({"path": dir.join("x.usda").to_string_lossy(), "physics": true, "base_frame": name});
        s.execute("file.export", &p).unwrap_err().to_string()
    };
    assert!(refused(&mut s, "Nothing").contains("no joint origin"));
    run(&mut s, "joint.origin", json!({"occurrence": "Base", "point": [5, 5, 0], "z": [0, 0, 1], "name": "imu"}));
    assert!(refused(&mut s, "Imu").contains("several joint origins"));
    // The exact name is the one taken.
    run(&mut s, "file.export", json!({"path": dir.join("exact.usda").to_string_lossy(), "physics": true, "base_frame": "imu"}));
    run(&mut s, "component.activate", json!({"component": "K1"}));
    run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "joint.origin", json!({"occurrence": "K1", "point": [25, 5, 5], "z": [0, 0, 1], "name": "OnK1"}));
    assert!(refused(&mut s, "OnK1").contains("holds parts of its own"));
}

/// The friction of a linked design's materials comes with its bodies when the design is inserted,
/// and stays after `component.break_link`: a design material's under the name its copy gets, a
/// built-in one's on the material itself unless this design gives it its own. Update Links takes a
/// friction changed in the linked design and leaves one changed here.
#[test]
fn physics_writes_the_contact_a_linked_designs_materials_bring() {
    let dir = temp_dir("linked-contact");
    let grip = |friction: f64| json!({"material": "Grip", "static_friction": friction, "dynamic_friction": 0.5});
    let steel = |friction: f64| json!({"material": "Steel", "static_friction": friction, "dynamic_friction": 0.6, "restitution": 0.1});
    let file = dir.join("part.solidcraft").to_string_lossy().into_owned();
    let mut part = Session::default();
    for (body, x) in [("Block", 0.0), ("Pad", 20.0)] {
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body}));
    }
    run(&mut part, "material.create", json!({"name": "Grip", "density_g_cm3": 1.2}));
    run(&mut part, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
    run(&mut part, "material.assign", json!({"bodies": ["Pad"], "material": "Grip"}));
    run(&mut part, "material.contact", steel(0.8));
    run(&mut part, "material.contact", grip(0.9));
    run(&mut part, "file.save", json!({"path": file}));

    // The static friction of each physics material written, sorted, and how many colliders have one.
    let frictions = |s: &mut Session| {
        let path = dir.join("robot.usda");
        run(s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
        let text = std::fs::read_to_string(&path).unwrap();
        let mut out: Vec<f64> = text
            .match_indices("\"PhysicsMaterialAPI\"")
            .map(|(at, _)| (value_after(&text, at, "float physics:staticFriction = ")[0] * 1e4).round() / 1e4)
            .collect();
        out.sort_by(f64::total_cmp);
        (out, text.matches("rel material:binding:physics").count())
    };
    // An assembly with a Grip of its own, the same but for its friction.
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": "Grip", "density_g_cm3": 1.2}));
    let comp = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert_eq!(s.doc.body_material("Pad"), "Grip (linked 1)");
    assert_eq!(s.doc.material_contact("Grip"), None, "the assembly's own material is left as it was");
    assert_eq!(frictions(&mut s), (vec![0.8, 0.9], 2));

    run(&mut part, "material.contact", grip(0.7));
    run(&mut part, "file.save", json!({"path": file}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(frictions(&mut s), (vec![0.7, 0.8], 2));

    // Broken, the link leaves the same materials on the bodies.
    run(&mut s, "component.break_link", json!({"component": comp}));
    assert!(s.doc.links.is_empty());
    assert_eq!(frictions(&mut s), (vec![0.7, 0.8], 2));

    // Values given here stay, through an update too.
    let mut s = Session::default();
    run(&mut s, "material.contact", steel(0.2));
    run(&mut s, "component.insert_design", json!({"path": file}));
    assert_eq!(s.doc.body_material("Pad"), "Grip");
    assert_eq!(frictions(&mut s), (vec![0.2, 0.7], 2));
    run(&mut s, "material.contact", grip(0.4));
    run(&mut part, "material.contact", grip(0.6));
    run(&mut part, "file.save", json!({"path": file}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(frictions(&mut s), (vec![0.2, 0.4], 2));
}

/// A slider's drive is written in N, m and s, as saved (the file is in metres). A cylindrical
/// joint has no form with a drive in the file: its saved dynamics are left out with a warning.
#[test]
fn physics_writes_a_sliders_drive_in_metres_and_warns_of_a_cylindrical_joints() {
    let dir = temp_dir("slider-drive");
    let mut s = Session::default();
    for (name, x) in [("Base", 0.0), ("Slide", 20.0), ("Rod", 40.0)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = s.doc.occurrence_of(s.doc.find_component("Base").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    for (kind, name, a, b, x) in [("slider", "J_Slide", "Base", "Slide", 15.0), ("cylindrical", "J_Rod", "Slide", "Rod", 35.0)] {
        let at = |o: &str| json!({"occurrence": o, "point": [x, 5.0, 5.0], "z": [0.0, 1.0, 0.0]});
        run(&mut s, "joint.create", json!({"type": kind, "a": at(a), "b": at(b), "flip": true, "name": name}));
    }
    let drive = json!({"joint": "J_Slide", "effort": 20.0, "drive_stiffness": 500.0, "drive_damping": 7.0, "drive_target": 0.012});
    run(&mut s, "joint.dynamics", drive);
    run(&mut s, "joint.dynamics", json!({"joint": "J_Rod", "index": 0, "drive_stiffness": 3.0}));
    let path = dir.join("slide.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    let joint = prim_block(&text, "PhysicsPrismaticJoint", "J_Slide");
    for (line, want) in [
        ("float drive:linear:physics:stiffness = ", 500.0),
        ("float drive:linear:physics:damping = ", 7.0),
        ("float drive:linear:physics:maxForce = ", 20.0),
        ("float drive:linear:physics:targetPosition = ", 0.012),
    ] {
        let got = value_after(joint, 0, line);
        assert!((got[0] - want).abs() <= 1e-5 * want, "{line}{got:?}, not {want}:\n{joint}");
    }
    assert_eq!(text.matches("PhysicsDriveAPI").count(), 1, "{text}");
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(warnings.iter().any(|w| w.contains("`J_Rod`") && w.contains("its saved drive")), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.contains("`J_Slide`")), "{warnings:?}");
}

/// A gear coupling joins the two gears, the parts its hinges turn, whichever side of each hinge
/// the grounded base is on: here B of one hinge and A of the other.
#[test]
fn a_gear_coupling_joins_the_gears_whichever_side_the_base_is_on() {
    let dir = temp_dir("gears-sides");
    let mut s = Session::default();
    let part = |s: &mut Session, name: &str, solid: &str, p: Value| {
        run(s, "component.activate", json!({"component": "root"}));
        run(s, "component.create", json!({"name": name, "grounded": false}));
        run(s, solid, p);
    };
    part(&mut s, "Base", "solid.box", json!({"length": 120, "width": 60, "height": 10, "corner": [-30, -30, -20]}));
    for (name, x, r) in [("G1", 0, 10), ("G2", 30, 20)] {
        part(&mut s, name, "solid.cylinder", json!({"base": [x, 0, 0], "axis": [0, 0, 1], "radius": r, "height": 5}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = s.doc.occurrence_of(s.doc.find_component("Base").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let at = |o: &str, p: [f64; 3]| json!({"occurrence": o, "point": p, "z": [0.0, 0.0, 1.0]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at("Base", [0.0; 3]), "b": at("G1", [0.0; 3]), "flip": true, "name": "H1"}));
    let p2 = [30.0, 0.0, 0.0];
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at("G2", p2), "b": at("Base", p2), "flip": true, "name": "H2"}));
    run(&mut s, "joint.gear", json!({"a": "H1", "b": "H2", "ra": 10, "rb": 20}));
    let path = dir.join("gears.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "physics": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    let at = text.find("def PhysxPhysicsGearJoint").unwrap_or_else(|| panic!("no gear joint: {reply}\n{text}"));
    let rest = &text[at + 1..];
    let gear = &rest[..rest.find("\n    def ").unwrap_or(rest.len())];
    let body = |rel: &str| -> String {
        let line = gear[gear.find(rel).unwrap_or_else(|| panic!("no {rel}:\n{gear}"))..].lines().next().unwrap();
        line[line.find('<').unwrap() + 1..line.find('>').unwrap()].to_string()
    };
    let bodies = [body("rel physics:body0 = "), body("rel physics:body1 = ")];
    assert!(bodies.iter().any(|b| b.ends_with("/G1_1")) && bodies.iter().any(|b| b.ends_with("/G2_1")), "{bodies:?}\n{gear}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A built-in surface bound in a render setup is written into an OpenUSD package with
/// `render_setup`: its four images are members and the body's mesh has coordinates.
#[cfg(feature = "bundled-render-library")]
#[test]
fn a_render_setups_builtin_surface_is_packaged() {
    let dir = temp_dir("surface");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "body_name": "Coupon"}));
    run(
        &mut s,
        "render.library.surface.bind",
        json!({"name": "Maps", "set": {"job": {"method": "gpu_path", "options": {}}}, "surface": {"id": "SURF-001", "body_index": 0, "body_name": "Coupon"}}),
    );
    let path = dir.join("coupon.usdz");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "render_setup": "Maps"}));
    // The reply leaves out an empty list of warnings.
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(warnings.is_empty(), "{warnings:?}");
    // A package is a ZIP archive: its texture members are entries with image bytes.
    let bytes = std::fs::read(&path).unwrap();
    let members = usdz_members(&bytes);
    let textures: Vec<&String> = members.keys().filter(|name| name.starts_with("textures/")).collect();
    assert_eq!(textures.len(), 4, "{textures:?}");
    for name in textures {
        let image = &members[name];
        assert!(image.starts_with(b"\x89PNG") || image.starts_with(&[0xFF, 0xD8]), "{name}: no image bytes");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without the built-in surfaces' images in the build, the body is written with its look, and a
/// warning says so; a setup that does not exist is refused.
#[test]
fn a_render_setup_without_its_images_warns_and_a_missing_setup_is_refused() {
    let dir = temp_dir("nosurface");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "body_name": "Coupon"}));
    let path = dir.join("coupon.usdz");
    let refused = s.execute("file.export", &json!({"path": path.to_string_lossy(), "render_setup": "Nowhere"}));
    assert!(refused.unwrap_err().to_string().contains("no render setup named `Nowhere`"));
    let refused = s.execute("file.export", &json!({"path": dir.join("c.stl").to_string_lossy(), "render_setup": "Maps"}));
    assert!(refused.unwrap_err().to_string().contains("`render_setup` is for OpenUSD"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `points` of mesh prim `prim` in `text`, in millimetres.
fn decal_points(text: &str, prim: &str) -> Vec<[f64; 3]> {
    // The decal's material has its name too: the mesh prim is the one to read.
    let at = text.find(&format!("def Mesh \"{prim}\"")).unwrap_or_else(|| panic!("no {prim} mesh:\n{text}"));
    let rest = &text[at..];
    let start = rest.find("point3f[] points = [").unwrap() + "point3f[] points = [".len();
    let body = &rest[start..start + rest[start..].find(']').unwrap()];
    let values: Vec<f64> = body.split(['(', ')', ',']).filter_map(|v| v.trim().parse().ok()).collect();
    values.chunks(3).map(|p| [p[0] * 1e3, p[1] * 1e3, p[2] * 1e3]).collect()
}

/// With `images`, an OpenUSD package holds each shown picture as a two-sided quad with its image,
/// in its component, 0.2 mm off the face on each side; the image is a member of the package. A
/// hidden picture is not written, nor any picture without `images`, and a text layer warns.
#[test]
fn images_write_the_shown_pictures_into_a_package() {
    use image::ImageEncoder;
    let dir = temp_dir("decals");
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "B"}));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&[200u8; 4 * 8], 4, 2, image::ExtendedColorType::Rgba8).unwrap();
    let file = picture_file(&dir, &png);
    run(&mut s, "canvas.decal", json!({"path": file, "face": [25, 5, 10], "width": 8, "name": "Logo"}));
    run(&mut s, "canvas.insert", json!({"path": file, "plane": "XY", "width": 8, "name": "Hidden"}));
    run(&mut s, "canvas.edit", json!({"canvas": "Hidden", "visible": false}));

    let path = dir.join("decals.usdz");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "images": true}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(warnings.is_empty(), "{warnings:?}");
    // A package is a ZIP archive: the layer is an entry, and the picture is a member with bytes.
    let bytes = std::fs::read(&path).unwrap();
    let members = usdz_members(&bytes);
    let text = String::from_utf8(members["root.usda"].clone()).unwrap();
    let image = format!("textures/{}.png", solidcraft_doc::render_resources::HdrId::of(&png));
    assert!(members.get(&image).is_some_and(|data| !data.is_empty()), "no {image} member");
    assert!(!text.contains("\"Hidden\""), "the hidden picture is written");
    // Worked out by hand: B is placed where it was built. The decal is 8 x 4 mm (the image is 2:1)
    // about (25, 5) on B's top face at z = 10, along the face's axes either way round; the front
    // quad 0.2 mm above the face, the back quad 0.2 mm below.
    let corners = decal_points(&text, "Logo");
    assert_eq!(corners.len(), 8, "{corners:?}");
    let plan = |c: &[[f64; 3]]| {
        let mut xy: Vec<(i64, i64)> = c.iter().map(|p| ((p[0] * 1e3).round() as i64, (p[1] * 1e3).round() as i64)).collect();
        xy.sort();
        xy
    };
    let along_x = [(21000, 3000), (21000, 7000), (29000, 3000), (29000, 7000)];
    let along_y = [(23000, 1000), (23000, 9000), (27000, 1000), (27000, 9000)];
    let front = plan(&corners[..4]);
    assert!(front == along_x || front == along_y, "{corners:?}");
    assert_eq!(plan(&corners[4..]), front);
    assert!(corners[..4].iter().all(|p| (p[2] - 10.2).abs() < 1e-3) && corners[4..].iter().all(|p| (p[2] - 9.8).abs() < 1e-3), "{corners:?}");

    let plain = dir.join("plain.usdz");
    run(&mut s, "file.export", json!({"path": plain.to_string_lossy()}));
    assert!(!String::from_utf8_lossy(&std::fs::read(&plain).unwrap()).contains("\"Logo\""));
    let layer = dir.join("decals.usda");
    let reply = run(&mut s, "file.export", json!({"path": layer.to_string_lossy(), "images": true}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(warnings.iter().any(|w| w.contains("written only in a .usdz package")), "{warnings:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `render_setup`, a body the setup gives optics is written as glass: the preview surface's
/// index of refraction, and the MaterialX shader's full transmission, with the colour 1 mm of the
/// absorption leaves (e^(−a)) at a depth of 1 mm; a warning says a reader of the preview surface
/// alone shows it opaque.
#[test]
fn render_setup_optics_are_written_as_transmission() {
    let dir = temp_dir("optics");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 3, "body_name": "Pane"}));
    run(
        &mut s,
        "render.settings.set",
        json!({"name": "Glass", "set": {"width": 4, "height": 4, "job": {"method": "cpu_raytrace", "options": {"lights": [],
               "environment": {"color": [1, 1, 1], "intensity": 1}, "progressive": {"samples_per_pixel": 1, "seed": 1}}}}}),
    );
    let revision = s.revision;
    run(
        &mut s,
        "render.optics.bind",
        json!({"name": "Glass", "body_index": 0, "body_name": "Pane", "expected_revision": revision,
               "optics": {"ior": 1.52, "absorption_per_mm": [0.1, 0.0, 2.0], "boundary": "closed_mesh"}}),
    );
    let path = dir.join("glass.usda");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "render_setup": "Glass"}));
    let warnings: Vec<String> = serde_json::from_value(reply["warnings"].clone()).unwrap_or_default();
    assert!(
        warnings.iter().any(|w| w.starts_with("Pane: the optics of render setup `Glass` are written as the MaterialX shader's transmission")),
        "{warnings:?}"
    );
    let text = std::fs::read_to_string(&path).unwrap();
    let preview = text.find("info:id = \"UsdPreviewSurface\"").unwrap_or_else(|| panic!("no preview surface:\n{text}"));
    assert!((value_after(&text, preview, "float inputs:ior = ")[0] - 1.52).abs() < 1e-6, "{text}");
    let pbr = text.find("info:id = \"ND_open_pbr_surface_surfaceshader\"").unwrap_or_else(|| panic!("no OpenPBR shader:\n{text}"));
    assert_eq!(value_after(&text, pbr, "float inputs:transmission_weight = "), [1.0]);
    let colour = value_after(&text, pbr, "color3f inputs:transmission_color = ");
    assert_eq!(colour.len(), 3, "{colour:?}");
    for (got, want) in colour.iter().zip([(-0.1f64).det_exp(), 1.0, (-2.0f64).det_exp()]) {
        assert!((got - want).abs() < 1e-6, "{colour:?}");
    }
    assert!((value_after(&text, pbr, "float inputs:transmission_depth = ")[0] - 0.001).abs() < 1e-9, "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design with a picture on a 10 mm cube in component B, and a loose cube at the root.
fn pictured(dir: &std::path::Path) -> Session {
    use image::ImageEncoder;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-30, 0, 0], "body_name": "Loose"}));
    run(&mut s, "component.create", json!({"name": "B"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&[200u8; 4 * 8], 4, 2, image::ExtendedColorType::Rgba8).unwrap();
    run(&mut s, "canvas.decal", json!({"path": picture_file(dir, &png), "face": [25, 5, 10], "width": 8, "name": "Logo"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

/// `purpose: distribution` writes meshes only, with the pictures shown on the model;
/// `interchange` (the default) writes the exact shapes and no pictures; `exact_brep` and
/// `images` override the purpose; `purpose` is for OpenUSD only.
#[test]
fn a_distribution_export_is_meshes_with_pictures() {
    let dir = temp_dir("purpose");
    let mut s = pictured(&dir);
    let export = |s: &mut Session, name: &str, extra: Value| {
        let path = dir.join(name);
        let mut p = json!({"path": path.to_string_lossy()});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        run(s, "file.export", p);
        String::from_utf8_lossy(&std::fs::read(&path).unwrap()).to_string()
    };
    let interchange = export(&mut s, "interchange.usdz", json!({}));
    assert!(interchange.contains("def BrepArray") && !interchange.contains("\"Logo\""), "{interchange}");
    let distribution = export(&mut s, "distribution.usdz", json!({"purpose": "distribution"}));
    assert!(!distribution.contains("BrepArray"), "{distribution}");
    assert_eq!(distribution.matches("def Mesh").count(), 3, "two cubes and the picture:\n{distribution}");
    assert!(distribution.contains("def Mesh \"Logo\""), "{distribution}");
    let exact = export(&mut s, "exact.usdz", json!({"purpose": "distribution", "exact_brep": true, "images": false}));
    assert!(exact.contains("def BrepArray") && !exact.contains("\"Logo\""), "{exact}");
    let stl = dir.join("x.stl");
    let refused = s.execute("file.export", &json!({"path": stl.to_string_lossy(), "purpose": "distribution"}));
    assert!(refused.unwrap_err().to_string().contains("`purpose` is for OpenUSD"));
    let refused = s.execute("file.export", &json!({"path": dir.join("y.usda").to_string_lossy(), "purpose": "print"}));
    assert!(refused.unwrap_err().to_string().contains("`purpose` must be interchange or distribution"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every local file header of the ZIP archive `bytes` in order, read from the bytes themselves: its
/// name, its compression method and where its data starts. The sizes stand in the headers, as a
/// `.usdz` package's do.
fn zip_headers(bytes: &[u8]) -> Vec<(String, u16, usize)> {
    let u16_at = |at: usize| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    let mut headers = Vec::new();
    let mut at = 0;
    while bytes[at..].starts_with(b"PK\x03\x04") {
        let size = u32::from_le_bytes(bytes[at + 18..at + 22].try_into().unwrap()) as usize;
        let (name, extra) = (usize::from(u16_at(at + 26)), usize::from(u16_at(at + 28)));
        let data = at + 30 + name + extra;
        headers.push((String::from_utf8(bytes[at + 30..at + 30 + name].to_vec()).unwrap(), u16_at(at + 8), data));
        at = data + size;
    }
    headers
}

/// The corners of the box around mesh `name` of the text layer `text` as the stage has them, in
/// its units: its points turned by the one transform written above it (USD's matrices act on row
/// vectors).
fn stage_box(text: &str, name: &str) -> [[f64; 3]; 2] {
    let numbers = |s: &str| -> Vec<f64> { s.split(['(', ')', ',', '[', ']']).filter_map(|v| v.trim().parse().ok()).collect() };
    assert_eq!(text.matches("xformOp:transform = ").count(), 1, "one transform:\n{text}");
    let turn = value_after(text, 0, "matrix4d xformOp:transform = ");
    assert_eq!(turn.len(), 16, "{turn:?}");
    let mesh = &text[text.find(&format!("def Mesh \"{name}\"")).unwrap_or_else(|| panic!("no {name} mesh:\n{text}"))..];
    let points = mesh.split("point3f[] points = [").nth(1).unwrap().split(']').next().unwrap();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in numbers(points).chunks(3) {
        for k in 0..3 {
            let v = p[0] * turn[k] + p[1] * turn[4 + k] + p[2] * turn[8 + k] + turn[12 + k];
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    [lo, hi]
}

/// `purpose: distribution` writes the `.usdz` a phone's viewer opens at true size (#33370): a ZIP
/// archive of uncompressed members, each one's data at a multiple of 64 bytes and the root layer
/// first; a stage in metres with Y up and a default prim; each body one mesh with normals and its
/// look's material. A 100 mm cube is 0.1 on each side. The 100 × 60 × 30 mm plate beside it, at
/// x = 200, y = 0 and z = 10 mm, tells the axes apart: the design's Z (10 to 40 mm) is the stage's
/// Y, and its Y (0 to 60 mm) the stage's -Z.
#[test]
fn a_distribution_package_is_true_size_with_y_up() {
    let dir = temp_dir("viewer");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 100, "body_name": "Cube"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "corner": [200, 0, 10], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Plate"], "color": "#ff0000"}));
    let path = dir.join("part.usdz");
    let out = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "purpose": "distribution"}));
    assert!(out.get("warnings").is_none_or(|w| w.as_array().is_some_and(Vec::is_empty)), "{out}");

    let bytes = std::fs::read(&path).unwrap();
    let headers = zip_headers(&bytes);
    assert_eq!(headers.len(), usdz_members(&bytes).len(), "every member has a header: {headers:?}");
    assert!(headers[0].0.ends_with(".usda"), "the root layer is first: {headers:?}");
    for (name, method, data) in &headers {
        assert_eq!((*method, data % 64), (0, 0), "{name} is stored, its data at a multiple of 64 bytes: {headers:?}");
    }

    let text = String::from_utf8(usdz_members(&bytes)[&headers[0].0].clone()).unwrap();
    let head = text.split("def ").next().unwrap();
    assert!(head.contains("metersPerUnit = 1\n") && head.contains("upAxis = \"Y\"") && head.contains("defaultPrim = \""), "{text}");
    assert_eq!((text.matches("def Mesh").count(), text.matches("normal3f[] normals").count()), (2, 2), "{text}");
    assert!(!text.contains("BrepArray"), "{text}");
    assert_eq!(text.matches("rel material:binding = ").count(), 2, "the red plate's and the cube's default:\n{text}");
    for (name, want) in [("Cube", [[0.0, 0.0, -0.1], [0.1, 0.1, 0.0]]), ("Plate", [[0.2, 0.01, -0.06], [0.3, 0.04, 0.0]])] {
        let got = stage_box(&text, name);
        for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
            assert!((g - w).abs() < 1e-7, "{name}: {got:?} is not {want:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The inputs of the preview surface bound to the mesh of body `name` of the text layer `text`: its
/// diffuse colour, metallic and roughness (`None` when the file does not state one). `None` when the
/// mesh has no material bound. The mesh is named after the body, or is in a prim that is, beside
/// the body's exact shape.
fn bound_surface(text: &str, name: &str) -> Option<[Option<Vec<f64>>; 3]> {
    let own = text.find(&format!("def Mesh \"{name}\""));
    let beside = || text.find(&format!("def Xform \"{name}\"")).and_then(|at| Some(at + text[at..].find("def Mesh ")?));
    let at = own.or_else(beside).unwrap_or_else(|| panic!("no {name} mesh:\n{text}"));
    let mesh = &text[at..];
    let mesh = &mesh[..mesh[1..].find("def ").map_or(mesh.len(), |end| end + 1)];
    let path = mesh.split("rel material:binding = <").nth(1)?.split('>').next().unwrap();
    let material = format!("def Material \"{}\"", path.rsplit('/').next().unwrap());
    let body = text.split(&material).nth(1).unwrap_or_else(|| panic!("no {material}:\n{text}"));
    let body = body.split("def Material").next().unwrap();
    assert!(body.contains("info:id = \"UsdPreviewSurface\""), "{body}");
    Some(
        ["color3f inputs:diffuseColor = ", "float inputs:metallic = ", "float inputs:roughness = "]
            .map(|line| body.contains(line).then(|| value_after(body, 0, line))),
    )
}

/// A distribution export gives a body with no colour a material of the app's default body colour
/// (sRGB 176, 186, 198), not a metal and half rough, so a phone's viewer does not show it in a look
/// of its own (#33370). A body with a colour keeps it, and an interchange export adds no material.
/// The file's values are linear: ((c / 255 + 0.055) / 1.055)^2.4 is 0.43415, 0.49102 and 0.56471.
#[test]
fn a_distribution_export_gives_an_uncoloured_body_the_default_grey() {
    let dir = temp_dir("viewer-grey");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plain"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new", "body_name": "Red"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Red"], "color": "#ff0000"}));
    let mut export = |name: &str, purpose: Value| {
        let path = dir.join(name);
        let mut p = purpose;
        p["path"] = json!(path.to_string_lossy());
        run(&mut s, "file.export", p);
        std::fs::read_to_string(&path).unwrap()
    };
    let viewer = export("viewer.usda", json!({"purpose": "distribution"}));
    let [colour, metallic, roughness] = bound_surface(&viewer, "Plain").unwrap_or_else(|| panic!("no material on the plain box:\n{viewer}"));
    let colour = colour.unwrap();
    assert_eq!(colour.len(), 3, "{colour:?}");
    for (got, want) in colour.iter().zip([0.434_15, 0.491_02, 0.564_71]) {
        assert!((got - want).abs() < 1e-4, "{colour:?}");
    }
    assert_eq!((metallic, roughness), (Some(vec![0.0]), Some(vec![0.5])), "{viewer}");
    let red = bound_surface(&viewer, "Red").unwrap_or_else(|| panic!("no material on the red box:\n{viewer}"));
    assert_eq!(red[0], Some(vec![1.0, 0.0, 0.0]), "{viewer}");

    for (name, purpose) in [("plain.usda", json!({})), ("interchange.usda", json!({"purpose": "interchange"}))] {
        let cad = export(name, purpose);
        assert_eq!(bound_surface(&cad, "Plain"), None, "{name}:\n{cad}");
        assert_eq!(bound_surface(&cad, "Red").unwrap()[0], Some(vec![1.0, 0.0, 0.0]), "{name}:\n{cad}");
        assert_eq!(cad.matches("def Material").count(), 1, "{name}: the red one only:\n{cad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A distribution export of an assembly, or of chosen bodies, has Y up in each encoding and reads
/// back, turned to stand Z up, where the design places its bodies. An interchange export keeps Z
/// up, and so does one with physics, whose world is the design's.
#[test]
fn a_distribution_export_reads_back_in_place_and_physics_keeps_z_up() {
    let dir = temp_dir("viewer-back");
    let mut s = bracket();
    let up = |text: &str| text.split("upAxis = \"").nth(1).and_then(|t| t.chars().next());
    for file in ["y.usda", "y.usdc", "y.usdz"] {
        let path = dir.join(file).to_string_lossy().to_string();
        run(&mut s, "file.export", json!({"path": path, "purpose": "distribution"}));
        let mut back = Session::default();
        let r = run(&mut back, "file.insert_mesh", json!({"path": path}));
        assert!(r["stand_up"].as_u64().is_some(), "{file}: the stage says Y is up: {r}");
        assert_eq!(shown_boxes(&back), bracket_boxes(), "{file}");
    }
    let path = dir.join("chosen.usda").to_string_lossy().to_string();
    run(&mut s, "file.export", json!({"path": path, "purpose": "distribution", "bodies": ["Loose"]}));
    assert_eq!(up(&std::fs::read_to_string(&path).unwrap()), Some('Y'));
    let mut back = Session::default();
    run(&mut back, "file.insert_mesh", json!({"path": path}));
    assert_eq!(shown_boxes(&back), vec![mm([-30.0, 0.0, 0.0, -20.0, 10.0, 10.0])]);

    let first = s.doc.occurrences.iter().find(|o| o.name.starts_with("Bracket")).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": first, "grounded": true}));
    for (name, options) in [("z.usda", json!({})), ("physics.usda", json!({"purpose": "distribution", "physics": true}))] {
        let path = dir.join(name);
        let mut p = options;
        p["path"] = json!(path.to_string_lossy());
        run(&mut s, "file.export", p);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(up(&text), Some('Z'), "{name}:\n{text}");
        assert_eq!(text.contains("def PhysicsFixedJoint"), name == "physics.usda", "{name}:\n{text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn openusd_exports_pass_openusd_validators() {
    let dir = temp_dir("validate");
    let mut s = pictured(&dir);
    let b = s.doc.occurrence_of(s.doc.find_component("B").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": b, "grounded": true}));
    run(&mut s, "browser.visibility", json!({"items": ["Loose"], "visible": false}));
    let mut files = Vec::new();
    for (name, options) in [
        ("interchange.usda", json!({})),
        ("interchange.usdc", json!({})),
        ("distribution.usdz", json!({"purpose": "distribution"})),
        ("physics.usda", json!({"physics": true})),
    ] {
        let path = dir.join(name);
        let mut p = options;
        p["path"] = json!(path.to_string_lossy());
        run(&mut s, "file.export", p);
        files.push(path);
    }
    // `SOLIDCRAFT_USD_PYTHON` names a Python that has the bindings: then nothing may skip.
    let required = std::env::var("SOLIDCRAFT_USD_PYTHON").ok();
    let python = required.clone().unwrap_or_else(|| "python3".into());
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/usd-validate.py");
    let out = std::process::Command::new(&python).arg(&script).args(["--ignore", "MissingShaderIdInRegistry"]).args(&files).output();
    match out {
        // Exit 3 is the script's "no bindings, nothing checked"; any other failure, a signal
        // included (no exit code), or a file that does not open (2) fails.
        Ok(out) if required.is_none() && out.status.code() == Some(3) => {
            eprintln!("skipped: {python} has no OpenUSD bindings: {}", String::from_utf8_lossy(&out.stderr));
        }
        Ok(out) => assert!(out.status.success(), "{}: {}{}", out.status, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)),
        Err(e) => {
            assert!(required.is_none(), "{python} does not run: {e}");
            eprintln!("skipped: {python} does not run: {e}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
