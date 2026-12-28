//! Midsurface where a wall steps in thickness (`steps` and `level`, #32886). The areas are the
//! sheets' own, derived for each part; a face between two levels adds its length times the
//! distance between the two mid-planes.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn design(commands: &[(&str, Value)]) -> Session {
    let mut s = crate::session();
    for (cmd, p) in commands {
        s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
    }
    s
}

/// A box of `size` with its lowest corner at `at`, joined to (or cut from) `Part`, which the first
/// one makes.
fn block(at: [f64; 3], size: [f64; 3], operation: &str) -> (&'static str, Value) {
    let mut p = json!({"corner": at, "length": size[0], "width": size[1], "height": size[2], "operation": operation});
    if operation == "new" {
        p["body_name"] = json!("Part");
    } else {
        p["targets"] = json!(["Part"]);
    }
    ("solid.box", p)
}

/// What a midsurface came out as.
#[derive(Debug)]
struct Made {
    area: f64,
    faces: usize,
    bodies: usize,
    /// Its lowest and highest z.
    z: [f64; 2],
    warning: String,
}

fn midsurface(s: &mut Session, extra: &Value) -> Result<Made, String> {
    let mut p = json!({"body": "Part", "body_name": "Mid"});
    for (k, v) in extra.as_object().unwrap() {
        p[k.as_str()] = v.clone();
    }
    let reply = s.execute("surface.midsurface", &p).map_err(|e| e.to_string())?;
    Ok(made(s, reply.get("warning").and_then(Value::as_str).unwrap_or_default()))
}

/// What the bodies other than `Part` are now.
fn made(s: &Session, warning: &str) -> Made {
    let state = s.model.state();
    let made: Vec<_> = state.bodies.iter().filter(|b| b.name != "Part").collect();
    let mut out = Made { area: 0.0, faces: 0, bodies: made.len(), z: [f64::INFINITY, f64::NEG_INFINITY], warning: warning.to_string() };
    for b in made {
        let bounds = b.body.exact_bounds().unwrap();
        out.area += solidcraft_kernel::measure(&b.body).unwrap().area;
        out.faces += b.body.face_count();
        out.z = [out.z[0].min(bounds.min.z), out.z[1].max(bounds.max.z)];
    }
    out
}

#[track_caller]
fn check(made: &Made, area: f64, faces: usize, z: [f64; 2]) {
    assert!((made.area - area).abs() < 1e-5, "area {area}: {made:?}");
    assert_eq!(made.faces, faces, "{made:?}");
    assert!((made.z[0] - z[0]).abs() < 1e-6 && (made.z[1] - z[1]).abs() < 1e-6, "z {z:?}: {made:?}");
}

/// A plate 100 x 60, 4 thick on one half and 2 on the other, flat underneath.
fn stepped_plate() -> Session {
    design(&[block([0.0, 0.0, 0.0], [50.0, 60.0, 4.0], "new"), block([50.0, 0.0, 0.0], [50.0, 60.0, 2.0], "join")])
}

/// Each half's sheet is 50 x 60 = 3000 mm², at z = 2 and z = 1. Apart, they are what they were
/// before the choice; connected, a face 60 long and 1 high joins them: 6060 in one body.
#[test]
fn a_stepped_plates_two_sheets_are_apart_or_connected() {
    for how in [json!({}), json!({"steps": "apart"})] {
        check(&midsurface(&mut stepped_plate(), &how).unwrap(), 6000.0, 2, [1.0, 2.0]);
    }
    let made = midsurface(&mut stepped_plate(), &json!({"steps": "connected"})).unwrap();
    check(&made, 6060.0, 3, [1.0, 2.0]);
    assert_eq!((made.bodies, made.warning.as_str()), (1, ""), "{made:?}");
    // Not sewn, the face between is a body of its own.
    let made = midsurface(&mut stepped_plate(), &json!({"steps": "connected", "stitch": false})).unwrap();
    check(&made, 6060.0, 3, [1.0, 2.0]);
    assert_eq!(made.bodies, 3);
}

/// The two halves cover as much, so the sheet lies halfway through the thinner one, z = 1, or
/// where `level` says, from the flat underside.
#[test]
fn a_stepped_plate_on_one_level_is_one_face() {
    for (level, z) in [(None, 1.0), (Some("1.5 mm"), 1.5), (Some("0 mm"), 0.0), (Some("4 mm"), 4.0)] {
        let mut p = json!({"steps": "one_level"});
        if let Some(level) = level {
            p["level"] = json!(level);
        }
        let made = midsurface(&mut stepped_plate(), &p).unwrap();
        check(&made, 6000.0, 1, [z, z]);
        assert!(made.warning.contains("it runs on at one level") && !made.warning.contains("need a decision"), "{made:?}");
    }
}

/// A plate 100 x 60 x 3 with a pad 40 x 20 x 3 on it.
fn padded_plate() -> Session {
    design(&[block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new"), block([30.0, 20.0, 3.0], [40.0, 20.0, 3.0], "join")])
}

/// By default the pad and the plate still need a decision. On one level the plate's sheet runs on
/// under the pad, 6000 mm² at z = 1.5. Connected, with the pad let through (its span is 4.7 times
/// its 6 mm), its sheet is at z = 3 over 40 x 20, the plate's has that cut out, and four faces 1.5
/// high stand round it: 6000 + 120 x 1.5 = 6180.
#[test]
fn a_pad_is_a_decision_run_through_or_connected() {
    let refused = midsurface(&mut padded_plate(), &json!({})).unwrap_err();
    assert!(refused.contains("no pairs to build"), "{refused}");
    check(&midsurface(&mut padded_plate(), &json!({"steps": "one_level"})).unwrap(), 6000.0, 1, [1.5, 1.5]);
    check(&midsurface(&mut padded_plate(), &json!({"steps": "one_level", "level": 2})).unwrap(), 6000.0, 1, [2.0, 2.0]);
    let made = midsurface(&mut padded_plate(), &json!({"steps": "connected", "min_aspect": 4})).unwrap();
    check(&made, 6180.0, 6, [1.5, 3.0]);
    assert_eq!(made.bodies, 1, "{made:?}");
    // The openings a pad stands in are no holes to fill.
    let made = midsurface(&mut padded_plate(), &json!({"steps": "connected", "min_aspect": 4, "carry_holes": false})).unwrap();
    check(&made, 6180.0, 6, [1.5, 3.0]);
    // Too chunky to be built, the pad is left out and said; the plate is whole.
    let made = midsurface(&mut padded_plate(), &json!({"steps": "connected"})).unwrap();
    check(&made, 6000.0, 1, [1.5, 1.5]);
    assert!(made.warning.contains("need a decision"), "{made:?}");
}

/// A recess 40 x 20, 2 deep, in a plate 4 thick: the sheets are at z = 2 and, under the recess,
/// z = 1, with faces 1 high round it: 6000 + 120.
#[test]
fn a_recess_is_run_through_or_connected() {
    let part = || design(&[block([0.0, 0.0, 0.0], [100.0, 60.0, 4.0], "new"), block([30.0, 20.0, 2.0], [40.0, 20.0, 2.0], "cut")]);
    check(&midsurface(&mut part(), &json!({"steps": "one_level"})).unwrap(), 6000.0, 1, [2.0, 2.0]);
    check(&midsurface(&mut part(), &json!({"steps": "connected"})).unwrap(), 6120.0, 6, [1.0, 2.0]);
}

/// A round pad of radius 10, 3 high, on a plate 3 thick: a cylinder 1.5 high between the two
/// sheets, 6000 + 2 pi 10 x 1.5 = 6000 + 30 pi.
#[test]
fn a_round_pad_is_connected_by_a_cylinder() {
    let mut s = design(&[
        block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new"),
        ("solid.cylinder", json!({"base": [50, 30, 3], "axis": "Z", "radius": 10, "height": 3, "operation": "join", "targets": ["Part"]})),
    ]);
    let made = midsurface(&mut s, &json!({"steps": "connected", "min_aspect": 2})).unwrap();
    check(&made, 6000.0 + 30.0 * std::f64::consts::PI, 3, [1.5, 3.0]);
    assert_eq!(made.bodies, 1, "{made:?}");
}

/// A pad in a corner of the plate, 40 x 20 and 3 high on 3: steps on its two inner sides only,
/// (40 + 20) x 1.5 = 90. The limit suggested for the plate alone, 4.5, leaves the 6 mm there out,
/// and the sheet with a notch of 40 x 20 (5200, as 0.72.0 builds it); with the steps asked for it
/// takes 6 too. A limit that was given is kept, and the notch with it.
#[test]
fn a_pad_at_the_plates_corner_is_connected_on_its_inner_sides() {
    let part = || design(&[block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new"), block([0.0, 0.0, 3.0], [40.0, 20.0, 3.0], "join")]);
    check(&midsurface(&mut part(), &json!({"steps": "connected", "min_aspect": 4})).unwrap(), 6090.0, 4, [1.5, 3.0]);
    check(&midsurface(&mut part(), &json!({"steps": "one_level"})).unwrap(), 6000.0, 1, [1.5, 1.5]);
    check(&midsurface(&mut part(), &json!({"steps": "one_level", "max_thickness": 4.5})).unwrap(), 5200.0, 1, [1.5, 1.5]);
    check(&midsurface(&mut part(), &json!({})).unwrap(), 5200.0, 1, [1.5, 1.5]);
}

/// A plate 60 wide that goes from 4 to 2 thick over a slope from x = 50 to 55. The face between
/// runs from (50, 2) to (55, 1), halfway through the slope: 60 x (50 + sqrt(26) + 45). On one
/// level the sheet runs on under the slope, 100 x 60, halfway through the larger, thicker part.
#[test]
fn a_leaning_step_is_connected_halfway_through_its_slope() {
    let part = || {
        design(&[
            ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"})),
            ("sketch.line", json!({"points": [[0, 0], [100, 0], [100, 2], [55, 2], [50, 4], [0, 4]], "closed": true})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 60, "body_name": "Part"})),
        ])
    };
    let made = midsurface(&mut part(), &json!({"steps": "connected"})).unwrap();
    check(&made, 60.0 * (95.0 + 26.0_f64.sqrt()), 3, [1.0, 2.0]);
    assert_eq!(made.bodies, 1, "{made:?}");
    check(&midsurface(&mut part(), &json!({"steps": "one_level"})).unwrap(), 6000.0, 1, [2.0, 2.0]);
}

/// A wall 3 thick and up to z = 30 along the middle of the stepped plate, across the step. The
/// plate's four sheets each reach its halfway plane, y = 30: 4 x 50 x 30 = 6000. Connected, the
/// face at the step reaches it too, 30 x 1 on each side, and the wall's foot follows the step:
/// 50 x 28 + 50 x 29 = 2850. On one level, z = 1, its foot is one line: 100 x 29 = 2900.
#[test]
fn a_wall_across_the_step_meets_the_plate_on_every_level() {
    let part = || {
        design(&[
            block([0.0, 0.0, 0.0], [50.0, 60.0, 4.0], "new"),
            block([50.0, 0.0, 0.0], [50.0, 60.0, 2.0], "join"),
            block([0.0, 28.5, 1.0], [100.0, 3.0, 29.0], "join"),
        ])
    };
    let connected = midsurface(&mut part(), &json!({"steps": "connected"})).unwrap();
    assert!((connected.area - 8910.0).abs() < 1e-5, "{connected:?}");
    let level = midsurface(&mut part(), &json!({"steps": "one_level"})).unwrap();
    assert!((level.area - 8900.0).abs() < 1e-5, "{level:?}");
    assert!((level.z[0] - 1.0).abs() < 1e-6, "{level:?}");
}

/// A level that has nothing to do, or lies off the wall, is refused, never ignored: with another
/// choice, on a plate that does not step, below the flat side or past the thickest part, and on
/// a wall with a pad on each side, which has no flat side.
#[test]
fn a_level_that_cannot_be_is_refused() {
    let refused = |s: &mut Session, p: Value, words: &str| {
        let why = midsurface(s, &p).unwrap_err();
        assert!(why.contains(words), "{p}: {why}");
    };
    refused(&mut stepped_plate(), json!({"level": 1}), "when `steps` is one_level");
    refused(&mut stepped_plate(), json!({"steps": "connected", "level": 1}), "when `steps` is one_level");
    refused(&mut stepped_plate(), json!({"steps": "one_level", "level": -1}), "must be 0 or more");
    refused(&mut stepped_plate(), json!({"steps": "one_level", "level": 5}), "outside the wall");
    refused(&mut stepped_plate(), json!({"steps": "middle"}), "steps");
    refused(&mut design(&[block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new")]), json!({"steps": "one_level", "level": 1}), "none of the walls");
    let both = || {
        design(&[
            block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new"),
            block([10.0, 10.0, 3.0], [30.0, 40.0, 1.0], "join"),
            block([60.0, 10.0, -2.0], [30.0, 40.0, 2.0], "join"),
        ])
    };
    refused(&mut both(), json!({"steps": "one_level", "level": 1}), "no flat side");
    // Its own main level needs none: the plate's, 6000 at z = 1.5.
    check(&midsurface(&mut both(), &json!({"steps": "one_level"})).unwrap(), 6000.0, 1, [1.5, 1.5]);
    // Connected: sheets at 1.5, 2 and 0.5, faces 140 long and 0.5 and 1 high.
    check(&midsurface(&mut both(), &json!({"steps": "connected"})).unwrap(), 6000.0 + 140.0 * 1.5, 11, [0.5, 2.0]);
}

/// A floor 100 x 60 whose top is flat at z = 3 and whose underside steps, 3 thick and then 2, with
/// a rib 3 thick and 20 high along the middle of the top, across the step. The rib splits the top
/// in two, and the floor's halfway planes are at z = 1.5 and z = 2.
///
/// Connected, the rib's foot steps with the floor, 50 x 21.5 + 50 x 21 = 2125, and the face at the
/// step reaches it on both sides, 2 x 30 x 0.5 = 30: 6000 + 2125 + 30. On one level the floor lies
/// at z = 2, halfway through the thinner half, and the rib is 100 x 21 = 2100; 1.5 below the top
/// it lies at z = 1.5 and the rib is 100 x 21.5 = 2150.
#[test]
fn a_rib_on_the_flat_side_steps_with_the_floor() {
    let part = || {
        design(&[
            block([0.0, 0.0, 0.0], [50.0, 60.0, 3.0], "new"),
            block([50.0, 0.0, 1.0], [50.0, 60.0, 2.0], "join"),
            block([0.0, 28.5, 3.0], [100.0, 3.0, 20.0], "join"),
        ])
    };
    let made = midsurface(&mut part(), &json!({"steps": "connected"})).unwrap();
    assert!((made.area - 8155.0).abs() < 1e-5 && (made.z[0] - 1.5).abs() < 1e-6, "{made:?}");
    assert!(!made.warning.contains("was not made"), "{made:?}");
    for (p, area, z) in [(json!({"steps": "one_level"}), 8100.0, 2.0), (json!({"steps": "one_level", "level": "1.5 mm"}), 8150.0, 1.5)] {
        let made = midsurface(&mut part(), &p).unwrap();
        assert!((made.area - area).abs() < 1e-5 && (made.z[0] - z).abs() < 1e-6, "{p}: {made:?}");
    }
}

/// Plates 8 and 3 thick side by side, 100 x 60 each and flat underneath, with a rib 60 x 3 x 5 on
/// the thin one that ends inside it. The rib's top closes the rib, and is no thickness of the
/// plate, though it lies 8 over the underside as the thick plate's top does. The plates cover as
/// much, so the sheet is at z = 1.5: 200 x 60 = 12000, and the rib from there to its top, 60 x 6.5.
#[test]
fn a_ribs_top_is_no_level_of_the_plate_it_stands_on() {
    let mut s = design(&[
        block([0.0, 0.0, 0.0], [100.0, 60.0, 8.0], "new"),
        block([100.0, 0.0, 0.0], [100.0, 60.0, 3.0], "join"),
        block([120.0, 28.5, 3.0], [60.0, 3.0, 5.0], "join"),
    ]);
    let made = midsurface(&mut s, &json!({"steps": "one_level", "max_thickness": 12})).unwrap();
    assert!((made.area - 12390.0).abs() < 1e-5, "{made:?}");
    assert!((made.z[0] - 1.5).abs() < 1e-6 && (made.z[1] - 8.0).abs() < 1e-6, "{made:?}");
}

/// A pad 40 x 40 x 2 on a plate 100 x 60 x 3 with a rib 35 x 3, 10 high, standing against its side.
/// The plate's sheet is open under the pad alone, not under the rib's foot: 6000 - 1600 at z = 1.5,
/// the pad's 1600 at z = 2.5, 160 x 1 round it, and the rib from z = 1.5 to 13, 35 x 11.5 = 402.5.
#[test]
fn a_rib_against_a_pad_keeps_the_plate_under_its_foot() {
    let mut s = design(&[
        block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new"),
        block([10.0, 10.0, 3.0], [40.0, 40.0, 2.0], "join"),
        block([50.0, 28.5, 3.0], [35.0, 3.0, 10.0], "join"),
    ]);
    let made = midsurface(&mut s, &json!({"steps": "connected", "max_thickness": 6})).unwrap();
    assert!((made.area - 6562.5).abs() < 1e-5, "{made:?}");
    // The step goes all the way round. The plate's sheet has no edge under the rib, which ends
    // inside it, so their joint is said, as it is without the pad.
    assert!(!made.warning.contains("along the step"), "{made:?}");
}

/// A bore of radius 4 through a pad 40 x 20 x 3 and the plate 3 thick under it. In the middle of
/// the pad it takes 16 pi of the pad's sheet, and the plate's opening round the pad holds it:
/// 6000 - 16 pi + 120 x 1.5. On the middle of the pad's short side it takes 8 pi of each sheet and
/// 8 of the step's 120, and the bore gets no wall: 6000 - 16 pi + 112 x 1.5, the step in 5 faces.
#[test]
fn a_bore_through_a_pad_is_no_step() {
    let part = |x: f64| {
        design(&[
            block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new"),
            block([30.0, 20.0, 3.0], [40.0, 20.0, 3.0], "join"),
            ("solid.cylinder", json!({"base": [x, 30, 0], "axis": "Z", "radius": 4, "height": 6, "operation": "cut", "targets": ["Part"]})),
        ])
    };
    let bore = 16.0 * std::f64::consts::PI;
    let how = json!({"steps": "connected", "min_aspect": 4});
    check(&midsurface(&mut part(50.0), &how).unwrap(), 6180.0 - bore, 6, [1.5, 3.0]);
    check(&midsurface(&mut part(70.0), &how).unwrap(), 6168.0 - bore, 7, [1.5, 3.0]);
}

/// On a panel 4000 x 2000 the two thicknesses are told apart however little they differ. 2.5 beside
/// 2: the mid-planes are 0.25 apart, a face 2000 x 0.25 = 500 between them. 2.4 beside 2 on one
/// level: one face, halfway through the thinner.
#[test]
fn a_small_step_on_a_large_panel_is_still_a_step() {
    let part = |t: f64| design(&[block([0.0, 0.0, 0.0], [2000.0, 2000.0, t], "new"), block([2000.0, 0.0, 0.0], [2000.0, 2000.0, 2.0], "join")]);
    let made = midsurface(&mut part(2.5), &json!({"steps": "connected"})).unwrap();
    assert!((made.area - 8_000_500.0).abs() < 1e-2 && made.faces == 3, "{made:?}");
    let made = midsurface(&mut part(2.4), &json!({"steps": "one_level"})).unwrap();
    assert!((made.area - 8_000_000.0).abs() < 1e-2 && made.faces == 1 && (made.z[1] - 1.0).abs() < 1e-5, "{made:?}");
}

/// A pad 40 x 30 x 1 on a pad 60 x 40 x 1 on a plate 3 thick: the sheets lie at z = 1.5, 2 and 2.5,
/// with 200 x 0.5 and 140 x 0.5 round the pads. On one level the plate's sheet runs under both.
#[test]
fn a_pad_on_a_pad_needs_no_decision() {
    let part = || {
        design(&[
            block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new"),
            block([20.0, 10.0, 3.0], [60.0, 40.0, 1.0], "join"),
            block([30.0, 15.0, 4.0], [40.0, 30.0, 1.0], "join"),
        ])
    };
    check(&midsurface(&mut part(), &json!({"steps": "connected"})).unwrap(), 6170.0, 11, [1.5, 2.5]);
    check(&midsurface(&mut part(), &json!({"steps": "one_level"})).unwrap(), 6000.0, 1, [1.5, 1.5]);
}

/// An edit of a feature's fields does not pass the command's checks, and a rebuild may find that no
/// wall steps any more. A level that then places nothing is said, and the wall's sheet lies at its
/// own z = 1.5; one off the wall fails the feature, and so does a level left with another choice of
/// `steps`. A thickness that the feature did not store is named: the corner pad's, which the limit
/// for the plate alone left out, once a larger limit sees it.
#[test]
fn an_edited_feature_says_what_its_level_and_steps_cannot_do() {
    let plate = || {
        let mut s = design(&[block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new")]);
        midsurface(&mut s, &json!({"name": "M"})).unwrap();
        s
    };
    let edit = |s: &mut Session, set: Value| s.execute("timeline.edit", &json!({"feature": "M", "set": set})).map_err(|e| e.to_string());
    let said = |s: &Session| {
        let id = s.doc.features.iter().find(|f| f.name == "M").unwrap().id;
        s.model.result(id).and_then(|f| f.warning.clone()).unwrap_or_default()
    };
    let mut s = plate();
    edit(&mut s, json!({"steps": "one_level", "level": "1 mm"})).unwrap();
    assert!(said(&s).contains("places nothing"), "{}", said(&s));
    let bounds = s.model.state().body("Mid").unwrap().body.exact_bounds().unwrap();
    assert!((bounds.min.z - 1.5).abs() < 1e-6 && (bounds.max.z - 1.5).abs() < 1e-6, "{bounds:?}");
    for (set, words) in
        [(json!({"steps": "one_level", "level": "5 mm"}), "outside the wall"), (json!({"level": "1 mm"}), "when `steps` is one_level")]
    {
        let why = edit(&mut plate(), set.clone()).unwrap_err();
        assert!(why.contains(words), "{set}: {why}");
    }
    let mut s = design(&[block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new"), block([0.0, 0.0, 3.0], [40.0, 20.0, 3.0], "join")]);
    midsurface(&mut s, &json!({"name": "M"})).unwrap();
    edit(&mut s, json!({"steps": "one_level", "max_thickness": "7 mm"})).unwrap();
    assert!(said(&s).contains("also step to the pairs of faces"), "{}", said(&s));
}

/// An edit that sends back the level its feature was saved with is made, though no wall steps any
/// more: the plate's sheet stays at z = 1.5 and the warning says that the level places nothing. A new
/// feature with that level, and an edit that gives another one, are refused.
#[test]
fn an_edit_keeps_a_level_whose_wall_no_longer_steps() {
    let mut s = design(&[block([0.0, 0.0, 0.0], [100.0, 60.0, 3.0], "new")]);
    let sent = |level: &str| json!({"body": "Part", "pairs": [[[50, 30, 3], [50, 30, 0]]], "steps": "one_level", "level": level});
    let none = "none of the walls built does";
    let e = s.execute("surface.midsurface", &sent("1 mm")).unwrap_err().to_string();
    assert!(e.contains(none), "{e}");
    let id = {
        midsurface(&mut s, &json!({"name": "M"})).unwrap();
        s.execute("timeline.edit", &json!({"feature": "M", "set": {"steps": "one_level", "level": "1 mm"}})).unwrap();
        s.doc.features.iter().find(|f| f.name == "M").unwrap().id
    };
    let mut again = |level: &str| s.execute("timeline.redefine", &json!({"feature": id, "command": "surface.midsurface", "params": sent(level)}));
    let e = again("2 mm").unwrap_err().to_string();
    assert!(e.contains(none), "{e}");
    again("1 mm").unwrap();
    let warning = s.model.result(id).and_then(|f| f.warning.clone()).unwrap_or_default();
    assert!(warning.contains("places nothing"), "{warning}");
    let bounds = s.model.state().body("Mid").unwrap().body.exact_bounds().unwrap();
    assert!((bounds.min.z - 1.5).abs() < 1e-6 && (bounds.max.z - 1.5).abs() < 1e-6, "{bounds:?}");
}

/// The plate 4 thick up to x = 50 and 2 thick past it, its thick half picked. On one level its sheet
/// runs on through the thin half, 100 x 60; with that pair left out, only the thick half is made,
/// 50 x 60, and the warning names the other. Its flat side is the thick half's too, so `exclude`,
/// which goes by faces, could not say it by a point there.
#[test]
fn a_pair_left_out_stays_out_of_the_sheet_on_one_level() {
    let thick = json!([[[25, 30, 4], [25, 30, 0]]]);
    let on = json!({"steps": "one_level", "pairs": thick.clone()});
    check(&midsurface(&mut stepped_plate(), &on).unwrap(), 6000.0, 1, [1.0, 1.0]);
    // Its points in the other order: a pair is its two faces.
    let left = json!({"steps": "one_level", "pairs": thick, "exclude_pairs": [[[75, 30, 0], [75, 30, 2]]]});
    let made = midsurface(&mut stepped_plate(), &left).unwrap();
    check(&made, 3000.0, 1, [2.0, 2.0]);
    assert!(made.warning.contains("also step to the pairs of faces"), "{}", made.warning);
    let astray = json!({"steps": "one_level", "exclude_pairs": [[[75, 30, 0], [75, 30, 9]]]});
    let e = midsurface(&mut stepped_plate(), &astray).unwrap_err();
    assert!(e.contains("`exclude_pairs`: no face"), "{e}");
}

/// A panel 4000 x 2000, 2 thick up to x = 2000 and 2.4 thick from x = 2000.2, its step a slope only
/// 0.2 wide. On one level its sheet is whole, 8 000 000: the strip over the slope, 400, was left out
/// as narrower than what two edges are matched within on a panel this large.
#[test]
fn a_narrow_sloped_step_is_in_the_sheet_on_one_level() {
    let outline = [[0.0, 0.0], [4000.0, 0.0], [4000.0, 2.4], [2000.2, 2.4], [2000.0, 2.0], [0.0, 2.0]];
    let mut s = design(&[
        ("sketch.create", json!({"plane": "XZ", "name": "Outline"})),
        ("sketch.line", json!({"points": outline, "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Outline", "distance": 2000, "operation": "new", "body_name": "Part"})),
    ]);
    let made = midsurface(&mut s, &json!({"steps": "one_level", "max_thickness": 3, "stitch": false})).unwrap();
    assert!((made.area - 8_000_000.0).abs() < 1e-3, "{made:?}");
    assert_eq!((made.faces, made.bodies), (1, 1), "{made:?}");
    assert!((made.z[1] - made.z[0]).abs() < 1e-6, "{made:?}");
}

/// The same plate, its thin half left out by its pair or by its top face, then edited as the window
/// does: the stored pair goes back, nothing says that another was left out, and `stitch` changes. The
/// sheet stays the thick half's, 50 x 60 at z = 2, and the warning names the other thickness. An edit
/// whose `pairs` name both halves gets both, 100 x 60.
#[test]
fn an_edit_leaves_out_what_its_feature_left_out() {
    let (thick, thin) = (json!([[25, 30, 4], [25, 30, 0]]), json!([[75, 30, 2], [75, 30, 0]]));
    for (key, left) in [("exclude_pairs", json!([thin.clone()])), ("exclude", json!([[75, 30, 2]]))] {
        let mut s = stepped_plate();
        let mut first = json!({"name": "M", "steps": "one_level", "pairs": [thick.clone()]});
        first[key] = left;
        check(&midsurface(&mut s, &first).unwrap(), 3000.0, 1, [2.0, 2.0]);
        let id = s.doc.features.iter().find(|f| f.name == "M").unwrap().id;
        let mut edit = |pairs: Value| {
            let params =
                json!({"body": "Part", "body_name": "Mid", "steps": "one_level", "stitch": false, "max_thickness": "4.5 mm", "pairs": pairs});
            s.execute("timeline.redefine", &json!({"feature": id, "command": "surface.midsurface", "params": params})).unwrap();
            made(&s, &s.model.result(id).and_then(|f| f.warning.clone()).unwrap_or_default())
        };
        for _ in 0..2 {
            let made = edit(json!([thick.clone()]));
            check(&made, 3000.0, 1, [2.0, 2.0]);
            assert!(made.warning.contains("also step to the pairs of faces"), "{key}: {}", made.warning);
        }
        check(&edit(json!([thick.clone(), thin.clone()])), 6000.0, 1, [1.0, 1.0]);
    }
}

/// A panel 4000 x 2000, 2 thick but for a strip 0.2 wide, 2.4 thick: a ridge across its middle, or
/// along one end. On one level its sheet is whole, 8 000 000. The ridge's part of it, 400, was taken
/// for where two outlines touch, being narrower than what two edges are matched within on a panel
/// this large, and the sheet came out in two.
#[test]
fn a_narrow_thickness_is_in_the_sheet() {
    // The outline's second axis is -z.
    let pair = |x: f64, z: f64| json!([[x, 1000, 0], [x, 1000, -z]]);
    let ridge = json!([[0, 0], [4000, 0], [4000, 2], [2000.2, 2], [2000.2, 2.4], [2000, 2.4], [2000, 2], [0, 2]]);
    let end = json!([[0, 0], [4000, 0], [4000, 2.4], [3999.8, 2.4], [3999.8, 2], [0, 2]]);
    for (outline, pairs) in
        [(ridge, json!([pair(1000.0, 2.0), pair(2000.1, 2.4), pair(3000.0, 2.0)])), (end, json!([pair(1000.0, 2.0), pair(3999.9, 2.4)]))]
    {
        let mut s = design(&[
            ("sketch.create", json!({"plane": "XZ", "name": "Outline"})),
            ("sketch.line", json!({"points": outline, "closed": true})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Outline", "distance": 2000, "operation": "new", "body_name": "Part"})),
        ]);
        let made = midsurface(&mut s, &json!({"steps": "one_level", "max_thickness": 3, "stitch": false, "pairs": pairs})).unwrap();
        assert!((made.area - 8_000_000.0).abs() < 1e-3, "{made:?}");
        assert_eq!(made.faces, 1, "{made:?}");
    }
}

/// Two plates with a gap of 1 between them, 2 and 1 thick, joined along one side or not at all: the
/// pair of the two outer faces, 4 apart, spans the gap. No wall steps between any two of the three
/// pairs, so what `steps` says settles nothing: they need a decision as they do with the default.
#[test]
fn walls_with_a_gap_between_them_are_no_steps_of_one() {
    let joined = [block([0.0, 0.0, 0.0], [100.0, 60.0, 4.0], "new"), block([10.0, 0.0, 2.0], [90.0, 60.0, 1.0], "cut")];
    let apart = [block([0.0, 0.0, 0.0], [100.0, 60.0, 2.0], "new"), block([0.0, 0.0, 3.0], [100.0, 60.0, 1.0], "join")];
    for part in [joined, apart] {
        for steps in ["apart", "one_level", "connected"] {
            let e = midsurface(&mut design(&part), &json!({"steps": steps, "max_thickness": 5})).unwrap_err();
            assert!(e.contains("no pairs to build") && e.contains("3 of them needing a decision"), "{steps}: {e}");
        }
    }
}

/// A terrace 120 x 60, 6, 4 and 2 thick over 40 each, its middle thickness left out: the sheets of
/// the other two, 40 x 60 each, stay apart, with either choice. The step between them was not made,
/// so the middle's own face is named as not built. With all three, one level is whole: 120 x 60.
#[test]
fn a_thickness_left_out_between_two_is_named() {
    let terrace = [
        block([0.0, 0.0, 0.0], [40.0, 60.0, 6.0], "new"),
        block([40.0, 0.0, 0.0], [40.0, 60.0, 4.0], "join"),
        block([80.0, 0.0, 0.0], [40.0, 60.0, 2.0], "join"),
    ];
    let (first, middle, last) = (json!([[20, 30, 6], [20, 30, 0]]), json!([[60, 30, 4], [60, 30, 0]]), json!([[100, 30, 2], [100, 30, 0]]));
    for steps in ["connected", "one_level"] {
        let two = json!({"steps": steps, "max_thickness": 7, "pairs": [first.clone(), last.clone()], "exclude_pairs": [middle.clone()]});
        let made = midsurface(&mut design(&terrace), &two).unwrap();
        assert!((made.area - 4800.0).abs() < 1e-5 && made.faces == 2, "{steps}: {made:?}");
        assert!(made.warning.contains("in a pair that was not chosen"), "{steps}: {}", made.warning);
    }
    let all = midsurface(&mut design(&terrace), &json!({"steps": "one_level", "max_thickness": 7})).unwrap();
    assert!((all.area - 7200.0).abs() < 1e-5 && all.faces == 1, "{all:?}");
    assert!(!all.warning.contains("not chosen"), "{}", all.warning);
}

/// A panel 4000 x 2000 x 2 with a pad 0.4 high whose sides lean by as much: 396 x 196 at its foot,
/// 395.2 x 195.2 at its top. The step isn't square, though the sides lean by less than what two edges
/// are matched within on a panel this large: the two sheets cover 8 000 000 - 77616 and 77143.04, and
/// four leaning faces between them, 0.2 high and 0.4 wide, 1182.4 x sqrt(0.2^2 + 0.4^2) together.
#[test]
fn a_low_pad_with_leaning_sides_is_connected_along_its_slopes() {
    let mut s = design(&[block([0.0, 0.0, 0.0], [4000.0, 2000.0, 2.0], "new"), block([1000.0, 900.0, 2.0], [396.0, 196.0, 0.4], "join")]);
    // A wedge cut off along each side; the second axis of XZ is -z.
    let sides = [("XZ", 1000.0, 0.4, -1.0, 2000), ("XZ", 1396.0, -0.4, -1.0, 2000), ("YZ", 900.0, 0.4, 1.0, 4000), ("YZ", 1096.0, -0.4, 1.0, 4000)];
    for (k, (plane, foot, lean, up, through)) in sides.into_iter().enumerate() {
        let name = format!("Side{k}");
        let wedge = [[foot, 2.0 * up], [foot, 2.4 * up], [foot + lean, 2.4 * up]];
        for (cmd, p) in [
            ("sketch.create", json!({"plane": plane, "name": name.clone()})),
            ("sketch.line", json!({"points": wedge, "closed": true})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": name, "distance": through, "operation": "cut", "targets": ["Part"]})),
        ] {
            s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
        }
    }
    let made = midsurface(&mut s, &json!({"steps": "connected", "max_thickness": 3, "stitch": false})).unwrap();
    let area = 8_000_000.0 - 396.0 * 196.0 + 395.2 * 195.2 + 1182.4 * 0.2_f64.det_hypot(0.4);
    assert!((made.area - area).abs() < 1e-3, "{area}: {made:?}");
    assert_eq!(made.faces, 6, "{made:?}");
}

/// `outline`, closed, on the plane at `origin` with the axes `x` and `y`, extruded by `height` to be
/// joined to `Part`, or to make it.
fn slab(s: &mut Session, [origin, x, y]: [[i32; 3]; 3], outline: &Value, height: f64, operation: &str) {
    let mut last = json!({"distance": height, "operation": operation});
    if operation == "new" {
        last["body_name"] = json!("Part");
    } else {
        last["targets"] = json!(["Part"]);
    }
    for (cmd, p) in [
        ("sketch.create", json!({"plane": {"origin": origin, "x_dir": x, "y_dir": y}})),
        ("sketch.line", json!({"points": outline, "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", last),
    ] {
        s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
    }
}

const FLOOR: [[i32; 3]; 3] = [[0, 0, 0], [1, 0, 0], [0, 1, 0]];

/// How long the edges of the bodies other than `Part` are that border one face only: the free edges
/// of flat sheets that are sewn wherever they meet.
fn free_edges(s: &Session) -> f64 {
    let state = s.model.state();
    let sheets = state.bodies.iter().filter(|b| b.name != "Part");
    let edges = sheets.flat_map(|b| b.body.edge_faces_and_points()).filter(|(faces, _)| faces.len() == 1);
    let length = |p: &[cad_values::Vec3]| (p[0].x - p[1].x).det_hypot(p[0].y - p[1].y).det_hypot(p[0].z - p[1].z);
    edges.map(|(_, points)| points.windows(2).map(length).sum::<f64>()).sum()
}

/// `part` connected at its steps: `area` in `faces` faces from z = `z[0]` to `z[1]`, one body with
/// free edges of the length `free`, and nothing to say.
#[track_caller]
fn check_connected(mut part: Session, area: f64, faces: usize, z: [f64; 2], free: f64) {
    let made = midsurface(&mut part, &json!({"steps": "connected", "max_thickness": 7})).unwrap();
    check(&made, area, faces, z);
    assert_eq!((made.bodies, made.warning.as_str()), (1, ""), "{made:?}");
    let open = free_edges(&part);
    assert!((open - free).abs() < 1e-5, "free edges {free}, not {open}: {made:?}");
}

/// A plate 50 x 60 x 4 with a tab 50 x 40 x 2, flat underneath: along the tab the plate's side is
/// the step, and past it the same face goes on down to the flat side. Connected, 3000 and 2000 with
/// a face 40 x 1 between them; the free edges are the three outlines, 220, 180 and 82, less the 40
/// that each two share, twice. On one level 5000, halfway through the plate, the larger part.
#[test]
fn a_tab_narrower_than_its_plate_is_connected_and_run_through() {
    for y in [0.0, 10.0] {
        let part = || design(&[block([0.0, 0.0, 0.0], [50.0, 60.0, 4.0], "new"), block([50.0, y, 0.0], [50.0, 40.0, 2.0], "join")]);
        check_connected(part(), 5040.0, 3, [1.0, 2.0], 322.0);
        for limit in [json!({}), json!({"max_thickness": 5})] {
            for (steps, area, z) in [("connected", 5040.0, [1.0, 2.0]), ("one_level", 5000.0, [2.0, 2.0])] {
                let mut p = limit.clone();
                p["steps"] = json!(steps);
                let made = midsurface(&mut part(), &p).unwrap();
                check(&made, area, if steps == "connected" { 3 } else { 1 }, z);
            }
        }
        let made = midsurface(&mut part(), &json!({"steps": "one_level", "level": 1})).unwrap();
        check(&made, 5000.0, 1, [1.0, 1.0]);
    }
}

/// A thin part that runs round a corner of the thick one, 50 x 80 beside it and 30 x 20 behind it:
/// one of the two faces between them is low all along, the other goes down to the flat side past
/// the thin part. 3000 + 4600 + 60 + 30. The outlines are 220 and 320 long, the faces between 122
/// and 62, and 60, 60, 30, 30 and the 1 at the corner are each on two of them.
#[test]
fn a_thin_part_round_a_corner_of_the_thick_one_is_connected_on_both_sides() {
    let part = || {
        design(&[
            block([0.0, 0.0, 0.0], [50.0, 60.0, 4.0], "new"),
            block([50.0, 0.0, 0.0], [50.0, 80.0, 2.0], "join"),
            block([20.0, 60.0, 0.0], [30.0, 20.0, 2.0], "join"),
        ])
    };
    check_connected(part(), 7690.0, 4, [1.0, 2.0], 362.0);
    let made = midsurface(&mut part(), &json!({"steps": "one_level", "max_thickness": 7})).unwrap();
    check(&made, 7600.0, 1, [1.0, 1.0]);
}

/// A step at an angle, from (40, 0) to (70, 60), with the thin part along the first 40 of its 60
/// in y: 3300 + 2000, and the face between is 20 sqrt 5 long and 1 high.
#[test]
fn a_tab_at_an_angle_is_connected_and_run_through() {
    let part = || {
        let mut s = design(&[]);
        slab(&mut s, FLOOR, &json!([[0, 0], [40, 0], [70, 60], [0, 60]]), 4.0, "new");
        slab(&mut s, FLOOR, &json!([[40, 0], [100, 0], [100, 40], [60, 40]]), 2.0, "join");
        s
    };
    let made = midsurface(&mut part(), &json!({"steps": "connected", "max_thickness": 7})).unwrap();
    check(&made, 5300.0 + 20.0 * 5.0_f64.sqrt(), 3, [1.0, 2.0]);
    assert_eq!((made.bodies, made.warning.as_str()), (1, ""), "{made:?}");
    check(&midsurface(&mut part(), &json!({"steps": "one_level", "max_thickness": 7})).unwrap(), 5300.0, 1, [2.0, 2.0]);
}

/// A disc of radius 30, 4 thick, with a strip 20 wide and 2 thick out to x = 80. The strip's own
/// part is 1600 less what of it lies in the disc, 10 sqrt 800 + 900 asin(1/3). On one level the two
/// are one sheet. Part of a round step is not connected yet: said, and the sheets stay as they are.
#[test]
fn a_strip_on_a_disc_is_run_through_and_its_curved_step_is_said() {
    let part = || {
        design(&[
            ("solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 30, "height": 4, "body_name": "Part"})),
            block([0.0, -10.0, 0.0], [80.0, 20.0, 2.0], "join"),
        ])
    };
    let area = 900.0 * std::f64::consts::PI + 1600.0 - 10.0 * 800.0_f64.sqrt() - 900.0 * (1.0_f64 / 3.0).det_asin();
    check(&midsurface(&mut part(), &json!({"steps": "one_level", "max_thickness": 7})).unwrap(), area, 1, [2.0, 2.0]);
    let made = midsurface(&mut part(), &json!({"steps": "connected", "max_thickness": 7})).unwrap();
    check(&made, area, 2, [1.0, 2.0]);
    assert!(made.warning.contains("follows a curve"), "{made:?}");
}

/// A block 4 thick over the rim of a plate 100 x 60 x 2, standing out past it by 10: at one side,
/// at a corner, over a whole end, and across a plate 40 wide in the middle. Each has the block's
/// sheet, what is left of the plate's, and a face 1 high along each side of the block on the plate:
/// 1600 + 4800 + 100, 1600 + 5100 + 60, 3200 + 4200 + 60, and 2400 + 2 x 1200 + 80.
#[test]
fn a_thick_part_over_the_plates_rim_is_connected_on_the_plate() {
    let part = |plate: [f64; 3], at: [f64; 3], size: [f64; 3]| move || design(&[block([0.0; 3], plate, "new"), block(at, size, "join")]);
    for (part, flat, upright, faces) in [
        (part([100.0, 60.0, 2.0], [30.0, -10.0, 0.0], [40.0, 40.0, 4.0]), 6400.0, 100.0, 5),
        (part([100.0, 60.0, 2.0], [-10.0, -10.0, 0.0], [40.0, 40.0, 4.0]), 6700.0, 60.0, 4),
        (part([100.0, 60.0, 2.0], [-10.0, -10.0, 0.0], [40.0, 80.0, 4.0]), 7400.0, 60.0, 3),
        (part([100.0, 40.0, 2.0], [30.0, -10.0, 0.0], [40.0, 60.0, 4.0]), 4800.0, 80.0, 5),
    ] {
        let made = midsurface(&mut part(), &json!({"steps": "connected", "max_thickness": 7})).unwrap();
        check(&made, flat + upright, faces, [1.0, 2.0]);
        assert_eq!((made.bodies, made.warning.as_str()), (1, ""), "{made:?}");
        let made = midsurface(&mut part(), &json!({"steps": "one_level", "max_thickness": 7, "level": 1})).unwrap();
        check(&made, flat, 1, [1.0, 1.0]);
    }
}

/// Three thicknesses that meet at one point: 6 along x < 50, then 2 and 4 side by side. The faces
/// between are 40 x 2, 20 x 1 and 50 x 1 on sheets of 6000, and all three have an edge at that
/// point: the tallest one's is cut where the other two end on it, so that no edge there is free.
/// Then the same with the thick part the widest: 5000 + 20 + 40 + 50. Outlines and faces are 768
/// and 688 long together, less 222 and 182 twice.
#[test]
fn three_thicknesses_that_meet_at_a_point_are_sewn_there() {
    let part = |four: [f64; 2], two: [f64; 2]| {
        design(&[
            block([0.0, 0.0, 0.0], [50.0, 60.0, 6.0], "new"),
            block([50.0, four[0], 0.0], [50.0, four[1], 4.0], "join"),
            block([50.0, two[0], 0.0], [50.0, two[1], 2.0], "join"),
        ])
    };
    check_connected(part([40.0, 20.0], [0.0, 40.0]), 6150.0, 6, [1.0, 3.0], 324.0);
    check_connected(part([0.0, 20.0], [20.0, 20.0]), 5110.0, 6, [1.0, 3.0], 324.0);
}

/// Four thicknesses round one point, 6, 4, 3 and 1, their sheets at 3, 2, 1.5 and 0.5. Each steps to
/// the two beside it, 40 x 1, 50 x 0.5, 20 x 1 and 50 x 2.5 on sheets of 6000, and to the one across
/// from it nowhere. Free are the outline of it all, 320, and the outer end of each of the four faces
/// between, 5 together. The same turned round the point, and with the sides the other way about.
#[test]
fn four_thicknesses_that_meet_at_a_point_are_sewn_there() {
    let [right, left] = [[50.0, 50.0], [0.0, 50.0]];
    let [low, high] = [[0.0, 40.0], [40.0, 20.0]];
    let quarter = |x: [f64; 2], y: [f64; 2], h: f64, how| block([x[0], y[0], 0.0], [x[1], y[1], h], how);
    for (a, b) in [(left, right), (right, left)] {
        let part = design(&[quarter(a, low, 6.0, "new"), quarter(b, low, 4.0, "join"), quarter(b, high, 3.0, "join"), quarter(a, high, 1.0, "join")]);
        check_connected(part, 6210.0, 8, [0.5, 3.0], 325.0);
    }
}

/// Two pads that touch, 40 x 40 x 2 and 40 x 40 x 4, on a plate 100 x 60 x 2: three thicknesses meet
/// at both ends of the line they touch on, on the rim of one opening. The pads' sides there are flush,
/// one face, and the opening is cut out pad by pad. 2800 + 1600 + 1600, with 120 x 1 and 120 x 2 up
/// from the plate and 40 x 1 from pad to pad. Only the plate's outline is free.
#[test]
fn two_pads_that_touch_are_sewn_to_their_plate_and_to_each_other() {
    let part = || {
        design(&[
            block([0.0, 0.0, 0.0], [100.0, 60.0, 2.0], "new"),
            block([10.0, 10.0, 0.0], [40.0, 40.0, 4.0], "join"),
            block([50.0, 10.0, 0.0], [40.0, 40.0, 6.0], "join"),
        ])
    };
    check_connected(part(), 6400.0, 10, [1.0, 3.0], 320.0);
    let made = midsurface(&mut part(), &json!({"steps": "one_level", "max_thickness": 7})).unwrap();
    check(&made, 6000.0, 1, [1.0, 1.0]);
}

/// A plate 200 x 120 x 2 with a pad 160 x 70 x 2 on it and, flush with the middle of the pad's side,
/// a block 40 x 40 x 4: the pad goes round the block, so its opening in the plate's sheet is the
/// whole 160 x 70, and that side of it is one edge where three of the faces between stand. The sheets
/// are 12800, 9600 and 1600; the plate goes up 1 along 460 - 40 and 2 along 40, the pad 1 along
/// 3 x 40. Only the plate's outline is free. Whichever is drawn first.
#[test]
fn a_block_flush_with_the_side_of_a_pad_is_sewn_to_both() {
    let pad = || block([20.0, 20.0, 0.0], [160.0, 70.0, 4.0], "join");
    let tall = || block([80.0, 20.0, 0.0], [40.0, 40.0, 6.0], "join");
    for [first, second] in [[pad(), tall()], [tall(), pad()]] {
        let part = || design(&[block([0.0, 0.0, 0.0], [200.0, 120.0, 2.0], "new"), first.clone(), second.clone()]);
        check_connected(part(), 24620.0, 12, [1.0, 3.0], 640.0);
        let made = midsurface(&mut part(), &json!({"steps": "one_level", "max_thickness": 7})).unwrap();
        check(&made, 24000.0, 1, [1.0, 1.0]);
    }
}

/// Three thicknesses at a point where the side of the thickest leans, from x = 50 at the top to 56 at
/// the flat side: the 2 and the 4 start where it has come down to them, at x = 54 and 52. Sheets of
/// 50 x 60, 46 x 40 and 48 x 20; between them 40 times the root of 20, 20 times the root of 5, and,
/// from the 4 down to the 2, a face 48 long above and 46 below: all three end on one line. The free
/// edges are the outlines past the steps, 160 + 86 + 68, and the three faces' outer ends.
#[test]
fn three_thicknesses_at_a_point_on_a_leaning_side_are_sewn_there() {
    let mut part = design(&[]);
    slab(&mut part, [[0, 60, 0], [1, 0, 0], [0, 0, 1]], &json!([[0, 0], [56, 0], [50, 6], [0, 6]]), 60.0, "new");
    for (cmd, p) in [block([50.0, 0.0, 0.0], [50.0, 40.0, 2.0], "join"), block([50.0, 40.0, 0.0], [50.0, 20.0, 4.0], "join")] {
        part.execute(cmd, &p).unwrap();
    }
    let root = 5.0_f64.sqrt();
    check_connected(part, 5847.0 + 100.0 * root, 6, [1.0, 3.0], 315.0 + 3.0 * root);
}

/// The leaning side of [`a_tab_on_a_side_that_is_not_square_is_connected`] with the tab in the middle
/// or at the other rim: the wall ends in the slope at both ends of the step, or at the other one. The
/// free edges are the outlines, 220, 170 and 80 + 2 times the root of 26, less the 40 that each two
/// share, twice. On one level, z = 2, the plate's end past the tab lies halfway down the slope, at
/// x = 55, as it does on a plate without a tab: 55 x 60 + 45 x 40.
#[test]
fn a_tab_anywhere_along_a_leaning_side_is_connected() {
    let root = 26.0_f64.sqrt();
    for y in [-60.0, -50.0, -40.0] {
        let part = || {
            let mut s = design(&[]);
            slab(&mut s, [[0, 0, 0], [1, 0, 0], [0, 0, 1]], &json!([[0, 0], [60, 0], [50, 4], [0, 4]]), 60.0, "new");
            let (cmd, p) = block([50.0, y, 0.0], [50.0, 40.0, 2.0], "join");
            s.execute(cmd, &p).unwrap();
            s
        };
        let made = midsurface(&mut part(), &json!({"steps": "one_level", "max_thickness": 7})).unwrap();
        check(&made, 5100.0, 1, [2.0, 2.0]);
        check_connected(part(), 4800.0 + 40.0 * root, 3, [1.0, 2.0], 310.0 + 2.0 * root);
    }
}

/// The same 6 and 2 with, in place of the 4, a wedge that is no thickness: the face between the two
/// ends inside the wall, where nothing meets its edge. It is made, 3000 + 2000 + 80, and that is
/// said.
#[test]
fn a_step_that_ends_inside_the_wall_is_said() {
    let mut s = design(&[block([0.0, 0.0, 0.0], [50.0, 60.0, 6.0], "new"), block([50.0, 0.0, 0.0], [50.0, 40.0, 2.0], "join")]);
    slab(&mut s, [[0, 60, 0], [1, 0, 0], [0, 0, 1]], &json!([[50, 0], [100, 0], [100, 5], [50, 4]]), 20.0, "join");
    let pairs = json!([[[25, 30, 6], [25, 30, 0]], [[75, 20, 2], [75, 20, 0]]]);
    let made = midsurface(&mut s, &json!({"steps": "connected", "max_thickness": 7, "pairs": pairs})).unwrap();
    check(&made, 5080.0, 3, [1.0, 3.0]);
    assert!(made.warning.contains("it ends inside the wall"), "{made:?}");
}

/// A tab of 50 x 40 x 2 beside a part 4 thick and 60 wide whose side is broken by a chamfer of 1 at
/// the top, or leans from x = 50 at the top to 60 at the flat side. The face between runs from the
/// one sheet's edge to the other's: from (49, 2) to (50, 1), and from (50, 2) to (55, 1).
#[test]
fn a_tab_on_a_side_that_is_not_square_is_connected() {
    let part = |outline: Value| {
        let mut s = design(&[]);
        slab(&mut s, [[0, 0, 0], [1, 0, 0], [0, 0, 1]], &outline, 60.0, "new");
        let (cmd, p) = block([50.0, -40.0, 0.0], [50.0, 40.0, 2.0], "join");
        s.execute(cmd, &p).unwrap();
        s
    };
    let chamfered = json!([[0, 0], [50, 0], [50, 3], [49, 4], [0, 4]]);
    let leaning = json!([[0, 0], [60, 0], [50, 4], [0, 4]]);
    for (outline, area) in [(chamfered, 4940.0 + 40.0 * 2.0_f64.sqrt()), (leaning, 4800.0 + 40.0 * 26.0_f64.sqrt())] {
        let made = midsurface(&mut part(outline), &json!({"steps": "connected", "max_thickness": 7})).unwrap();
        check(&made, area, 3, [1.0, 2.0]);
        assert_eq!((made.bodies, made.warning.as_str()), (1, ""), "{made:?}");
    }
}

/// The tab flush with neither face of the plate. From z = 0.5 to 2.5 its sheet lies at 1.5 and the
/// plate's at 2, with a step on either side: the two stay apart, 5000, and both choices say so. From
/// 1 to 3 the two sheets lie in one plane, and are sewn along the tab: 220 + 180 - 2 x 40 is free.
#[test]
fn a_wall_that_steps_on_both_sides_is_said_or_sewn() {
    let part = |z: f64| design(&[block([0.0, 0.0, 0.0], [50.0, 60.0, 4.0], "new"), block([50.0, 0.0, z], [50.0, 40.0, 2.0], "join")]);
    for steps in ["connected", "one_level"] {
        let made = midsurface(&mut part(0.5), &json!({"steps": steps, "max_thickness": 7})).unwrap();
        check(&made, 5000.0, 2, [1.5, 2.0]);
        assert!(made.warning.contains("steps on both its sides"), "{steps}: {made:?}");
        let mut level = part(1.0);
        let made = midsurface(&mut level, &json!({"steps": steps, "max_thickness": 7})).unwrap();
        check(&made, 5000.0, 2, [2.0, 2.0]);
        assert_eq!((made.bodies, made.warning.as_str()), (1, ""), "{steps}: {made:?}");
        let open = free_edges(&level);
        assert!((open - 320.0).abs() < 1e-5, "{steps}: {open}");
    }
    let e = midsurface(&mut part(0.5), &json!({"steps": "one_level", "level": 1, "max_thickness": 7})).unwrap_err();
    assert!(e.contains("none of the walls built does"), "{e}");
}

/// A plate 100 x 100 x 2 with a pad 60 x 60 x 1 on it, a pad 40 x 40 x 1 on that, and the thickness
/// between left out: the step from 2 to 4 is not made. The plate's sheet then stays as it is
/// without `steps`, whole, 10000 + 1600: what the pads cover was cut out of it, 3600, with no face
/// made in its place.
#[test]
fn a_step_that_is_not_made_leaves_the_sheets_whole() {
    let pairs = json!([[[5, 5, 2], [5, 5, 0]], [[50, 50, 4], [50, 50, 0]]]);
    for steps in ["apart", "connected"] {
        let mut s = design(&[
            block([0.0, 0.0, 0.0], [100.0, 100.0, 2.0], "new"),
            block([20.0, 20.0, 2.0], [60.0, 60.0, 1.0], "join"),
            block([30.0, 30.0, 3.0], [40.0, 40.0, 1.0], "join"),
        ]);
        let made = midsurface(&mut s, &json!({"steps": steps, "max_thickness": 5, "pairs": pairs.clone()})).unwrap();
        check(&made, 11600.0, 2, [1.0, 2.0]);
        assert_eq!(made.warning.contains("another thickness between the two"), steps == "connected", "{steps}: {made:?}");
    }
}

/// An edit that names no `pairs` builds the confident ones, and that is not to name them: the thin
/// half that the feature left out stays out, 50 x 60 at z = 2, and the warning names it.
#[test]
fn an_edit_without_pairs_brings_back_no_thickness_left_out() {
    let mut s = stepped_plate();
    let first = json!({"name": "M", "steps": "one_level", "pairs": [[[25, 30, 4], [25, 30, 0]]], "exclude_pairs": [[[75, 30, 2], [75, 30, 0]]]});
    check(&midsurface(&mut s, &first).unwrap(), 3000.0, 1, [2.0, 2.0]);
    let id = s.doc.features.iter().find(|f| f.name == "M").unwrap().id;
    for review in [false, true] {
        let params = json!({"body": "Part", "body_name": "Mid", "steps": "one_level", "max_thickness": 5, "include_review_pairs": review});
        s.execute("timeline.redefine", &json!({"feature": id, "command": "surface.midsurface", "params": params})).unwrap();
        let made = made(&s, &s.model.result(id).and_then(|f| f.warning.clone()).unwrap_or_default());
        check(&made, 3000.0, 1, [2.0, 2.0]);
        assert!(made.warning.contains("also step to the pairs of faces"), "{}", made.warning);
    }
}

/// `params` for the midsurface `M` of `Part` on one level, sent as an edit of it: what is made then,
/// or why it is refused.
fn redefined(s: &mut Session, params: &Value) -> Result<Made, String> {
    let id = s.doc.features.iter().find(|f| f.name == "M").unwrap().id;
    let mut p = json!({"body": "Part", "body_name": "Mid", "steps": "one_level"});
    for (k, v) in params.as_object().unwrap() {
        p[k.as_str()] = v.clone();
    }
    s.execute("timeline.redefine", &json!({"feature": id, "command": "surface.midsurface", "params": p})).map_err(|e| e.to_string())?;
    Ok(made(s, &s.model.result(id).and_then(|f| f.warning.clone()).unwrap_or_default()))
}

/// The plate's one half on one level, the other left out, then an edit without `pairs` whose limits
/// keep the half it has out and take the other: 3 mm at most for the 2 beside the 4, and 3 at least
/// for the 4 beside the 2. What was left out isn't built in its place: the edit is refused, and the
/// sheet is what it was, 50 x 60 at z = 2 or 1. Named in `pairs`, it is built.
#[test]
fn limits_that_hide_the_thickness_a_feature_has_bring_back_none_it_left_out() {
    let (thick, thin) = (json!([[25, 30, 4], [25, 30, 0]]), json!([[75, 30, 2], [75, 30, 0]]));
    for (own, other, limits, z, other_z) in [
        (&thick, &thin, json!({"max_thickness": 3}), 2.0, 1.0),
        (&thick, &thin, json!({"max_thickness": 3, "include_review_pairs": true}), 2.0, 1.0),
        (&thin, &thick, json!({"min_thickness": 3, "max_thickness": 5}), 1.0, 2.0),
    ] {
        let mut s = stepped_plate();
        let first = json!({"name": "M", "steps": "one_level", "max_thickness": 5, "pairs": [own.clone()], "exclude_pairs": [other.clone()]});
        check(&midsurface(&mut s, &first).unwrap(), 3000.0, 1, [z, z]);
        let e = redefined(&mut s, &limits).unwrap_err();
        assert!(e.contains("this feature was made without"), "{limits}: {e}");
        check(&made(&s, ""), 3000.0, 1, [z, z]);
        let mut named = limits.clone();
        named["pairs"] = json!([other.clone()]);
        check(&redefined(&mut s, &named).unwrap(), 3000.0, 1, [other_z, other_z]);
    }
}

/// The same plate with a wall 2 thick, 40 long and 20 high on its thick half, on one level without
/// the thin half. An edit without `pairs` that looks up to 3 mm finds the wall and the thin half:
/// the wall alone is built, 40 x 20 from the plate's top at z = 4 to 24, not the 50 x 60 beside it.
#[test]
fn an_edits_smaller_limit_builds_the_other_walls_only() {
    let mut s = stepped_plate();
    let (cmd, p) = block([20.0, 10.0, 4.0], [2.0, 40.0, 20.0], "join");
    s.execute(cmd, &p).unwrap();
    let pairs = json!([[[40, 30, 4], [40, 30, 0]], [[20, 30, 14], [22, 30, 14]]]);
    let first = json!({"name": "M", "steps": "one_level", "max_thickness": 5, "pairs": pairs, "exclude_pairs": [[[75, 30, 2], [75, 30, 0]]]});
    midsurface(&mut s, &first).unwrap();
    check(&redefined(&mut s, &json!({"max_thickness": 3})).unwrap(), 800.0, 1, [4.0, 24.0]);
}

/// The thick half made 5 thick after the midsurface: the point stored on its top lies on no face any
/// more, so nothing tells what the feature left out. An edit without `pairs` is refused and says to
/// name them; named, with the thin half left out again, 50 x 60 is built at z = 2.5.
#[test]
fn an_edit_of_a_feature_whose_pair_is_gone_asks_for_its_pairs() {
    let (cmd, mut thick) = block([0.0, 0.0, 0.0], [50.0, 60.0, 4.0], "new");
    thick["name"] = json!("Thick");
    let mut s = design(&[(cmd, thick), block([50.0, 0.0, 0.0], [50.0, 60.0, 2.0], "join")]);
    let thin = json!([[[75, 30, 2], [75, 30, 0]]]);
    let first = json!({"name": "M", "steps": "one_level", "max_thickness": 7, "pairs": [[[25, 30, 4], [25, 30, 0]]], "exclude_pairs": thin.clone()});
    check(&midsurface(&mut s, &first).unwrap(), 3000.0, 1, [2.0, 2.0]);
    s.execute("timeline.edit", &json!({"feature": "Thick", "set": {"height": 5}})).unwrap();
    let e = redefined(&mut s, &json!({"max_thickness": 7})).unwrap_err();
    assert!(e.contains("not all on the body any more"), "{e}");
    let named = json!({"max_thickness": 7, "pairs": [[[25, 30, 5], [25, 30, 0]]], "exclude_pairs": thin});
    check(&redefined(&mut s, &named).unwrap(), 3000.0, 1, [2.5, 2.5]);
}

/// A plate 100 x 100 x 4 with two walls 4 thick crossing on it up to z = 24, and a pad 24 x 24 x 2
/// in each of the four quarters, its centre 26 from both walls' middles.
fn quarters_with_pads() -> Session {
    let mut commands = vec![block([-50.0, -50.0, 0.0], [100.0, 100.0, 4.0], "new")];
    for (name, plane, corners) in [
        ("RX", json!({"origin": [-50, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}), [[-2, 2], [2, 24]]),
        ("RY", json!({"origin": [0, -50, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]}), [[2, -2], [24, 2]]),
    ] {
        commands.extend([
            ("sketch.create", json!({"name": name, "plane": plane})),
            ("sketch.rectangle.two_point", json!({"p0": corners[0], "p1": corners[1]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": name, "distance": 100, "operation": "new", "body_name": name})),
        ]);
    }
    commands.push(("solid.combine", json!({"target": "Part", "tools": ["RX", "RY"], "operation": "join"})));
    for [x, y] in QUARTERS {
        commands.push(block([26.0 * x - 12.0, 26.0 * y - 12.0, 4.0], [24.0, 24.0, 2.0], "join"));
    }
    design(&commands)
}

/// The quarters of [`quarters_with_pads`], by the signs of x and y; the first is the one whose
/// sheet comes out turned over when the sheets are sewn in the order they come.
const QUARTERS: [[f64; 2]; 4] = [[-1.0, -1.0], [-1.0, 1.0], [1.0, -1.0], [1.0, 1.0]];

/// Which way the midsurface's face at `at` faces, seen along `axis`: `area` moved by 1 along its
/// normal lies 1 further on (1) or 1 back (-1).
#[track_caller]
fn facing(s: &mut Session, at: [f64; 3], axis: usize, area: f64) -> i32 {
    s.execute("surface.offset", &json!({"body": "Mid", "faces": [at], "distance": 1, "body_name": "Moved"}))
        .unwrap_or_else(|e| panic!("{at:?}: {e}"));
    let measured = {
        let state = s.model.state();
        solidcraft_kernel::measure(&state.body("Moved").unwrap().body).unwrap()
    };
    s.execute("edit.undo", &json!({})).unwrap();
    assert!((measured.area - area).abs() < 1e-6, "{at:?}: {}", measured.area);
    let read = |v: cad_values::Vec3| [v.x, v.y, v.z][axis];
    let (low, high) = (read(measured.bbox.min) - at[axis], read(measured.bbox.max) - at[axis]);
    assert!((high - low).abs() < 1e-9 && (low.abs() - 1.0).abs() < 1e-9, "{at:?}: from {low} to {high}");
    if low > 0.0 { 1 } else { -1 }
}

/// Sheets that a step joins are turned over with it (#38412 beside #32886). The plate's sheet is
/// four quarters at z = 2, two of them on each seam with a wall's sheet between them.
///
/// Connected, each quarter has its pad's opening cut out, 50² - 24² = 1924 mm², the pad's sheet of
/// 576 at z = 3 and four faces 24 x 1 round it. In all the plate's 10000, 4 x 96 x 1 = 384 at the
/// pads and the walls' 2 x 100 x 22 = 4400: 14784, in 4 + 4 + 16 faces and 4 of the walls. The
/// sides all face the same way: where a quarter faces up, so does its pad's sheet, and the faces
/// between them face away from the pad, as a normal that points up at the quarter turns back when
/// the sheet turns up. On one level each quarter runs on under its pad, 2500 mm² at z = 2, 14400 in
/// all, in 4 + 4 faces.
///
/// Sewn in the order they come, the first quarter faces down, with all that its steps join to it.
/// An edit that changes what the steps do keeps that, as it keeps it without steps. Sewn to face
/// one way, every quarter faces up.
#[test]
fn quarters_with_steps_are_turned_over_whole() {
    let check_all = |s: &mut Session, made: &Made, connected: bool, first: i32, what: &str| {
        if connected {
            check(made, 14784.0, 28, [2.0, 24.0]);
        } else {
            check(made, 14400.0, 8, [2.0, 24.0]);
        }
        assert_eq!(made.bodies, 1, "{what}: {made:?}");
        for (i, [x, y]) in QUARTERS.into_iter().enumerate() {
            let way = if i == 0 { first } else { 1 };
            let what = format!("{what}, quarter {x} {y}");
            assert_eq!(facing(s, [7.0 * x, 7.0 * y, 2.0], 2, if connected { 1924.0 } else { 2500.0 }), way, "{what}");
            if connected {
                assert_eq!(facing(s, [26.0 * x, 26.0 * y, 3.0], 2, 576.0), way, "{what}, the pad");
                assert_eq!(facing(s, [26.0 * x + 12.0, 26.0 * y, 2.5], 0, 24.0), way, "{what}, a face between");
            }
        }
    };
    let options = |steps: &str| json!({"name": "M", "steps": steps, "min_aspect": 3, "max_thickness": 8});
    for (steps, other) in [("connected", "one_level"), ("one_level", "connected")] {
        let mut s = quarters_with_pads();
        let made = midsurface(&mut s, &options(steps)).unwrap();
        check_all(&mut s, &made, steps == "connected", 1, steps);

        let mut s = quarters_with_pads();
        let mut in_order = options(steps);
        in_order["faces_one_way"] = json!(false);
        let made = midsurface(&mut s, &in_order).unwrap();
        check_all(&mut s, &made, steps == "connected", -1, &format!("{steps}, in order"));
        let edited = redefined(&mut s, &options(other)).unwrap();
        check_all(&mut s, &edited, other == "connected", -1, &format!("{steps}, in order, then {other}"));
    }
}
