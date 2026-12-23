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
