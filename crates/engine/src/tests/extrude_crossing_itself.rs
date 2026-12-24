use super::*;

/// #39380: a cubic with a very short handle can cross the outline's next curve a hair from their
/// corner: here 3e-5 mm and 6e-3 mm from it. Extrude took the inside of the prism for its outside
/// there and made a body with no volume, without a word. Now it says so, or, where the outline is
/// turned and the inside is found, makes the outline's volume.
#[test]
fn an_outline_crossing_itself_beside_a_corner_never_extrudes_to_a_body_without_volume() {
    type Pieces = [&'static [[f64; 2]]];
    // The first is refused for its tight curve (Bad CurveCusp), but came out with no volume where
    // that curve was cut in two beside its end. The second did in 0.71.0 too.
    let outlines: [&Pieces; 2] = [
        &[
            &[[7.649, 1.828], [0.73, 8.83]],
            &[[0.73, 8.83], [12.239, 17.892]],
            &[[12.239, 17.892], [12.228, 17.899], [16.107, 9.461], [18.64, 7.057]],
            &[[18.64, 7.057], [15.387, 4.553], [10.808, 4.696], [7.649, 1.828]],
        ],
        &[
            &[[18.794, 8.295], [18.758, 8.129], [13.725, 12.821], [11.504, 14.813]],
            &[[11.504, 14.813], [7.14, 14.52]],
            &[[7.14, 14.52], [3.629, 8.764]],
            &[[3.629, 8.764], [4.679, 6.799], [4.953, 4.79], [6.314, 2.769]],
            &[[6.314, 2.769], [8.919, 2.882], [11.048, 2.251], [12.923, 1.014]],
            &[[12.923, 1.014], [14.276, 3.343], [16.309, 5.788], [18.794, 8.295]],
        ],
    ];
    // The area by Green's theorem, half the sum of the integrals of x dy - y dx: a line gives its
    // ends' cross product, and a cubic with control points p0..p3 gives
    // (6 p0xp1 + 3 p0xp2 + p0xp3 + 3 p1xp2 + 3 p1xp3 + 6 p2xp3) / 10.
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    let twice = |c: &[[f64; 2]]| match *c {
        [a, b] => cross(a, b),
        [a, b, c, d] => {
            let near = 6.0 * cross(a, b) + 3.0 * cross(a, c) + cross(a, d);
            (near + 3.0 * cross(b, c) + 3.0 * cross(b, d) + 6.0 * cross(c, d)) / 10.0
        }
        _ => f64::NAN,
    };
    for (i, outline) in outlines.iter().enumerate() {
        let area = (outline.iter().map(|c| twice(c)).sum::<f64>() / 2.0).abs();
        for (turn, distance) in [(0, 2.0), (1, 2.0), (2, 2.0), (3, 2.0), (0, -2.0)] {
            let at = format!("outline {i}, {turn} quarter turns, {distance} mm");
            let turned = |p: [f64; 2]| (0..turn).fold(p, |[x, y], _| [-y, x]);
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            for piece in *outline {
                let points: Vec<_> = piece.iter().map(|&p| turned(p)).collect();
                let command = if points.len() == 2 { "sketch.line" } else { "sketch.spline.control_point" };
                run(&mut s, command, json!({ "points": points }));
            }
            run(&mut s, "sketch.finish", json!({}));
            let extruded = s.execute("solid.extrude", &json!({"distance": distance, "operation": "new"}));
            if turn == 0 {
                let said = extruded.as_ref().expect_err(&at).to_string();
                assert!(i == 0 || said.contains("the profile crosses itself beside a corner"), "{at}: {said}");
            }
            if extruded.is_err() {
                continue;
            }
            let measured = run(&mut s, "inspect.measure", json!({}));
            let bodies = measured["bodies"].as_array().unwrap();
            assert_eq!(bodies.len(), 1, "{at}: {measured}");
            assert_eq!(bodies[0]["closed"], true, "{at}: {measured}");
            // The bound is the 1e-6 mm modelling tolerance over the solid's area, under 600 mm^2.
            let volume = bodies[0]["volume_mm3"].as_f64().unwrap();
            assert!((volume - 2.0 * area).abs() < 6e-4, "{at}: {volume} vs {} mm^3", 2.0 * area);
        }
    }
}

/// The second outline above, extruded and saved by 0.71.0 with its body of no volume. It opens
/// as it was saved; the rebuild says that Extrude refuses it now, and the saved body stays.
#[test]
fn a_body_without_volume_saved_by_0_71_0_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-crossing-itself-at-a-corner-0.71.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let bodies = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(bodies(&opened), ["T"], "shown as 0.71.0 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("the profile crosses itself beside a corner"), "{said}");
    assert_eq!(bodies(&opened), ["T"], "kept as saved: {said}");
}
