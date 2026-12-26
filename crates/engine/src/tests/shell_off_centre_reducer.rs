use super::*;

/// A pipe of radius 12.407 with a loft on its end to a circle of radius 10.055 off its axis.
fn reducer() -> Session {
    let mut s = Session::default();
    for (name, z, center, radius) in [("P", 0.0, [0.0, 0.0], 12.407), ("R", 16.005, [0.0, 0.0], 12.407), ("O", 34.455, [8.836, 0.553], 10.055)] {
        let plane = json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": center, "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": 16.005, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "R"}, {"sketch": "O"}], "operation": "join", "targets": ["A"]}));
    s
}

/// #39539: closing the narrow gaps in the inset's loops made a shell the check refuses, and the
/// ways that build this one were no longer tried.
///
/// The wall lies between the outer faces and the same faces moved in by `wall`. The area of the
/// layers between them changes evenly with their depth but for a term in the depth squared, so the
/// volume is the mean of the outer and the inner area times the wall. That term is about the wall
/// over the pipe's radius, squared: 2.4e-4 here.
#[test]
fn a_thin_shell_of_an_off_centre_reducer_builds() {
    let area = |s: &mut Session| s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["area_mm2"].as_f64().unwrap();
    let wall = 0.193;
    let mut s = reducer();
    let outer = area(&mut s);
    run(&mut s, "solid.shell", json!({"body": "A", "faces": [], "thickness": wall}));
    let (both, got) = (area(&mut s), volume(&mut s));
    let inner = both - outer;
    assert!(inner > 0.9 * outer && inner < outer, "a cavity of {inner} inside {outer}");
    let want = wall * both / 2.0;
    assert!(rel(got, want) < 2.4e-4, "{got}, not {want}");
}
