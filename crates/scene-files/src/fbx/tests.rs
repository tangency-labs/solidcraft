use super::tree::{self, Element, MAGIC, Value};
use super::*;
use crate::tests::{hostile, same, sample};
use crate::*;

fn back(bytes: &[u8]) -> Result<Scene> {
    super::read(bytes)
}

#[test]
fn a_scene_comes_back_from_fbx() {
    let scene = sample();
    let (bytes, notes) = write(&scene, &Options::default()).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    let read = back(&bytes).unwrap();
    same(&read, &scene, false);
    assert!(read.notes.is_empty(), "{:?}", read.notes);
    assert_eq!(write(&scene, &Options::default()).unwrap().0, bytes, "the same scene gives the same file");
}

/// Every way of writing a file holds the same scene; a custom one names metallic, roughness and
/// refraction beside FBX's own numbers, and its version is the target's.
#[test]
fn a_file_for_each_program_holds_the_same_scene() {
    let mut scene = sample();
    // Each object below its parent, so that Unity's root is the one difference.
    scene.materials[0].ior = 1.33;
    scene.materials[1].transmission = 0.5;
    for (target, version, wide) in [(Target::Any, 7400u32, false), (Target::Blender, 7400, false), (Target::Unity, 7700, true)] {
        for custom in [false, true] {
            let (bytes, notes) = write(&scene, &Options { target, custom }).unwrap();
            // Each program's own way with glass is said, and nothing else.
            let glass = custom && target != Target::Any;
            assert!(notes.len() == usize::from(glass) && notes.iter().all(|n| n.contains("see-through")), "{target:?}: {notes:?}");
            assert_eq!(bytes[23..27], version.to_le_bytes());
            // The first element's end is where the next begins, in the version's own width.
            let end = if wide {
                u64::from_le_bytes(bytes[27..35].try_into().unwrap()) as usize
            } else {
                u32::from_le_bytes(bytes[27..31].try_into().unwrap()) as usize
            };
            assert_eq!(&bytes[end + if wide { 25 } else { 13 }..][..6], b"FileId", "{target:?}");
            let read = back(&bytes).unwrap();
            let mut want = scene.clone();
            let physical = custom && target != Target::Any;
            // Glass is faded where only a see-through surface can be said.
            if !physical || target == Target::Unity {
                want.materials[1].opacity = want.materials[1].faded();
            }
            same(&read, &want, custom && target == Target::Unity);
            let numbers = |s: &Scene| [s.materials[0].ior, s.materials[1].transmission];
            let held = if !physical {
                [1.5, 0.0]
            } else if target == Target::Unity {
                [1.33, 0.0]
            } else {
                [1.33, 0.5]
            };
            assert_eq!(numbers(&read), held, "{target:?} {custom}");
        }
    }
}

/// The end of a binary file: its version stands at a multiple of 16, before 120 zeros and 16 bytes.
#[test]
fn a_binary_file_ends_as_fbx_files_do() {
    let (bytes, _) = write(&sample(), &Options::default()).unwrap();
    let end = bytes.len() - 140;
    assert_eq!(end % 16, 0);
    assert_eq!(bytes[end..end + 4], 7400u32.to_le_bytes());
    assert!(bytes[end + 4..end + 124].iter().all(|b| *b == 0));
}

/// A file as 3D programs write it in text: centimetres, Y up, the last corner of a face as its
/// complement, and a mesh moved in its object by a setting of its own.
const TEXT: &str = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXVersion: 7400
	Creator: "Another program"
}
GlobalSettings:  {
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",1
		P: "FrontAxis", "int", "Integer", "",2
		P: "CoordAxis", "int", "Integer", "",0
		P: "UnitScaleFactor", "double", "Number", "",1
	}
}
Objects:  {
	Geometry: 100, "Geometry::Sheet", "Mesh" {
		Vertices: *12 {
			a: 0,0,0,2,0,0,2,3,0,0,3,
0
		}
		PolygonVertexIndex: *4 {
			a: 0,1,2,-4
		}
		LayerElementUV: 0 {
			Name: "map1"
			MappingInformationType: "ByPolygonVertex"
			ReferenceInformationType: "IndexToDirect"
			UV: *4 {
				a: 0,0,1,1
			}
			UVIndex: *4 {
				a: 0,1,1,0
			}
		}
	}
	Model: 200, "Model::Sheet", "Mesh" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A",10,0,0
			P: "Lcl Rotation", "Lcl Rotation", "", "A",0,0,90
			P: "GeometricTranslation", "Vector3D", "Vector", "",0,0,5
		}
		Shading: T
		Culling: "CullingOff"
	}
	Material: 300, "Material::Clear &quot;1&quot;", "" {
		Properties70:  {
			P: "DiffuseColor", "Color", "", "A",0.25,0.5,1
			P: "TransparencyFactor", "Number", "", "A",0.25
			P: "TransparentColor", "Color", "", "A",1,1,1
			P: "ReflectionFactor", "Number", "", "A",0.5
		}
	}
}
Connections:  {
	;Model::Sheet, Model::RootNode
	C: "OO",200,0
	C: "OO",100,200
	C: "OO",300,200
}
"#;

#[test]
fn a_text_file_is_read_to_millimetres_with_z_up() {
    let scene = back(TEXT.as_bytes()).unwrap();
    assert_eq!((scene.nodes.len(), scene.meshes.len()), (1, 1));
    let world = scene.worlds()[0];
    // The corner (2, 0, 0) cm: 5 to the front, a quarter turn about Z onto Y, then 10 to the side;
    // up is Y and the front is Z there, and Z and -Y here.
    let mesh = &scene.meshes[0];
    let p = cad_geom::affine::apply_point(&world, mesh.points[1]);
    for (a, b) in p.iter().zip([100.0, -50.0, 20.0]) {
        assert!((a - b).abs() < 1e-9, "{p:?}");
    }
    assert_eq!(mesh.corners, [0, 1, 2, 3]);
    assert_eq!(mesh.uvs[0].coords, [[0.0, 0.0], [1.0, 1.0], [1.0, 1.0], [0.0, 0.0]]);
    let m = &scene.materials[0];
    assert_eq!((m.name.as_str(), m.color, m.opacity), ("Clear \"1\"", [0.25, 0.5, 1.0], 0.75));
    assert_eq!(m.metallic, 0.0, "a reflection is no metal in another program's file");
    assert_eq!(scene.nodes[0].slots, [Some(0)]);
}

/// The same file with Z up and inches: the axes are the scene's own.
/// What a scene has no place for is said, once each.
#[test]
fn motion_bones_cameras_and_lights_are_said_to_be_left_out() {
    let more = [
        "Model: 201, \"Model::Arm\", \"LimbNode\" {\n}",
        "Model: 202, \"Model::Eye\", \"Camera\" {\n}",
        "Model: 203, \"Model::Lamp\", \"Light\" {\n}",
        "AnimationCurve: 400, \"AnimCurve::\", \"\" {\n}",
        "Deformer: 500, \"Deformer::\", \"Skin\" {\n}",
    ];
    let text = TEXT.replace("Objects:  {\n", &format!("Objects:  {{\n{}\n", more.join("\n")));
    let text =
        text.replace("\tC: \"OO\",200,0\n", "\tC: \"OO\",200,0\n\tC: \"OO\",201,0\n\tC: \"OO\",202,0\n\tC: \"OO\",203,0\n\tC: \"OO\",500,100\n");
    let mut notes = back(text.as_bytes()).unwrap().notes;
    notes.sort_unstable();
    let left = ["animation is not read", "bone weights are not read", "bones are not read", "cameras and lights are not read"];
    assert!(notes.len() == left.len() && notes.iter().zip(left).all(|(note, start)| note.starts_with(start)), "{notes:?}");
    assert!(back(TEXT.as_bytes()).unwrap().notes.is_empty());
}

#[test]
fn the_files_own_axes_and_unit_are_kept_to() {
    let text = TEXT
        .replace("\"UpAxis\", \"int\", \"Integer\", \"\",1", "\"UpAxis\", \"int\", \"Integer\", \"\",2")
        .replace(
            "\"FrontAxis\", \"int\", \"Integer\", \"\",2",
            "\"FrontAxis\", \"int\", \"Integer\", \"\",1\n\t\tP: \"FrontAxisSign\", \"int\", \"Integer\", \"\",-1",
        )
        .replace("\"Number\", \"\",1\n", "\"Number\", \"\",2.54\n");
    let scene = back(text.as_bytes()).unwrap();
    let p = cad_geom::affine::apply_point(&scene.worlds()[0], scene.meshes[0].points[1]);
    for (a, b) in p.iter().zip([254.0, 50.8, 127.0]) {
        assert!((a - b).abs() < 1e-9, "{p:?}");
    }
}

#[test]
fn an_older_version_is_named_and_other_files_are_refused() {
    let error = |bytes: &[u8]| back(bytes).unwrap_err().to_string();
    assert!(error(TEXT.replace("FBXVersion: 7400", "FBXVersion: 6100").as_bytes()).contains("version 6.1"));
    let mut old = tree::MAGIC.to_vec();
    old.extend([0x1a, 0]);
    old.extend(6100u32.to_le_bytes());
    assert!(error(&old).contains("version 6.1"));
    assert!(error(b"solid cube").contains("not an FBX file"));
    // One axis for two directions.
    assert!(
        error(TEXT.replace("\"CoordAxis\", \"int\", \"Integer\", \"\",0", "\"CoordAxis\", \"int\", \"Integer\", \"\",1").as_bytes())
            .contains("axis twice")
    );
}

/// From version 7.5 an element's header has 64-bit numbers.
#[test]
fn a_file_with_wide_headers_reads_the_same() {
    fn wide(out: &mut Vec<u8>, e: &Element) {
        let start = out.len();
        out.extend([0; 24]);
        out.push(e.name.len() as u8);
        out.extend(e.name.as_bytes());
        let from = out.len();
        for v in &e.values {
            match v {
                Value::Int(n) | Value::Long(n) => {
                    out.push(b'L');
                    out.extend(n.to_le_bytes());
                }
                Value::Real(x) => {
                    out.push(b'F');
                    out.extend((*x as f32).to_le_bytes());
                }
                Value::Flag(on) => out.extend([b'C', u8::from(*on)]),
                Value::Text(t) | Value::Raw(t) => {
                    out.push(if matches!(v, Value::Text(_)) { b'S' } else { b'R' });
                    out.extend((t.len() as u32).to_le_bytes());
                    out.extend(t);
                }
                Value::Ints(v) => {
                    out.push(b'l');
                    out.extend([v.len() as u32, 0, v.len() as u32 * 8].map(u32::to_le_bytes).as_flattened());
                    out.extend(v.iter().flat_map(|n| n.to_le_bytes()));
                }
                Value::Reals(v) => {
                    out.push(b'f');
                    out.extend([v.len() as u32, 0, v.len() as u32 * 4].map(u32::to_le_bytes).as_flattened());
                    out.extend(v.iter().flat_map(|x| (*x as f32).to_le_bytes()));
                }
            }
        }
        let size = out.len() - from;
        e.children.iter().for_each(|c| wide(out, c));
        if !e.children.is_empty() {
            out.extend([0; 25]);
        }
        let head = [out.len() as u64, e.values.len() as u64, size as u64];
        out[start..start + 24].copy_from_slice(head.map(u64::to_le_bytes).as_flattened());
    }
    let (narrow, _) = write(&sample(), &Options::default()).unwrap();
    let (_, top) = tree::read(&narrow).unwrap();
    let mut bytes = tree::MAGIC.to_vec();
    bytes.extend([0x1a, 0]);
    bytes.extend(7700u32.to_le_bytes());
    top.children.iter().for_each(|e| wide(&mut bytes, e));
    bytes.extend([0; 25]);
    same(&back(&bytes).unwrap(), &sample(), false);
}

/// Programs that model in centimetres and say so by enlarging the top object 100 times.
#[test]
fn an_object_enlarged_for_its_unit_is_brought_to_its_size() {
    let text = TEXT.replace("P: \"Lcl Rotation\"", "P: \"Lcl Scaling\", \"Lcl Scaling\", \"\", \"A\",100,100,100\n\t\t\tP: \"Lcl Rotation\"");
    let scene = back(text.as_bytes()).unwrap();
    let parts = cad_geom::trs::Trs::of(&scene.nodes[0].local, 1e-9).unwrap();
    for s in parts.scale {
        assert!((s - 1.0).abs() < 1e-12);
    }
    let p = cad_geom::affine::apply_point(&scene.worlds()[0], scene.meshes[0].points[1]);
    for (a, b) in p.iter().zip([100.0, -5000.0, 2000.0]) {
        assert!((a - b).abs() < 1e-9, "{p:?}");
    }
}

/// A sheet below one stretched twice along X, itself turned a quarter about Z; `inherit` says how it
/// takes that stretch. Where its corner (2, 0, 0) cm goes, less where its origin does.
#[test]
fn a_turned_object_takes_its_parents_stretch_as_the_file_says() {
    let corner = |inherit: &str| {
        let text = TEXT
            .replace(
                "\tMaterial: 300",
                "\tModel: 400, \"Model::Parent\", \"Null\" {\n\t\tProperties70:  {\n\t\t\tP: \"Lcl Scaling\", \"Lcl Scaling\", \"\", \"A\",2,1,1\n\t\t}\n\t}\n\tMaterial: 300",
            )
            .replace("C: \"OO\",200,0", "C: \"OO\",400,0\n\tC: \"OO\",200,400")
            .replace("P: \"Lcl Rotation\"", &format!("{inherit}P: \"Lcl Rotation\""));
        let scene = back(text.as_bytes()).unwrap();
        let at = scene.nodes.iter().position(|n| n.name == "Sheet").unwrap();
        let mesh = &scene.meshes[0];
        let [a, b] = [0, 1].map(|p| cad_geom::affine::apply_point(&scene.worlds()[at], mesh.points[p]));
        // Up is Y there and Z here.
        [b[0] - a[0], b[2] - a[2], b[1] - a[1]].map(|v| (v * 1e6).round() / 1e6 + 0.0)
    };
    let kind = |n: u8| format!("P: \"InheritType\", \"enum\", \"\", \"\",{n}\n\t\t\t");
    // Its X points along the parent's Y, which is not stretched.
    assert_eq!(corner(""), [0.0, 20.0, 0.0]);
    assert_eq!(corner(&kind(1)), [0.0, 20.0, 0.0]);
    // The stretch is along its own X.
    assert_eq!(corner(&kind(0)), [0.0, 40.0, 0.0]);
    // It does not take the parent's own stretch.
    assert_eq!(corner(&kind(2)), [0.0, 20.0, 0.0]);
}

/// A material's image for its opacity and how strongly its normal map bends, down to not at all.
#[test]
fn a_flat_normal_map_and_where_an_opacity_comes_from_are_kept() {
    let mut scene = sample();
    scene.materials[0].maps.get_mut(&Channel::Normal).unwrap().strength = 0.0;
    scene.materials[1].maps.insert(Channel::Opacity, Map::new(1));
    scene.materials[2].maps.insert(Channel::Opacity, Map { pick: Pick::Alpha, ..Map::new(1) });
    let (bytes, notes) = write(&scene, &Options::default()).unwrap();
    assert!(notes.iter().any(|n| n.starts_with("\"Steel\" is as opaque as an image is bright")), "{notes:?}");
    let read = back(&bytes).unwrap();
    assert_eq!(read.materials[0].maps[&Channel::Normal].strength, 0.0);
    assert_eq!([1, 2].map(|m| read.materials[m].maps[&Channel::Opacity].pick), [Pick::Color, Pick::Alpha]);
}

/// A value that goes on past the end of its element, into the next one.
#[test]
fn a_value_keeps_within_its_element() {
    let texts = ["One", "Two"].map(|name| Element { name: name.into(), values: vec![Value::Raw(vec![7; 40])], ..Default::default() });
    let mut bytes = tree::write(7400, &texts).unwrap();
    assert_eq!(tree::read(&bytes).unwrap().1.children.len(), 2);
    let length = bytes.windows(4).position(|w| w == 40u32.to_le_bytes()).unwrap();
    assert_eq!(bytes[length - 1], b'R');
    bytes[length] = 41;
    assert!(tree::read(&bytes).is_err());
}

/// A small file that stands for far more: numbers that grow as they are read, and a few objects
/// linked to each other again and again.
#[test]
fn a_small_file_does_not_grow_past_the_limits() {
    let element = |values: &[u8], count: u32| {
        let mut out = MAGIC.to_vec();
        out.extend([0x1a, 0]);
        out.extend(7400u32.to_le_bytes());
        let end = (out.len() + 14 + values.len()) as u32;
        out.extend([end, count, values.len() as u32].into_iter().flat_map(u32::to_le_bytes));
        out.extend([1, b'V']);
        out.extend(values);
        out.extend([0; 13]);
        out
    };
    // One byte each in the file, eight in memory.
    let bytes = [&b"b"[..], &200_000_000u32.to_le_bytes(), &1u32.to_le_bytes(), &0u32.to_le_bytes()].concat();
    assert!(matches!(back(&element(&bytes, 1)), Err(Error::Limit(_))));
    let shape = "Deformer: 500, \"Deformer::\", \"BlendShape\" {\n}\nDeformer: 501, \"SubDeformer::Key\", \"BlendShapeChannel\" {\n}\nGeometry: 502, \"Geometry::Key\", \"Shape\" {\n}\n";
    let linked = |times: usize| {
        let links = "\tC: \"OO\",500,100\n\tC: \"OO\",501,500\n".repeat(times) + "\tC: \"OO\",502,501\n";
        let text = TEXT.replace("Objects:  {\n", &format!("Objects:  {{\n{shape}"));
        back(text.replace("\tC: \"OO\",200,0\n", &format!("\tC: \"OO\",200,0\n{links}")).as_bytes())
    };
    assert_eq!(linked(3).unwrap().meshes[0].keys.len(), 9);
    assert!(matches!(linked(1000), Err(Error::Limit(_))));
}

/// Unity's root is one object more above all others: a file its own reader refuses is not written.
#[test]
fn a_scene_too_deep_with_unitys_root_is_refused() {
    let mut scene = sample();
    for _ in 0..limits::MAX_DEPTH {
        let parent = scene.nodes.iter().rposition(|n| n.name == "Deep");
        scene.nodes.push(Node { parent, ..Node::new("Deep") });
    }
    let deep = |scene: &Scene, target| write(scene, &Options { target, custom: true }).map(|(bytes, _)| back(&bytes).unwrap());
    deep(&scene, Target::Unity).unwrap();
    let parent = Some(scene.nodes.len() - 1);
    scene.nodes.push(Node { parent, ..Node::new("Deep") });
    deep(&scene, Target::Blender).unwrap();
    assert!(matches!(deep(&scene, Target::Unity), Err(Error::Limit(_))));
}

#[test]
fn hostile_fbx_never_panics() {
    for target in [Target::Blender, Target::Unity] {
        hostile(&write(&sample(), &Options { target, custom: true }).unwrap().0, back);
    }
    hostile(TEXT.as_bytes(), back);
    // An object in itself, and an array that says it is far larger than it is.
    let looped = TEXT.replace("C: \"OO\",200,0", "C: \"OO\",200,200");
    assert!(back(looped.as_bytes()).unwrap().nodes.is_empty());
    let nested = "a: {".repeat(5000);
    assert!(back(format!("; FBX 7.4.0 project file\nFBXVersion: 7400\n{nested}").as_bytes()).is_err());
}
