use super::*;
use cad_values::Vec3;
use solidcraft_derive::json;

/// A plate over straight sides and one spline side, its sides leaning out by `taper`: the spline
/// side runs on along its end tangents to the sides beside it, a narrow flat triangle at each of
/// its two corners.
fn plate(sides: &[[f64; 2]], spline: &[[f64; 2]], height: f64, taper: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": sides}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": spline}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": height, "taper": taper, "body_name": "B"}));
    s
}

/// The plate of the first case below.
fn first_plate() -> Session {
    plate(
        &[[0.0, 28.668], [0.0, 0.0], [93.309, 0.0], [93.309, 28.668]],
        &[[93.309, 28.668], [65.316, 38.388], [27.993, 36.462], [0.0, 28.668]],
        27.681,
        "3 deg",
    )
}

/// #42395: plates with a spline side whose corner triangles are so narrow that a wall covers them
/// inside, open at the top. At these walls each was refused ("the walls offset from this body do not
/// close into a solid"), but the last, the first plate at 1.703 mm: that one is made without joining
/// a triangle to the spline side, and stays as it was.
///
/// The volumes by hand, from the outline alone: at height `z` the outside is the outline moved out
/// by `z tan a`, the inside, from `z = wall` up, by `z tan a - wall / cos a`, the straight sides
/// and the end tangents of the spline (a natural cubic over its chord lengths) run on to where they
/// meet. The areas between the two, integrated over the height.
#[test]
fn a_wall_that_covers_the_flat_corners_beside_a_spline_side_shells() {
    let mut cases = vec![(first_plate(), [46.0, 4.0, 27.681], 0.4, 4_070.457_608)];
    cases.push((
        plate(
            &[[0.0, 42.144], [0.0, 0.0], [36.147, 0.0], [90.368, 0.0], [90.368, 42.144]],
            &[[90.368, 42.144], [63.258, 52.416], [27.11, 51.45], [0.0, 42.144]],
            18.267,
            "2 deg",
        ),
        [45.0, 6.0, 18.267],
        0.7465,
        6_877.737_555,
    ));
    cases.push((
        plate(
            &[[0.0, 23.027], [0.0, 0.0], [9.84, 0.0], [24.599, 0.0], [24.599, 23.027]],
            &[[24.599, 23.027], [17.219, 26.497], [7.38, 23.4], [0.0, 23.027]],
            5.77,
            "1 deg",
        ),
        [12.0, 3.0, 5.77],
        0.0541,
        62.615_945,
    ));
    cases.push((
        plate(
            &[[0.0, 123.107], [36.446, 0.0], [329.932, 0.0], [366.378, 123.107]],
            &[[366.378, 123.107], [256.465, 139.047], [109.913, 147.07], [0.0, 123.107]],
            67.634,
            "8 deg",
        ),
        [183.0, 18.0, 67.634],
        3.5498,
        382_647.259_293,
    ));
    cases.push((
        plate(
            &[[0.0, 21.219], [0.0, 0.0], [25.754, 0.0], [25.754, 21.219]],
            &[[25.754, 21.219], [18.028, 26.07], [7.726, 26.77], [0.0, 21.219]],
            9.818,
            "2 deg",
        ),
        [12.0, 3.0, 9.818],
        0.4845,
        755.084_019,
    ));
    cases.push((first_plate(), [46.0, 4.0, 27.681], 1.703, 16_581.211_205));
    for (mut s, top, wall, right) in cases {
        run(&mut s, "solid.shell", json!({"body": "B", "faces": [top], "thickness": wall}));
        let got = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - right).abs() < 1e-7 * right, "{wall} mm: {got}, want {right}");
    }
}

/// #42395: at a wall of 0.4 mm the corner triangles are one face with the spline side, but only while
/// the hollow is made: the shelled plate has every outside face it had, two triangles at each of its
/// four corners among them, and the walls of the hollow are named after the plate's. At 1.703 mm the
/// plate is made without that, and its 23 faces have the same names, letter for letter.
///
/// The hollow's walls along the three straight sides carry the name of a triangle beside that side,
/// not `inner(side:l1)`, so they and those triangles are told apart by the faces beside them.
#[test]
fn a_shelled_plate_keeps_the_names_of_its_flat_corners() {
    let names = |s: &mut Session| -> Vec<String> {
        let faces = run(s, "model.faces", json!({"body": "B"}));
        let mut names: Vec<String> = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect();
        names.sort();
        names
    };
    for wall in [0.4, 1.703] {
        let mut s = first_plate();
        let outside = names(&mut s);
        assert_eq!(outside.len(), 16, "two caps, three straight sides, three pieces of the spline side, two triangles at each corner: {outside:?}");
        let extrude = format!("F{}:", s.doc.features.last().unwrap().id);
        run(&mut s, "solid.shell", json!({"body": "B", "faces": [[46, 4, 27.681]], "thickness": wall}));
        let shell = format!("F{}:", s.doc.features.last().unwrap().id);
        let inner = |face: &str| format!("{shell}inner({extrude}{face})");
        // A triangle and the straight side beside it; the hollow's other faces beside that side's wall.
        let twice = [
            ("face:1", "side:l3", vec![inner("side:s1#3"), inner("start")]),
            ("face:7", "side:l1", vec![inner("side:s1#1"), inner("start")]),
            ("face:10", "side:l2", vec![inner("start")]),
        ];
        let mut want: Vec<String> =
            outside.iter().filter(|name| !twice.iter().any(|(face, ..)| **name == format!("{extrude}{face}"))).cloned().collect();
        assert_eq!(want.len(), 13, "{outside:?}");
        for (face, side, walls) in twice {
            want.push(format!("{extrude}{face}#[{extrude}{side}]"));
            want.push(format!("{extrude}{face}#[{}]", walls.join(",")));
        }
        want.extend(["side:s1#1", "side:s1#2", "side:s1#3", "start"].map(inner));
        want.sort();
        assert_eq!(names(&mut s), want, "{wall} mm");
    }
}

/// #42395: an axis on the edge between a corner triangle and the straight side beside it, saved
/// after a wall of 0.4 mm, whose hollow has the triangle and the spline side as one face, finds that
/// edge again when the design is opened and given 1.703 mm, where the hollow is made without that,
/// and 0.4 mm again.
///
/// The edge runs from the outline's corner (0, 28.668, 0) to the top, at z = 27.681. The straight
/// side is moved out by 27.681 tan 3 degrees = 1.450700 there, and so is the spline side's end
/// tangent, which meets it at y = 29.737525.
#[test]
fn an_axis_on_the_edge_of_a_flat_corner_finds_it_again_in_a_saved_design() {
    let mut s = first_plate();
    run(&mut s, "solid.shell", json!({"body": "B", "faces": [[46, 4, 27.681]], "thickness": 0.4}));
    let shell = s.doc.features.last().unwrap().id;
    let corner = Vec3::new(0.0, 28.668, 0.0);
    let along = Vec3::new(-1.450_700, 1.069_525, 27.681);
    let middle = corner + along * 0.5;
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [middle.x, middle.y, middle.z]}, "name": "Corner"}));
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for wall in [1.703, 0.4] {
        run(&mut s, "timeline.edit", json!({"feature": shell, "set": {"thickness": wall}}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{wall} mm: {:?}", s.model.results);
        let state = s.model.state();
        let axis = state.construct.iter().find(|c| c.name == "Corner").map(|c| c.geom.clone()).unwrap();
        let solidcraft_doc::construct::ConstructGeom::Axis { origin, dir } = axis else { panic!("{axis:?}") };
        for at in [corner, corner + along] {
            let off = (at - origin).cross(dir).len() / dir.len();
            assert!(off < 1e-5, "{wall} mm: the axis passes {at:?} at {off}");
        }
    }
}
