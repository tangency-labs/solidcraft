use super::*;

/// The volume of the one body that `commands` leave, or the error of the first that fails.
fn volume_of(commands: &[(&str, Value)]) -> std::result::Result<f64, String> {
    let mut s = Session::default();
    for (id, params) in commands {
        s.execute(id, params).map_err(|e| format!("{id}: {e}"))?;
    }
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    Ok(bodies[0]["volume_mm3"].as_f64().unwrap())
}

/// A plate whose side dips by 0.0057 into the box it stands on, joined to it: 0.72.0 built it, and
/// #37951 made the join fail ("the union deleted face 0"). The dip lies in the box, so the body is
/// the box, 11 by 5 by 4, and the plate's 9 by 3 by 2 above it.
#[test]
fn a_plate_that_dips_a_hair_into_its_box_joins_again() {
    let volume = solidcraft_kernel::rigor::following_designs(|| {
        volume_of(&[
            ("sketch.create", json!({"plane": "XY", "name": "S"})),
            (
                "sketch.spline.control_knots",
                json!({"points": [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [3.0, 0.0], [4.0, -0.009530808300771689], [5.0, 0.0], [6.0, -0.0017743692473309886], [7.0, 0.0], [8.0, 0.0], [9.0, 0.0]], "degree": 4, "knots": [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 6.0, 6.0, 6.0, 6.0]}),
            ),
            ("sketch.line", json!({"points": [[0.0, 0.0], [0, 3], [9.0, 3], [9.0, 0.0]]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 2, "operation": "new", "body_name": "Plate"})),
            ("solid.box", json!({"corner": [-1, -5, -1], "length": 11, "width": 5, "height": 4, "operation": "new", "body_name": "Box"})),
            ("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "join"})),
        ])
    });
    assert!(volume.as_ref().is_ok_and(|v| (v - 274.0).abs() < 1e-5), "{volume:?}");
}

/// A plate whose side runs almost flush with the top of the box cut from it (#41007): 0.032 below it at
/// the deepest, and above it by 0.000024 at the most from x = 6 on. What is left is the plate above the
/// box, 0.5 times 33 less the integral of the spline where it is above 0, 0.0000379.
#[test]
fn a_plate_almost_flush_with_the_box_cut_from_it_is_cut() {
    let volume = solidcraft_kernel::rigor::following_designs(|| {
        volume_of(&[
            ("sketch.create", json!({"plane": "XY", "name": "S"})),
            (
                "sketch.spline.control_knots",
                json!({"points": [[0.0, -0.002434008802151851], [1.0, -0.002434008802151851], [2.0, 0.0], [3.0, 0.0002977455126412511], [4.0, -0.04853778145930643], [5.0, 0.0], [6.0, 0.0], [7.0, 0.0], [8.0, 3.628486467719941e-05], [9.0, 0.0], [10.0, 0.0], [11.0, 0.0]], "degree": 3, "knots": [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 9.0, 9.0, 9.0]}),
            ),
            ("sketch.line", json!({"points": [[0.0, -0.002434008802151851], [0, 3], [11.0, 3], [11.0, 0.0]]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 0.5, "operation": "new", "body_name": "Plate"})),
            ("solid.box", json!({"corner": [-1, -5, -1], "length": 13, "width": 5, "height": 2.5, "operation": "new", "body_name": "Box"})),
            ("solid.combine", json!({"target": "Plate", "tools": ["Box"], "operation": "cut"})),
        ])
    });
    assert!(volume.as_ref().is_ok_and(|v| (v - 16.499_981).abs() < 5e-5), "{volume:?}");
}

/// Beads swept along a helix on a cylinder, one cut and one joined: 0.72.0 built both, and #35339 made
/// them fail. The volumes are the cylinder's and what the profile sweeps on one side of its wall,
/// `turns * integral of ((R + x) cos a + (pitch / 2 pi) sin a) dA`, `a` the helix's rise. The path
/// follows the helix to 0.003 and the profile is 2.2 across, so over 283 and 97 long the volumes may be off by
/// 1.9 and 0.64 at the most.
#[test]
fn beads_along_a_helix_are_cut_and_joined_again() {
    let (cut, joined) = solidcraft_kernel::rigor::following_designs(|| {
        let cut = volume_of(&[
            ("solid.cylinder", json!({"radius": 24.75, "height": 9.8736, "operation": "new", "name": "core"})),
            ("sketch.create3d", json!({"name": "helix"})),
            (
                "sketch.equation_curve",
                json!({"sketch": "helix", "x": "24.75 * cos(t * 360)", "y": "24.75 * sin(t * 360)", "z": "1.3 + 4 * t", "start": 0, "end": 1.818391622026752, "tolerance": 0.003}),
            ),
            ("construct.plane.along_path", json!({"name": "p0", "path": {"curve": "w1", "sketch": "helix"}, "t": 0})),
            ("sketch.create", json!({"plane": "p0", "name": "profile"})),
            ("sketch.arc.three_point", json!({"start": [0, -1.1], "through": [-1.2, 0], "end": [0, 1.1], "connect": true})),
            ("sketch.line", json!({"points": [[0, 1.1], [0.5, 1.1], [0.5, -1.1], [0, -1.1]], "closed": false, "connect": true})),
            ("sketch.finish", json!({})),
            (
                "solid.sweep",
                json!({"sketch": "profile", "path_sketch": "helix", "path": [{"curve": "w1", "sketch": "helix"}], "operation": "cut", "orientation": [0, 0, 1], "name": "bead"}),
            ),
        ]);
        let joined = volume_of(&[
            ("solid.cylinder", json!({"radius": 36.491, "height": 4.7203, "operation": "new", "name": "core"})),
            ("sketch.create3d", json!({"name": "helix"})),
            (
                "sketch.equation_curve",
                json!({"sketch": "helix", "x": "36.491 * cos(t * 360)", "y": "36.491 * sin(t * 360)", "z": "1.3 + 5 * t", "start": 0, "end": 0.4240635755503118, "tolerance": 0.003}),
            ),
            ("construct.plane.along_path", json!({"name": "p0", "path": {"curve": "w1", "sketch": "helix"}, "t": 0})),
            ("sketch.create", json!({"plane": "p0", "name": "profile"})),
            ("sketch.arc.three_point", json!({"start": [0, -1.1], "through": [-1.2, 0], "end": [0, 1.1], "connect": true})),
            ("sketch.line", json!({"points": [[0, 1.1], [0.5, 1.1], [0.5, -1.1], [0, -1.1]], "closed": false, "connect": true})),
            ("sketch.finish", json!({})),
            (
                "solid.sweep",
                json!({"sketch": "profile", "path_sketch": "helix", "path": [{"curve": "w1", "sketch": "helix"}], "operation": "join", "orientation": [0, 0, 1], "name": "bead"}),
            ),
        ]);
        (cut, joined)
    });
    assert!(cut.as_ref().is_ok_and(|v| (v - 18692.936).abs() < 0.2), "{cut:?}");
    assert!(joined.as_ref().is_ok_and(|v| (v - 19956.136).abs() < 0.2), "{joined:?}");
}
