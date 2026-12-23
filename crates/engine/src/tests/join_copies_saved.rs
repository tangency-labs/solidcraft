use super::*;

/// The design of `spoke-pattern-split-wheel-0.69.0.sc`: a rim (Wheel, radius 66 less radius 63,
/// 3 thick along Y), a 24 x 24 square hub joined to it (Box1, which touches nothing, so the join
/// separates it as its own piece), a 52 x 2 x 2.5 spoke from the hub's corner into the rim
/// (Box2, joined to Wheel), and Box2 patterned 4 times round Y.
fn split_wheel_with_patterned_spoke(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 66, "height": 3, "axis": "Y", "body_name": "Wheel"}));
    run(s, "solid.cylinder", json!({"radius": 63, "height": 3, "axis": "Y", "operation": "cut", "targets": ["Wheel"]}));
    run(s, "solid.box", json!({"corner": [-12, 0, -12], "length": 24, "width": 3, "height": 24, "operation": "join", "targets": ["Wheel"]}));
    run(s, "solid.box", json!({"corner": [12, 0.5, 12], "length": 52, "width": 2, "height": 2.5, "operation": "join", "targets": ["Wheel"]}));
    run(s, "solid.pattern.circular", json!({"features": ["Box2"], "axis": "Y", "count": 4, "angle": "360 deg"}));
}

/// Each body's volume, smallest first.
fn volumes(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let mut v: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    v.sort_by(f64::total_cmp);
    v
}

/// #33040: SolidCraft 0.69.0 saved `spoke-pattern-split-wheel-0.69.0.sc` from the design above.
/// The hub's join separated it from the rim, and 0.69.0's pattern did not join the copied
/// spokes to the rim it split off: five bodies, the hub `24 * 24 * 3 = 1728`, the rim with the
/// first spoke `1161 pi + 260 - o`, and three loose copies of `52 * 2 * 2.5 = 260`, where the
/// annulus is `pi (66^2 - 63^2) 3 = 1161 pi` and each spoke overlaps the rim by
/// `o = 2 * integral[12, 14.5] (64 - sqrt(63^2 - z^2)) dz`. This build follows the join's split
/// to the rim for every copy (the revised fingerprints of separate joins and of feature
/// patterns), so the saved bodies are not this build's result: opened, the design is shown as
/// saved, the rebuild says it came out differently and keeps it, and Undo shows it rebuilt as
/// built fresh here: two bodies, the hub and the rim with all four spokes, `1161 pi + 4 (260 - o)`.
#[test]
fn a_spoke_pattern_on_a_split_wheel_saved_by_0_69_0_says_it_came_out_differently() {
    let wall = |z: f64| {
        let r: f64 = 63.0;
        (z * (r * r - z * z).sqrt() + r * r * (z / r).det_asin()) / 2.0
    };
    let overlap = 2.0 * (64.0 * 2.5 - (wall(14.5) - wall(12.0)));
    let annulus = 1161.0 * PI;
    let saved = [260.0, 260.0, 260.0, 1728.0, annulus + 260.0 - overlap];
    let rebuilt = [1728.0, annulus + 4.0 * (260.0 - overlap)];
    let near = |got: Vec<f64>, want: &[f64], what: &str| {
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| rel(*g, *w) < 1e-9), "{what}: {got:?} against {want:?}");
    };

    let mut fresh = Session::default();
    split_wheel_with_patterned_spoke(&mut fresh);
    near(volumes(&mut fresh), &rebuilt, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoke-pattern-split-wheel-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(volumes(&mut opened), &saved, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(volumes(&mut opened), &saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(volumes(&mut opened), &rebuilt, "rebuilt as built here");
}

/// `ring-bored-shell-0.69.0.sc`, saved by SolidCraft 0.69.0: a ring of one full turn (radius 10 to
/// 20, 5 high) with a bore of radius 1 through its side, shelled 0.5 with the bottom open. It
/// rebuilds as it was saved. With a wall of 1, which 0.69.0 refused, the tube round the bore runs
/// out through the cavity's roof and the shell builds (#36844): the volume the same ring made of
/// two halves has.
#[test]
fn a_bored_ring_shelled_by_0_69_0_takes_a_thicker_wall() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ring-bored-shell-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 927.623_349_815_4) < 1e-9, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), 927.623_349_815_4) < 1e-9, "rebuilt: {}", volume(&mut s));
    run(&mut s, "timeline.edit", json!({"feature": "Shell1", "set": {"thickness": 1.0}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), 1_758.538_541_355) < 1e-9, "thicker: {}", volume(&mut s));
}

/// A 20 x 20 x 10 block (A) under a sleeve (B: radius 8, bore 5.05, z = 2 to 22) that stands 2 clear
/// of it, and a pin 30 long from inside the block (z = -1) up through the bore, joined to
/// whichever of the two it meets: a hexagonal pin with its corners at radius 5, or a round one of
/// radius 5 that leans 1 in 1200.
fn pin_through_a_sleeve(s: &mut Session, hexagonal: bool) {
    run(s, "solid.box", json!({"corner": [-10, -10, -10], "length": 20, "width": 20, "height": 10, "operation": "new", "body_name": "A"}));
    run(s, "solid.cylinder", json!({"radius": 8, "height": 20, "base": [0, 0, 2], "operation": "new", "body_name": "B"}));
    run(s, "solid.cylinder", json!({"radius": 5.05, "height": 20, "base": [0, 0, 2], "operation": "cut", "targets": ["B"]}));
    if hexagonal {
        let h = 2.5 * 3f64.sqrt();
        run(s, "sketch.create", json!({"plane": "XY", "offset": -1, "name": "P"}));
        run(s, "sketch.line", json!({"points": [[5, 0], [2.5, h], [-2.5, h], [-5, 0], [-2.5, -h], [2.5, -h]], "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "P", "distance": 30, "operation": "join", "name": "Pin"}));
    } else {
        run(s, "solid.cylinder", json!({"radius": 5, "axis": [1.0 / 1200.0, 0, 1], "height": 30, "base": [0, 0, -1], "operation": "join"}));
    }
}

/// #34448: SolidCraft 0.70.0 saved `hex-pin-through-sleeve-0.70.0.sc` and
/// `tilted-pin-through-sleeve-0.70.0.sc` from the design above. The pin clears the bore by at
/// least 0.03, but 0.70.0's contact test left the two undecided, which a join of several targets
/// takes as touching: one body A of two separate pieces. This build proves the gap (the boolean
/// family's pending `boolean-contact-trim-hulls-piece-normals.txt`), so the pin joins the block
/// alone and the sleeve stays its own body. Opened, the design is shown as saved, the rebuild
/// says it came out differently and keeps it (the sleeve in A, as saved, and not once more as the
/// body the rebuild makes of it), and Undo shows it rebuilt as built fresh here.
///
/// By hand: the sleeve is `pi (8^2 - 5.05^2) 20`; the block's body is 4000 and the pin above
/// z = 0, `29 * 75 sqrt(3) / 2` for the hexagon and `25 pi (30 - sqrt(1 + 1 / 1200^2))` for the
/// leaning round pin, whose axis crosses z = 0 that far from its middle at z = -1.
#[test]
fn a_pin_joined_through_a_sleeve_it_clears_saved_by_0_70_0_says_it_came_out_differently() {
    let sleeve = PI * (64.0 - 5.05 * 5.05) * 20.0;
    let hexagon = 29.0 * 37.5 * 3f64.sqrt();
    let leaning = 25.0 * PI * (30.0 - (1.0 + 1.0 / (1200.0 * 1200.0_f64)).sqrt());
    for (file, hexagonal, pin) in [("hex-pin-through-sleeve-0.70.0.sc", true, hexagon), ("tilted-pin-through-sleeve-0.70.0.sc", false, leaning)] {
        let (saved, rebuilt) = ([4000.0 + pin + sleeve], [sleeve, 4000.0 + pin]);
        let near = |got: Vec<f64>, want: &[f64], what: &str| {
            assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| rel(*g, *w) < 1e-9), "{file}, {what}: {got:?} against {want:?}");
        };

        let mut fresh = Session::default();
        pin_through_a_sleeve(&mut fresh, hexagonal);
        near(volumes(&mut fresh), &rebuilt, "built here");

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        near(volumes(&mut opened), &saved, "shown as 0.70.0 saved it at first");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("A came out differently when this version of SolidCraft rebuilt the design"), "{file}: {said}");
        assert!(said.contains("The body as it was saved is kept") && said.contains("Undo shows the rebuilt one"), "{file}: {said}");
        near(volumes(&mut opened), &saved, "kept as saved");
        run(&mut opened, "edit.undo", json!({}));
        near(volumes(&mut opened), &rebuilt, "rebuilt as built here");
    }
}
