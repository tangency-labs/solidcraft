use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_doc::FeatureKind;
use solidcraft_scene_files::{Channel, ColorLayer, Map, ShapeKey, Texture};

use super::*;

/// A 10 × 20 × 30 box from the origin, its last corner raised by a shape key, placed 100 to the
/// side at twice its size, with a red and a grey material and an image.
fn scene() -> Scene {
    let points = (0..8u8).map(|i| [0, 1, 2].map(|axis| f64::from(i >> axis & 1) * 10.0 * f64::from(axis + 1))).collect();
    let corners: Vec<u32> = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]].into_iter().flatten().collect();
    let mesh = Mesh {
        name: "Box".into(),
        points,
        starts: (0..=6).map(|i| i * 4).collect(),
        corners,
        face_slots: vec![0, 0, 0, 0, 0, 1],
        keys: vec![ShapeKey {
            name: "Raise".into(),
            offsets: vec![(4, [0.0, 0.0, 10.0]), (5, [0.0, 0.0, 10.0]), (6, [0.0, 0.0, 10.0]), (7, [0.0, 0.0, 10.0])],
            weight: 0.0,
        }],
        ..Default::default()
    };
    let mut red = Material { color: [1.0, 0.0, 0.0], ..Material::new("Red") };
    red.maps.insert(Channel::Color, Map::new(0));
    let node = Node {
        local: [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [100.0, 0.0, 0.0, 1.0]],
        mesh: Some(0),
        slots: vec![Some(0), Some(1)],
        ..Node::new("Crate")
    };
    Scene {
        name: "Store".into(),
        nodes: vec![node.clone(), Node { name: "Spare".into(), visible: false, ..node }],
        meshes: vec![mesh],
        materials: vec![red, Material::new("Grey")],
        textures: vec![Texture { name: "Dots".into(), file: "dots.png".into(), bytes: Arc::from([0x89, b'P', b'N', b'G']) }],
        ..Default::default()
    }
}

/// The bodies' boxes together, where the import's components place them.
fn reach(import: &mut GltfImport) -> ([f64; 3], [f64; 3]) {
    import.flatten();
    let FeatureKind::MeshImport { meshes, .. } = &import.feature.kind else { panic!("a mesh import") };
    let (mut low, mut high) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in meshes.iter().flat_map(|m| m.positions.as_chunks::<3>().0) {
        for k in 0..3 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    (low, high)
}

fn near(a: [f64; 3], b: [f64; 3]) {
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() < 1e-3, "{a:?} is not {b:?}");
    }
}

fn nothing(name: &str) -> std::result::Result<Vec<u8>, String> {
    Err(name.into())
}

/// What a design takes of the box in an FBX file: it is where it was, in the look most of it has.
#[test]
fn an_fbx_file_brings_the_box_in_where_it_is() {
    let mut scene = scene();
    scene.materials[1].emission = [0.0, 1.0, 0.0];
    scene.meshes[0].colors = vec![ColorLayer { name: "Paint".into(), colors: vec![[1.0; 4]; 24] }];
    let (bytes, notes) = write_fbx(&scene, &FbxOptions::default()).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert!(crate::is_mesh_path("store.fbx"), "it opens as a mesh");
    let mut read = crate::formats::read_mesh(&bytes, "store.fbx", &crate::formats::ReadOptions::default(), &mut nothing).unwrap();
    assert_eq!(read.y_up, Some(false));
    // One closed body, red as most of it is, though its top is grey.
    let looks: Vec<_> = read.import.looks.iter().flatten().map(|l| l.name.clone()).collect();
    assert_eq!(looks, ["Red"]);
    let (low, high) = reach(&mut read.import);
    near(low, [100.0, 0.0, 0.0]);
    near(high, [120.0, 40.0, 60.0]);
    let said = read.import.feature.warnings.join("\n");
    assert!(said.contains("1 mesh with several materials is kept whole"), "{said}");
    for left in ["1 hidden object was left out", "1 image was", "shape keys", "painted on the points", "the glow of Grey was"] {
        assert!(said.contains(left), "{left}: {said}");
    }
}

/// An FBX file that names an image outside its own folder, by both ways there are.
#[test]
fn a_file_gets_no_image_from_outside_its_folder() {
    let mut scene = scene();
    scene.textures[0].bytes = Vec::new().into();
    for path in ["../../private.png", "/home/me/priv.png", "C:\\Users\\priv.png"] {
        scene.textures[0].file = "x".repeat(path.len() - 4) + ".png";
        let mut bytes = write_fbx(&scene, &FbxOptions::default()).unwrap().0;
        let from = scene.textures[0].file.clone().into_bytes();
        for at in 0..bytes.len() - from.len() {
            if bytes[at..].starts_with(&from) {
                bytes[at..at + from.len()].copy_from_slice(path.as_bytes());
            }
        }
        let mut asked = Vec::new();
        let read = read_fbx(&bytes, "store.fbx", &mut |name| {
            asked.push(name.to_string());
            Ok(vec![1])
        });
        // Only its name beside the file is looked for.
        assert_eq!(asked, [path.rsplit(['/', '\\']).next().unwrap()]);
        assert_eq!(&*read.unwrap().textures[0].bytes, [1]);
    }
}

/// Parts that are open anyway, or closed on their own, are a body for each material.
#[test]
fn a_mesh_is_cut_up_by_material_when_that_opens_nothing() {
    let looks = |scene: Scene| import(scene, "store.fbx").unwrap().looks.into_iter().flatten().map(|l| l.name).collect::<Vec<_>>();
    // Without its base the box is open.
    let mut open = scene();
    let mesh = &mut open.meshes[0];
    mesh.corners.drain(16..20);
    mesh.face_slots.remove(4);
    mesh.starts = (0..=5).map(|i| i * 4).collect();
    assert_eq!(looks(open), ["Red", "Grey"]);
    // Two boxes in one mesh.
    let mut two = scene();
    let mesh = &mut two.meshes[0];
    let more: Vec<[f64; 3]> = mesh.points.iter().map(|p| [p[0] + 50.0, p[1], p[2]]).collect();
    mesh.points.extend(more);
    mesh.corners.extend(mesh.corners.clone().iter().map(|c| c + 8));
    mesh.starts = (0..=12).map(|i| i * 4).collect();
    mesh.face_slots = [[0; 6], [1; 6]].concat();
    assert_eq!(looks(two), ["Red", "Grey"]);
}

#[test]
fn a_shape_key_is_built_at_its_weight() {
    let mut raised = scene();
    raised.meshes[0].keys[0].weight = 0.5;
    let (_, high) = reach(&mut import(raised, "store.fbx").unwrap());
    // Half of 10 up, twice as large.
    near(high, [120.0, 40.0, 70.0]);
    let mut hidden = scene();
    hidden.nodes.iter_mut().for_each(|n| n.visible = false);
    assert!(import(hidden, "store.fbx").err().unwrap().to_string().contains("2 hidden objects"));
}

/// Two triangles that meet along an edge in another material, and one that is a line.
#[test]
fn a_body_is_written_with_its_points_shared_and_its_faces_materials() {
    let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let mesh = solidcraft_geom::Mesh {
        positions: vec![at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 1.0)],
        normals: vec![Vec3::new(0.0, 0.0, 1.0); 6],
        triangles: vec![[0, 1, 2], [3, 4, 5], [1, 3, 4]],
        tri_face: vec![0, 1, 1],
        ..Default::default()
    };
    let body = GlbBody { name: "Sheet".into(), mesh, material: 4, faces: BTreeMap::from([(1, 2)]), parent: None };
    let (mesh, slots) = welded(&body).unwrap();
    assert_eq!((mesh.points.len(), mesh.face_count(), mesh.normals.len()), (4, 2, 6));
    assert_eq!((slots, mesh.face_slots.clone()), (vec![4, 2], vec![0, 1]));
}
