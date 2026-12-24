use super::*;

/// The designs of `surface-fillet-arch-on-split-box-0.70.0.sc` and
/// `surface-fillet-arch-on-notched-box-0.70.0.sc`: a box (x −8…8, y 2…8, z −10…0) whose top is
/// split at y = 5 and its half y > 5 again at x = 0, or whose top is cut away 3 deep for x > 0 and
/// y > 5 (`notched`); an arch above it (Wall, radius 5 about the line x = 0, z = 1, from (5, 1)
/// over the top through 185°, y 2…8), and the arch rounded by 0.5 onto the box's top, extended to
/// meet it.
fn arch_on_a_box(s: &mut Session, notched: bool) {
    run(s, "solid.box", json!({"length": 16, "width": 6, "height": 10, "corner": [-8, 2, -10], "body_name": "Box"}));
    if notched {
        let notch = json!({"length": 8, "width": 3, "height": 3, "corner": [0, 5, -3], "operation": "cut", "targets": ["Box"]});
        run(s, "solid.box", notch);
    } else {
        run(s, "solid.split_face", json!({"body": "Box", "faces": [[0, 3, 0]], "plane": {"origin": [0, 5, 0], "normal": [0, 1, 0]}}));
        run(s, "solid.split_face", json!({"body": "Box", "faces": [[-4, 6.5, 0]], "plane": {"origin": [0, 5, 0], "normal": [1, 0, 0]}}));
    }
    run(s, "sketch.create", json!({"name": "SW", "plane": {"origin": [0, 8, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(s, "sketch.arc.center_point", json!({"center": [0, 1], "start": [5, 1], "sweep": 185, "id": "w1"}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "SW", "curves": ["w1"], "distance": 6, "body_name": "Wall"}));
    let fillet = json!({"a": {"body": "Wall", "point": [0, 5, 6]}, "b": {"body": "Box", "point": [0, 3, 0]}, "radius": 0.5, "extend": true});
    run(s, "surface.fillet", fillet);
}

/// The arch's area.
fn wall(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == json!("Wall")).unwrap()["area_mm2"].as_f64().unwrap()
}

/// SolidCraft 0.70.0 saved both fixtures from the designs above. A ball of radius 0.5 on the box
/// and inside the arch has its centre 4.5 from the arch's axis and 0.5 below it, so it touches the
/// arch t = asin(1/9) below the axis's height and turns through π/2 − t from there to the box.
/// 0.70.0 brought down the foot nearest the box alone (x < 0) and rounded it along its 6, and left
/// the other at the axis's height, 1 above the box: 30 (π + t) + 3 (π/2 − t) on either box. Now
/// both feet come down (#36215). On the split top each is rounded along its 6, across the faces it
/// crosses: 30 (π + 2t) + 6 (π/2 − t). On the notched one the foot at x > 0 has the top beside it
/// for y 2…5 only: its round ends square at y = 5 and the arch runs on past it to the top's plane,
/// asin(1/5) below the axis's height, along the other 3:
/// 30 (π + 2t) + 4.5 (π/2 − t) + 15 (asin(1/5) − t). Opened, each design is shown as saved, the
/// rebuild says the arch came out differently, and Undo shows it rebuilt as built fresh here.
#[test]
fn surface_fillets_of_an_arch_saved_by_0_70_0_with_one_foot_rounded_say_it_came_out_differently() {
    let t = (1.0_f64 / 9.0).det_asin();
    let turn = PI / 2.0 - t;
    let saved = 30.0 * (PI + t) + 3.0 * turn;
    let on_split = 30.0 * (PI + 2.0 * t) + 6.0 * turn;
    let on_notched = 30.0 * (PI + 2.0 * t) + 4.5 * turn + 15.0 * (0.2_f64.det_asin() - t);
    for (notched, file, rebuilt) in
        [(false, "surface-fillet-arch-on-split-box-0.70.0.sc", on_split), (true, "surface-fillet-arch-on-notched-box-0.70.0.sc", on_notched)]
    {
        let near = |got: f64, want: f64, what: &str| assert!(rel(got, want) < 1e-5, "{file}, {what}: {got} against {want}");

        let mut fresh = Session::default();
        arch_on_a_box(&mut fresh, notched);
        near(wall(&mut fresh), rebuilt, "built here");

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        near(wall(&mut opened), saved, "shown as 0.70.0 saved it at first");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("Wall came out differently"), "{file}: {said}");
        near(wall(&mut opened), saved, "kept as saved");
        run(&mut opened, "edit.undo", json!({}));
        near(wall(&mut opened), rebuilt, "rebuilt as built here");
    }
}

/// The design of `surface-fillet-arch-round-alone-0.70.0.sc`: the arch above (Wall) over a sheet at
/// z = 0 (Floor, x −8…8, y 2…8), rounded by 0.5 onto it, extended to meet it, with `trim: "none"`,
/// so that the round is a body of its own beside both sheets; and a surface offset from the round at
/// x < 0 by 0.1, away from its axis (Beside).
fn arch_rounded_alone(s: &mut Session) {
    for (name, curve, body) in [("SW", "w1", "Wall"), ("SF", "f1", "Floor")] {
        run(s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 8, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        if curve == "w1" {
            run(s, "sketch.arc.center_point", json!({"center": [0, 1], "start": [5, 1], "sweep": 185, "id": curve}));
        } else {
            run(s, "sketch.line", json!({"points": [[-8, 0], [8, 0]], "ids": [curve]}));
        }
        run(s, "sketch.finish", json!({}));
        run(s, "surface.extrude", json!({"sketch": name, "curves": [curve], "distance": 6, "body_name": body}));
    }
    let (a, b) = (json!({"body": "Wall", "point": [0, 5, 6]}), json!({"body": "Floor", "point": [0, 5, 0]}));
    run(s, "surface.fillet", json!({"a": a, "b": b, "radius": 0.5, "extend": true, "trim": "none"}));
    run(s, "surface.offset", json!({"faces": [[-4.6, 5, 0.2]], "distance": 0.1, "body_name": "Beside"}));
}

/// SolidCraft 0.70.0 saved the fixture from the design above with one round, Body1, at the foot
/// nearest the floor (x < 0). It turns through π/2 − t with t = asin(1/9), as above, along 6:
/// 3 (π/2 − t). Beside is that at radius 0.6: 3.6 (π/2 − t). Now the other foot is rounded too
/// (#36215), and the design is the same mirrored in x = 0 there, so that round has Body1's area; it
/// is a second body. What 0.70.0 saved comes back as it was, the sheets, the round and what was made
/// from it, so nothing came out differently and nothing is kept as saved: the open shows the four
/// saved bodies at first, and the five of the rebuild once it is taken, with no step for Undo. That
/// a body was added is not said yet, for any feature that makes one more than it did (#38508), so
/// what is said is checked for the saved bodies only.
#[test]
fn surface_fillet_beside_an_arch_saved_by_0_70_0_with_one_round_opens_with_the_second_added() {
    let turn = PI / 2.0 - (1.0_f64 / 9.0).det_asin();
    let saved = [("Beside", 3.6 * turn), ("Body1", 3.0 * turn), ("Floor", 96.0), ("Wall", 30.0 * PI * 185.0 / 180.0)];
    // Every body's name, area and whether it lies at x > 0, by name.
    let bodies = |s: &mut Session| -> Vec<(String, f64, bool)> {
        let m = run(s, "inspect.measure", json!({}));
        let of = |b: &Value| (b["name"].as_str().unwrap().to_string(), b["area_mm2"].as_f64().unwrap(), b["bbox"]["min"][0].as_f64().unwrap() > 0.0);
        let mut all: Vec<_> = m["bodies"].as_array().unwrap().iter().map(of).collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };
    let check = |got: Vec<(String, f64, bool)>, second: Option<&str>, when: &str| {
        let mut want: Vec<(&str, f64, bool)> = saved.iter().map(|&(name, area)| (name, area, false)).collect();
        want.extend(second.map(|name| (name, 3.0 * turn, true)));
        want.sort_by_key(|body| body.0);
        let same = got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| g.0 == w.0 && rel(g.1, w.1) < 1e-5 && g.2 == w.2);
        assert!(same, "{when}: {got:?} against {want:?}");
    };

    let mut fresh = Session::default();
    arch_rounded_alone(&mut fresh);
    check(bodies(&mut fresh), Some("Body2"), "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-fillet-arch-round-alone-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    check(bodies(&mut opened), None, "shown as 0.70.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    for (name, _) in saved {
        assert!(!said.contains(&format!("{name} came out differently")), "{name} came back as it was: {said}");
    }
    // The design has one name for the feature's bodies, Body1, so the second is called after it.
    check(bodies(&mut opened), Some("Body1 (2)"), "as rebuilt");
    assert!(opened.execute("edit.undo", &json!({})).is_err(), "nothing was kept as saved, so there is no step to undo");
    check(bodies(&mut opened), Some("Body1 (2)"), "still as rebuilt");
}
