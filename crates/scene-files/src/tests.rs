//! The scene the tests write and read again, and the comparison of what comes back.

use std::sync::Arc;

use cad_geom::affine;
use cad_geom::trs::Trs;

use crate::*;

/// What starts as a PNG file does; no test looks further.
pub(crate) const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0, 0x3a, 0x7e, 0x9b, 0x55, 0, 0,
    0, 10, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63, 0x60, 0, 0, 0, 2, 0, 1, 0x48, 0xaf, 0xa4, 0x71, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42,
    0x60, 0x82,
];

/// A 200 × 400 × 600 box with all a mesh can hold, a turned and stretched child with a pyramid on
/// five sides, and a second, hidden pyramid under an empty object.
pub(crate) fn sample() -> Scene {
    let points = (0..8u8).map(|i| [0, 1, 2].map(|axis| if i >> axis & 1 == 1 { 100.0 } else { -100.0 } * f64::from(axis + 1))).collect();
    let corners: Vec<u32> = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]].into_iter().flatten().collect();
    let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].repeat(6);
    let mut cube = Mesh {
        name: "Box".into(),
        points,
        starts: (0..=6).map(|i| i * 4).collect(),
        corners,
        smooth: vec![false; 6],
        uvs: vec![
            UvLayer { name: "UVMap".into(), coords: square.clone() },
            UvLayer { name: "Lightmap".into(), coords: square.iter().map(|[u, v]| [u * 0.5, v * 0.25]).collect() },
        ],
        colors: vec![ColorLayer { name: "Paint".into(), colors: (0..24).map(|i| [1.0, f64::from(i % 2), 0.0, 1.0]).collect() }],
        face_slots: vec![0, 1, 0, 1, 0, 1],
        ..Default::default()
    };
    cube.keys = vec![
        ShapeKey { name: "Smile".into(), offsets: vec![(7, [50.0, 0.0, 100.0])], weight: 0.25 },
        ShapeKey { name: "Blink".into(), offsets: vec![(0, [0.0, -75.0, 0.0]), (7, [12.5, 0.0, 25.0])], weight: 0.0 },
    ];
    let mut pyramid = Mesh { name: "Pyramid".into(), starts: vec![0, 5], corners: vec![4, 3, 2, 1, 0], ..Default::default() };
    pyramid.points = vec![[100.0, 0.0, 0.0], [30.0, 95.0, 0.0], [-80.0, 60.0, 0.0], [-80.0, -60.0, 0.0], [30.0, -95.0, 0.0], [0.0, 0.0, 100.0]];
    for side in 0..5 {
        pyramid.corners.extend([side, (side + 1) % 5, 5]);
        pyramid.starts.push(pyramid.corners.len() as u32);
    }
    pyramid.smooth = vec![false, true, true, true, true, true];
    let mut red = Material::new("Red");
    red.color = [1.0; 3];
    red.roughness = 0.4;
    red.maps.insert(Channel::Color, Map { offset: [0.25, 0.5], scale: [2.0, 4.0], uv: Some("UVMap".into()), ..Map::new(0) });
    red.maps.insert(Channel::Normal, Map { strength: 0.5, turn: 0.75, uv: Some("Lightmap".into()), ..Map::new(1) });
    let steel = Material { color: [0.5, 0.25, 0.125], metallic: 1.0, roughness: 0.25, ..Material::new("Steel") };
    let glow = Material { color: [0.125, 0.25, 0.75], opacity: 0.5, emission: [0.0, 2.0, 1.0], ..Material::new("Glow") };
    let image = |name: &str, extra: u8| Texture {
        name: name.into(),
        file: format!("{name}.png"),
        bytes: Arc::from(PNG.iter().copied().chain([extra]).collect::<Vec<_>>()),
    };
    let place = |translation, rotation, scale| Trs { translation, rotation, scale }.matrix().unwrap();
    let layer = |name: &str| Layer { name: name.into(), parent: None, visible: true };
    let node = |name: &str| Node::new(name);
    Scene {
        name: "Sample".into(),
        nodes: vec![
            Node {
                local: place([1000.0, 2000.0, 3000.0], [0.5, 0.5, 0.5, 0.5], [1.0, 1.0, 1.5]),
                mesh: Some(0),
                slots: vec![Some(0), Some(1)],
                layers: vec![0],
                ..node("Cube")
            },
            Node {
                parent: Some(0),
                local: place([0.0, 0.0, 400.0], [0.8, 0.0, 0.6, 0.0], [1.0; 3]),
                mesh: Some(1),
                slots: vec![Some(2)],
                layers: vec![1],
                ..node("Top")
            },
            Node { local: affine::translation_of([-5000.0, 0.0, 0.0]), layers: vec![1], ..node("Holder") },
            Node { parent: Some(2), mesh: Some(1), slots: vec![Some(2)], layers: vec![1], visible: false, ..node("Spare") },
        ],
        meshes: vec![cube, pyramid],
        materials: vec![red, steel, glow],
        textures: vec![image("Checker", 1), image("Bumps", 2)],
        layers: vec![layer("Body"), layer("Detail")],
        notes: Vec::new(),
    }
}

fn near(a: &[f64], b: &[f64], tolerance: f64, what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() <= tolerance, "{what}: {a:?} is not {b:?}");
    }
}

/// Asserts that `got` shows what `want` does: the same objects at the same places in the world,
/// with the same surfaces. With `root`, one object above the others was added.
pub(crate) fn same(got: &Scene, want: &Scene, root: bool) {
    got.check().unwrap();
    assert_eq!(got.nodes.len(), want.nodes.len() + usize::from(root));
    let (worlds, wanted) = (got.worlds(), want.worlds());
    for (i, n) in want.nodes.iter().enumerate() {
        // By name: a format may keep another order.
        let at = got.nodes.iter().position(|g| g.name == n.name).unwrap_or_else(|| panic!("no object {}", n.name));
        let g = &got.nodes[at];
        assert_eq!(
            g.parent.map(|p| got.nodes[p].name.as_str()).filter(|p| want.nodes.iter().any(|n| n.name == *p)),
            n.parent.map(|p| want.nodes[p].name.as_str())
        );
        if n.mesh.is_some() {
            assert_eq!(got.shown()[at], want.shown()[i], "{}", n.name);
        }
        let layers = |s: &Scene, n: &Node| n.layers.iter().map(|&l| s.layers[l].name.clone()).collect::<Vec<_>>();
        assert_eq!(layers(got, g), layers(want, n), "{}", n.name);
        let slots = |s: &Scene, n: &Node| n.slots.iter().map(|m| m.map(|m| s.materials[m].name.clone())).collect::<Vec<_>>();
        assert_eq!(slots(got, g), slots(want, n), "{}", n.name);
        let (Some(a), Some(b)) = (g.mesh, n.mesh) else {
            assert_eq!(g.mesh.is_some(), n.mesh.is_some(), "{}", n.name);
            near(&worlds[at][3], &wanted[i][3], 0.01, &n.name);
            continue;
        };
        let (a, b) = (&got.meshes[a], &want.meshes[b]);
        assert_eq!((&a.starts, &a.corners, &a.face_slots, &a.smooth), (&b.starts, &b.corners, &b.face_slots, &b.smooth), "{}", n.name);
        let seen = |m: &Mesh, w: &affine::Matrix, points: Vec<[f64; 3]>| -> Vec<f64> {
            assert_eq!(points.len(), m.points.len());
            points.into_iter().flat_map(|p| affine::apply_point(w, p)).collect()
        };
        near(&seen(a, &worlds[at], a.points.clone()), &seen(b, &wanted[i], b.points.clone()), 0.01, &n.name);
        assert_eq!(a.keys.len(), b.keys.len());
        for (k, l) in a.keys.iter().zip(&b.keys) {
            assert_eq!((&k.name, k.weight), (&l.name, l.weight));
            let full = |m: &Mesh, key: &ShapeKey| m.posed(|k| f64::from(u8::from(k.name == key.name)));
            near(&seen(a, &worlds[at], full(a, k)), &seen(b, &wanted[i], full(b, l)), 0.01, &k.name);
        }
        for (k, l) in a.uvs.iter().zip(&b.uvs) {
            assert_eq!(k.name, l.name);
            near(k.coords.as_flattened(), l.coords.as_flattened(), 1e-6, &k.name);
        }
        for (k, l) in a.colors.iter().zip(&b.colors) {
            near(k.colors.as_flattened(), l.colors.as_flattened(), 1e-6, &k.name);
        }
        assert_eq!((a.uvs.len(), a.colors.len()), (b.uvs.len(), b.colors.len()));
    }
    for (a, b) in got.materials.iter().zip(&want.materials) {
        assert_eq!(a.name, b.name);
        near(&a.color, &b.color, 1e-6, &a.name);
        near(&a.emission, &b.emission, 1e-6, &a.name);
        near(&[a.metallic, a.roughness, a.opacity], &[b.metallic, b.roughness, b.opacity], 1e-6, &a.name);
        assert_eq!(a.maps.keys().collect::<Vec<_>>(), b.maps.keys().collect::<Vec<_>>(), "{}", a.name);
        for (s, t) in a.maps.values().zip(b.maps.values()) {
            near(
                &[s.offset[0], s.offset[1], s.scale[0], s.scale[1], s.turn, s.strength],
                &[t.offset[0], t.offset[1], t.scale[0], t.scale[1], t.turn, t.strength],
                1e-6,
                &a.name,
            );
            assert_eq!(s.uv, t.uv, "{}", a.name);
            assert_eq!(got.textures[s.texture].bytes, want.textures[t.texture].bytes, "{}", a.name);
        }
    }
    assert_eq!(got.materials.len(), want.materials.len());
}

/// Cuts a file short and changes its bytes in many places: every reader must say no or read
/// something whole, and never panic.
pub(crate) fn hostile(bytes: &[u8], read: impl Fn(&[u8]) -> Result<Scene>) {
    let step = (bytes.len() / 400).max(1);
    for at in (0..bytes.len()).step_by(step) {
        for scene in [
            read(&bytes[..at]),
            read(&{
                let mut b = bytes.to_vec();
                b[at] ^= 0xff;
                b
            }),
            read(&{
                let mut b = bytes.to_vec();
                b[at] = 0x7f;
                b
            }),
        ]
        .into_iter()
        .flatten()
        {
            scene.check().unwrap();
        }
    }
    assert!(read(&[]).is_err());
}

#[test]
fn a_skewed_object_keeps_its_shape_at_the_top() {
    let mut scene = sample();
    // A turned child of a stretched parent is skewed: no position, turn and scale give it.
    scene.nodes[0].local = Trs { scale: [1.0, 3.0, 1.0], ..Trs::IDENTITY }.matrix().unwrap();
    scene.nodes[1].local = Trs { rotation: [0.9, 0.0, 0.0, 0.4], scale: [1.0, 2.0, 1.0], ..Trs::IDENTITY }.matrix().unwrap();
    scene.nodes[1].local = affine::concat(&scene.nodes[1].local, &scene.nodes[0].local);
    let world = scene.worlds()[1];
    let (flat, notes) = scene.clone().without_shear("FBX").unwrap();
    assert!(notes.len() == 1 && notes[0].starts_with("\"Top\" is skewed, which FBX"), "{notes:?}");
    assert_eq!(flat.nodes[1].parent, None);
    let shape = &flat.meshes[flat.nodes[1].mesh.unwrap()];
    for (p, q) in shape.points.iter().zip(&scene.meshes[1].points) {
        near(p, &affine::apply_point(&world, *q), 1e-9, "skewed");
    }
    // The other object that shows the pyramid still shows it as it was.
    assert_eq!(flat.nodes[3].mesh, Some(1));
}

#[test]
fn a_scene_that_is_not_whole_is_refused() {
    type Break = fn(&mut Scene);
    let breaks: [(&str, Break); 9] = [
        ("a corner at no point", |s| s.meshes[0].corners[3] = 8),
        ("a point that is no number", |s| s.meshes[0].points[0][1] = f64::NAN),
        ("a face of two corners", |s| s.meshes[0].starts[1] = 2),
        ("a short layer", |s| s.meshes[0].uvs[0].coords.truncate(5)),
        ("a key at no point", |s| s.meshes[0].keys[0].offsets[0].0 = 8),
        ("a parent after its child", |s| s.nodes[0].parent = Some(1)),
        ("a mesh that is not there", |s| s.nodes[0].mesh = Some(2)),
        ("a texture that is not there", |s| s.textures.clear()),
        ("a placement that is no number", |s| s.nodes[2].local[3][0] = f64::INFINITY),
    ];
    for (what, spoil) in breaks {
        let mut scene = sample();
        spoil(&mut scene);
        assert!(scene.check().is_err(), "{what}");
        assert!(fbx::write(&scene, &fbx::Options::default()).is_err(), "{what}");
    }
    sample().check().unwrap();
}

/// A shape key's normals go with it, and a scene too large for its numbers is refused.
#[test]
fn a_posed_mesh_is_shaded_as_it_is_shaped() {
    let mut mesh = sample().meshes.swap_remove(0);
    mesh.normals = mesh.shown_normals();
    let before = mesh.clone();
    mesh.keys[0].weight = 0.0;
    let mut still = mesh.clone();
    still.pose();
    assert!(still.keys.is_empty() && still.normals == before.normals);
    mesh.keys[0].weight = 1.0;
    mesh.pose();
    // Two of its faces lean; the point stays in the plane of the third at it.
    let turned = mesh.normals.iter().zip(&before.normals).filter(|(now, then)| now != then).count();
    assert_eq!(turned, 8);
    let bare = Mesh { normals: Vec::new(), ..mesh.clone() };
    near(mesh.normals.as_flattened(), bare.shown_normals().as_flattened(), 1e-12, "as its flat faces are");
    let mut scene = sample();
    scene.meshes[0].points[0] = [1e308, 0.0, 0.0];
    let grow = cad_geom::trs::scale_matrix([2.0; 3]);
    assert!(scene.in_frame(&grow).is_err());
}

#[test]
fn empty_objects_go_and_the_ones_above_a_mesh_stay() {
    let mut scene = sample();
    scene.nodes.push(Node { parent: Some(2), ..Node::new("Bone") });
    let kept = scene.without_empty_nodes();
    assert_eq!(kept.nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["Cube", "Top", "Holder", "Spare"]);
}

#[test]
fn a_name_is_made_safe_for_files_and_its_own() {
    use crate::scene::{Names, file_name};
    for (name, want) in [("a/b:c", "a_b_c"), ("  ..", "X"), ("CON.png", "X"), ("com1", "X"), ("ねこ.png", "ねこ.png"), ("../../x", "_.._x")] {
        assert_eq!(file_name(name, "X"), want);
    }
    let mut names = Names::default();
    assert_eq!([names.unique("A", "x"), names.unique("a", "x"), names.unique("", "x"), names.unique(" ", "x")], ["A", "a.001", "x", "x.001"]);
    // An image keeps its extension, whatever is cut or added, and the number stays before it.
    let long = format!("{}.jpeg", "木".repeat(100));
    let images = [names.image("a.png"), names.image("A.PNG"), names.image("a.jpg"), names.image("b"), names.image(&long)];
    assert_eq!(images[..4], ["a.png", "A.001.PNG", "a.jpg", "b.png"]);
    assert_eq!(images[4], format!("{}.jpeg", "木".repeat(66)));
}

/// A file can hold very many objects of one name; each is given its number at once.
#[test]
fn many_of_one_name_are_numbered_in_order() {
    use crate::scene::Names;
    let mut names = Names::up_to(8);
    names.unique("Bolt.002", "x");
    let mut last = String::new();
    for _ in 0..100_000 {
        last = names.unique("Bolt", "x");
    }
    assert_eq!(last, "B.100000");
    assert_eq!([names.unique("Nut", "x"), names.unique("Nut", "x")], ["Nut", "Nut.001"]);
}

#[test]
fn room_is_taken_before_a_mesh_is_copied() {
    use crate::scene::{KEY_COST, LAYER_COST, Room};
    // The box has 8 points, 24 corners in two UV layers and one of colours, and keys at 1 and 2 points.
    let mut meshes = sample().meshes[..1].to_vec();
    let one = Room { points: 8, corners: 24, layer_corners: 72 + 3 * LAYER_COST, key_points: 3 + 2 * KEY_COST };
    let less = |change: fn(&mut Room)| {
        let mut room = Room { ..one };
        change(&mut room);
        room
    };
    for mut room in [less(|r| r.points -= 1), less(|r| r.corners -= 1), less(|r| r.layer_corners -= 1), less(|r| r.key_points -= 1)] {
        assert!(matches!(room.copy(&mut meshes, 0, |_| panic!("not made")), Err(Error::Limit(_))));
        assert_eq!(meshes.len(), 1);
    }
    let mut room = Room { ..one };
    assert_eq!(room.copy(&mut meshes, 0, |m| m.name = "Copy".into()).unwrap(), 1);
    assert_eq!((room, meshes[1].name.as_str()), (Room { points: 0, corners: 0, layer_corners: 0, key_points: 0 }, "Copy"));
}

/// Objects that are hidden in each way there is, and which of them are seen: a hidden one hides what
/// is below it, one that is not drawn and one in a hidden layer do not.
pub(crate) fn hiding() -> (Scene, Vec<(&'static str, bool)>) {
    let mesh = sample().meshes.pop().unwrap();
    let node = |name: &str, parent| Node { parent, mesh: Some(0), layers: vec![0], ..Node::new(name) };
    let nodes = vec![
        Node { visible: false, ..node("Off", None) },
        node("BelowOff", Some(0)),
        Node { drawn: false, ..node("Undrawn", None) },
        node("BelowUndrawn", Some(2)),
        Node { drawn: false, ..node("AlsoUndrawn", Some(3)) },
        Node { layers: vec![1], ..node("Filed", None) },
        node("BelowFiled", Some(5)),
        node("Plain", None),
    ];
    let layers = [("Seen", true), ("Unseen", false)].map(|(name, visible)| Layer { name: name.into(), parent: None, visible });
    let scene = Scene { name: "Hiding".into(), nodes, meshes: vec![mesh], layers: layers.into(), ..Default::default() };
    let seen = ["BelowUndrawn", "BelowFiled", "Plain"];
    let expected = scene.nodes.iter().map(|n| n.name.as_str());
    let all = ["Off", "BelowOff", "Undrawn", "BelowUndrawn", "AlsoUndrawn", "Filed", "BelowFiled", "Plain"];
    assert!(expected.eq(all));
    (scene, all.map(|name| (name, seen.contains(&name))).into())
}

#[test]
fn what_is_hidden_alone_does_not_hide_what_is_below_it() {
    let (scene, seen) = hiding();
    let shown = |scene: &Scene| -> Vec<(String, bool)> {
        let of = |name: &str| scene.nodes.iter().position(|n| n.name == name).unwrap();
        seen.iter().map(|(name, _)| (name.to_string(), scene.shown()[of(name)])).collect()
    };
    let wanted = shown(&scene);
    assert!(wanted.iter().map(|(name, seen)| (name.as_str(), *seen)).eq(seen.iter().copied()));
    let mut files: Vec<(String, Scene)> = Vec::new();
    for target in [fbx::Target::Any, fbx::Target::Blender, fbx::Target::Unity] {
        for custom in [false, true] {
            let (bytes, _) = fbx::write(&scene, &fbx::Options { target, custom }).unwrap();
            files.push((format!("FBX for {target:?}, custom: {custom}"), fbx::read(&bytes).unwrap()));
        }
    }
    for (what, read) in files {
        assert_eq!(shown(&read), wanted, "{what}");
    }
    // An object made skewless leaves the hidden one it was below.
    let mut skewed = scene;
    skewed.nodes[1].local = [[1.0, 0.5, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let (flat, _) = skewed.without_shear("FBX").unwrap();
    assert_eq!((flat.nodes[1].parent, shown(&flat)), (None, wanted));
}
