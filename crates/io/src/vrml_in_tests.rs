use super::*;

const QUAD: &str = r#"#VRML V2.0 utf8
Transform {
  translation 1 2 3
  rotation 0 0 1 1.5707963267948966
  children [
    Shape {
      appearance Appearance { material Material { diffuseColor 0.8 0.2 0.1 } }
      geometry IndexedFaceSet {
        coord Coordinate { point [ 0 0 0, 2 0 0, 2 1 0, 0 1 0 ] }
        coordIndex [ 0, 1, 2, -1, 0, 2, 3, -1 ]
      }
    }
  ]
}
"#;

#[test]
fn reads_a_transformed_indexed_face_set() {
    let mesh = read_vrml(QUAD.as_bytes(), "part.wrl").unwrap();
    assert_eq!(mesh.triangles.len(), 2);
    assert_eq!(mesh.color, Some([0.8, 0.2, 0.1]));
    // (0,0,0) and (2,0,0) turn a quarter turn about Z, then move by (1,2,3).
    let find = |want: Vec3| mesh.positions.iter().any(|p| (*p - want).len() < 1e-9);
    assert!(find(Vec3::new(1.0, 2.0, 3.0)), "{:?}", mesh.positions);
    assert!(find(Vec3::new(1.0, 4.0, 3.0)), "{:?}", mesh.positions);
    assert_eq!(mesh.warnings, Vec::<String>::new());
}

/// A concave face (an L of area 3, from a corner that does not see the others) keeps its notch,
/// and `ccw FALSE` still turns its triangles over.
#[test]
fn a_concave_face_keeps_its_notch() {
    for (ccw, up) in [("TRUE", 1.0), ("FALSE", -1.0)] {
        let source = format!(
            "#VRML V2.0 utf8\nShape {{ geometry IndexedFaceSet {{ convex FALSE ccw {ccw} coord Coordinate {{ point [ 2 0 0, 2 1 0, 1 1 0, 1 2 0, 0 2 0, 0 0 0 ] }} coordIndex [ 0, 1, 2, 3, 4, 5, -1 ] }} }}\n"
        );
        let mesh = read_vrml(source.as_bytes(), "ell.wrl").unwrap();
        let areas: Vec<f64> = mesh
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
                0.5 * (b - a).cross(c - a).z * up
            })
            .collect();
        assert_eq!(areas.len(), 4);
        assert!(areas.iter().all(|a| *a > 0.0) && (areas.iter().sum::<f64>() - 3.0).abs() < 1e-12, "{areas:?}");
    }
}

#[test]
fn resolves_def_use_and_counts_primitives() {
    let source = r#"#VRML V2.0 utf8
DEF box Shape { geometry Box { size 2 2 2 } }
Group { children [ USE box, Transform { children [ USE box ] } ] }
"#;
    let mesh = read_vrml(source.as_bytes(), "boxes.wrl").unwrap();
    assert_eq!(mesh.triangles.len(), 36, "the DEF node and its two USE copies, six quads each");
}

#[test]
fn refuses_vrml_1_and_unterminated_files() {
    assert!(read_vrml(b"#VRML V1.0 ascii\nSeparator {}\n", "old.wrl").is_err());
    assert!(read_vrml(b"#VRML V2.0 utf8\nShape { geometry Box {", "bad.wrl").is_err());
    assert!(!is_vrml_path("part.step"));
    assert!(is_vrml_path("part.WRL"));
}

#[test]
fn refuses_excessively_nested_lists() {
    let nesting = MAX_DEPTH + 1;
    let mut source = String::from("#VRML V2.0 utf8\nShape { geometry Box { size ");
    source.push_str(&"[".repeat(nesting));
    source.push('1');
    source.push_str(&"]".repeat(nesting));
    source.push_str(" } }\n");

    let error = read_vrml(source.as_bytes(), "nested.wrl").unwrap_err();
    assert!(error.to_string().contains("nesting exceeds"), "{error}");
}

#[test]
fn refuses_a_model_without_geometry() {
    let error = read_vrml(b"#VRML V2.0 utf8\nGroup { children [ ] }\n", "empty.wrl").unwrap_err();
    assert!(error.to_string().contains("no geometry"));
}

#[test]
fn repeated_use_shares_the_definition_payload() {
    let source = "DEF points Coordinate { point [ 0 1 2 3 4 5 ] } USE points USE points";
    let mut parser = Parser { tokens: tokenize(source).unwrap(), next: 0, nodes: 0, used: 0, defs: HashMap::new() };
    let definition = parser.node(0).unwrap().unwrap();
    let cost = parser.defs.get("points").unwrap().1;
    let before = parser.nodes;
    let reused = parser.node(0).unwrap().unwrap();
    assert!(std::ptr::eq(definition.field("point").unwrap(), reused.field("point").unwrap()));
    assert_eq!(reused.numbers("point"), Some(vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0]));
    assert_eq!(parser.nodes, before + 1 + cost);
    parser.nodes = MAX_NODES - 1;
    assert!(parser.node(0).is_err(), "sharing does not remove the expanded-node limit");
}

/// A use shares its definition's node, but every walk reads the node's lists whole. One face set
/// with a long index list stayed under the node limit however often it was used, while its
/// walks read the list again each time: minutes of work for a file of a few megabytes.
#[test]
fn refuses_uses_that_repeat_too_many_tokens() {
    let model = |indices: usize, uses: usize| {
        let mut source =
            String::from("#VRML V2.0 utf8\nDEF long Shape { geometry IndexedFaceSet { coord Coordinate { point [ 0 0 0 ] } coordIndex [ ");
        source.push_str(&"-1 ".repeat(indices));
        source.push_str("] } }\n");
        source.push_str(&"USE long ".repeat(uses));
        source
    };
    // 200 uses of 400,000 indices repeat 80 million tokens, over the 64 million allowed.
    let error = read_vrml(model(400_000, 200).as_bytes(), "uses.wrl").unwrap_err();
    assert!(error.to_string().contains("tokens through USE"), "{error}");
    // A use inside a definition counts each time that definition is used.
    let nested = format!("{}DEF ten Group {{ children [ {} ] }}\n{}", model(400_000, 0), "USE long ".repeat(10), "USE ten ".repeat(20));
    let error = read_vrml(nested.as_bytes(), "nested.wrl").unwrap_err();
    assert!(error.to_string().contains("tokens through USE"), "{error}");
    // Uses under the limit read: one point for the definition and one for each use.
    assert_eq!(read_vrml(model(100_000, 50).as_bytes(), "uses.wrl").unwrap().positions.len(), 51);
}

#[test]
fn nested_definitions_reuse_the_same_nodes() {
    let source = "DEF box Shape { geometry Box {} } DEF group Group { children [ USE box USE box ] } USE group";
    let mut parser = Parser { tokens: tokenize(source).unwrap(), next: 0, nodes: 0, used: 0, defs: HashMap::new() };
    let shape = parser.node(0).unwrap().unwrap();
    let group = parser.node(0).unwrap().unwrap();
    let reused = parser.node(0).unwrap().unwrap();
    let children = group.nodes("children");
    assert_eq!(children.len(), 2);
    assert!(std::ptr::eq(children[0], children[1]));
    assert!(std::ptr::eq(shape.node("geometry").unwrap(), children[0].node("geometry").unwrap()));
    assert!(std::ptr::eq(group.field("children").unwrap(), reused.field("children").unwrap()));
}

/// A one-quad shape, 2 wide and 1 tall, inside the given `Transform` fields.
fn quad_in(fields: &str) -> VrmlMesh {
    let source = format!(
        "#VRML V2.0 utf8\nTransform {{ {fields} children [ Shape {{ geometry IndexedFaceSet {{ \
         coord Coordinate {{ point [ 0 0 0, 2 0 0, 2 1 0, 0 1 0 ] }} coordIndex [ 0, 1, 2, 3, -1 ] }} }} ] }}\n"
    );
    read_vrml(source.as_bytes(), "part.wrl").unwrap()
}

#[test]
fn a_transforms_centre_and_scale_orientation_are_honoured() {
    let has = |m: &VrmlMesh, want: Vec3| m.positions.iter().any(|p| (*p - want).len() < 1e-9);
    // Turned a quarter about Z around (1,0,0): (0,0,0) goes to (1,-1,0) and (2,1,0) to (0,1,0).
    let m = quad_in("center 1 0 0 rotation 0 0 1 1.5707963267948966");
    assert!(has(&m, Vec3::new(1.0, -1.0, 0.0)) && has(&m, Vec3::new(0.0, 1.0, 0.0)), "{:?}", m.positions);
    // A scale of 2 along x in a frame turned a quarter about Z is a stretch of the height: y doubles.
    let m = quad_in("scale 2 1 1 scaleOrientation 0 0 1 1.5707963267948966");
    assert!(has(&m, Vec3::new(2.0, 2.0, 0.0)) && has(&m, Vec3::new(0.0, 2.0, 0.0)), "{:?}", m.positions);
    // The centre is where the scale is about too: (0,0,0) stays 1 away from (1,0,0) along x, then doubles to 2 away.
    let m = quad_in("center 1 0 0 scale 2 1 1");
    assert!(has(&m, Vec3::new(-1.0, 0.0, 0.0)) && has(&m, Vec3::new(3.0, 1.0, 0.0)), "{:?}", m.positions);
}

#[test]
fn a_switch_draws_the_choice_that_which_choice_names() {
    let source = |which: &str| {
        format!(
            "#VRML V2.0 utf8\nSwitch {{ {which} choice [ Shape {{ geometry Box {{ size 1 1 1 }} }}, \
             Shape {{ geometry IndexedFaceSet {{ coord Coordinate {{ point [ 0 0 0, 1 0 0, 0 1 0 ] }} \
             coordIndex [ 0, 1, 2, -1 ] }} }} ] }}\n"
        )
    };
    let triangles = |which: &str| read_vrml(source(which).as_bytes(), "part.wrl").map(|m| m.triangles.len());
    assert_eq!(triangles("").unwrap(), 12, "without whichChoice the first, as before");
    assert_eq!(triangles("whichChoice -1").unwrap(), 12, "a negative one draws nothing in VRML; the first is kept");
    assert_eq!(triangles("whichChoice 0").unwrap(), 12);
    assert_eq!(triangles("whichChoice 1").unwrap(), 1, "the second choice");
    assert!(triangles("whichChoice 2").is_err(), "a choice the switch does not have draws nothing, so no geometry");
    for huge in ["whichChoice 600000", "whichChoice 1e300"] {
        assert!(triangles(huge).is_err(), "{huge}: a choice far past the last draws nothing, not the first");
    }
}

/// A `ROUTE` (three words), an `EXTERNPROTO` (which has no body) and a `PROTO` (whose interface may
/// hold a node of its own) draw nothing, and leave the shape after them as it is. A comma between
/// their parts is white space.
#[test]
fn a_route_or_a_prototype_leaves_the_shape_after_it() {
    let shape = "Shape { geometry Box { size 2 2 2 } }\n";
    for before in [
        "ROUTE clock.fraction_changed TO turn.set_fraction\n",
        "EXTERNPROTO Bolt [ field SFFloat length ] \"bolt.wrl\"\n",
        "EXTERNPROTO Bolt [ ] [ \"bolt.wrl\" \"http://example.com/bolt.wrl\" ]\n",
        "ROUTE clock.fraction_changed, TO, turn.set_fraction,\n",
        "EXTERNPROTO, Bolt, [ ], \"bolt.wrl\",\n",
        "PROTO Bolt, [ ], { Shape { geometry Box { size 3 3 3 } } }\n",
        "PROTO Bolt [ field SFNode head Sphere { } field SFFloat length 3 ] { Group { children [ Shape { geometry Sphere { } } ] } }\n",
    ] {
        let mesh = read_vrml(format!("#VRML V2.0 utf8\n{before}{shape}").as_bytes(), "part.wrl").unwrap();
        assert_eq!(mesh.triangles.len(), 12, "{before}");
        let both = read_vrml(format!("#VRML V2.0 utf8\n{shape}{before}{shape}").as_bytes(), "part.wrl").unwrap();
        assert_eq!(both.triangles.len(), 24, "{before}");
    }
}

#[test]
fn utf8_bom_is_ignored_in_vrml_header_and_root_nodes() {
    let v1 = b"\xEF\xBB\xBF#VRML V1.0 ascii\nSeparator { Cube {} }\n";
    let err = read_vrml(v1, "old.wrl").unwrap_err().to_string();
    assert!(err.contains("VRML 1.0 models are not supported"), "{err}");

    let plain = b"Shape { geometry Box { size 2 2 2 } }\n";
    let mut with_bom = b"\xEF\xBB\xBF".to_vec();
    with_bom.extend_from_slice(plain);
    let a = read_vrml(plain, "box.wrl").unwrap();
    let b = read_vrml(&with_bom, "box.wrl").unwrap();
    assert_eq!(a.positions, b.positions);
    assert_eq!(a.triangles, b.triangles);
}
