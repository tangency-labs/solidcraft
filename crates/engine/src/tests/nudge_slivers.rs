//! #1488: a loft joined into a slab, flush with the slab's outer face and its bottom, takes the
//! boolean's last retry (the tool nudged a fraction of a micron). That leaves sliver faces
//! along the flush faces, one of which reads as a face whose boundary crosses itself; every
//! later round on the body was then refused for it ("the rounds would leave openings"), even
//! one 36 mm away. A round is now refused only for crossed faces it makes.

use solidcraft_derive::json;
use solidcraft_kernel::FaceKind;

use super::run;
use crate::Session;

/// The issue's slab `width` thick with a window through it and the pleat loft joined into it.
fn slab_with_pleat(width: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-60, 0, 0], "length": 120, "width": width, "height": 95, "body_name": "Wall"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-24, -0.5, -1], "length": 48, "width": width + 1.0, "height": 91, "operation": "cut", "targets": ["Wall"]}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bottom"}));
    run(
        &mut s,
        "sketch.line",
        json!({"closed": true, "infer": false, "connect": false, "points": [
            [-26, 3], [-24.76384, 3], [-16.0568, 14.97217], [-8, 4.90117], [0, 14.90117], [8, 4.90117], [16.0568, 14.97217], [24.76384, 3], [26, 3],
            [26, 0], [23.23616, 0], [15.9432, 10.02783], [8, 0.09883], [0, 10.09883], [-8, 0.09883], [-15.9432, 10.02783], [-23.23616, 0], [-26, 0]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 90.5, "name": "Top"}));
    run(
        &mut s,
        "sketch.line",
        json!({"closed": true, "infer": false, "connect": false, "points": [
            [-26, 3], [-24, 3], [-16, 3], [-8, 3], [0, 3], [8, 3], [16, 3], [24, 3], [26, 3],
            [26, 0], [24, 0], [16, 0], [8, 0], [0, 0], [-8, 0], [-16, 0], [-24, 0], [-26, 0]]}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.loft",
        json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}], "operation": "join", "targets": ["Wall"], "name": "Pleat"}),
    );
    s
}

fn wall(s: &Session) -> solidcraft_kernel::Body {
    s.model.state().body("Wall").map(|b| b.body.clone()).unwrap()
}

#[cfg(feature = "solidcore")]
/// The R1 round on the slab's end edge at x = −60 works after the join, as it does on the 3 mm
/// slab (and on the 3.5 mm one before the loft), and adds no crossed face of its own.
#[test]
fn a_round_far_from_the_joined_loft_works() {
    for (width, pick) in [(3.5, [-60.0, 1.75, 95.0]), (3.0, [-60.0, 1.5, 95.0])] {
        let mut s = slab_with_pleat(width);
        let before = wall(&s);
        let r = s.execute("solid.fillet", &json!({"body": "Wall", "edges": [pick], "radius": 1}));
        assert!(r.is_ok(), "{width} mm: {r:?}");
        let after = wall(&s);
        assert_eq!(after.face_count(), before.face_count() + 1, "{width} mm: one round face");
        assert_eq!(after.crossed_faces().unwrap(), before.crossed_faces().unwrap(), "{width} mm");
        // The round lies along the picked edge: the end face's top corner is gone.
        let m = solidcraft_kernel::measure(&after).unwrap();
        assert!((m.bbox.min.x + 60.0).abs() < 1e-6 && (m.bbox.max.z - 95.0).abs() < 1e-6, "{width} mm: {:?}", m.bbox);
    }
}

/// A round that does cross faces is still refused, joined loft or not (#871's check stands).
#[test]
fn rounds_that_overlap_are_still_refused() {
    let mut s = slab_with_pleat(3.5);
    // Both long top edges of the 3.5 mm slab with a radius over half its thickness.
    let r = s.execute("solid.fillet", &json!({"body": "Wall", "edges": [[-40, 0, 95], [-40, 3.5, 95]], "radius": 2}));
    assert!(r.is_err(), "{r:?}");
}

/// `join-hairline-step-round-0.69.0.sc` was saved by SolidCraft 0.69.0 from a 40 x 30 x 20 block
/// with a 16 x 15 x 20 boss joined 0.000015 mm behind its front face, and a 1 mm round of the
/// block's front top edge picked beside the boss. 0.69.0 read the two front faces as one, so the
/// boss parted the edge and only the 8 mm beside it were rounded. The hairline step now keeps the
/// block's front face whole and the round takes the 16 mm past the boss too. Opened now, the
/// saved part is shown first, the rebuild says it came out differently and keeps it, and Undo
/// shows the new one.
#[test]
fn a_join_behind_a_hairline_step_saved_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-hairline-step-round-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let part = |s: &Session| {
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        (bodies[0].body.face_count(), solidcraft_kernel::measure(&bodies[0].body).unwrap().volume)
    };
    // The block and what stands above it of the boss, less the round along `length` mm.
    let rounded = |length: f64| 40.0 * 30.0 * 20.0 + 16.0 * 15.0 * 6.0 - (1.0 - std::f64::consts::FRAC_PI_4) * length;
    let (faces, volume) = part(&opened);
    // The block's six, the boss's five above and in front of it, and the round.
    assert_eq!(faces, 12);
    assert!((volume - rounded(8.0)).abs() < 1e-3, "shown as 0.69.0 saved it: {volume}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    assert!((part(&opened).1 - rounded(8.0)).abs() < 1e-3, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let (_, volume) = part(&opened);
    assert!((volume - rounded(24.0)).abs() < 1e-3, "{volume}");
}

/// `cylinder-groove-0.71.0.sc` was saved by SolidCraft 0.71.0 from a 40 x 30 x 10 block and a
/// cylinder of radius 5 along its top, cut 0.000015 mm deep into it (#21194). 0.71.0 read the
/// cylinder's lowest strip and the top as one face and gave the block back whole. The groove, a
/// circular segment 0.0245 mm wide, now parts the top in two. Opened now, the saved block is shown
/// first, the rebuild says it came out differently and keeps it, and Undo shows the grooved one.
#[test]
fn a_cylinder_groove_lost_by_0_71_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cylinder-groove-0.71.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let part = |s: &Session| {
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        (bodies[0].body.face_count(), solidcraft_kernel::measure(&bodies[0].body).unwrap().volume)
    };
    let (faces, volume) = part(&opened);
    assert_eq!(faces, 6, "shown as 0.71.0 saved it");
    assert!((volume - 12_000.0).abs() < 1e-6, "{volume}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    assert_eq!(part(&opened).0, 6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let (faces, volume) = part(&opened);
    // The block's sides and bottom, the top's two halves and the groove's floor. The groove adds
    // its two lines and, at either end, an arc and one more piece of the block's edge to the 12
    // edges, and 4 corners to the 8.
    assert_eq!(faces, 8);
    let body = &opened.model.state().bodies[0].body;
    assert_eq!((body.edge_count(), body.vertex_count()), (18, 12));
    let floors = solidcraft_kernel::face_kinds(body).into_iter().filter(|kind| *kind == FaceKind::Cylinder).count();
    assert_eq!(floors, 1);
    assert!((volume - 12_000.0).abs() < 1e-3, "{volume}");
}
