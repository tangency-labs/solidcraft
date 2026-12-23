//! Offset Face on the top of a plate with a flange: the bend's inside round follows the top down
//! and its outside round stays.

use super::*;

/// The volume of the only body and its number of faces.
fn sheet(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let b = &m["bodies"][0];
    (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
}

/// `offset-flanged-plate-0.69.0.sc`, saved by SolidCraft 0.69.0: an 80 x 50 plate of 2.5 mm sheet
/// with a 15 mm flange on its long edge, bent with 2.5 mm inside, its top moved in by 1 mm. It
/// opens as it was. The top and the inside round go down together, over the 47.5 mm from the
/// plate's far edge to the flange's inside, so a move by `d` takes off `80 * 47.5 * d`. By 2 mm
/// it was refused ("its offset's loops cross"); it leaves 12178.0972 - 7600 = 4578.0972 mm³, and
/// the bend's two rounds, whose names later features keep.
#[test]
fn the_top_of_a_flanged_plate_from_0_69_0_moves_in_by_most_of_its_thickness() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-flanged-plate-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    let round = |r: f64, turn: f64| turn * std::f64::consts::PI / 4.0 * r * r;
    let whole = 80.0 * (2.5 * 45.0 + round(5.0, 1.0) - round(2.5, 1.0) + 2.5 * 10.0);
    let at = |s: &mut Session, d: f64| {
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{d}: {errors:?}");
        let (volume, faces) = sheet(s);
        let want = whole - 80.0 * 47.5 * d;
        assert!(rel(volume, want) < 1e-6 && faces == 10, "{d}: {volume} with {faces} faces, against {want}");
    };
    at(&mut s, 1.0);
    for d in [2.0, 2.25, 0.5, 1.0] {
        run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": -d}}));
        at(&mut s, d);
    }
    run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": -2}}));
    let (volume, _) = sheet(&mut s);
    assert!((volume - 4578.097).abs() < 1e-3, "{volume}");
}

/// #37278: the volume of a plate 80 long and `wide`, `t` thick, with a flange `high` on its short edge, bent
/// with `r` inside, less what its top moved in by `d` takes off: the top and the inside round go
/// down together over the `80 - t` from the far edge to the flange's inside.
fn flanged(wide: f64, t: f64, r: f64, high: f64, d: f64) -> f64 {
    let bend = std::f64::consts::PI / 4.0 * ((r + t) * (r + t) - r * r);
    wide * (t * (80.0 - r - t) + bend + t * (high - r - t) - (80.0 - t) * d)
}

/// #37278: at these thicknesses and radii the bend's cylinder runs on past the bend, so the bend
/// was not taken for a round: the top moved without it and left a step `d` high where the bend
/// begins, as wide as the plate, with nothing said. The bend follows now, in and out, and however
/// long it is: a surface that runs on by a small angle runs on, beside 5 m of bend too.
#[test]
fn a_flange_s_bend_follows_the_top_at_every_radius() {
    let short = [(1.0, 1.0), (2.0, 1.2), (2.0, 4.0), (2.5, 2.5), (3.0, 3.0), (5.0, 5.0)].map(|(t, r)| (50.0, t, r));
    let long = [(300.0, 3.0, 3.0), (2000.0, 1.0, 1.0), (2000.0, 3.0, 3.0), (5000.0, 5.0, 5.0)];
    for (wide, t, r) in short.into_iter().chain(long) {
        for share in [0.9, 0.5, -0.4] {
            let (d, high): (f64, f64) = (share * t, 15.0 + r + t);
            let mut s = Session::default();
            let rule = json!({"name": "R", "thickness": format!("{t} mm"), "k_factor": 0.44, "bend_radius": format!("{r} mm"), "active": true});
            run(&mut s, "sheet.manage_rules", rule);
            run(&mut s, "sketch.create", json!({"name": "Base", "plane": "XY"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"sketch": "Base", "p0": [0, 0], "p1": [80, wide]}));
            run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
            run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[80, wide / 2.0, t]], "height": high}));
            run(&mut s, "solid.offset_face", json!({"faces": [[30, 20, t]], "distance": -d}));
            let (volume, faces) = sheet(&mut s);
            let want = flanged(wide, t, r, high, d);
            assert!(rel(volume, want) < 1e-6 && faces == 10, "{wide} {t} {r} {d}: {volume} with {faces} faces, against {want}");
        }
    }
}

/// #37278: `offset-flanged-plate-step-0.69.0.sc` and `offset-flanged-plate-step-0.70.0.sc`, saved
/// by those releases: a 3 mm plate bent with 3 mm inside, its top moved in by 2 mm and the step of
/// 300 mm³ left at the bend. Each opens as saved and says that it now comes out differently. Undo
/// shows the rebuild, whose bend moved with the top, and so does another distance.
#[test]
fn a_plate_saved_with_a_step_opens_as_saved_and_says_so() {
    for release in ["0.69.0", "0.70.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/offset-flanged-plate-step-{release}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("differently"), "{release}: {said}");
        let (volume, faces) = sheet(&mut s);
        let saved = flanged(50.0, 3.0, 3.0, 15.0, 2.0) + 300.0;
        assert!(rel(volume, saved) < 1e-6 && faces == 11, "{release}: {volume} with {faces} faces, against {saved}");
        run(&mut s, "edit.undo", json!({}));
        let (volume, faces) = sheet(&mut s);
        let want = flanged(50.0, 3.0, 3.0, 15.0, 2.0);
        assert!(rel(volume, want) < 1e-6 && faces == 10, "{release} rebuilt: {volume} with {faces} faces, against {want}");
        for d in [1.0, 2.0] {
            run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": -d}}));
            let (volume, faces) = sheet(&mut s);
            let want = flanged(50.0, 3.0, 3.0, 15.0, d);
            assert!(rel(volume, want) < 1e-6 && faces == 10, "{release} {d}: {volume} with {faces} faces, against {want}");
        }
    }
}
