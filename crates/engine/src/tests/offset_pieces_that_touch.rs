//! A face moved on a body whose separate pieces already lie on each other (#41357).

use super::*;
use solidcraft_derive::json;

/// The body `part` of the STEP file `file`, two boxes in one body of which the second one's end lies on
/// the first one's side, with a slot cut into the first from that side on.
fn slotted(file: &str, corner: [f64; 3], size: [f64; 3]) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let [length, width, height] = size;
    run(&mut s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": height, "operation": "cut", "targets": ["part"]}));
    s
}

/// The one body's volume, whether it is closed, and how many closed skins it has.
fn part(s: &mut Session) -> (f64, bool, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    let b = &bodies[0];
    (b["volume_mm3"].as_f64().unwrap_or(f64::NAN), b["closed"] == json!(true), b["kernel"]["shells"].as_u64().unwrap())
}

/// #41357: `two-touching-boxes-one-body.step` holds the boxes (8.427, 0, 0) to (17.508, 3.068, 11.507) and
/// (0, 0, 0) to (8.427, 3.068, 4.927) as one body. The slot is 1.377 deep and goes from z 2.082 to
/// 4.36 through the first one's 9.081. Its floor moved up, or its ceiling down, fills 1.377 x 9.081 a
/// mm; the other way it takes as much. 2.2 deep, the slot passes the middle of the second one's end. Transform Face was refused where it fills: joined with what the
/// face swept, the two boxes became one and had a face that runs along itself. They stay two.
#[test]
fn a_slot_is_filled_beside_a_piece_that_lies_on_the_moved_one() {
    for depth in [1.377, 2.2] {
        let start = 9.081 * 3.068 * 11.507 + 8.427 * 3.068 * 4.927 - 9.081 * depth * 2.278;
        for (face, up) in [([16.8714, 0.6365, 2.082], 1.0), ([16.8714, 0.7404, 4.36], -1.0)] {
            for d in [0.25, 1.0, -0.25] {
                for (command, params) in [
                    ("solid.transform_face", json!({"body": "part", "face": face, "translate": [0, 0, up * d]})),
                    ("solid.offset_face", json!({"body": "part", "faces": [face], "distance": d})),
                ] {
                    let what = format!("{command} {face:?} by {d}, {depth} deep");
                    let mut s = slotted("two-touching-boxes-one-body.step", [8.427, 0.0, 2.082], [9.559, depth, 2.278]);
                    assert!(rel(part(&mut s).0, start) < 1e-9, "{what}, the slot: {}", part(&mut s).0);
                    run(&mut s, command, params);
                    let (got, closed, skins) = part(&mut s);
                    let want = start + depth * 9.081 * d;
                    assert!(rel(got, want) < 1e-9, "{what}: {got} not {want}");
                    assert!(closed && skins == 2, "{what}: closed {closed}, {skins} skins");
                }
            }
        }
    }
}

/// #41357: the same with a second box whose end lies only partly beside the slot, (0, 0.929, 0) to
/// (6.263, 5.739, 5.635) on (6.263, 0, 0) to (13.742, 6.588, 9.459), the slot 2.197 deep from z 3.038 to
/// 4.544. The slot's ceiling moved down 0.25 came out as an open body without a volume in 0.73.0, and
/// nothing said so. It is the solid with 2.197 x 7.479 x 0.25 more.
#[test]
fn a_face_moved_beside_a_piece_that_lies_on_part_of_it_leaves_no_open_body() {
    let start = 7.479 * 6.588 * 9.459 + 6.263 * 4.81 * 5.635 - 7.479 * 2.197 * 1.506;
    let mut s = slotted("two-boxes-touching-in-part-one-body.step", [6.263, 0.0, 3.038], [7.979, 2.197, 1.506]);
    assert!(rel(part(&mut s).0, start) < 1e-9, "the slot: {}", part(&mut s).0);
    run(&mut s, "solid.transform_face", json!({"body": "part", "face": [11.3025, 1.1095, 4.544], "translate": [0, 0, -0.25]}));
    let want = start + 2.197 * 7.479 * 0.25;
    let (got, closed, _) = part(&mut s);
    assert!(closed && rel(got, want) < 1e-9, "{got} not {want}, closed {closed}");
}

/// `boxes`, each by its lowest and highest corner, as one body of closed shells in a STEP file.
fn boxes_as_step(boxes: &[[[f64; 3]; 2]]) -> String {
    use std::fmt::Write as _;
    let mut t = String::from(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('p','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n\
         #1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n\
         #3=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n\
         #4=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-7),#1,'','');\n\
         #5=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#4))\
         GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3))REPRESENTATION_CONTEXT('',''));\n",
    );
    let mut last = 5;
    let mut put = |t: &mut String, entity: String| {
        last += 1;
        writeln!(t, "#{last}={entity};").unwrap();
        last
    };
    // A box's faces: the axis across it and its side, the axis its plane's x runs along, and its
    // rim. Corner `c` is at the high end along x, y, z where its bit 0, 1, 2 is set.
    let sides = [
        (2, -1.0, 0, [(0, 2), (2, 3), (1, 3), (0, 1)]),
        (2, 1.0, 0, [(4, 5), (5, 7), (6, 7), (4, 6)]),
        (1, -1.0, 0, [(0, 1), (1, 5), (4, 5), (0, 4)]),
        (1, 1.0, 0, [(2, 6), (6, 7), (3, 7), (2, 3)]),
        (0, -1.0, 1, [(0, 4), (4, 6), (2, 6), (0, 2)]),
        (0, 1.0, 1, [(1, 3), (3, 7), (5, 7), (1, 5)]),
    ];
    let triple = |p: [f64; 3]| format!("({:?},{:?},{:?})", p[0], p[1], p[2]);
    let unit = |i: usize, s: f64| triple(std::array::from_fn(|j| if i == j { s } else { 0.0 }));
    let mut shells = Vec::new();
    for [low, high] in boxes {
        let at = |c: usize| triple(std::array::from_fn(|i| if c >> i & 1 == 1 { high[i] } else { low[i] }));
        let corners: Vec<usize> = (0..8)
            .map(|c| {
                let p = put(&mut t, format!("CARTESIAN_POINT('',{})", at(c)));
                put(&mut t, format!("VERTEX_POINT('',#{p})"))
            })
            .collect();
        let mut edges = std::collections::BTreeMap::new();
        let mut faces = Vec::new();
        for (across, side, x, rim) in sides {
            let mut used = Vec::new();
            for (i, (a, b)) in rim.into_iter().enumerate() {
                let edge = *edges.entry((a, b)).or_insert_with(|| {
                    let d = put(&mut t, format!("DIRECTION('',{})", unit((b - a) / 2, 1.0)));
                    let v = put(&mut t, format!("VECTOR('',#{d},1.)"));
                    let p = put(&mut t, format!("CARTESIAN_POINT('',{})", at(a)));
                    let line = put(&mut t, format!("LINE('',#{p},#{v})"));
                    put(&mut t, format!("EDGE_CURVE('',#{},#{},#{line},.T.)", corners[a], corners[b]))
                });
                let way = if i < 2 { ".T." } else { ".F." };
                used.push(format!("#{}", put(&mut t, format!("ORIENTED_EDGE('',*,*,#{edge},{way})"))));
            }
            let rim_loop = put(&mut t, format!("EDGE_LOOP('',({}))", used.join(",")));
            let bound = put(&mut t, format!("FACE_OUTER_BOUND('',#{rim_loop},.T.)"));
            let p = put(&mut t, format!("CARTESIAN_POINT('',{})", at(rim[0].0)));
            let normal = put(&mut t, format!("DIRECTION('',{})", unit(across, side)));
            let x = put(&mut t, format!("DIRECTION('',{})", unit(x, 1.0)));
            let place = put(&mut t, format!("AXIS2_PLACEMENT_3D('',#{p},#{normal},#{x})"));
            let plane = put(&mut t, format!("PLANE('',#{place})"));
            faces.push(format!("#{}", put(&mut t, format!("ADVANCED_FACE('',(#{bound}),#{plane},.T.)"))));
        }
        shells.push(format!("#{}", put(&mut t, format!("CLOSED_SHELL('',({}))", faces.join(",")))));
    }
    let app = put(&mut t, "APPLICATION_CONTEXT('automotive design')".into());
    let context = put(&mut t, format!("PRODUCT_CONTEXT('',#{app},'mechanical')"));
    let product = put(&mut t, format!("PRODUCT('Import','Import','',(#{context}))"));
    let formation = put(&mut t, format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
    let stage = put(&mut t, format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"));
    let definition = put(&mut t, format!("PRODUCT_DEFINITION('design','',#{formation},#{stage})"));
    let shape = put(&mut t, format!("PRODUCT_DEFINITION_SHAPE('','',#{definition})"));
    let model = put(&mut t, format!("SHELL_BASED_SURFACE_MODEL('',({}))", shells.join(",")));
    let held = put(&mut t, format!("MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#{model}),#5)"));
    put(&mut t, format!("SHAPE_DEFINITION_REPRESENTATION(#{shape},#{held})"));
    t + "ENDSEC;\nEND-ISO-10303-21;\n"
}

/// #44810: a face of an imported body of boxes that lie face to face moves, whichever box it is
/// on. The volumes by hand: the boxes', and what the moved face sweeps.
#[test]
fn a_face_of_an_imported_body_of_boxes_face_to_face_moves() {
    let dir = tempfile::tempdir().unwrap();
    let cube = [[0.0, 0.0, 0.0], [20.0, 20.0, 20.0]];
    let on_top = |x: f64| [[0.0, 0.0, 20.0], [x, 20.0, 40.0]];
    let low = [[7.42, 20.0, 10.59], [22.0, 38.83, 33.68]];
    let left = [[-22.61, 0.0, 0.0], [0.0, 20.0, 20.0]];
    let cases = [
        (vec![cube, on_top(18.59)], "solid.transform_face", json!({"face": [10, 20, 10], "translate": [0, 4.28, 0]}), 17148.0),
        (vec![cube, on_top(9.8)], "solid.transform_face", json!({"face": [0, 10, 20.4], "translate": [3.3, 0, 0]}), 10600.0),
        (vec![low, on_top(20.25), cube], "solid.transform_face", json!({"face": [10, 0, 19.6], "translate": [0, 3.59, 0]}), 21003.1609),
        (
            vec![low, on_top(20.25), cube],
            "solid.transform_face",
            json!({"face": [10, 0, 19.6], "axis": [0, 0, 1], "origin": [0, 0, 10], "angle": 4.96}),
            22092.02,
        ),
        (
            vec![cube, [[20.0, 7.08, 11.82], [38.59, 24.85, 24.85]], on_top(18.81)],
            "solid.transform_face",
            json!({"face": [20, 13.54, 22.425], "axis": [0, 0, 1], "origin": [20, 7.08, 18.335], "angle": -6.06}),
            19609.981,
        ),
        (
            vec![on_top(23.46), cube, [[20.0, 0.0, 0.0], [29.26, 20.0, 20.0]]],
            "solid.transform_face",
            json!({"face": [26.36, 10, 20], "translate": [0, 0, -4.01]}),
            20345.348,
        ),
        (
            vec![[[20.0, 5.19, 0.0], [29.41, 16.87, 20.0]], on_top(9.72), cube],
            "solid.transform_face",
            json!({"face": [24.705, 11.03, 20], "axis": [0, 1, 0], "origin": [20, 11.03, 20], "angle": -3.4}),
            14116.8986,
        ),
        (
            vec![on_top(23.5), cube, [[1.93, 20.0, 1.95], [8.85, 29.64, 13.49]]],
            "solid.transform_face",
            json!({"face": [14.425, 20, 7.72], "axis": [0, 0, 1], "origin": [0, 20, 10], "angle": -7.87}),
            17616.9083,
        ),
        (vec![cube, on_top(18.39)], "solid.transform_face", json!({"face": [0, 10, 20.4], "translate": [6.1, 0, 0]}), 12916.0),
        (
            vec![cube, on_top(18.39)],
            "solid.transform_face",
            json!({"face": [0, 10, 20.4], "axis": [0, 0, 1], "origin": [0, 0, 30], "angle": -5.36}),
            14980.706,
        ),
        (vec![cube, left, on_top(8.02)], "solid.offset_face", json!({"faces": [[-11.305, 10, 0]], "distance": -6.78}), 17186.084),
        (
            vec![cube, left, on_top(8.02)],
            "solid.transform_face",
            json!({"face": [4.01, 20, 30], "axis": [0, 0, 1], "origin": [0, 20, 30], "angle": -3.37}),
            20214.1246,
        ),
        (
            vec![on_top(12.59), [[20.0, 4.2, 0.0], [41.64, 11.09, 20.0]], cube],
            "solid.draft",
            json!({"faces": [[12.59, 10, 30]], "angle": 2.85, "neutral": {"origin": [6.295, 10, 20], "normal": [0, 0, 1]}, "pull": [0, 0, 1]}),
            15818.8602,
        ),
        // (these six the first try builds, the ones above the second, its rays as narrow as asked)
        (
            vec![[[0.0, 0.0, 20.0], [8.33, 20.0, 40.0]], [[0.0, 20.0, 0.0], [9.39, 40.0, 20.0]], cube],
            "solid.offset_face",
            json!({"faces": [[14.695, 20, 10.0]], "distance": -6.48}),
            12496.0,
        ),
        (
            vec![[[0.0, 0.0, 20.0], [8.33, 20.0, 40.0]], [[0.0, 20.0, 0.0], [9.39, 40.0, 20.0]], cube],
            "solid.transform_face",
            json!({"face": [14.695, 20, 10.0], "translate": [0, -4.5, 0]}),
            13288.0,
        ),
        (
            vec![[[0.0, 0.0, 20.0], [8.33, 20.0, 40.0]], [[0.0, 20.0, 0.0], [9.39, 40.0, 20.0]], cube],
            "solid.transform_face",
            json!({"face": [14.165, 10.0, 20], "axis": [0, 1, 0], "origin": [0, 10.0, 20], "angle": 3.39}),
            14851.056800347,
        ),
        (
            vec![[[0.0, 0.0, 20.0], [22.18, 20.0, 40.0]], [[-9.36, 0.0, 0.0], [0.0, 20.0, 20.0]], cube],
            "solid.transform_face",
            json!({"face": [10.0, 10.0, 0], "translate": [0, 0, 4.94]}),
            18640.0,
        ),
        (
            vec![[[0.0, 0.0, 20.0], [22.18, 20.0, 40.0]], [[-9.36, 0.0, 0.0], [0.0, 20.0, 20.0]], cube],
            "solid.transform_face",
            json!({"face": [10.0, 10.0, 0], "axis": [0, 1, 0], "origin": [0, 10.0, 0], "angle": 6.0}),
            21036.416941063,
        ),
        (
            vec![[[0.0, 0.0, 20.0], [12.59, 20.0, 40.0]], [[20.0, 4.2, 0.0], [41.64, 11.09, 20.0]], cube],
            "solid.offset_face",
            json!({"faces": [[0, 10.0, 30.0]], "distance": -2.05}),
            15197.992,
        ),
    ];
    let mut off = Vec::new();
    for (i, (boxes, command, params, right)) in cases.into_iter().enumerate() {
        let path = dir.path().join(format!("{i}.step"));
        std::fs::write(&path, boxes_as_step(&boxes)).unwrap();
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let before: f64 = boxes.iter().map(|[a, b]| (0..3).map(|i| b[i] - a[i]).product::<f64>()).sum();
        let imported = volume(&mut s);
        assert!(rel(imported, before) < 1e-9, "{i}: {imported} for {before}");
        match s.execute(command, &params) {
            Ok(_) => {
                let got = volume(&mut s);
                if rel(got, right) >= 1e-7 {
                    off.push(format!("{i}: {got} for {right}"));
                }
            }
            Err(e) => off.push(format!("{i}: {e}")),
        }
    }
    assert!(off.is_empty(), "{}", off.join("\n"));
}
