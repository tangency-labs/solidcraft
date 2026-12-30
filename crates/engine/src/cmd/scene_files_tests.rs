use std::path::PathBuf;

use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;
use solidcraft_scene_files::{Material, Mesh, Node, Scene, ShapeKey, fbx};

use super::*;

/// A folder of a test's own, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("solidcraft-scene-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn file(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A 10 mm cube 50 to the side whose top a shape key raises by 5, half of its 10.
fn cube() -> Scene {
    let points = (0..8u8).map(|i| [0, 1, 2].map(|axis| f64::from(i >> axis & 1) * 10.0)).collect();
    let mesh = Mesh {
        name: "Cube".into(),
        points,
        starts: (0..=6).map(|i| i * 4).collect(),
        corners: [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]].into_iter().flatten().collect(),
        keys: vec![ShapeKey { name: "Tall".into(), offsets: (4..8).map(|p| (p, [0.0, 0.0, 10.0])).collect(), weight: 0.5 }],
        ..Default::default()
    };
    let place = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [50.0, 0.0, 0.0, 1.0]];
    Scene {
        name: "Cube".into(),
        nodes: vec![Node { local: place, mesh: Some(0), slots: vec![Some(0)], ..Node::new("Block") }],
        meshes: vec![mesh],
        materials: vec![Material::new("Paint")],
        ..Default::default()
    }
}

/// The design's bodies: how many, their volume and the box round them.
fn measured(s: &mut Session) -> (usize, f64, [f64; 6]) {
    let world = s.world_state().unwrap();
    let mut size = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
    let mut volume = 0.0;
    for body in &world.bodies {
        let mesh = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
        volume += mesh.measure().volume;
        for p in &mesh.positions {
            for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                size[k] = size[k].min(v);
                size[k + 3] = size[k + 3].max(v);
            }
        }
    }
    (world.bodies.len(), volume, size)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * b.abs().max(1.0)
}

fn opened(path: &str) -> Session {
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    s
}

/// The way to a printer: an FBX file opens as mesh bodies, which are written as STL and 3MF.
#[test]
fn an_fbx_file_opens_and_is_written_for_printing() {
    let dir = Folder::new("print");
    let source = dir.file("cube.fbx");
    std::fs::write(&source, fbx::write(&cube(), &fbx::Options::default()).unwrap().0).unwrap();
    let mut s = opened(&source);
    let (bodies, volume, size) = measured(&mut s);
    assert_eq!(bodies, 1);
    assert!(close(volume, 1500.0), "{volume}");
    assert!(size.iter().zip([50.0, 0.0, 0.0, 60.0, 10.0, 15.0]).all(|(a, b)| close(*a, b)), "{size:?}");
    for print in ["stl", "3mf"] {
        let printed = dir.file(&format!("cube.{print}"));
        s.execute("file.export", &json!({"path": printed})).unwrap();
        let (_, volume, _) = measured(&mut opened(&printed));
        assert!(close(volume, 1500.0), "{print}: {volume}");
    }
    // Inserted in a design, it is a component of its own.
    let mut design = Session::default();
    design.execute("solid.box", &json!({"width": 5, "length": 5, "height": 5})).unwrap();
    design.execute("file.insert_mesh", &json!({"path": source})).unwrap();
    assert_eq!(measured(&mut design).0, 2);
}

/// A design leaves as an FBX file at its size and place, whatever program the file is for.
#[test]
fn a_design_is_written_as_fbx() {
    let dir = Folder::new("export");
    let mut s = Session::default();
    s.execute("solid.box", &json!({"width": 20, "length": 10, "height": 5, "name": "Plate"})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [40, 0, 0], "radius": 5, "height": 30, "operation": "new", "name": "Pin"})).unwrap();
    let (bodies, volume, size) = measured(&mut s);
    for mut params in
        [json!({}), json!({"fbx_preset": "blender"}), json!({"fbx_preset": "unity"}), json!({"fbx_preset": "unity", "fbx_custom": true})]
    {
        let path = dir.file("d.fbx");
        params["path"] = json!(path);
        let reply = s.execute("file.export", &params).unwrap();
        assert_eq!(reply["bytes"].as_u64().unwrap(), std::fs::metadata(&path).unwrap().len());
        let back = measured(&mut opened(&path));
        assert_eq!(back.0, bodies, "{params}");
        assert!(close(back.1, volume), "{params}: {} is not {volume}", back.1);
        assert!(back.2.iter().zip(size).all(|(a, b)| close(*a, b)), "{params}: {:?} is not {size:?}", back.2);
    }
}

/// A custom FBX holds what the design shows beside its bodies, and says what it can't hold.
#[test]
fn a_custom_fbx_has_the_folders_hidden_bodies_sketches_and_pictures() {
    let dir = Folder::new("custom");
    let mut s = Session::default();
    s.execute("solid.box", &json!({"width": 20, "length": 10, "height": 5, "name": "Plate"})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [40, 0, 0], "radius": 5, "height": 30, "operation": "new", "name": "Pin"})).unwrap();
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let [plate, pin] = names.as_slice() else { panic!("{names:?}") };
    s.execute("browser.group", &json!({"folder": "bodies", "name": "Fasteners", "items": [pin]})).unwrap();
    s.execute("browser.visibility", &json!({"visible": false, "items": [pin]})).unwrap();
    let image = dir.file("dot.png");
    std::fs::write(&image, crate::drawing_pictures::tests::png(4, 2)).unwrap();
    s.execute("canvas.decal", &json!({"path": image, "face": [5, 10, 5], "width": 4, "name": "Label"})).unwrap();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Path"})).unwrap();
    s.execute("sketch.line", &json!({"points": [[0, 50], [30, 50]]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();

    let path = dir.file("d.fbx");
    let export = |s: &mut Session, extra: Value| {
        let mut params = extra;
        params["path"] = json!(path);
        s.execute("file.export", &params)
    };
    for program in ["blender", "unity"] {
        let plain = export(&mut s, json!({"fbx_preset": program})).unwrap();
        assert!(plain.get("warnings").is_none(), "{plain}");
        let read = |path: &str| fbx::read(&std::fs::read(path).unwrap()).unwrap();
        let shapes = |scene: &Scene| scene.nodes.iter().filter(|n| n.mesh.is_some()).map(|n| (n.name.clone(), n.visible)).collect::<Vec<_>>();
        assert_eq!(shapes(&read(&path)), [(plate.clone(), true), (pin.clone(), true)]);

        let reply = export(&mut s, json!({"fbx_preset": program, "fbx_custom": true})).unwrap();
        let scene = read(&path);
        let sheets = shapes(&scene);
        for wanted in [(plate.as_str(), true), (pin, false), ("Path", true), ("Label", true)] {
            assert!(sheets.iter().any(|(name, shown)| (name.as_str(), *shown) == wanted), "{program}: {wanted:?} is not in {sheets:?}");
        }
        assert_eq!(sheets.len(), 4);
        let parent = scene.nodes.iter().find(|n| n.name == *pin).and_then(|n| n.parent).unwrap();
        assert_eq!(scene.nodes[parent].name, "Fasteners");
        let label = scene.nodes.iter().find(|n| n.name == "Label").and_then(|n| n.mesh).unwrap();
        assert_eq!(scene.meshes[label].uvs.len(), 1);
        assert_eq!(scene.textures.len(), 1, "the picture is in the file");
        let warnings = reply["warnings"].to_string();
        assert!(warnings.contains("Path") && warnings.contains("tubes"), "{warnings}");
        // Chosen bodies come alone, by a list of names or one name.
        for bodies in [json!([plate]), json!(plate)] {
            export(&mut s, json!({"fbx_preset": program, "fbx_custom": true, "bodies": bodies})).unwrap();
            assert_eq!(shapes(&read(&path)).len(), 1);
        }
    }
    for (bad, said) in [
        (json!({"fbx_custom": true}), "fbx_preset"),
        (json!({"fbx_preset": "maya"}), "blender or unity"),
        (json!({"fbx_preset": "unity", "fbx_custom": "yes"}), "true or false"),
    ] {
        let error = export(&mut s, bad).unwrap_err().to_string();
        assert!(error.contains(said), "{error}");
    }
}

/// The threads that are only drawn are named, but not the ones on bodies that are not written.
#[test]
fn a_custom_fbx_names_the_threads_it_writes_smooth() {
    let dir = Folder::new("threads");
    let mut s = Session::default();
    s.execute("solid.box", &json!({"width": 20, "length": 10, "height": 5, "name": "Plate"})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [40, 0, 0], "radius": 5, "height": 30, "operation": "new", "name": "Pin"})).unwrap();
    s.execute("solid.thread", &json!({"face": [45, 0, 15], "size": "M10", "name": "Pin thread"})).unwrap();
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let [plate, pin] = names.as_slice() else { panic!("{names:?}") };
    for (bodies, named) in [(json!(null), true), (json!([pin]), true), (json!([plate]), false)] {
        let params = json!({"path": dir.file("d.fbx"), "fbx_preset": "blender", "fbx_custom": true, "bodies": bodies});
        let reply = s.execute("file.export", &params).unwrap();
        assert_eq!(reply["warnings"].to_string().contains("smooth faces (Pin thread)"), named, "{bodies}: {reply}");
    }
}
