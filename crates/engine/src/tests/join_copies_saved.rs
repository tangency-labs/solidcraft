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

/// The design of `half-rings-joined-offset-0.69.0.sc`: the rectangle 10 to 20 from Z and 5 high
/// revolved 180 degrees each way about Z (`A`, `B`) and joined, then the outer wall offset out by
/// 2, picked on `B`'s half, and back in by 1, picked on `A`'s half.
fn half_rings_joined_then_offset(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    run(s, "sketch.line", json!({"points": [[10, 0], [20, 0], [20, -5], [10, -5]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.revolve", json!({"sketch": "P", "axis": "Z", "angle": "180 deg", "body_name": "A"}));
    run(s, "solid.revolve", json!({"sketch": "P", "axis": "Z", "angle": "-180 deg", "body_name": "B"}));
    run(s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    run(s, "solid.offset_face", json!({"faces": [[0, -20, 2.5]], "distance": 2}));
    run(s, "solid.offset_face", json!({"faces": [[0, 22, 2.5]], "distance": -1}));
}

/// Checks the one body is a closed ring from radius 10 to `outer`, 5 high (`5 pi (outer^2 - 100)`),
/// with this many kernel faces and edges.
fn is_ring(s: &mut Session, outer: f64, faces: u64, edges: u64, what: &str) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{what}: {m}");
    let b = &m["bodies"][0];
    let volume = b["volume_mm3"].as_f64().unwrap();
    let want = 5.0 * PI * (outer * outer - 100.0);
    assert!(b["closed"] == true && rel(volume, want) < 1e-9, "{what}: {volume} against {want}");
    assert_eq!((b["kernel"]["faces"].as_u64(), b["kernel"]["edges"].as_u64()), (Some(faces), Some(edges)), "{what}");
}

/// Opens `fixture` (saved by 0.69.0) and checks that it shows as saved (`outer`, 6 faces, 12 edges),
/// that the rebuild says it came out differently and keeps the saved body, and that Undo shows it
/// rebuilt with every step in place.
fn opened_and_rebuilt(fixture: &str, saved: impl Fn(&mut Session, &str)) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    saved(&mut opened, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    saved(&mut opened, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    for f in &opened.doc.features {
        assert_eq!(opened.model.result(f.id).and_then(|r| r.error.clone()), None, "{}", f.name);
    }
    opened
}

/// #14423: 0.69.0 left two half turns joined into a ring with each round wall in two halves (6
/// faces, 12 edges); joined here, each wall is one face with one seam (4 faces, 6 edges: two rims
/// and a seam on each wall). Offset Face moved the whole wall from a pick on either half in
/// 0.69.0, so its saved ring is the one built fresh here, radius 20 + 2 - 1 = 21. The saved offset
/// names `B`'s half, a part of the turn that is one wall now, so it still finds that wall: Undo
/// shows the same ring rebuilt.
#[test]
fn half_rings_joined_and_offset_saved_by_0_69_0_keep_their_shape() {
    let mut fresh = Session::default();
    half_rings_joined_then_offset(&mut fresh);
    is_ring(&mut fresh, 21.0, 4, 6, "built here");
    let mut opened = opened_and_rebuilt("half-rings-joined-offset-0.69.0.sc", |s, what| is_ring(s, 21.0, 6, 12, what));
    is_ring(&mut opened, 21.0, 4, 6, "rebuilt");
}

/// The same ring, its outer wall offset out by 1 with a pick on each half in one step
/// (`half-rings-joined-offset-both-0.69.0.sc`): both names lead to the one wall, which moves once,
/// to radius 21.
#[test]
fn half_rings_offset_on_both_halves_at_once_saved_by_0_69_0_move_the_wall_once() {
    let mut opened = opened_and_rebuilt("half-rings-joined-offset-both-0.69.0.sc", |s, what| is_ring(s, 21.0, 6, 12, what));
    is_ring(&mut opened, 21.0, 4, 6, "rebuilt");
}

/// The same ring, the outer edge at `z = 0` rounded by 1 with a pick on the second half's rim
/// (`half-rings-joined-round-0.69.0.sc`). The round takes the section `1 - pi / 4` at the corner
/// (20, 0) off all the way round: its centroid lies `(1/2 - (pi / 4) (1 - 4 / (3 pi))) / (1 - pi / 4)`
/// in from the wall.
#[test]
fn half_rings_rounded_on_the_second_half_saved_by_0_69_0_keep_the_round() {
    let off = 1.0 - PI / 4.0;
    let inwards = (0.5 - PI / 4.0 * (1.0 - 4.0 / (3.0 * PI))) / off;
    let want = 5.0 * PI * 300.0 - 2.0 * PI * (20.0 - inwards) * off;
    let is_rounded = |s: &mut Session, what: &str| {
        let v = volumes(s);
        assert!(v.len() == 1 && rel(v[0], want) < 1e-9, "{what}: {v:?} against {want}");
    };
    let mut opened = opened_and_rebuilt("half-rings-joined-round-0.69.0.sc", is_rounded);
    is_rounded(&mut opened, "rebuilt");
}

/// The outer walls of two 120 degree turns joined at angle 0 (radius 20, 5 high) with a slot 4 wide
/// cut through the joint from radius 14 out, moved out by 0.5 on `sides` of the slot: the body less
/// any offset, and per side the third of a turn between radius 20 and 20.5 less its strip in the slot
/// (`|y| < 2`).
fn thirds_with_a_slot(sides: f64) -> f64 {
    // The area under the arc of radius `r` over `0 < y < 2`.
    let strip = |r: f64| (2.0 * (r * r - 4.0).sqrt() + r * r * (2.0 / r).det_asin()) / 2.0;
    let slot = 2.0 * (strip(20.0) - 2.0 * 14.0);
    let body = 5.0 * (2.0 * PI / 3.0 * 300.0 - slot);
    let moved = 5.0 * (PI / 3.0 * (20.5 * 20.5 - 400.0) - (strip(20.5) - strip(20.0)));
    body + sides * moved
}

/// #14423: 0.70.0 kept the walls of two joined turns apart, so with a slot through their joint an
/// Offset Face of one wall moved that one. The two are pieces of one joined wall here, and each
/// part's name still means the piece it was picked on: rebuilt, the same one wall moves.
#[test]
fn joined_turns_with_a_slot_between_them_saved_by_0_70_0_offset_the_wall_that_was_picked() {
    for (fixture, sides) in [("thirds-joined-slot-offset-0.70.0.sc", 1.0), ("thirds-joined-slot-offset-both-0.70.0.sc", 2.0)] {
        let want = thirds_with_a_slot(sides);
        let is_right = |s: &mut Session, what: &str| {
            let v = volumes(s);
            assert!(v.len() == 1 && rel(v[0], want) < 1e-9, "{fixture}, {what}: {v:?} against {want}");
        };
        let mut opened = opened_and_rebuilt(fixture, is_right);
        is_right(&mut opened, "rebuilt");
    }
}

/// The same body with the outer edge at `z = 0` rounded by 0.5 on one side of the slot
/// (`thirds-joined-slot-round-0.70.0.sc`): that edge's name finds the piece of the rim it was picked on.
/// 0.70.0 measured 3020.1331 for it, 2.1272 less than the body without the round.
#[test]
fn joined_turns_with_a_slot_between_them_saved_by_0_70_0_round_the_edge_that_was_picked() {
    let mut opened = opened_and_rebuilt("thirds-joined-slot-round-0.70.0.sc", |s, what| {
        let v = volumes(s);
        assert!(v.len() == 1 && (v[0] - 3020.1331).abs() < 1e-3, "{what}: {v:?}");
    });
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - 3020.1331).abs() < 1e-3, "rebuilt: {rebuilt}");
}

/// The same body made here: a pick on one wall moves that one, and picks on both move both.
#[test]
fn a_joined_wall_cut_in_two_offsets_the_picked_pieces() {
    let made = |picks: &[f64]| {
        let mut s = Session::default();
        for (body, sketch, angle) in [("A", "P", "120 deg"), ("B", "Q", "-120 deg")] {
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": sketch}));
            run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0], [20, -5], [10, -5]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.revolve", json!({"sketch": sketch, "axis": "Z", "angle": angle, "body_name": body}));
        }
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "K"}));
        run(&mut s, "sketch.line", json!({"points": [[14, -2], [26, -2], [26, 2], [14, 2]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 12, "operation": "cut", "targets": ["A"], "name": "Slot"}));
        let at: Vec<[f64; 3]> = picks.iter().map(|y| [(400.0 - y * y).sqrt(), *y, 2.0]).collect();
        run(&mut s, "solid.offset_face", json!({"faces": at, "distance": 0.5}));
        volume(&mut s)
    };
    for (picks, sides) in [(&[-15.0][..], 1.0), (&[15.0], 1.0), (&[-15.0, 15.0], 2.0)] {
        let (got, want) = (made(picks), thirds_with_a_slot(sides));
        assert!(rel(got, want) < 1e-9, "{picks:?}: {got} against {want}");
    }
}

/// Two half rings of radius 10 to 20, 5 and 8 high, joined, and the outer wall offset out by 1 with a
/// pick on the lower half (`half-rings-unequal-offset-0.69.0.sc`): 0.69.0 moved the wall of both, all
/// the way round, so half of the ring to radius 21 is 5 high and half 8. The lower half is a part of
/// the turn as the taller one is, so its name still finds the joined wall.
#[test]
fn half_rings_of_unequal_height_saved_by_0_69_0_keep_their_offset() {
    let want = PI / 2.0 * (21.0 * 21.0 - 100.0) * (5.0 + 8.0);
    let is_right = |s: &mut Session, what: &str| {
        let v = volumes(s);
        assert!(v.len() == 1 && rel(v[0], want) < 1e-9, "{what}: {v:?} against {want}");
    };
    let mut opened = opened_and_rebuilt("half-rings-unequal-offset-0.69.0.sc", is_right);
    is_right(&mut opened, "rebuilt");
}

/// A ring of `degrees` (radius 10 to 20, 5 high) with `slots` slots 4 wide cut through its wall from
/// radius 14 out, the wall moved out by 0.5 over `moved` degrees with a slot's side at both ends: the
/// slot takes the arc's area over `|v| < 2` less 28 off, and each end the strip `v < 2` off what moved.
fn slotted_ring(degrees: f64, slots: f64, moved: f64) -> f64 {
    let strip = |r: f64| (2.0 * (r * r - 4.0).sqrt() + r * r * (2.0 / r).det_asin()) / 2.0;
    let slot = 2.0 * (strip(20.0) - 2.0 * 14.0);
    let body = degrees.to_radians() * 150.0 - slots * slot;
    5.0 * (body + moved.to_radians() / 2.0 * (20.5 * 20.5 - 400.0) - 2.0 * (strip(20.5) - strip(20.0)))
}

/// #14423: rings of two half turns with slots in their wall, an Offset Face of 0.5 on a piece of the
/// second half's wall. 0.69.0 and 0.70.0 named the piece after that half and what it lies beside; the
/// joined wall's pieces are named after the first half, and the saved name still finds the one it was
/// picked on. The third was slotted before the join and picked on both pieces of that half.
#[test]
fn a_piece_of_the_second_halfs_wall_saved_by_a_release_is_found_on_the_joined_wall() {
    for (fixture, slots, moved) in [
        ("half-rings-slotted-offset-0.69.0.sc", 1.0, 360.0),
        ("half-rings-two-slots-offset-0.70.0.sc", 2.0, 180.0),
        ("half-rings-one-slotted-offset-0.70.0.sc", 1.0, 360.0),
    ] {
        let want = slotted_ring(360.0, slots, moved);
        let is_right = |s: &mut Session, what: &str| {
            let v = volumes(s);
            assert!(v.len() == 1 && rel(v[0], want) < 1e-9, "{fixture}, {what}: {v:?} against {want}");
        };
        let mut opened = opened_and_rebuilt(fixture, is_right);
        is_right(&mut opened, "rebuilt");
    }
}

/// The third of those rings with its second half shortened to 110 degrees: one of the half's two
/// picks, at 135 degrees round, is left on nothing. The list names the half once for each pick, which
/// is all its wall, so what is left past the slot moves with the rest, as in 0.70.0.
#[test]
fn a_shortened_half_keeps_the_offset_of_all_its_wall() {
    let mut opened = opened_and_rebuilt("half-rings-one-slotted-offset-0.70.0.sc", |_, _| ());
    run(&mut opened, "timeline.edit", json!({"feature": "HalfB", "set": {"angle": "-110 deg"}}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let (v, want) = (volumes(&mut opened), slotted_ring(290.0, 1.0, 290.0));
    assert!(v.len() == 1 && rel(v[0], want) < 1e-9, "{v:?} against {want}");
}

/// Only the parts of one turn answer to their old names on the face they were joined into. The
/// ring's flat top is one face too, but a step that picked one half of it did not pick the rest,
/// and neither did one that picked one of two like cylinders stacked end to end: those names still
/// find no face.
#[test]
fn only_parts_of_one_turn_keep_their_names_on_a_merged_face() {
    let found = |s: &Session, name: &str, at: [f64; 3]| {
        solidcraft_doc::naming::locate_face(&s.model.state(), name, cad_values::Vec3::new(at[0], at[1], at[2])).map(|hit| hit.face)
    };
    let mut ring = Session::default();
    run(&mut ring, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    run(&mut ring, "sketch.line", json!({"points": [[10, 0], [20, 0], [20, -5], [10, -5]], "closed": true}));
    run(&mut ring, "sketch.finish", json!({}));
    run(&mut ring, "solid.revolve", json!({"sketch": "P", "axis": "Z", "angle": "180 deg", "body_name": "A"}));
    run(&mut ring, "solid.revolve", json!({"sketch": "P", "axis": "Z", "angle": "-180 deg", "body_name": "B"}));
    run(&mut ring, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    is_ring(&mut ring, 20.0, 4, 6, "joined");
    let wall = found(&ring, "F2:side:l2", [0.0, 20.0, 2.5]);
    assert!(wall.is_some() && found(&ring, "F3:side:l2", [0.0, -20.0, 2.5]) == wall, "{wall:?}");
    assert!(found(&ring, "F2:side:l1", [0.0, 15.0, 0.0]).is_some());
    assert_eq!(found(&ring, "F3:side:l1", [0.0, -15.0, 0.0]), None, "a flat face");

    let mut rod = Session::default();
    run(&mut rod, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "A"}));
    run(&mut rod, "solid.cylinder", json!({"base": [0, 0, 10], "radius": 5, "height": 10, "body_name": "B"}));
    run(&mut rod, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    assert_eq!(run(&mut rod, "inspect.measure", json!({}))["bodies"][0]["kernel"]["faces"], 3, "one side");
    assert!(found(&rod, "F1:side", [5.0, 0.0, 5.0]).is_some());
    assert_eq!(found(&rod, "F2:side", [5.0, 0.0, 15.0]), None, "a cylinder on top");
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

/// An edit made before the rebuild of the hexagonal pin's design ended. The sleeve made thinner
/// (radius 7) stays that way, though it still lies in the saved A, which has it 8: A is shown as
/// rebuilt, which is said. A box beside them changes nothing of A, which is kept as saved, and the
/// rebuild's own sleeve is not shown beside it.
#[test]
fn an_edit_of_the_sleeve_saved_in_the_pins_body_stays() {
    let pinned = 4000.0 + 29.0 * 37.5 * 3f64.sqrt();
    let sleeve = |radius: f64| PI * (radius * radius - 5.05 * 5.05) * 20.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hex-pin-through-sleeve-0.70.0.sc");
    let thinner = ("timeline.edit", json!({"feature": "Cylinder1", "set": {"radius": 7}}));
    let beside = ("solid.box", json!({"corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}));
    for ((command, params), want, told) in
        [(thinner, [sleeve(7.0), pinned], "A is shown as rebuilt"), (beside, [125.0, pinned + sleeve(8.0)], "The body as it was saved is kept")]
    {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!(s.rechecking(), "{command}: the rebuild has not ended");
        run(&mut s, command, params);
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("A came out differently") && said.contains(told), "{command}: {said}");
        let got = volumes(&mut s);
        assert!(got.len() == 2 && got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-9), "{command}: {got:?} against {want:?}");
    }
}

/// #37901: `patterned-combine-skip-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli
/// run --save --allow-errors`): a 40 x 50 x 3 plate (6000 mm³), a 30 x 2 x 12 wall (720 mm³) joined
/// to it by a Combine that does not keep its tools, and both patterned four times with the second
/// copy skipped. 0.69.0 refused the pattern, as the Combine had taken the wall it looked for, so
/// the file keeps the plate with its own wall: 6720 mm³. Opened, it is shown as saved, the rebuild
/// says the plate came out differently and keeps it, and Undo shows the pattern: the plate with its
/// wall and copies 3 and 4 joined, 6000 + 3 x 720 = 8160 mm³, and those two copies of the wall,
/// 720 mm³ each, as bodies of their own.
#[test]
fn a_patterned_combine_with_a_skipped_copy_refused_by_0_69_0_builds_when_opened() {
    let error = |s: &Session| s.model.results.iter().find_map(|r| r.error.clone());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patterned-combine-skip-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused = error(&s);
    assert!(refused.as_deref().is_some_and(|e| e.contains("a tool of K")), "0.69.0 refused it: {refused:?}");
    let plate = |s: &mut Session| volumes(s).last().copied().unwrap();
    assert!(rel(plate(&mut s), 6720.0) < 1e-9, "shown as saved: {}", plate(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Base came out differently"), "{said}");
    assert_eq!(error(&s), None, "the pattern builds now");
    assert!(rel(plate(&mut s), 6720.0) < 1e-9, "kept as saved: {}", plate(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(error(&s), None);
    let rebuilt = volumes(&mut s);
    let want = [720.0, 720.0, 8160.0];
    assert!(rebuilt.len() == 3 && rebuilt.iter().zip(want).all(|(got, want)| rel(*got, want) < 1e-9), "{rebuilt:?} against {want:?}");
}

/// Where the hub and the rim of a spoked wheel are: the name each has and how far up it was moved.
fn hub_and_rim(s: &Session) -> [(String, f64); 2] {
    let state = s.model.state();
    let of = |hub: bool| {
        let found = state.bodies.iter().find(|b| b.name.starts_with("Wheel") && (b.body.face_count() == 3) == hub).unwrap();
        (found.name.clone(), found.body.exact_bounds().unwrap().min.y)
    };
    [of(true), of(false)]
}

/// #37253: `spoked-wheel-9-0.69.0.sc`, saved by SolidCraft 0.69.0: a wheel (radius 66 less 63,
/// 3 thick), a hub of radius 12, a filleted 52 x 2 x 2.5 spoke joined to it and patterned 9 times,
/// touching the hub only along lines, and a Move of `Wheel` 10 up. 0.69.0 called the rim `Wheel`,
/// so the rim moved. Built here, the hub is `Wheel`. The design keeps the names it was saved with:
/// nothing came out differently, nothing is unsaved, nothing is there to undo, and the rim is the
/// piece that moves after the spokes' height, their number and the hub's radius change, and once
/// saved and opened again.
#[test]
fn a_wheel_saved_by_0_69_0_keeps_the_name_and_the_move_on_the_rim() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-9-0.69.0.sc");
    let as_saved = |s: &Session, when: &str| {
        let [(hub, low), (rim, up)] = hub_and_rim(s);
        assert!(
            hub == "Wheel (1)" && low.abs() < 1e-6 && rim == "Wheel" && (up - 10.0).abs() < 1e-6,
            "{when}: hub {hub} at {low}, rim {rim} at {up}"
        );
    };
    let edits = |s: &mut Session, how: &str| {
        for (feature, set) in [
            ("SpokeF", json!({"height": 2.4})),
            ("Pat", json!({"pattern.count": 10})),
            ("Pat", json!({"pattern.count": 9})),
            ("Hub", json!({"radius": 11.99})),
            ("Hub", json!({"radius": 12})),
        ] {
            let said = run(s, "timeline.edit", json!({"feature": feature, "set": set}));
            if feature != "Hub" || set["radius"] == json!(12) {
                as_saved(s, &format!("{how}, {feature} {set}: {said}"));
            }
        }
    };

    // In a window: shown as saved, then rebuilt beside it.
    let mut window = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut window, "doc.open", json!({"path": path}));
    let said = window.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    as_saved(&window, "window");
    assert!(!window.is_dirty() && window.undo.is_empty(), "nothing unsaved and nothing to undo");
    edits(&mut window, "window");
    while !window.undo.is_empty() {
        run(&mut window, "edit.undo", json!({}));
    }
    as_saved(&window, "every edit undone");

    // By a command, and as `run --in` reads it.
    let mut opened = Session::default();
    let reply = run(&mut opened, "doc.open", json!({"path": path}));
    assert!(reply.get("warnings").is_none(), "{reply}");
    as_saved(&opened, "opened");
    assert!(!opened.is_dirty() && opened.undo.is_empty());
    let bytes = std::fs::read(&path).unwrap();
    let (mut headless, warnings) = Session::opened_container_at(&bytes, path.to_str().unwrap(), Default::default(), true).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    as_saved(&headless, "--in");
    edits(&mut headless, "--in");

    // Saved by this build, the names stay without the older saved bodies.
    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("again.json");
    run(&mut opened, "file.save_as", json!({"path": again}));
    let mut reopened = Session::default();
    let reply = run(&mut reopened, "doc.open", json!({"path": again}));
    assert!(reply.get("warnings").is_none(), "{reply}");
    as_saved(&reopened, "saved again");
    edits(&mut reopened, "saved again");

    // Linked: inserted, and updated from its file.
    let mut assembly = Session::default();
    run(&mut assembly, "component.insert_design", json!({"path": path}));
    as_saved(&assembly, "linked");
    run(&mut assembly, "component.update_links", json!({"force": true}));
    as_saved(&assembly, "updated");
}

/// #37253: the same design with no saved bodies to compare with (saved as JSON) opens as this
/// build names the pieces, and the open names the step to check; so does a linked one.
#[test]
fn a_wheel_saved_by_0_69_0_without_its_model_names_the_step_to_check() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-9-0.69.0.sc");
    let bytes = std::fs::read(path).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("document.json").unwrap(), &mut text).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("wheel.json");
    std::fs::write(&plain, text).unwrap();
    let named = |reply: &serde_json::Value| {
        let said = reply["warnings"].to_string();
        assert!(said.contains("J and Pat split Wheel into Wheel and Wheel (1)") && said.contains("check that Mv, made on one of them"), "{reply}");
    };
    let mut s = Session::default();
    named(&run(&mut s, "doc.open", json!({"path": plain})));
    assert!(!s.is_dirty() && s.undo.is_empty());
    let mut assembly = Session::default();
    named(&run(&mut assembly, "component.insert_design", json!({"path": plain})));
}

/// #37253: `spoked-wheel-19-0.69.0.sc`, the same wheel with 19 spokes. 0.69.0 missed that they touch the
/// hub, and kept hub and rim as one body, which the move takes along whole. The join and the pattern
/// store that they keep one body, so it opens as it was saved, says so, and follows an edit as 0.69.0
/// did. Use Rebuilt Body makes them two, as in a new design, in one undo step.
#[test]
fn a_wheel_0_69_0_saved_as_one_body_stays_one_until_it_is_separated() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-19-0.69.0.sc");
    let mut window = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut window, "doc.open", json!({"path": path}));
    let said = window.settle_recheck(true).join(" ");
    assert!(said.contains(&format!("Wheel {}", crate::cmd::KEPT_AS_ONE)) && !said.contains("came out differently"), "{said}");
    assert!(window.kept_as_saved().is_empty() && !window.document_differs(), "nothing to save");
    let wheels =
        |s: &Session| -> Vec<f64> { s.model.state().bodies.iter().filter(|b| b.name.starts_with("Wheel")).filter_map(|b| b.volume()).collect() };
    let is = |s: &Session, want: &[f64]| {
        let got = wheels(s);
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| rel(*a, *b) < 1e-6), "{got:?} against {want:?}");
    };
    // Hub and rim as one: pi 12^2 3 and the rim with its 19 spokes.
    is(&window, &[9641.257]);
    // 0.69.0 gives 9447.497 for the same edit of the same file.
    run(&mut window, "timeline.edit", json!({"feature": "SpokeF", "set": {"height": 2.4}}));
    is(&window, &[9447.497]);
    run(&mut window, "edit.undo", json!({}));
    is(&window, &[9641.257]);

    // Saved and opened again it is one body still, with nothing more to say.
    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("wheel.sc");
    run(&mut window, "file.save_as", json!({"path": again}));
    let mut second = Session::default();
    let reply = run(&mut second, "doc.open", json!({"path": again}));
    assert!(!reply.to_string().contains(crate::cmd::KEPT_AS_ONE) && second.settle_recheck(true).is_empty(), "{reply}");
    is(&second, &[9641.257]);

    // Turned off, the hub is a body of its own: pi 12^2 3 less what the spokes' ends take of it. The rim,
    // the larger piece, keeps the name, as in a new design.
    let steps = second.undo.len();
    assert_eq!(second.rebuilt_to_use(), ["Wheel"]);
    let reply = run(&mut second, "timeline.use_rebuilt", json!({"bodies": ["Wheel"]}));
    assert_eq!((&reply["bodies"], &reply["deleted"]), (&json!(["Wheel"]), &json!([])), "{reply}");
    is(&second, &[8284.0894, 1357.168]);
    assert!(second.rebuilt_to_use().is_empty());
    assert_eq!(second.undo.len(), steps + 1, "one undo step");
    // The pieces keep their names when only the count changes, then and once saved.
    let named = hub_and_rim(&second).map(|(name, _)| name);
    let apart = dir.path().join("apart.json");
    run(&mut second, "file.save_as", json!({"path": apart}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": apart}));
    for s in [&mut second, &mut reopened] {
        for count in [20, 18] {
            run(s, "timeline.edit", json!({"feature": "Pat", "set": {"pattern.count": count}}));
            assert_eq!(hub_and_rim(s).map(|(name, _)| name), named, "{count} spokes");
            run(s, "edit.undo", json!({}));
        }
    }
    run(&mut second, "edit.undo", json!({}));
    is(&second, &[9641.257]);
}

/// #37253: joins the user asked for one body in an older build, which stored no record, are not taken for
/// ones kept so because they were saved so: Use Rebuilt Body refuses alone, and beside a wheel that
/// is kept as one, separates only the wheel. Neither is one whose Touching was changed and set back.
#[test]
fn joins_the_user_asked_for_one_body_stay_so() {
    let dir = tempfile::tempdir().unwrap();
    let boxes = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [100, 0, 100], "length": 10, "width": 10, "height": 10, "body_name": "A"}));
        run(s, "solid.box", json!({"corner": [110, 10, 100], "length": 10, "width": 10, "height": 10, "body_name": "B"}));
        run(s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join", "touching": "one_body", "name": "Edge"}));
    };
    let volumes = |s: &Session, name: &str| -> Vec<f64> {
        s.model.state().bodies.iter().filter(|b| b.name.starts_with(name)).filter_map(|b| b.volume()).map(f64::round).collect()
    };
    // As an older build saved it: no record, and no word that its joins are settled.
    let mut made = Session::default();
    boxes(&mut made);
    let mut doc = (*made.doc).clone();
    doc.feature_mut(3).unwrap().name_kept_by = None;
    doc.pieces_named_before = true;
    let path = dir.path().join("boxes.json");
    std::fs::write(&path, doc.to_json()).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(volumes(&s, "A"), [2000.0]);
    assert!(s.rebuilt_to_use().is_empty() && s.one_body_as_saved(3).is_empty());
    let refused = s.execute("timeline.use_rebuilt", &json!({})).unwrap_err().to_string();
    assert!(refused.contains("no body of this design is kept as it was saved"), "{refused}");
    assert_eq!(volumes(&s, "A"), [2000.0]);

    let wheel = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-19-0.69.0.sc");
    let mut window = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut window, "doc.open", json!({"path": wheel}));
    window.settle_recheck(true);
    boxes(&mut window);
    let edge = window.doc.features.iter().find(|f| f.name == "Edge").unwrap().id;
    window.doc_mut().feature_mut(edge).unwrap().name_kept_by = None;
    let both = dir.path().join("both.sc");
    run(&mut window, "file.save_as", json!({"path": both}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": both}));
    assert_eq!(again.rebuilt_to_use(), ["Wheel"], "saved and opened again");
    run(&mut again, "timeline.use_rebuilt", json!({}));
    assert_eq!((volumes(&again, "Wheel").len(), volumes(&again, "A")), (2, vec![2000.0]));

    // The user's own choice from then on.
    for touching in ["separate", "one_body"] {
        for join in ["J", "Pat"] {
            run(&mut window, "timeline.edit", json!({"feature": join, "set": {"touching": touching}}));
        }
    }
    assert!(volumes(&window, "Wheel").len() == 1 && window.rebuilt_to_use().is_empty());
}

/// The same wheel is one body as a script reads it. Linked into an assembly, a body of several pieces
/// is a body for each, as in 0.69.0, and the move has taken both along.
#[test]
fn a_wheel_0_69_0_saved_as_one_body_moves_whole_in_a_script_and_in_an_assembly() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-19-0.69.0.sc");
    let (script, said) = Session::opened_container_at(&std::fs::read(&path).unwrap(), path.to_str().unwrap(), Default::default(), true).unwrap();
    assert!(said.iter().any(|w| w.contains(crate::cmd::KEPT_AS_ONE)), "{said:?}");
    let mut assembly = Session::default();
    let reply = run(&mut assembly, "component.insert_design", json!({"path": path}));
    assert!(!reply.to_string().contains("Wheel into") && !reply.to_string().contains(crate::cmd::KEPT_AS_ONE), "{reply}");
    for (read, s, want) in [("script", &script, vec![9641.257]), ("assembly", &assembly, vec![1357.168, 8284.0894])] {
        let state = s.model.state();
        let wheels: Vec<(f64, f64)> =
            state.bodies.iter().filter(|b| b.name.starts_with("Wheel")).map(|b| (b.volume().unwrap(), b.measure().unwrap().bbox.min.y)).collect();
        assert_eq!(wheels.len(), want.len(), "{read}: {wheels:?}");
        // Lifted by 10 from y = 0.
        assert!(wheels.iter().zip(want).all(|((v, y), want)| rel(*v, want) < 1e-6 && (y - 10.0).abs() < 1e-6), "{read}: {wheels:?}");
    }
}

/// #37253: a file with no room for the state after the pattern doesn't say which piece had which name
/// there. Both pieces are kept as saved, the pattern stores the names the rebuild gives them and the
/// step to check is said. The rebuild calls the hub `Wheel`, so a new spoke height changes its `Wheel (1)`, the rim,
/// and the rim shown is the one kept as `Wheel`: the edit's reply names both.
#[test]
fn a_wheel_whose_file_left_the_step_out_keeps_the_names_of_its_rebuild() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-9-0.69.0.sc");
    let (doc, mut stale) = solidcraft_io::read_design_with_stale_model(&std::fs::read(path).unwrap()).unwrap();
    let at = doc.features.iter().position(|f| f.name == "Pat").unwrap();
    assert!(stale.records["features"][at].as_object_mut().unwrap().remove("state").is_some());
    let mut s = Session::opened(doc.clone(), None);
    let said = crate::cmd::piece_names::settle(&mut s, Some(&stale));
    assert!(said.len() == 1 && said[0].contains("check that Mv, made on one of them"), "{said:?}");
    let state = s.model.state();
    let hub = state.bodies.iter().find(|b| b.name.starts_with("Wheel") && b.body.face_count() == 3).unwrap();
    assert_eq!(hub.name, "Wheel", "the rebuild calls the hub so");
    let record = s.doc.features[at].name_kept_by.clone().unwrap();
    assert!(
        record.len() == 1 && record[0].1.starts_with(&format!("F{}:", s.doc.features.iter().find(|f| f.name == "Hub").unwrap().id)),
        "{record:?}"
    );
    assert!(!s.is_dirty() && s.undo.is_empty());
    let kept = crate::cmd::open_saved_model::keep_saved_model(&mut s, &stale);
    assert_eq!(kept.iter().filter(|k| k.contains("came out differently")).count(), 2, "{kept:?}");
    let [(hub, low), (rim, up)] = hub_and_rim(&s);
    assert!(hub == "Wheel (1)" && low.abs() < 1e-6 && rim == "Wheel" && (up - 10.0).abs() < 1e-6, "hub {hub} at {low}, rim {rim} at {up}");
    run(&mut s, "inspect.measure", json!({}));
    let reply = run(&mut s, "timeline.edit", json!({"feature": "SpokeF", "set": {"height": 2.4}}));
    let warned = reply["warnings"].to_string();
    assert!(warned.contains("Wheel is kept as it was saved") && warned.contains("Wheel (1) is kept as it was saved"), "{reply}");
}

/// #37253: `spoked-wheel-4-0.70.0.sc`, saved by SolidCraft 0.70.0: the same wheel with 4 spokes,
/// whose rim it called `Wheel` and moved. It keeps those names here as a design from 0.69.0 does,
/// with nothing unsaved or to undo, after a size edit and its Undo, and linked.
#[test]
fn a_wheel_saved_by_0_70_0_keeps_the_name_and_the_move_on_the_rim() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-4-0.70.0.sc");
    let as_saved = |s: &Session, when: &str| {
        let [(hub, low), (rim, up)] = hub_and_rim(s);
        assert!(
            hub == "Wheel (1)" && low.abs() < 1e-6 && rim == "Wheel" && (up - 10.0).abs() < 1e-6,
            "{when}: hub {hub} at {low}, rim {rim} at {up}"
        );
    };
    let mut window = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut window, "doc.open", json!({"path": path}));
    let said = window.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    as_saved(&window, "opened");
    assert!(!window.is_dirty() && window.undo.is_empty(), "nothing unsaved and nothing to undo");
    run(&mut window, "timeline.edit", json!({"feature": "SpokeF", "set": {"height": 2.4}}));
    as_saved(&window, "lower spokes");
    run(&mut window, "edit.undo", json!({}));
    as_saved(&window, "undone");
    let mut assembly = Session::default();
    run(&mut assembly, "component.insert_design", json!({"path": path}));
    as_saved(&assembly, "linked");
}

/// #37253: `spoked-wheel-31-0.69.0.sc`, whose hub 0.69.0 called `Wheel` and moved, as this build does.
/// The pattern stores that as the design opens, with nothing unsaved, so the hub, not the larger rim,
/// keeps the name and the move when the spokes' height, then their number changes.
#[test]
fn a_wheel_named_as_saved_keeps_its_names_after_a_size_and_a_count_change() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-31-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    assert!(!s.is_dirty() && s.undo.is_empty(), "nothing unsaved and nothing to undo");
    let pattern = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Pattern { .. })).unwrap().clone();
    assert_eq!(pattern.name_kept_by.as_ref().map(Vec::len), Some(1), "{:?}", pattern.name_kept_by);
    for (feature, set) in [("SpokeF", json!({"height": 2.4})), (pattern.name.as_str(), json!({"pattern.count": 21}))] {
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": set}));
        let [(hub, up), (rim, low)] = hub_and_rim(&s);
        assert!(hub == "Wheel" && (up - 10.0).abs() < 1e-6 && rim == "Wheel (1)" && low.abs() < 1e-6, "{set}: hub {hub} at {up}, rim {rim} at {low}");
    }
}

/// #37253: the app's own open, in steps, of a design with no saved bodies (as JSON) names the step to
/// check, as `doc.open` does.
#[test]
fn a_wheel_opened_in_steps_without_its_model_names_the_step_to_check() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-9-0.69.0.sc");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(path).unwrap())).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("document.json").unwrap(), &mut text).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("wheel.json");
    std::fs::write(&plain, text).unwrap();
    let mut steps = crate::OpenSteps::start(&json!({"path": plain}), Default::default()).unwrap().expect("a design");
    while steps.step() {}
    let mut s = Session::default();
    let reply = steps.finish(&mut s).unwrap();
    let said = reply["warnings"].to_string();
    assert!(said.contains("J and Pat split Wheel into Wheel and Wheel (1)") && said.contains("check that Mv, made on one of them"), "{reply}");
    assert!(!s.is_dirty() && s.undo.is_empty());
}

/// #37253: a file with no room for the state after the pattern, whose bodies all come out as they were
/// saved: the names are the saved ones, so they are stored, and stay after a size and a count change.
#[test]
fn a_wheel_that_comes_out_as_saved_keeps_its_names_without_the_state_of_the_step() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-31-0.69.0.sc");
    let (doc, mut stale) = solidcraft_io::read_design_with_stale_model(&std::fs::read(path).unwrap()).unwrap();
    let at = doc.features.iter().position(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Pattern { .. })).unwrap();
    let pattern = doc.features[at].name.clone();
    assert!(stale.records["features"][at].as_object_mut().unwrap().remove("state").is_some());
    let mut s = Session::opened(doc, None);
    let said = crate::cmd::piece_names::settle(&mut s, Some(&stale));
    assert!(said.is_empty(), "{said:?}");
    assert!(!s.is_dirty() && s.undo.is_empty(), "nothing unsaved and nothing to undo");
    assert_eq!(s.doc.features[at].name_kept_by.as_ref().map(Vec::len), Some(1), "{:?}", s.doc.features[at].name_kept_by);
    for (feature, set) in [("SpokeF", json!({"height": 2.4})), (pattern.as_str(), json!({"pattern.count": 21}))] {
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": set}));
        let [(hub, up), (rim, low)] = hub_and_rim(&s);
        assert!(hub == "Wheel" && (up - 10.0).abs() < 1e-6 && rim == "Wheel (1)" && low.abs() < 1e-6, "{set}: hub {hub} at {up}, rim {rim} at {low}");
    }
}

/// #37253: one pattern splits two bodies, each a block and a lower one beside it that a copy of a bar
/// reaches only along an edge. A record for each, as a design an older build saved can have, keeps
/// each name on the piece it names, whichever piece of each that is.
#[test]
fn a_pattern_that_splits_two_bodies_keeps_the_name_each_record_says() {
    let mut s = Session::default();
    for (name, y) in [("C", -100.0), ("A", 0.0), ("B", 100.0)] {
        run(&mut s, "solid.box", json!({"corner": [0, y, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": name}));
        if name != "C" {
            let far = json!({"corner": [30, y + 10.0, 0], "length": 10, "width": 10, "height": 5, "operation": "join", "targets": [name]});
            run(&mut s, "solid.box", far);
        }
    }
    let bar = json!({"corner": [5, -95, 0], "length": 25, "width": 5, "height": 10, "operation": "join", "targets": ["C", "A", "B"], "name": "Bar"});
    run(&mut s, "solid.box", bar);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Bar"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 100}));
    let pattern = s.doc.features.last().unwrap().id;
    let splits = s.model.state().bodies_split_by_join(pattern);
    assert_eq!(splits.len(), 2, "{splits:?}");
    // How high the piece with each body's name is: 10 for the one with the bar, 5 for the other.
    let high = |s: &Session| {
        let state = s.model.state();
        ["A", "B"].map(|n| state.body(n).unwrap().body.exact_bounds().unwrap().max.z.round())
    };
    let heights: std::collections::BTreeMap<String, f64> =
        s.model.state().bodies.iter().map(|b| (b.name.clone(), b.body.exact_bounds().unwrap().max.z.round())).collect();
    for pick in [[0, 0], [0, 1], [1, 0], [1, 1]] {
        let of = |body: &str| {
            splits.iter().zip(pick).find(|(split, _)| split.pieces[0].0 == body).map(|(split, at)| heights[&split.pieces[at].0]).unwrap()
        };
        let record = splits.iter().zip(pick).map(|(split, at)| (split.source, split.pieces[at].1.clone().unwrap())).collect();
        s.doc_mut().feature_mut(pattern).unwrap().name_kept_by = Some(record);
        s.refresh();
        assert_eq!(high(&s), [of("A"), of("B")], "{pick:?}");
    }
}

/// #37253: a wheel of this build whose hub is taller than its rim: `Wheel` is the hub once the first
/// spoke is joined, and the rim, the larger piece, once the spokes are patterned. The pattern stores
/// that, so `Wheel` and the Move on it stay on the rim when only the count changes, up or down, in the
/// session and once saved, with and without its built model, and opened again.
#[test]
fn a_wheel_with_a_tall_hub_keeps_its_name_when_only_the_count_changes() {
    let dir = tempfile::tempdir().unwrap();
    for (count, to) in [(5, 8), (5, 6), (24, 23)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 66, "height": 3, "axis": "Y", "body_name": "Wheel"}));
        run(&mut s, "solid.cylinder", json!({"radius": 63, "height": 3, "axis": "Y", "operation": "cut", "targets": ["Wheel"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 12, "height": 10, "axis": "Y", "operation": "join", "targets": ["Wheel"]}));
        let spoke = json!({"corner": [12, 0.5, -1.2], "length": 52, "width": 2, "height": 2.4, "body_name": "Spoke", "name": "SpokeF"});
        run(&mut s, "solid.box", spoke);
        let edges = json!([[42, 0.5, -1.2], [42, 0.5, 1.2], [42, 2.5, -1.2], [42, 2.5, 1.2]]);
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 0.5}));
        run(&mut s, "solid.combine", json!({"target": "Wheel", "tools": ["Spoke"], "operation": "join", "name": "J"}));
        let turn = json!({"features": ["SpokeF", "J"], "axis": "Y", "count": count, "angle": "360 deg", "name": "Pat"});
        run(&mut s, "solid.pattern.circular", turn);
        run(&mut s, "solid.move", json!({"bodies": ["Wheel"], "translate": [0, 10, 0]}));
        let on_the_rim = |s: &Session, when: &str| {
            let [(hub, low), (rim, up)] = hub_and_rim(s);
            let right = rim == "Wheel" && (up - 10.0).abs() < 1e-6 && hub == "Wheel (1)" && low.abs() < 1e-6;
            assert!(right, "{count} spokes, {when}: hub {hub} at {low}, rim {rim} at {up}");
        };
        on_the_rim(&s, "made");
        let files = ["sc", "json"].map(|kind| dir.path().join(format!("wheel-{count}-{to}.{kind}")));
        for file in &files {
            run(&mut s, "file.save_as", json!({"path": file}));
        }
        let fewer_or_more = json!({"feature": "Pat", "set": {"pattern.count": to}});
        run(&mut s, "timeline.edit", fewer_or_more.clone());
        on_the_rim(&s, &format!("{to} in the session"));
        for file in &files {
            let mut opened = Session::default();
            run(&mut opened, "doc.open", json!({"path": file}));
            on_the_rim(&opened, "opened");
            run(&mut opened, "timeline.edit", fewer_or_more.clone());
            on_the_rim(&opened, &format!("{to} once {} is opened", file.display()));
        }
    }
}

/// #37253: a design of 0.69.0 or 0.70.0 with no saved bodies opens with the pieces named as this build
/// does. Saved here and opened again, a change of the count alone, up or down, leaves each name and the
/// Move on its piece, with the built model the file has and without one.
#[test]
fn a_wheel_whose_names_could_not_be_told_keeps_them_when_only_the_count_changes() {
    let dir = tempfile::tempdir().unwrap();
    for (file, count) in [("9-0.69.0", 9), ("19-0.69.0", 19), ("31-0.69.0", 31), ("4-0.70.0", 4)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/spoked-wheel-{file}.sc"));
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(path).unwrap())).unwrap();
        let mut text = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("document.json").unwrap(), &mut text).unwrap();
        let plain = dir.path().join(format!("{file}.json"));
        std::fs::write(&plain, text).unwrap();
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": plain}));
        let shown = hub_and_rim(&s);
        let pattern = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Pattern { .. })).unwrap().id;
        let same = |s: &Session, when: &str| {
            let now = hub_and_rim(s);
            let still = now.iter().zip(&shown).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-6);
            assert!(still, "{file}, {when}: {now:?} against {shown:?}");
        };
        for kind in ["sc", "json"] {
            let again = dir.path().join(format!("{file}-again.{kind}"));
            run(&mut s, "file.save_as", json!({"path": again}));
            for to in [count - 1, count + 1] {
                let mut opened = Session::default();
                run(&mut opened, "doc.open", json!({"path": again}));
                same(&opened, "opened again");
                run(&mut opened, "timeline.edit", json!({"feature": pattern, "set": {"pattern.count": to}}));
                same(&opened, &format!("{to} from .{kind}"));
                run(&mut opened, "edit.undo", json!({}));
                same(&opened, "undone");
            }
        }
    }
}

/// The document of a fixture alone, as a `.json` design in `dir`, and that fixture's path.
fn without_its_model(dir: &std::path::Path, fixture: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(&path).unwrap())).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("document.json").unwrap(), &mut text).unwrap();
    let plain = dir.join("wheel.json");
    std::fs::write(&plain, text).unwrap();
    (plain, path)
}

/// Whether the join and the pattern of a wheel both store which piece keeps the name.
fn names_stored(s: &Session) -> bool {
    let mut splits = s.doc.features.iter().filter(|f| ["J", "Pat"].contains(&f.name.as_str()));
    splits.all(|f| f.name_kept_by.as_ref().is_some_and(|kept| kept.len() == 1))
}

/// #37253: a design with no saved bodies, opened a second time, takes the model this build kept at the
/// first. The step to check is said again and the names are stored, in a window's steps and by
/// `doc.open`, so once saved they stay when the count changes.
#[test]
fn a_wheel_opened_again_from_the_model_kept_here_stores_its_names() {
    let dir = tempfile::tempdir().unwrap();
    let (plain, _) = without_its_model(dir.path(), "spoked-wheel-9-0.69.0.sc");
    let mut first = Session::default();
    run(&mut first, "doc.open", json!({"path": plain}));
    assert!(names_stored(&first));
    crate::wait_for_kept_designs();
    for stepped in [true, false] {
        let mut s = Session::default();
        let reply = if stepped {
            let steps = crate::OpenSteps::start(&json!({"path": plain}), Default::default()).unwrap().expect("a design");
            assert!(steps.done(), "the kept model is taken");
            steps.finish(&mut s).unwrap()
        } else {
            run(&mut s, "doc.open", json!({"path": plain}))
        };
        assert!(reply["warnings"].to_string().contains("check that Mv, made on one of them"), "stepped {stepped}: {reply}");
        assert!(names_stored(&s) && !s.is_dirty() && s.undo.is_empty(), "stepped {stepped}");
        let again = dir.path().join(format!("again-{stepped}.json"));
        run(&mut s, "file.save_as", json!({"path": again}));
        let mut reopened = Session::default();
        let reply = run(&mut reopened, "doc.open", json!({"path": again}));
        assert!(reply.get("warnings").is_none(), "{reply}");
        let before = hub_and_rim(&reopened).map(|(name, _)| name);
        for count in [10, 8] {
            run(&mut reopened, "timeline.edit", json!({"feature": "Pat", "set": {"pattern.count": count}}));
            assert_eq!(hub_and_rim(&reopened).map(|(name, _)| name), before, "stepped {stepped}, {count} spokes");
        }
    }
}

/// #37253: a design rebuilt beside the window that has no saved body to keep. The file's model
/// that only says the names (as one saved while its checks ran does) gives them, with nothing to say. With none, the step to check is said. The names are stored each time, and by a save when
/// the rebuild was dropped.
#[test]
fn a_rebuild_with_no_body_to_keep_stores_the_names_of_the_pieces() {
    use crate::cmd::open_saved_model::Recheck;
    let dir = tempfile::tempdir().unwrap();
    let (_, path) = without_its_model(dir.path(), "spoked-wheel-9-0.69.0.sc");
    let bytes = std::fs::read(&path).unwrap();
    let stale = || solidcraft_io::read_design_with_stale_model(&bytes).unwrap().1;
    let mut unchecked = stale();
    unchecked.records["unchecked"] = json!(true);
    for (names, sure) in [(Some(stale()), true), (Some(unchecked), true), (None, false)] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        s.recheck = Recheck::start_named(s.doc.clone(), names.map(std::sync::Arc::new), s.model.state(), s.validation());
        let said = s.settle_recheck(true).join(" ");
        assert_eq!(said.contains("check that Mv, made on one of them"), !sure, "{said}");
        let records: Vec<_> = s.doc.features.iter().map(|f| (&f.name, &f.name_kept_by)).collect();
        assert!(names_stored(&s) && !s.doc.pieces_named_before, "sure {sure}, before {}: {records:?}", s.doc.pieces_named_before);
        if sure {
            let [(hub, low), (rim, up)] = hub_and_rim(&s);
            assert!(said.is_empty() && !s.is_dirty(), "{said}");
            assert!(hub == "Wheel (1)" && low.abs() < 1e-6 && rim == "Wheel" && (up - 10.0).abs() < 1e-6, "hub {hub} at {low}, rim {rim} at {up}");
        }
    }
    let mut dropped = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut dropped, "doc.open", json!({"path": path}));
    dropped.drop_recheck();
    run(&mut dropped, "file.save_as", json!({"path": dir.path().join("dropped.sc")}));
    assert!(names_stored(&dropped) && !dropped.doc.pieces_named_before);
}

/// #37253: joins switched on again while the design is still rebuilt beside the window split no body in
/// that rebuild. The one after it says the step to check, once, and stores their names.
#[test]
fn joins_switched_on_before_the_rebuild_ends_store_the_names_of_the_pieces() {
    use crate::cmd::open_saved_model::Recheck;
    let dir = tempfile::tempdir().unwrap();
    let (_, path) = without_its_model(dir.path(), "spoked-wheel-9-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s.drop_recheck();
    let on = |s: &mut Session, on: bool| {
        for join in ["J", "Pat"] {
            run(s, "timeline.suppress", json!({"feature": join, "suppressed": !on}));
        }
    };
    on(&mut s, false);
    s.recheck = Recheck::start_named(s.doc.clone(), None, s.model.state(), s.validation());
    assert!(s.rechecking() && s.doc.pieces_named_before);
    on(&mut s, true);
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(said.matches("check that Mv, made on one of them").count(), 1, "{said}");
    assert!(names_stored(&s) && !s.doc.pieces_named_before);
    assert!(s.undo.iter().all(|step| !step.doc.pieces_named_before));
}

/// #37253: a design the first build that stores the names saved without them is looked at again, and
/// one it saved with them is left alone, with nothing said. One with the later record
/// alone says what to check (#38829): that step may be one made after the join nobody looked at.
#[test]
fn a_wheel_saved_without_its_names_by_the_first_build_that_stores_them_gets_them() {
    let dir = tempfile::tempdir().unwrap();
    let (plain, _) = without_its_model(dir.path(), "spoked-wheel-9-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": plain}));
    // A join that build made later, which has a record, says nothing of the ones before it.
    run(&mut s, "solid.box", json!({"corner": [200, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new", "body_name": "Aside"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [205, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "join", "targets": ["Aside"], "name": "Later"}),
    );
    assert_eq!(s.doc.features.iter().find(|f| f.name == "Later").unwrap().name_kept_by, Some(Vec::new()));
    let saved = dir.path().join("saved.json");
    run(&mut s, "file.save_as", json!({"path": saved}));
    let mut design: serde_json::Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    // Format 101 while it was pending, as that build wrote it: with every change but the one that
    // settles the names (`join-piece-names-settled`). It says so before and after a release numbers it.
    design["format"] = json!(solidcraft_doc::format::format_string(101));
    design["format_pending"] = json!([
        "design-notes",
        "edit-face-driven",
        "hole-reference-length-in-design-unit",
        "joins-saved-as-one",
        "kicad-stackup-dimensions",
        "loft-section-loop-3d",
        "numbered-edge-link-planes",
        "rib-copy-side",
        "scale-turned-directions",
        "sketch-3d-blend-follows",
        "sketch-copy-visibility",
        "sketch-group-text",
        "surface-chamfer-up",
        "tangent-draft",
    ]);
    // With both records, with the pattern's alone, with none.
    let on_them = "J splits Wheel into Wheel and Wheel (1)";
    let on_one = "check that Mv, made on one of them";
    for (without, said) in [(None, None), (Some("J"), Some(on_them)), (Some("Pat"), Some(on_one))] {
        for f in design["features"].as_array_mut().unwrap() {
            if without.is_some_and(|name| f["name"] == name) {
                f.as_object_mut().unwrap().remove("name_kept_by");
            }
        }
        let first = dir.path().join(format!("first-{}.json", without.unwrap_or("both")));
        std::fs::write(&first, design.to_string()).unwrap();
        let mut opened = Session::default();
        let reply = run(&mut opened, "doc.open", json!({"path": first}));
        match said {
            Some(said) => assert!(reply["warnings"].to_string().contains(said) && reply["warnings"].to_string().contains("Mv"), "{reply}"),
            None => assert!(reply.get("warnings").is_none(), "{reply}"),
        }
        assert!(names_stored(&opened) && !opened.is_dirty());
    }
}

/// #37253: a design saved while its checks still ran (right after a STEP file was inserted, say) keeps
/// the names it was saved with as any other does, in a window's `doc.open` and in its steps: nothing is
/// said or unsaved, and once saved the Move stays on the rim when the count changes.
#[test]
fn a_wheel_saved_while_its_checks_ran_keeps_the_name_and_the_move_on_the_rim() {
    use std::io::{Read as _, Write as _};
    let dir = tempfile::tempdir().unwrap();
    let (_, path) = without_its_model(dir.path(), "spoked-wheel-9-0.69.0.sc");
    let mut from = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(path).unwrap())).unwrap();
    let mut to = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut marked = false;
    for i in 0..from.len() {
        let mut entry = from.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut manifest: serde_json::Value = serde_json::from_slice(&data).unwrap();
            manifest["model"]["unchecked"] = json!(true);
            data = serde_json::to_vec(&manifest).unwrap();
            marked = true;
        }
        to.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        to.write_all(&data).unwrap();
    }
    assert!(marked);
    let bytes = to.finish().unwrap().into_inner();
    let (_, stale) = solidcraft_io::read_design_with_stale_model(&bytes).unwrap();
    assert!(stale.is_unchecked());
    let path = dir.path().join("early.sc");
    std::fs::write(&path, bytes).unwrap();
    let on_the_rim = |s: &Session, when: &str| {
        let [(hub, low), (rim, up)] = hub_and_rim(s);
        assert!(
            hub == "Wheel (1)" && low.abs() < 1e-6 && rim == "Wheel" && (up - 10.0).abs() < 1e-6,
            "{when}: hub {hub} at {low}, rim {rim} at {up}"
        );
    };
    for stepped in [false, true] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        if stepped {
            let mut steps = crate::OpenSteps::start(&json!({"path": path}), Default::default()).unwrap().expect("a design");
            while steps.step() {}
            steps.finish(&mut s).unwrap();
        } else {
            run(&mut s, "doc.open", json!({"path": path}));
        }
        assert!(s.rechecking(), "stepped {stepped}: rebuilt beside the window");
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty() && s.undo.is_empty(), "stepped {stepped}: {said:?}");
        on_the_rim(&s, "opened");
        let again = dir.path().join(format!("again-{stepped}.json"));
        run(&mut s, "file.save_as", json!({"path": again}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": again}));
        for count in [10, 8] {
            run(&mut reopened, "timeline.edit", json!({"feature": "Pat", "set": {"pattern.count": count}}));
            on_the_rim(&reopened, &format!("stepped {stepped}, {count} spokes"));
        }
    }
}

/// #38829: 0.71.0 could open the wheel without looking at the names of its pieces, and save it again.
/// `spoked-wheel-9-unasked-0.71.0.sc` is that wheel as 0.71.0 saved it, less the join's and the
/// pattern's `name_kept_by` (and the hash of the design in its cache redone): the hub is `Wheel` and moved, though 0.69.0 moved the rim. Its saved bodies
/// agree with the rebuild, so only the missing records tell. The step to check is said once, in a
/// window's `doc.open`, in its steps and with no window, and the names are stored.
#[test]
fn a_wheel_0_71_0_saved_again_without_asking_names_the_step_to_check() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-9-unasked-0.71.0.sc");
    let (_, stale) = solidcraft_io::read_design_with_stale_model(&std::fs::read(&path).unwrap()).expect("its saved bodies are read");
    assert!(stale.final_state().unwrap().body("Wheel").is_some_and(|hub| hub.body.face_count() == 3), "saved with the hub as Wheel");
    let dir = tempfile::tempdir().unwrap();
    for (window, stepped) in [(true, false), (true, true), (false, false)] {
        let when = format!("window {window}, stepped {stepped}");
        let mut s = Session::default();
        if window {
            s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        }
        let reply = if stepped {
            let mut steps = crate::OpenSteps::start(&json!({"path": path}), Default::default()).unwrap().expect("a design");
            while steps.step() {}
            steps.finish(&mut s).unwrap()
        } else {
            run(&mut s, "doc.open", json!({"path": path}))
        };
        let said = format!("{} {}", reply["warnings"], s.settle_recheck(true).join(" "));
        assert_eq!(said.matches("check that Mv, made on one of them").count(), 1, "{when}: {said}");
        assert!(names_stored(&s) && !s.is_dirty() && s.undo.is_empty(), "{when}");
        let again = dir.path().join(format!("{window}-{stepped}.sc"));
        run(&mut s, "file.save_as", json!({"path": again}));
        let mut reopened = Session::default();
        let reply = run(&mut reopened, "doc.open", json!({"path": again}));
        assert!(reply.get("warnings").is_none(), "{when}: {reply}");
        for count in [10, 8] {
            run(&mut reopened, "timeline.edit", json!({"feature": "Pat", "set": {"pattern.count": count}}));
            let [(hub, up), (rim, low)] = hub_and_rim(&reopened);
            assert!(
                hub == "Wheel" && (up - 10.0).abs() < 1e-6 && rim == "Wheel (1)" && low.abs() < 1e-6,
                "{when}, {count}: {hub} at {up}, {rim} at {low}"
            );
        }
    }
}

/// `pattern-splits-two-0.71.0.sc`, made in 0.71.0: a pattern splits two bodies at once, which that build
/// stores no record for, and B is moved 30 up after it. It stores one for the joins before the pattern, so the
/// pattern is its own, and nothing is to be checked: B is the post at 110 that moved, as saved.
#[test]
fn a_pattern_0_71_0_split_two_bodies_with_opens_with_nothing_to_check() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pattern-splits-two-0.71.0.sc");
    for window in [true, false] {
        let mut s = Session::default();
        if window {
            s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        }
        assert!(run(&mut s, "doc.open", json!({"path": path})).get("warnings").is_none(), "window {window}");
        assert_eq!(s.settle_recheck(true), Vec::<String>::new(), "window {window}");
        let pattern = s.doc.features.iter().find(|f| f.name == "Pat").unwrap();
        let before: Vec<bool> =
            s.doc.features.iter().filter(|f| ["Low", "High", "Bar"].contains(&f.name.as_str())).map(|f| f.name_kept_by.is_some()).collect();
        assert!(before == [true; 3] && pattern.name_kept_by.as_ref().is_none_or(|kept| kept.len() == 2), "{:?}", pattern.name_kept_by);
        let moved = s.model.state().body("B").unwrap().body.exact_bounds().unwrap();
        assert!((moved.min.y - 110.0).abs() < 1e-6 && (moved.min.z - 30.0).abs() < 1e-6, "{moved:?}");
        assert!(!s.is_dirty() && s.undo.is_empty());
    }
}

/// #38721: the join and the pattern of an older wheel, suppressed or after the history marker when it
/// opens, brought back at once or once saved here. The step to check is said then, once, and the names
/// are stored, so they stay when the count changes and through Undo and Redo.
#[test]
fn joins_of_an_older_design_brought_back_store_the_names_and_say_the_step_to_check() {
    const CHECK: &str = "check that Mv, made on one of them";
    let dir = tempfile::tempdir().unwrap();
    let (plain, _) = without_its_model(dir.path(), "spoked-wheel-9-0.69.0.sc");
    let whole: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&plain).unwrap()).unwrap();
    let at = |name: &str| whole["features"].as_array().unwrap().iter().position(|f| f["name"] == name).unwrap();
    let (join, pattern) = (at("J"), at("Pat"));
    for rolled in [false, true] {
        for saved in [false, true] {
            let mut design = whole.clone();
            if rolled {
                design["marker"] = json!(join);
            } else {
                for k in [join, pattern] {
                    design["features"][k]["suppressed"] = json!(true);
                }
            }
            let mut path = dir.path().join(format!("off-{rolled}-{saved}.json"));
            std::fs::write(&path, design.to_string()).unwrap();
            let mut s = Session::default();
            let reply = run(&mut s, "doc.open", json!({"path": path}));
            assert!(!reply.to_string().contains(CHECK), "{reply}");
            if saved {
                path = dir.path().join(format!("saved-{rolled}.json"));
                run(&mut s, "file.save_as", json!({"path": path}));
                s = Session::default();
                run(&mut s, "doc.open", json!({"path": path}));
            }
            let case = format!("rolled back {rolled}, saved {saved}");
            let steps = s.undo.len();
            let reply = if rolled {
                run(&mut s, "timeline.rollback", json!({"position": "end"}))
            } else {
                run(&mut s, "timeline.suppress", json!({"features": ["J", "Pat"], "suppressed": false}))
            };
            assert_eq!(reply["warnings"].to_string().matches(CHECK).count(), 1, "{case}: {reply}");
            assert!(names_stored(&s), "{case}");
            assert!(s.undo.len() <= steps + 1, "{case}");
            let named = hub_and_rim(&s).map(|(name, _)| name);
            for count in [10, 8] {
                let reply = run(&mut s, "timeline.edit", json!({"feature": "Pat", "set": {"pattern.count": count}}));
                assert!(!reply.to_string().contains(CHECK), "{case}: {reply}");
                assert_eq!(hub_and_rim(&s).map(|(name, _)| name), named, "{case}, {count} spokes");
                run(&mut s, "edit.undo", json!({}));
            }
            if !rolled {
                run(&mut s, "edit.undo", json!({}));
                let reply = run(&mut s, "edit.redo", json!({}));
                assert!(names_stored(&s) && !reply.to_string().contains(CHECK), "{case}: {reply}");
            }
        }
    }
}

/// #38721: a window evaluates a command ahead on a copy of the design, and its results, taken from the
/// cache, have no history of their faces. SolidCraft 0.70.0 saved this wheel with J and Spokes
/// suppressed. Switched on so, from its file and from one saved here, they store the names and say the
/// step to check, and the hub (432 pi) has the name, as in 0.70.0, also when the count changes. The file
/// saved here keeps its results: opened, the spoke the pattern copies comes without a history.
#[test]
fn joins_switched_on_in_a_window_store_the_names_and_say_the_step_to_check() {
    let dir = tempfile::tempdir().unwrap();
    let (old, here) = (dir.path().join("off.sc"), dir.path().join("off-here.sc"));
    std::fs::write(&old, include_bytes!("fixtures/spoked-wheel-12-off-0.70.0.sc")).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": old}));
    run(&mut s, "file.save_as", json!({"path": here}));
    let ahead = |s: &mut Session, id: &str, params: serde_json::Value| {
        let evaluated = s.ahead().evaluate(&[(id.to_string(), params.clone())]).unwrap();
        s.prime(&evaluated);
        let reply = run(s, id, params);
        s.unprime();
        reply
    };
    let on_hub = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let wheel = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Wheel").and_then(|b| b["volume_mm3"].as_f64()).unwrap();
        (wheel - 432.0 * std::f64::consts::PI).abs() < 1e-3
    };
    for path in [old, here] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.doc.pieces_named_before, "{said:?}");
        let reply = ahead(&mut s, "timeline.suppress", json!({"features": ["J", "Spokes"], "suppressed": false}));
        let stored = |name: &str| s.doc.features.iter().any(|f| f.name == name && f.name_kept_by.as_ref().is_some_and(|r| !r.is_empty()));
        assert!(stored("J") && stored("Spokes"), "{}: {reply}", path.display());
        assert_eq!(reply["warnings"].to_string().matches("check that Lift, made on one of them").count(), 1, "{reply}");
        assert_eq!(s.model.last_recomputed, 0, "{}: the window evaluates nothing itself", path.display());
        assert!(on_hub(&mut s), "{}", path.display());
        for count in [13, 11] {
            ahead(&mut s, "timeline.edit", json!({"feature": "Spokes", "set": {"pattern.count": count}}));
            assert!(on_hub(&mut s), "{}, {count} spokes", path.display());
        }
    }
}
