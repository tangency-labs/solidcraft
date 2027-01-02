use super::*;

/// The design of `trim-three-kept-end-short-0.75.0.sc` and `trim-three-kept-end-short-0.76.0.sc`: along y = 2…8 an arch of radius 5 about
/// z = 1, from (5, 1) over the top and down through the floor to 30° below its middle; the floor
/// z = 0 from x = −20 to 20; and the wall x = 0 from z = −3 to 10. The arch is trimmed with the
/// other two and extended, keeping its right half, the floor under that and the wall between.
fn arch_floor_and_wall(s: &mut Session) {
    let plane = json!({"origin": [0, 8, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(s, "sketch.create", json!({"name": "SArch", "plane": plane}));
    run(s, "sketch.arc.center_point", json!({"center": [0, 1], "start": [5, 1], "sweep": 210, "id": "g1"}));
    run(s, "sketch.finish", json!({}));
    for (name, ends) in [("Floor", [[-20, 0], [20, 0]]), ("Wall", [[0, -3], [0, 10]])] {
        run(s, "sketch.create", json!({"name": format!("S{name}"), "plane": plane}));
        run(s, "sketch.line", json!({"points": ends, "ids": ["g1"]}));
        run(s, "sketch.finish", json!({}));
    }
    for name in ["Arch", "Floor", "Wall"] {
        run(s, "surface.extrude", json!({"sketch": format!("S{name}"), "curves": ["g1"], "distance": 6, "body_name": name}));
    }
    let trim = json!({"body": "Arch", "keep": [4, 5, 4], "with": ["Floor", "Wall"], "keep_with": [[2, 5, 0], [0, 5, 3]], "extend": true});
    run(s, "surface.trim", trim);
}

/// #42906: SolidCraft 0.75.0 and 0.76.0 each saved the design above (`solidcraft-cli run --save`),
/// with the same areas. The arch reached the floor by the end that the wall cuts away, so
/// the half kept stayed as long as it was drawn, 30 · π/2, with its foot 1 above the floor. This
/// build runs it on to the floor, through asin(1/5) more of the circle. The floor from the wall to
/// the arch, 6 √24, and the wall between the two, 6 · 6, were right. Opened, the design is shown
/// as saved; the rebuild says it came out differently and keeps it, and Undo shows it as built here.
#[test]
fn a_trim_of_three_saved_with_its_kept_end_short_says_it_came_out_differently() {
    let areas = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        ["Arch", "Floor", "Wall"].map(|name| {
            let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap();
            body["area_mm2"].as_f64().unwrap()
        })
    };
    let near = |got: [f64; 3], arch: f64, what: &str| {
        let want = [arch, 6.0 * 24.0_f64.sqrt(), 36.0];
        assert!(got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-6), "{what}: {got:?} against {want:?}");
    };
    let (saved, rebuilt) = (15.0 * PI, 15.0 * PI + 30.0 * 0.2_f64.det_asin());

    let mut fresh = Session::default();
    arch_floor_and_wall(&mut fresh);
    near(areas(&mut fresh), rebuilt, "built here");

    for version in ["0.75.0", "0.76.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/trim-three-kept-end-short-{version}.sc"));
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        near(areas(&mut opened), saved, "shown as saved at first");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{said}");
        near(areas(&mut opened), saved, "kept as saved");
        run(&mut opened, "edit.undo", json!({}));
        near(areas(&mut opened), rebuilt, "rebuilt as built here");
    }
}
