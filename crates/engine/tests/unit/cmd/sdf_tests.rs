//! SDF model export (docs/sdf.md): the folder, its files and where the meshes put the body and
//! the decal, against values worked out by hand.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_io::urdf::UrdfOptions;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A fresh folder for one test's files.
fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("solidcraft-sdf-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap_or_else(|e| panic!("{e}"));
    d
}

fn files_in(d: &Path) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    files.sort();
    files
}

/// The smallest and largest corner of a binary STL's triangles.
fn stl_bounds(bytes: &[u8]) -> ([f32; 3], [f32; 3]) {
    let n = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
    assert_eq!(bytes.len(), 84 + n * 50, "binary STL");
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for t in 0..n {
        for v in 0..3 {
            for k in 0..3 {
                let at = 84 + t * 50 + 12 + v * 12 + k * 4;
                let x = f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
                lo[k] = lo[k].min(x);
                hi[k] = hi[k].max(x);
            }
        }
    }
    (lo, hi)
}

/// A 40 x 30 x 10 mm box with an 8 x 4 mm decal centred on its top face: the folder holds
/// `model.config` and `model.sdf`, `meshes/` the box's STL in metres and the decal's OBJ quad
/// 0.2 mm above and below the face, and `textures/` the decal's image. An image placed as a canvas is written the same
/// way; a hidden one is not.
#[test]
fn a_model_folder_holds_the_body_the_decal_and_the_files_naming_them() {
    use image::ImageEncoder;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]}));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&[200u8; 4 * 8], 4, 2, image::ExtendedColorType::Rgba8).unwrap();
    let data = crate::tests::image_file(&png);
    run(&mut s, "canvas.decal", json!({"path": data, "face": [20, 15, 10], "width": 8, "name": "Aruco"}));
    // An image placed as a canvas is a texture of the model too; a hidden one is not.
    run(&mut s, "canvas.insert", json!({"path": data, "plane": "XY", "width": 8, "opacity": 1, "name": "Tag"}));
    run(&mut s, "canvas.insert", json!({"path": data, "plane": "XY", "width": 8, "name": "Hidden"}));
    run(&mut s, "canvas.edit", json!({"canvas": "Hidden", "visible": false}));
    let body = s.model.state().bodies[0].name.clone();
    let d = temp("box");
    // The save picker's `.sdf` is dropped: the model is the folder `Panel`.
    let r = run(&mut s, "file.export", json!({"path": d.join("Panel.sdf").to_string_lossy()}));
    let folder = d.join("Panel");
    assert_eq!(files_in(&d), ["Panel"], "{r}");
    let stl = format!("{}.stl", body.replace(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-', "_"));
    // The model files at the top, every mesh in `meshes/` and every image in `textures/`.
    assert_eq!(files_in(&folder), ["meshes", "model.config", "model.sdf", "textures"], "{r}");
    let mut want_meshes = vec!["Aruco.obj".to_string(), "Tag.obj".into(), stl.clone()];
    want_meshes.sort();
    assert_eq!(files_in(&folder.join("meshes")), want_meshes, "{r}");
    assert_eq!(files_in(&folder.join("textures")), ["Aruco.png", "Tag.png"], "{r}");
    assert_eq!(
        (r["format"].as_str(), r["name"].as_str(), r["bodies"].as_u64(), r["decals"].as_u64()),
        (Some("Sdf"), Some("Panel"), Some(1), Some(2)),
        "{r}"
    );
    assert!(std::fs::read_to_string(folder.join("model.sdf")).unwrap().contains("<albedo_map>textures/Tag.png</albedo_map>"), "the canvas's texture");
    assert!(r["files"].as_array().unwrap().last().unwrap().as_str().unwrap().ends_with("model.sdf"), "model.sdf last: {r}");
    assert_eq!(std::fs::read(folder.join("textures").join("Aruco.png")).unwrap(), png, "the image as it is");

    // The box in metres.
    let (lo, hi) = stl_bounds(&std::fs::read(folder.join("meshes").join(&stl)).unwrap());
    for (got, want) in lo.iter().chain(&hi).zip([0.0, 0.0, 0.0, 0.04, 0.03, 0.01]) {
        assert!((got - want).abs() < 1e-6, "{lo:?} {hi:?}");
    }

    let config = std::fs::read_to_string(folder.join("model.config")).unwrap();
    assert!(config.contains("<name>Panel</name>") && config.contains("<sdf version=\"1.9\">model.sdf</sdf>"), "{config}");
    let sdf = std::fs::read_to_string(folder.join("model.sdf")).unwrap();
    for part in [
        "<model name=\"Panel\">",
        "<static>true</static>",
        &format!("<geometry><mesh><uri>meshes/{stl}</uri></mesh></geometry>"),
        "<uri>meshes/Aruco.obj</uri>",
        "<albedo_map>textures/Aruco.png</albedo_map>",
    ] {
        assert!(sdf.contains(part), "no {part}: {sdf}");
    }
    assert_eq!(sdf.matches("<collision ").count(), 1, "the closed box collides, the decal does not: {sdf}");

    // The decal's front quad: 8 x 4 mm about (20, 15), along the face's axes either way round,
    // 0.2 mm above the top face; the back quad 0.2 mm below it.
    let obj = std::fs::read_to_string(folder.join("meshes").join("Aruco.obj")).unwrap();
    let positions: Vec<f64> =
        obj.lines().filter_map(|l| l.strip_prefix("v ")).flat_map(|l| l.split_whitespace().filter_map(|v| v.parse().ok())).collect();
    assert_eq!(positions.len(), 24, "{obj}");
    let corners: Vec<[f64; 3]> = positions.chunks(3).map(|p| [p[0] * 1e3, p[1] * 1e3, p[2] * 1e3]).collect();
    let mut front: Vec<(i64, i64)> = corners[..4].iter().map(|p| ((p[0] * 1e3).round() as i64, (p[1] * 1e3).round() as i64)).collect();
    front.sort();
    let along_x = [(16000, 13000), (16000, 17000), (24000, 13000), (24000, 17000)];
    let along_y = [(18000, 11000), (18000, 19000), (22000, 11000), (22000, 19000)];
    assert!(front == along_x || front == along_y, "{corners:?}");
    assert!(corners[..4].iter().all(|p| (p[2] - 10.2).abs() < 1e-9) && corners[4..].iter().all(|p| (p[2] - 9.8).abs() < 1e-9), "{corners:?}");

    // Again into the same folder, named through the model path, and not static.
    let r = run(&mut s, "file.export_sdf", json!({"path": folder.to_string_lossy(), "model_uris": true, "static": false}));
    let sdf = std::fs::read_to_string(folder.join("model.sdf")).unwrap();
    assert!(
        sdf.contains("<albedo_map>model://Panel/textures/Aruco.png</albedo_map>") && sdf.contains("<uri>model://Panel/meshes/Aruco.obj</uri>"),
        "{sdf}"
    );
    // Not static: a mass, its centre in the middle of the box, (20, 15, 5) mm.
    assert!(sdf.contains("<static>false</static>") && sdf.contains("<mass>"), "{r}: {sdf}");
    let pose: Vec<f64> = sdf
        .split("<inertial>")
        .nth(1)
        .and_then(|x| x.split("<pose>").nth(1))
        .and_then(|x| x.split('<').next())
        .map(|x| x.split_whitespace().filter_map(|v| v.parse().ok()).collect())
        .unwrap_or_default();
    assert_eq!(pose.len(), 6, "{sdf}");
    for (got, want) in pose.iter().zip([0.02, 0.015, 0.005, 0.0, 0.0, 0.0]) {
        assert!((got - want).abs() < 1e-9, "{pose:?}");
    }
    assert_eq!(files_in(&folder.join("meshes")), want_meshes, "the same files, replaced");
    assert_eq!(files_in(&folder), ["meshes", "model.config", "model.sdf", "textures"]);

    // A file where the folder goes is refused, and nothing is written.
    let file = d.join("Taken");
    std::fs::write(&file, b"x").unwrap();
    let e = s.execute("file.export_sdf", &json!({"path": file.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("folder"), "{e}");
    assert_eq!(std::fs::read(&file).unwrap(), b"x");
    let _ = std::fs::remove_dir_all(&d);
}

/// A sub-assembly placed three times, its housing and knob on a revolute joint with limits, and a
/// decal on the knob: with `kinematics`, each placement is a link of its own and each copy of the
/// sub-assembly has its own revolute joint with the same limits, so a simulator turns each knob on
/// its own. The links of a component share its one STL (written once, however many links draw it),
/// each knob draws the decal, and every file `model.sdf` names is in the folder.
#[test]
fn every_copy_of_a_sub_assembly_has_its_own_joints_and_shares_its_meshes() {
    use image::ImageEncoder;
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 5, "corner": [0, 0, 0]}));
    let base = s.doc.find_component("Base").and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let switch = run(&mut s, "component.create", json!({"name": "Switch"}));
    run(&mut s, "component.create", json!({"name": "Housing"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 5]}));
    run(&mut s, "component.activate", json!({"component": switch["component"]}));
    run(&mut s, "component.create", json!({"name": "Knob"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 6, "corner": [3, 3, 15]}));
    // The decal first, while the knob's top face is where the pick says.
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&[200u8; 4 * 8], 4, 2, image::ExtendedColorType::Rgba8).unwrap();
    let data = crate::tests::image_file(&png);
    run(&mut s, "canvas.decal", json!({"path": data, "face": [5, 5, 21], "width": 3, "opacity": 1, "name": "Mark"}));
    let occ = |s: &Session, name: &str| s.doc.find_component(name).and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
    let (housing, knob) = (occ(&s, "Housing"), occ(&s, "Knob"));
    let at = |o: u64| json!({"occurrence": o, "point": [5, 5, 15], "z": [0, 0, 1]});
    let turn = json!({"type": "revolute", "a": at(housing), "b": at(knob), "flip": true, "limits": [[-30, 45]], "name": "Turn"});
    run(&mut s, "joint.create", turn);
    run(&mut s, "component.activate", json!({"component": "root"}));
    for x in [30, 60] {
        run(&mut s, "occurrence.copy", json!({"component": switch["component"], "translate": [x, 0, 0]}));
    }

    let d = temp("copies");
    let folder = d.join("Panel");
    let r = run(&mut s, "file.export_sdf", json!({"path": folder.to_string_lossy(), "kinematics": true}));
    let sdf = std::fs::read_to_string(folder.join("model.sdf")).unwrap();
    // Three revolute joints, one per copy, each named apart and each with the design's 75° of
    // travel (written from the pose the knob is in, so only the span is fixed).
    let revolute: Vec<&str> = sdf.split("<joint ").skip(1).filter(|j| j.contains("type=\"revolute\"")).collect();
    assert_eq!(revolute.len(), 3, "{r}: {sdf}");
    let names: HashSet<&str> = revolute.iter().filter_map(|j| j.split('"').nth(1)).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    for j in &revolute {
        let number = |tag: &str| -> f64 {
            j.split(&format!("<{tag}>")).nth(1).and_then(|x| x.split('<').next()).and_then(|x| x.trim().parse().ok()).unwrap_or(f64::NAN)
        };
        assert!((number("upper") - number("lower") - 75f64.to_radians()).abs() < 1e-9, "{j}");
    }
    // Each knob turns on the housing of its own copy, not on the first copy's.
    let tag = |j: &str, t: &str| j.split(&format!("<{t}>")).nth(1).and_then(|x| x.split('<').next()).unwrap_or_default().to_string();
    let pairs: Vec<(String, String)> = revolute.iter().map(|&j| (tag(j, "parent"), tag(j, "child"))).collect();
    assert_eq!(pairs.iter().map(|(parent, _)| parent).collect::<HashSet<_>>().len(), 3, "a housing each: {pairs:?}");
    for (parent, child) in &pairs {
        assert!(parent.contains("Housing") && parent.replace("Housing", "Knob") == *child, "{pairs:?}");
    }
    assert!(!r["warnings"].to_string().contains("copy of a jointed"), "no copy is held fixed: {r}");
    // A link per placement: the base, three switches, three housings and three knobs.
    assert_eq!(r["links"].as_u64(), Some(1 + 1 + 9), "base_link, Base and the switches' nine: {r}");
    // One STL per component that has bodies, however many links draw it; one image and one quad
    // for the decal, which each of the three knobs draws.
    let meshes = files_in(&folder.join("meshes"));
    assert_eq!(meshes.iter().filter(|f| f.ends_with(".stl")).count(), 3, "{meshes:?}");
    assert_eq!(meshes.iter().filter(|f| f.ends_with(".obj")).count(), 1, "{meshes:?}");
    assert_eq!(files_in(&folder.join("textures")).len(), 1);
    assert_eq!(sdf.matches("<albedo_map>textures/").count(), 3, "{sdf}");
    assert_eq!(r["decals"].as_u64(), Some(3), "{r}");
    // Every file model.sdf names is in the folder.
    for part in sdf.split("<uri>").skip(1).chain(sdf.split("<albedo_map>").skip(1)) {
        let file = part.split('<').next().unwrap_or_default();
        assert!(folder.join(file).is_file(), "{file}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Two components whose bodies make the same mesh, each body named apart: with `kinematics`, each
/// component is a link of its own, and both draw the one STL the folder keeps for that content.
#[test]
fn two_components_with_the_same_mesh_share_one_file() {
    let mut s = Session::default();
    for name in ["Left", "Right"] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": name}));
    }
    let d = temp("same-mesh");
    let folder = d.join("Pair");
    let r = run(&mut s, "file.export_sdf", json!({"path": folder.to_string_lossy(), "kinematics": true}));
    let sdf = std::fs::read_to_string(folder.join("model.sdf")).unwrap();
    // The mesh a link draws.
    let mesh = |name: &str| -> String {
        let link = sdf.split(&format!("<link name=\"{name}\">")).nth(1).unwrap_or_else(|| panic!("no link {name}: {sdf}"));
        link.split("<uri>").nth(1).and_then(|x| x.split('<').next()).unwrap_or_default().to_string()
    };
    assert_eq!(mesh("Left"), mesh("Right"), "{r}");
    assert!(folder.join(mesh("Left")).is_file(), "{sdf}");
    let meshes = files_in(&folder.join("meshes"));
    assert_eq!(meshes.iter().filter(|f| f.ends_with(".stl")).count(), 1, "{meshes:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// A leg of 3 kg with its centre and inertia given, mirrored as opposite hand: each robot export
/// writes the same mass, the centre 5 mm from the other end of the 40 mm block, xy and xz with the
/// other sign, and the sphere it collides as (#44912). It weighed the drawn block and collided as
/// its mesh.
#[test]
fn a_mirrored_part_has_its_mass_override_in_every_robot_export() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Leg"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Leg"}));
    run(&mut s, "body.collision", json!({"body": "Leg", "shape": "sphere"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let given = json!({"component": "Leg", "mass": 3, "com": [5, 6, 7], "inertia": [0.02, 0.03, 0.04, 0.001, 0.002, 0.003]});
    run(&mut s, "component.physical_override", given);
    let plane = json!({"origin": [-50, 0, 0], "normal": [1, 0, 0]});
    run(&mut s, "component.mirror", json!({"components": ["Leg:1"], "plane": plane, "as": "opposite_hand"}));
    let d = temp("mirrored-mass");
    let mut export = |command: &str, to: &str, written: &str| -> String {
        run(&mut s, command, json!({"path": d.join(to).to_string_lossy()}));
        std::fs::read_to_string(d.join(written)).unwrap()
    };
    let mjcf = export("file.export_mjcf", "legs.xml", "legs.xml");
    assert!(mjcf.contains(r#"<inertial pos="0.035 0.006 0.007" mass="3" fullinertia="0.02 0.03 0.04 -0.001 -0.002 0.003"/>"#), "{mjcf}");
    assert_eq!(mjcf.matches(r#"<geom type="sphere" size="0.02" pos="0.02 0.01 0.005""#).count(), 2, "{mjcf}");
    let urdf = export("file.export_urdf", "legs.urdf", "legs.urdf");
    assert_eq!(urdf.matches(r#"<mass value="3"/>"#).count(), 2, "{urdf}");
    for line in
        [r#"<origin xyz="0.035 0.006 0.007" rpy="0 0 0"/>"#, r#"<inertia ixx="0.02" ixy="-0.001" ixz="-0.002" iyy="0.03" iyz="0.003" izz="0.04"/>"#]
    {
        assert!(urdf.contains(line), "{line}: {urdf}");
    }
    run(&mut s, "file.export_sdf", json!({"path": d.join("Legs").to_string_lossy(), "kinematics": true}));
    let sdf = std::fs::read_to_string(d.join("Legs/model.sdf")).unwrap();
    let link = sdf.split("<link name=\"Leg__mirror_\">").nth(1).and_then(|l| l.split("</link>").next()).unwrap_or_default();
    for line in ["<pose>0.035 0.006 0.007 0 0 0</pose>", "<mass>3</mass>", "<ixy>-0.001</ixy>", "<ixz>-0.002</ixz>", "<iyz>0.003</iyz>", "<sphere>"] {
        assert!(link.contains(line), "{line}: {sdf}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Simple collision shapes (#35273): a rod of radius 5 and 40 mm along x, its collision shape left
/// Automatic, collides as a cylinder of its radius and length centred 20 mm along it; a plate given
/// a sphere by hand keeps its sphere. Left off, the default, the rod collides as its mesh. No
/// collision mesh is written beside the links' meshes.
#[test]
fn simple_collision_shapes_fit_each_automatic_body() {
    let mut s = Session::default();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Rod"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [1, 0, 0], "radius": 5, "height": 40, "body_name": "Rod"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 4, "corner": [0, 20, 0], "body_name": "Plate"}));
    run(&mut s, "body.collision", json!({"body": "Plate", "shape": "sphere"}));
    let d = temp("simple-collisions");
    let folder = d.join("Pair");
    let export = |s: &mut Session, simple: bool| -> String {
        run(s, "file.export_sdf", json!({"path": folder.to_string_lossy(), "kinematics": true, "simple_collisions": simple}));
        std::fs::read_to_string(folder.join("model.sdf")).unwrap()
    };
    // A link's visual or collision element, and the numbers of an element in it.
    let part = |sdf: &str, link: &str, kind: &str| -> String {
        let link = sdf.split(&format!("<link name=\"{link}\">")).nth(1).and_then(|l| l.split("</link>").next()).unwrap_or_default();
        let open = link.split(&format!("<{kind} ")).nth(1).unwrap_or_else(|| panic!("no {kind}: {sdf}"));
        open.split(&format!("</{kind}>")).next().unwrap_or_default().to_string()
    };
    let numbers = |text: &str, tag: &str| -> Vec<f64> {
        let inner = text.split(&format!("<{tag}>")).nth(1).and_then(|x| x.split('<').next()).unwrap_or_default();
        inner.split_whitespace().filter_map(|v| v.parse().ok()).collect()
    };

    let sdf = export(&mut s, false);
    assert!(part(&sdf, "Rod", "collision").contains("<mesh>"), "off, the default: the rod collides as its mesh: {sdf}");

    let sdf = export(&mut s, true);
    let rod = part(&sdf, "Rod", "collision");
    assert!(rod.contains("<cylinder>") && !rod.contains("<mesh>"), "{sdf}");
    assert_eq!(numbers(&rod, "radius").len(), 1, "{rod}");
    assert!((numbers(&rod, "radius")[0] - 0.005).abs() < 1e-6 && (numbers(&rod, "length")[0] - 0.04).abs() < 1e-6, "{rod}");
    // Its centre is 20 mm along the rod from the component's origin, where the visual's mesh is.
    let (at, origin) = (numbers(&rod, "pose"), numbers(&part(&sdf, "Rod", "visual"), "pose"));
    let apart: f64 = at.iter().zip(&origin).take(3).map(|(a, b)| (a - b) * (a - b)).sum();
    assert!((apart.sqrt() - 0.02).abs() < 1e-6, "{at:?} {origin:?}");
    // Given a sphere by hand: the sphere round its exact box, 15 mm, not a fitted shape.
    let plate = part(&sdf, "Plate", "collision");
    assert!(plate.contains("<sphere>") && (numbers(&plate, "radius")[0] - 0.015).abs() < 1e-9, "{plate}");
    let meshes = files_in(&folder.join("meshes"));
    assert!(meshes.iter().all(|f| !f.contains("collision")), "{meshes:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// `mesh_uris: file` names the model folder the files reach (#35273): a `..` after a link goes up
/// from where the link points, also after a folder the export makes, as making the folders does.
#[cfg(unix)]
#[test]
fn a_file_uri_names_the_folder_the_files_reach_through_a_link() {
    let d = temp("file-uris-link");
    std::fs::create_dir_all(d.join("actual").join("child")).unwrap();
    std::os::unix::fs::symlink(d.join("actual").join("child"), d.join("alias")).unwrap();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    // alias/.. is actual, and missing/.. is actual again once missing is made.
    let path = d.join("alias/../missing/../Model");
    run(&mut s, "file.export_sdf", json!({"path": path.to_string_lossy(), "mesh_uris": "file"}));
    let reached = d.join("actual").join("Model").canonicalize().unwrap();
    let sdf = std::fs::read_to_string(reached.join("model.sdf")).unwrap();
    assert!(sdf.contains(&format!("<uri>file://{}/meshes/", reached.display())), "{sdf}");
    let _ = std::fs::remove_dir_all(&d);
}

/// A linked subassembly (#5526) placed twice, each placement rigid or flexible on its own: the
/// model moves as the design does, every link where the design has its placement. A rigid copy
/// is fixed at its own pose, even though the first placement is turned; a flexible copy turns on
/// its own joint, under that joint's name and from its own angle, whether the first placement is
/// flexible or rigid.
#[test]
fn each_placement_of_a_linked_subassembly_moves_as_the_design_moves_it() {
    let d = temp("linked-copies");
    let mut unit = super::urdf_tests::two_cubes();
    super::urdf_tests::joint(&mut unit, "revolute", "Turn", json!([[-30, 45]]));
    let unit_path = d.join("unit.sc");
    run(&mut unit, "file.save", json!({"path": unit_path.to_string_lossy()}));
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": unit_path.to_string_lossy(), "structure": true, "flexible": true}));
    let (top, first) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
    let again = json!({"path": unit_path.to_string_lossy(), "reuse": true, "translate": [0, 100, 0]});
    let second = run(&mut s, "component.insert_design", again)["occurrence"].as_u64().unwrap();
    // The names of the revolute joints `model.sdf` has; and every link of the model a simulator
    // gets where the design has its placement.
    let export = |s: &mut Session, tag: &str| -> (Value, Vec<String>) {
        let folder = d.join(tag);
        let r = run(s, "file.export_sdf", json!({"path": folder.to_string_lossy(), "kinematics": true}));
        let sdf = std::fs::read_to_string(folder.join("model.sdf")).unwrap();
        let mut revolute: Vec<String> = sdf
            .split("<joint ")
            .skip(1)
            .filter(|j| j.contains("type=\"revolute\""))
            .filter_map(|j| j.split('"').nth(1))
            .map(str::to_string)
            .collect();
        revolute.sort();
        let options = UrdfOptions { jointed_copies: true, ..UrdfOptions::default() };
        let model = solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &options).unwrap_or_else(|e| panic!("{e}")).model;
        super::urdf_tests::assert_fk(&model, s, tag);
        (r, revolute)
    };
    // The joint a flexible placement has for the design's Turn, and what its name becomes.
    let own = |s: &Session, occurrence: u64| -> String {
        let id = s.doc.links[&top].tree.as_ref().and_then(|t| t.flexible.get(&occurrence)).and_then(|j| j.values().next().copied()).unwrap();
        s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.name.clone()).unwrap()
    };
    let clean = |name: &str| -> String { name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect() };

    // The first flexible and turned, the second rigid: one hinge, the first's; the second is fixed
    // at its own pose, not the first's.
    let first_joint = own(&s, first);
    run(&mut s, "joint.drive", json!({"joint": first_joint, "value": 40}));
    let (r, revolute) = export(&mut s, "rigid");
    assert_eq!(revolute, [clean(&own(&s, first))], "{r}");
    assert!(r["warnings"].to_string().contains("copy of a jointed"), "the rigid copy is held fixed: {r}");

    // Both flexible, at their own angles: each turns on its own joint, the second under its own
    // name.
    run(&mut s, "component.link_mode", json!({"component": top, "occurrence": second, "flexible": true}));
    let second_joint = own(&s, second);
    run(&mut s, "joint.drive", json!({"joint": second_joint, "value": -25}));
    let (r, revolute) = export(&mut s, "flexible");
    let mut want = [clean(&own(&s, first)), clean(&own(&s, second))];
    want.sort();
    assert_eq!(revolute, want, "{r}");

    // The first rigid, the second flexible: the second still turns on its own joint.
    run(&mut s, "component.link_mode", json!({"component": top, "occurrence": first, "flexible": false}));
    let second_joint = own(&s, second);
    let (r, revolute) = export(&mut s, "first-rigid");
    assert_eq!(revolute, [clean(&second_joint)], "{r}");
    assert!(!r["warnings"].to_string().contains(&format!("joint `{second_joint}` is skipped")), "{r}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Non-kinematic SDF export places a component's decal on every active occurrence of that
/// component (#25030).
#[test]
fn an_sdf_model_exports_a_components_decal_on_every_occurrence() {
    use image::ImageEncoder;
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Cell"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Body"}));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&[200u8; 4 * 8], 4, 2, image::ExtendedColorType::Rgba8).unwrap();
    let data = crate::tests::image_file(&png);
    run(&mut s, "canvas.decal", json!({"path": data, "face": [5, 5, 10], "width": 6, "opacity": 1.0, "name": "Badge"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": "Cell", "translate": [30, 0, 0]}));

    let d = temp("sdf_multi_occ_decal");
    let folder = d.join("Pack");
    let r = run(&mut s, "file.export_sdf", json!({"path": folder.to_string_lossy(), "name": "Pack"}));
    assert_eq!((r["bodies"].as_u64(), r["decals"].as_u64()), (Some(2), Some(2)), "{r}");
    let _ = std::fs::remove_dir_all(&d);
}

/// A robot export writes one colour for a body, so a face painted another colour is left out:
/// URDF, MJCF and SDF each say so and name the body. Before, their warnings were empty.
#[test]
fn a_robot_export_says_when_face_colours_are_left_out() {
    let d = temp("face-colours");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Plate"], "color": "#0000ff"}));
    let said = |s: &mut Session, format: &str, command: &str, to: &str| -> Vec<String> {
        let reply = run(s, command, json!({"path": d.join(to).to_string_lossy()}));
        let warnings = reply["warnings"].as_array().cloned().unwrap_or_default();
        warnings.iter().filter_map(Value::as_str).filter(|w| w.contains("face colours")).map(|w| w.replace(format, "X")).collect()
    };
    let exports = [("URDF", "file.export_urdf", "p.urdf"), ("MJCF", "file.export_mjcf", "p.xml"), ("SDF", "file.export_sdf", "Plate")];
    for (format, command, to) in exports {
        assert_eq!(said(&mut s, format, command, to), Vec::<String>::new(), "{format}: the body's colour is kept");
    }
    run(&mut s, "appearance.assign", json!({"faces": [[20, 15, 10]], "color": "#ff0000"}));
    for (format, command, to) in exports {
        let note = "X keeps no colours of single faces, so face colours are left out for 1 body: `Plate`";
        assert_eq!(said(&mut s, format, command, to), [note], "{format}");
    }
    // A model of chosen bodies names none it does not write.
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Plain"}));
    let reply = run(&mut s, "file.export_sdf", json!({"path": d.join("Plain").to_string_lossy(), "bodies": ["Plain"]}));
    let warnings = reply["warnings"].to_string();
    assert!(!warnings.contains("face colours"), "{warnings}");
    let _ = std::fs::remove_dir_all(&d);
}

/// A model of one link names its bodies as they are placed: choosing a second placement of a
/// painted part by that name still warns, under that name.
#[test]
fn an_sdf_model_of_a_chosen_placement_says_when_face_colours_are_left_out() {
    let d = temp("face-colours-placed");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "appearance.assign", json!({"faces": [[20, 15, 10]], "color": "#ff0000"}));
    let part = run(&mut s, "component.from_bodies", json!({"bodies": ["Plate"]}));
    let component = s.doc.occurrences.last().map(|o| o.component).unwrap_or_else(|| panic!("no occurrence: {part}"));
    run(&mut s, "occurrence.copy", json!({"component": component, "translate": [100, 0, 0]}));
    let placed = s.world_state().unwrap();
    let second = placed.bodies.last().unwrap().name.clone();
    assert_ne!(second, "Plate", "the second placement has a name of its own");
    let reply = run(&mut s, "file.export_sdf", json!({"path": d.join("Placed").to_string_lossy(), "bodies": [second]}));
    let warnings = reply["warnings"].to_string();
    assert!(warnings.contains("face colours are left out for 1 body"), "{second}: {warnings}");
    let _ = std::fs::remove_dir_all(&d);
}
