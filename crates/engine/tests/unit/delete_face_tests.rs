//! Delete Face: a fillet, a hole and a chamfer taken off, healed from the neighbouring planes.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session, b: &str) -> f64 {
    run(s, "inspect.measure", json!({ "bodies": [b] }))["bodies"][0]["volume_mm3"].as_f64().unwrap_or(0.0)
}

#[test]
fn delete_a_fillet_face() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5}));
    assert!(volume(&mut s, "B") < 24000.0 - 1.0);
    // A point on the fillet's surface: 45° round from its axis (35, ·, 15).
    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let r = run(&mut s, "face.delete", json!({"faces": [[35.0 + h, 15, 15.0 + h]]}));
    assert!(r["feature"].is_u64(), "{r}");
    assert!((volume(&mut s, "B") - 24000.0).abs() < 1e-3 * 24000.0, "{}", volume(&mut s, "B"));
    // Undo-able as a timeline feature, and named after its kind.
    let f = s.doc.features.last().unwrap();
    assert_eq!(f.kind.type_name(), "DeleteFaceFeature");
}

/// A selection point stays in the viewport's frame even when its component is active.
#[test]
fn delete_a_selected_fillet_on_a_moved_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5}));
    let full = 40.0 * 30.0 * 20.0;
    // The round cuts the area outside a quarter circle from a 5 mm square along the 30 mm edge.
    let rounded = full - 30.0 * 25.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    assert!((volume(&mut s, "B") - rounded).abs() < 1e-6);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Part:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 100, 0]}));

    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let point = [35.0 + h, 115.0, 15.0 + h];
    for active in ["root", "Part"] {
        run(&mut s, "component.activate", json!({"component": active}));
        run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "B", "point": point}]}));
        let selected = json!({"items": &s.selection});
        let mut preview = selected.clone();
        preview["dry_run"] = true.into();
        let before = s.doc.features.len();
        run(&mut s, "selection.delete", preview);
        assert_eq!(s.doc.features.len(), before);
        run(&mut s, "selection.delete", selected);
        assert!((volume(&mut s, "B") - full).abs() < 1e-6, "{active}");
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s, "B") - rounded).abs() < 1e-6, "{active}");
    }
}

/// A through hole picked in the Delete selection: both halves of its wall go, and the plate
/// closes up.
#[test]
fn delete_a_hole_through_the_selection() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [25, 15, -1], "radius": 4, "height": 12, "body_name": "Drill"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Drill"], "operation": "cut"}));
    let v = volume(&mut s, "Plate");
    assert!(v < 15000.0 - 100.0, "{v}");
    run(&mut s, "selection.delete", json!({"items": [{"type": "face", "body": "Plate", "index": 0, "point": [29, 15, 5]}]}));
    assert!((volume(&mut s, "Plate") - 15000.0).abs() < 1e-3 * 15000.0, "{}", volume(&mut s, "Plate"));
}

/// #38575: a wall 2 thick and 20 high with one 30° bend, its inner corner rounded 6, ends 20 short
/// of the side of its plate, 160 x 140 x 2. The round of 3 along its bent foot comes off: the
/// plate and the part of the wall above it, 18 high. In plan the wall is 2 wide along its middle
/// line, 80 to the bend and 60 / cos 30° past it, and the round in the corner adds
/// 6^2 (tan 15° - 15° in radians). The end's edge on the plate runs back to the sharp corner; its
/// trims kept their old length, and the round was refused ("Edge/Edge Gap").
#[test]
fn the_round_along_a_bent_wall_that_stops_short_comes_off() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 160, "width": 140, "height": 2, "corner": [0, -60, 0], "body_name": "Part"}));
    let outline =
        [[0.0, -1.0], [80.26794919243112, -1.0], [140.0, 33.48631561299828], [140.0, 35.79571668975679], [79.73205080756888, 1.0], [0.0, 1.0]];
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wall Sketch"}));
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "join", "targets": ["Part"], "name": "Wall"}));
    run(&mut s, "solid.fillet", json!({"edges": [[79.73205080756888, 1.0, 10.0]], "radius": 6, "body": "Part"}));
    let before = volume(&mut s, "Part");
    let corner = 36.0 * ((2.0 - 3f64.sqrt()) - std::f64::consts::PI / 12.0);
    let sharp = 160.0 * 140.0 * 2.0 + 18.0 * (2.0 * (80.0 + 60.0 / (3f64.sqrt() / 2.0)) + corner);
    assert!((before - sharp).abs() < 1e-7 * sharp, "{before}, want {sharp}");
    run(&mut s, "solid.fillet", json!({"edges": [[40, 1, 2]], "radius": 3, "body": "Part"}));
    let picks = [
        [139.47993607954947, 38.29249068759994, 2.056147992958845],
        [78.37225361133669, 1.649727142318496, 3.1427968031072258],
        [68.05957145696321, 1.6652819642599095, 3.1160966867723996],
    ];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let v = volume(&mut s, "Part");
    assert!((v - sharp).abs() < 1e-7 * sharp, "{v}, want {sharp}");
}

/// #38575: `delete-face-round-of-a-bent-wall-refused-0.70.0.sc`, saved by the SolidCraft 0.70.0
/// release, is the part above on a plate that was 140 long, up to the wall's end, when the round was
/// taken off, and was made 160 long after that. 0.70.0 then refused to take the round off, and saved
/// the part with it. Opened now, it is shown without the round, the note naming the step that builds
/// now, and Undo shows it as saved.
#[test]
fn the_round_along_a_bent_wall_0_70_0_refused_comes_off_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-round-of-a-bent-wall-refused-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let (saved, want) = (
        50_466.471_115_727,
        44_800.0 + 18.0 * (2.0 * (80.0 + 60.0 / (3f64.sqrt() / 2.0)) + 36.0 * ((2.0 - 3f64.sqrt()) - std::f64::consts::PI / 12.0)),
    );
    let is = |s: &mut Session, want: f64, when: &str| {
        let v = volume(s, "Part");
        assert!((v - want).abs() < 1e-7 * want, "{when}: {v}, want {want}");
    };
    is(&mut opened, saved, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Part");
    is(&mut opened, saved, "kept as saved");
    run(&mut opened, "edit.redo", json!({}));
    is(&mut opened, want, "rebuilt");
}

/// #38594: a block 92 x 20 x 56 with a pocket 16 deep, three of its walls flat and the fourth a
/// cylinder, and a round of 2 all the way round its floor. The four faces of the round come off
/// together: the pocket is 80 x 30 and the segment under an arc of chord 80 and rise 6. They were
/// refused because one wall is curved.
#[test]
fn the_floor_rounds_of_a_pocket_with_one_curved_wall_come_off() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 92, "width": 20, "height": 56, "corner": [-6, 0, -6], "body_name": "B"}));
    // On XZ a sketch's second coordinate runs down: (x, -z).
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P", "offset": 4}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, -30], "end": [80, -30], "through": [40, -36]}));
    run(&mut s, "sketch.line", json!({"points": [[80, -30], [80, 0], [0, 0], [0, -30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": 16, "operation": "cut", "targets": ["B"]}));
    let radius: f64 = (40.0 * 40.0 + 6.0 * 6.0) / 12.0;
    let segment = radius * radius * (40.0 / radius).det_asin() - 40.0 * (radius - 6.0);
    let sharp = 92.0 * 20.0 * 56.0 - 16.0 * (80.0 * 30.0 + segment);
    let (cut, count) = (volume(&mut s, "B"), faces(&s, "B"));
    assert!((cut - sharp).abs() < 1e-7 * sharp, "{cut}, want {sharp}");
    run(&mut s, "solid.fillet", json!({"edges": [[40, 4, 0], [40, 4, 36], [80, 4, 15], [0, 4, 15]], "radius": 2, "body": "B"}));
    // Halfway round each: 2 (1 - 1/sqrt 2) off the wall and off the floor.
    let h = 2.0 - 2f64.sqrt();
    let picks = [[40.0, 4.0 + h, h], [40.0, 4.0 + h, 36.0 - h], [80.0 - h, 4.0 + h, 15.0], [h, 4.0 + h, 15.0]];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "B"}));
    let v = volume(&mut s, "B");
    assert!((v - sharp).abs() < 1e-7 * sharp, "{v}, want {sharp}");
    assert_eq!(faces(&s, "B"), count);
}

/// #38594: a wall 40 x 6 on a plate whose top is a cylinder about the y direction, chord 80 and
/// rise 6.4, with a round of 2 all the way round its foot. The four faces come off together: the
/// plate, 80 x 40 and 7.6 high at its sides, and the wall above it up to z = 30.
#[test]
fn the_foot_rounds_of_a_wall_on_a_curved_plate_come_off() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, -7.6], "end": [80, -7.6], "through": [40, -14]}));
    run(&mut s, "sketch.line", json!({"points": [[80, -7.6], [80, 0], [0, 0], [0, -7.6]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": 40, "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.box", json!({"corner": [20, 17, 2], "length": 40, "width": 6, "height": 28, "operation": "join", "targets": ["B"]}));
    let radius: f64 = (40.0 * 40.0 + 6.4 * 6.4) / 12.8;
    // Under the arc, from the middle to x either side: the circle's half chord strip.
    let under = |x: f64| x * (radius * radius - x * x).sqrt() + radius * radius * (x / radius).det_asin();
    let plate = 40.0 * (80.0 * (14.0 - radius) + under(40.0));
    let sharp = plate + 6.0 * (40.0 * (30.0 - 14.0 + radius) - under(20.0));
    let (joined, count) = (volume(&mut s, "B"), faces(&s, "B"));
    assert!((joined - sharp).abs() < 1e-7 * sharp, "{joined}, want {sharp}");
    // The top at x, over the cylinder's axis (40, 14 - radius).
    let top = |x: f64, r: f64| 14.0 - radius + (r * r - (x - 40.0) * (x - 40.0)).sqrt();
    let foot = top(20.0, radius);
    let edges = [[20.0, 20.0, foot], [60.0, 20.0, foot], [40.0, 17.0, 14.0], [40.0, 23.0, 14.0]];
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 2, "body": "B"}));
    // Along the sides, halfway round. At the ends the round is a cylinder whose axis is 2 off the
    // wall and radius + 2 off the plate's: the point of it at 45 degrees to the wall.
    let (d, h) = (2f64.sqrt(), 2.0 - 2f64.sqrt());
    let end = top(62.0, radius + 2.0) - d;
    let picks = [[40.0, 17.0 - h, 14.0 + h], [40.0, 23.0 + h, 14.0 + h], [62.0 - d, 20.0, end], [18.0 + d, 20.0, end]];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "B"}));
    let v = volume(&mut s, "B");
    assert!((v - sharp).abs() < 1e-7 * sharp, "{v}, want {sharp}");
    assert_eq!(faces(&s, "B"), count);
}

/// #38594: `delete-face-ring-curved-wall-refused-0.70.0.sc`, saved by the SolidCraft 0.70.0 release,
/// is a block 92 x 20 x 56 with a pocket 16 deep, 80 x 30 when the round of 2 along its floor was
/// taken off. Its far wall was then made a cylinder, from 23.999 at both sides to 29.999 in the
/// middle, and 0.70.0 refused to take the round off and saved the part with it. Opened now, it is
/// shown without the round, the note naming the step that builds now, and Undo shows it as saved.
#[test]
fn the_floor_rounds_0_70_0_refused_beside_a_curved_wall_come_off_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-ring-curved-wall-refused-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let radius: f64 = (40.0 * 40.0 + 6.0 * 6.0) / 12.0;
    let segment = radius * radius * (40.0 / radius).det_asin() - 40.0 * (radius - 6.0);
    let (saved, want) = (67_354.989_061_770, 92.0 * 20.0 * 56.0 - 16.0 * (80.0 * 23.999 + segment));
    let is = |s: &mut Session, want: f64, when: &str| {
        let v = volume(s, "B");
        assert!((v - want).abs() < 1e-7 * want, "{when}: {v}, want {want}");
    };
    is(&mut opened, saved, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "B");
    is(&mut opened, saved, "kept as saved");
    run(&mut opened, "edit.redo", json!({}));
    is(&mut opened, want, "rebuilt");
}

/// #38595: an L section with a root round of 5, swept along a line, a 3° arc, and a second line
/// without turning. The part is one sweep, so there is no later round to take off first, as the
/// refusal said: the round comes off to the sharp corner. The section stays parallel to itself, so
/// the bar's volume is the section's area times the path's reach across it: 30 x 3 + 27 x 3, and
/// 5^2 (1 - pi/4) for the round.
#[test]
fn a_root_round_on_a_bar_swept_without_turning_comes_off() {
    let mut s = crate::session();
    let end = [62.09343824971773, -0.05481860981704364];
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Sec"}));
    run(&mut s, "sketch.line", json!({"points": [[3, 8], [3, 30], [0, 30], [0, 0], [30, 0], [30, 3], [8, 3]]}));
    let middle = 8.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.arc.three_point", json!({"start": [8, 3], "through": [middle, middle], "end": [3, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [60, 0], "through": [61.04707793231493, -0.013707000977710493], "end": end}));
    run(&mut s, "sketch.line", json!({"points": [end, [122.01121033499219, -3.194975984393675]]}));
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"sketch": "Sec", "path_sketch": "Path", "path": ["l1", "a1", "l2"], "body_name": "Part", "orientation": "parallel"});
    run(&mut s, "solid.sweep", path);
    let (reach, sharp) = (122.01121033499219, 171.0);
    let rounded = (sharp + 25.0 * (1.0 - std::f64::consts::FRAC_PI_4)) * reach;
    let before = volume(&mut s, "Part");
    assert!((before - rounded).abs() < 1e-6 * rounded, "{before}, want {rounded}");
    let picks = [
        [44.554431240128935, 4.183529686322075, 4.810307466052011],
        [60.39662703512573, 4.191002753193947, 4.762754469896368],
        [62.54048797052688, 4.182209099417834, 4.890180642124643],
    ];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let (v, want) = (volume(&mut s, "Part"), sharp * reach);
    assert!((v - want).abs() < 1e-6 * want, "{v}, want {want}");
}

/// #39963: three upright corners of a pocket, or of a boss, rounded, then a smaller round all the
/// way round the pocket's floor or the boss's top. The three uprights come off together and the
/// later round stays, mitred at the four sharp corners. At a height where a round of `r` stands `d`
/// off the walls the section is `(60 - 2 d)(40 - 2 d)`, so the round fills, or takes off,
/// `200 (1 - pi/4) r^2 - 4 (5/3 - pi/2) r^3`.
#[test]
fn three_corner_rounds_come_off_under_a_later_round_all_the_way_round() {
    let pi = std::f64::consts::PI;
    let r = 2.32;
    let round = 200.0 * (1.0 - pi / 4.0) * r * r - 4.0 * (5.0 / 3.0 - pi / 2.0) * r * r * r;
    for (boss, want) in [(false, 96_000.0 + round), (true, 96_000.0 - round)] {
        // `uprights`: with the three corner rounds, or never made
        let part = |uprights: bool| {
            let mut s = crate::session();
            let (base, tool, level) = if boss { (10, "join", 30) } else { (30, "cut", 10) };
            run(&mut s, "solid.box", json!({"length": 80, "width": 60, "height": base, "body_name": "P"}));
            run(&mut s, "solid.box", json!({"corner": [10, 10, 10], "length": 60, "width": 40, "height": 20, "operation": tool, "targets": ["P"]}));
            if uprights {
                run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[70, 10, 20], [10, 10, 20], [10, 50, 20]], "radius": 6.04}));
            }
            let along = [[40, 10, level], [40, 50, level], [10, 30, level], [70, 30, level]];
            run(&mut s, "solid.fillet", json!({"body": "P", "edges": along, "radius": r}));
            s
        };
        let count = faces(&part(false), "P");
        let mut s = part(true);
        // Halfway round each upright: 6.04 (1 - 1/sqrt 2) off both walls.
        let h = 6.04 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let picks = [[70.0 - h, 10.0 + h, 20.0], [10.0 + h, 10.0 + h, 20.0], [10.0 + h, 50.0 - h, 20.0]];
        run(&mut s, "face.delete", json!({"body": "P", "faces": picks}));
        let v = volume(&mut s, "P");
        assert!((v - want).abs() < 1e-7 * want, "boss {boss}: {v}, want {want}");
        assert_eq!(faces(&s, "P"), count, "boss {boss}");
    }
}

/// A face whose neighbours can't close the gap is refused, and the design is unchanged.
#[test]
fn a_box_face_cannot_be_deleted() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B"}));
    let n = s.doc.features.len();
    let e = s.execute("face.delete", &json!({"faces": [[5, 5, 10]]})).unwrap_err().to_string();
    assert!(e.contains("Delete Face"), "{e}");
    assert_eq!(s.doc.features.len(), n);
}

/// Deleting the round on a cylinder's top edge gives the plain cylinder back: the cylinder's
/// side extends up to the top plane to close the gap (#14938).
#[test]
fn delete_a_round_on_a_cylinder_edge() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Post"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 20]], "radius": 2}));
    let full = std::f64::consts::PI * 10.0 * 10.0 * 20.0;
    assert!(volume(&mut s, "Post") < full - 1.0);
    // A point on the round: 45° round its section circle, centred 8 mm out at height 18.
    let h = 2.0 * std::f64::consts::FRAC_1_SQRT_2;
    let r = run(&mut s, "face.delete", json!({"faces": [[8.0 + h, 0, 18.0 + h]]}));
    assert!(r["feature"].is_u64(), "{r}");
    assert!((volume(&mut s, "Post") - full).abs() < 1e-3 * full, "{} vs {full}", volume(&mut s, "Post"));
}

/// A deleted face whose stored name no longer finds a face (a design saved by an older version
/// names merged faces differently) is still deleted by the point it was picked at (#14206).
#[test]
fn a_deleted_face_with_a_stale_name_is_found_by_its_point() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5}));
    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "face.delete", json!({"faces": [[35.0 + h, 15, 15.0 + h]]}));
    assert!((volume(&mut s, "B") - 24000.0).abs() < 1e-3 * 24000.0);
    let id = s.doc.features.last().map(|f| f.id).unwrap_or_default();
    s.doc_mut().feature_mut(id).unwrap().face_names = vec!["F99:side:l9".to_string()];
    s.refresh();
    assert!((volume(&mut s, "B") - 24000.0).abs() < 1e-3 * 24000.0, "{}", volume(&mut s, "B"));
}

/// With a stale name, the point must hold exactly one face of the feature's body: on an edge two
/// faces hold it, and in the air none does, so nothing is deleted and the face is to be picked again.
#[test]
fn a_stale_name_deletes_nothing_when_the_point_holds_no_face_or_several() {
    for point in [[35.0, 15.0, 20.0], [20.0, 15.0, 60.0]] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
        run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5}));
        let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
        run(&mut s, "face.delete", json!({"faces": [[35.0 + h, 15, 15.0 + h]]}));
        let id = s.doc.features.last().map(|f| f.id).unwrap_or_default();
        let f = s.doc_mut().feature_mut(id).unwrap();
        f.face_names = vec!["F99:side:l9".to_string()];
        for (p, q) in f.kind.face_points_mut().into_iter().zip([point]) {
            *p = cad_values::Vec3::new(q[0], q[1], q[2]);
        }
        s.refresh();
        assert!(volume(&mut s, "B") < 24000.0 - 1.0, "{point:?}: the fillet stays");
    }
}

/// A 60 x 40 x 10 plate with a blind hole, r3 and 5 deep from the top at (30, 20), and a point on
/// the hole's wall. The wall alone leaves the floor with no edge, so the plain heal refuses it.
fn blind_hole() -> (Session, Value) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 20, 5], "radius": 3, "height": 6, "body_name": "Drill"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Drill"], "operation": "cut"}));
    assert!(volume(&mut s, "Plate") < 24000.0 - 100.0);
    (s, json!([[33, 20, 7.5]]))
}

fn faces(s: &Session, body: &str) -> usize {
    s.model.state().body(body).map_or(0, |b| b.body.face_count())
}

/// The wall alone deletes the floor it closes in too: the plate heals whole, the model names the
/// face it added (no warning stays on the feature), and one undo puts the hole back.
#[test]
fn a_blind_holes_wall_alone_takes_its_floor_and_says_so() {
    let (mut s, wall) = blind_hole();
    let holed = volume(&mut s, "Plate");
    let r = run(&mut s, "face.delete", json!({"faces": wall, "body": "Plate"}));
    assert!((volume(&mut s, "Plate") - 24000.0).abs() < 1e-3 * 24000.0, "{}", volume(&mut s, "Plate"));
    assert_eq!(faces(&s, "Plate"), 6);
    let id = r["feature"].as_u64().unwrap();
    let grown = s.model.result(id).and_then(|r| r.state.grown_faces(id).cloned()).expect("the floor went too");
    assert_eq!((grown.body.as_str(), grown.faces.len()), ("Plate", 1));
    assert_eq!(grown.notice(), "Delete Face: also removed 1 face (the face closed in by the pick)");
    assert!(r.get("warning").is_none_or(Value::is_null), "no lasting warning on the feature: {r}");
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s, "Plate") - holed).abs() < 1e-6 * holed, "one undo step");
}

/// A Delete Face saved before growth (no `grow` in its JSON) keeps the plain refusal, and an edit
/// that names no `grow` keeps it off.
#[test]
fn a_delete_face_saved_without_grow_stays_refused() {
    let (mut s, wall) = blind_hole();
    let plain = s.execute("face.delete", &json!({"faces": wall, "body": "Plate", "grow": false})).unwrap_err().to_string();
    run(&mut s, "face.delete", json!({"faces": wall, "body": "Plate"}));
    let id = s.doc.features.last().map(|f| f.id).unwrap_or_default();
    let f = s.doc_mut().feature_mut(id).unwrap();
    let mut saved = serde_json::to_value(&f.kind).unwrap();
    assert_eq!(saved["grow"], json!(true), "{saved}");
    saved.as_object_mut().unwrap().remove("grow");
    f.kind = serde_json::from_value(saved).unwrap();
    s.refresh();
    let error = s.model.result(id).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(!error.is_empty() && plain.contains(&error), "{error} / {plain}");
    assert!(s.model.result(id).is_some_and(|r| r.state.grown_faces(id).is_none()));
    let edit = json!({"feature": id, "command": "face.delete", "params": {"faces": wall, "body": "Plate"}});
    assert!(s.execute("timeline.redefine", &edit).is_err(), "an edit keeps growth off");
    assert!(matches!(s.doc.feature(id).map(|f| &f.kind), Some(solidcraft_doc::FeatureKind::DeleteFace { grow: false, .. })));
}

/// The Delete key on the wall grows the same way, and its reply carries the note.
#[test]
fn deleting_a_blind_holes_wall_from_the_selection_takes_its_floor() {
    let (mut s, _) = blind_hole();
    let r = run(&mut s, "selection.delete", json!({"items": [{"type": "face", "body": "Plate", "index": 0, "point": [33, 20, 7.5]}]}));
    assert!((volume(&mut s, "Plate") - 24000.0).abs() < 1e-3 * 24000.0, "{}", volume(&mut s, "Plate"));
    assert_eq!(r["warnings"], json!(["Delete Face: also removed 1 face (the face closed in by the pick)"]), "{r}");
}

/// A 10 mm box whose top a STEP file holds as two triangles on one plane, as exporters that
/// triangulate faces write it: a pick on one triangle takes the other too (the rest of its
/// surface), and the whole top cannot close between parallel sides. The refusal names the triangle
/// the pick took, so the plane beside the picked one is seen to go with it.
#[test]
fn a_refused_pick_names_the_face_it_took_on_the_same_surface() {
    let path = std::env::temp_dir().join(format!("solidcraft-delete-face-triangles-{}.step", std::process::id()));
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B"}));
    run(&mut s, "solid.split_face", json!({"faces": [[7, 3, 10]], "plane": {"origin": [5, 5, 0], "normal": [1, -1, 0]}}));
    run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "bodies": ["B"]}));
    let mut s = crate::session();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    // A cube's 6 faces, 12 edges and 8 corners, and the diagonal: one face and one edge more.
    let counts = s.model.state().body("B").map(|b| (b.body.face_count(), b.body.edge_count(), b.body.vertex_count(), b.body.shell_count()));
    assert_eq!(counts, Some((7, 13, 8, 1)));
    // The triangle off the pick, (0, 0), (10, 10), (0, 10): its centroid is (10/3, 20/3, 10).
    let listed = run(&mut s, "model.faces", json!({"body": "B"}));
    let near = |f: &Value| (0..3).map(|k| f["centroid"][k].as_f64().unwrap_or(f64::NAN) - [10.0 / 3.0, 20.0 / 3.0, 10.0][k]).all(|d| d.abs() < 1e-6);
    let others: Vec<u64> = listed["faces"].as_array().unwrap().iter().filter(|f| near(f)).filter_map(|f| f["index"].as_u64()).collect();
    let [other] = others[..] else { panic!("one face at the other triangle's centroid: {listed}") };
    let n = s.doc.features.len();
    for grow in [true, false] {
        let e = s.execute("face.delete", &json!({"faces": [[7, 3, 10]], "body": "B", "grow": grow})).unwrap_err().to_string();
        assert!(e.contains("cannot close: no neighbouring plane extends across it"), "grow {grow}: {e}");
        assert!(
            e.ends_with(&format!("(the pick also takes face {} (index {other}), which joins it on the same surface)", other + 1)),
            "grow {grow}: {e}"
        );
    }
    // Both triangles picked: the pick took nothing on its own, so the refusal stays as it was.
    let both = json!({"faces": [[7, 3, 10], [10.0 / 3.0, 20.0 / 3.0, 10]], "body": "B"});
    let e = s.execute("face.delete", &both).unwrap_err().to_string();
    assert!(e.contains("cannot close: no neighbouring plane extends across it") && !e.contains("the pick also takes"), "{e}");
    assert_eq!(s.doc.features.len(), n);
}

/// #32212: a 40 × 40 × 10 block with its +X and +Y sides split at half height; the upper +X
/// piece deleted with heal on. The +X side is one face of 400 mm² again, and the +Y side is as
/// it was: two pieces of 200 mm² divided at z = 5 (they were 300 and 100, the split line's end
/// at the shared corner moved up to z = 10). With all four sides split the other three keep
/// their pieces too. The body is the block: 16000 mm³, 4800 mm².
#[test]
fn deleting_one_piece_of_a_split_face_leaves_the_neighbours_split_lines_where_they_are() {
    for sides in [vec![[20, 0, 5], [0, 20, 5]], vec![[20, 0, 5], [0, 20, 5], [-20, 0, 5], [0, -20, 5]]] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
        run(&mut s, "solid.split_face", json!({"body": "Block", "faces": sides, "plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}));
        let split = faces(&s, "Block");
        run(&mut s, "face.delete", json!({"body": "Block", "faces": [[20, 0, 7.5]], "heal": true}));
        assert_eq!(faces(&s, "Block"), split - 1, "{sides:?}");
        assert!((volume(&mut s, "Block") - 16000.0).abs() < 1e-6, "{sides:?}");
        let listed = run(&mut s, "model.faces", json!({"body": "Block"}));
        let listed = listed["faces"].as_array().cloned().unwrap_or_default();
        let num = |f: &Value, key: &str, k: usize| f[key][k].as_f64().unwrap_or(f64::NAN);
        // The faces whose centroid is at `at`, by their areas.
        let areas = |at: [f64; 3]| -> Vec<f64> {
            listed.iter().filter(|f| (0..3).all(|k| (num(f, "centroid", k) - at[k]).abs() < 1e-6)).filter_map(|f| f["area"].as_f64()).collect()
        };
        let one = |at: [f64; 3], area: f64| {
            let found = areas(at);
            assert!(found.len() == 1 && (found[0] - area).abs() < 1e-6, "{sides:?}: at {at:?} {found:?}, want {area}: {listed:?}");
        };
        one([20.0, 0.0, 5.0], 400.0);
        for side in sides.iter().skip(1) {
            let (x, y) = (f64::from(side[0]), f64::from(side[1]));
            one([x, y, 2.5], 200.0);
            one([x, y, 7.5], 200.0);
        }
        let total: f64 = listed.iter().filter_map(|f| f["area"].as_f64()).sum();
        assert!((total - 4800.0).abs() < 1e-6, "{sides:?}: {total}");
    }
}

/// `delete-face-split-piece-0.64.0.sc` was saved by the SolidCraft 0.64.0 release CLI from the
/// two-sides script above (#32212), when the heal slanted the +Y side's split line: its pieces
/// 300 and 100 mm². Opened now, the rebuild says the block came out differently and keeps it as
/// saved; Undo shows it rebuilt, the +Y pieces 200 mm² each.
#[test]
fn a_split_piece_deleted_by_0_64_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-split-piece-0.64.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    // The areas of the +Y side's pieces, smallest first.
    let y_pieces = |s: &mut Session| {
        let listed = run(s, "model.faces", json!({"body": "Block"}));
        let mut areas: Vec<f64> = listed["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|f| (f["centroid"][1].as_f64().unwrap_or(f64::NAN) - 20.0).abs() < 1e-6)
            .filter_map(|f| f["area"].as_f64())
            .collect();
        areas.sort_by(f64::total_cmp);
        areas
    };
    let near = |got: &[f64], want: [f64; 2]| got.len() == 2 && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    let saved = y_pieces(&mut opened);
    assert!(near(&saved, [100.0, 300.0]), "shown as 0.64.0 saved it at first: {saved:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    let kept = y_pieces(&mut opened);
    assert!(near(&kept, [100.0, 300.0]), "kept as saved: {kept:?}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = y_pieces(&mut opened);
    assert!(near(&rebuilt, [200.0, 200.0]), "{rebuilt:?}");
}

/// #34472: a 100 × 10 × 60 box joined with a 10 mm tab whose sides sit 1.871e-5 mm inside the box's
/// sides (as an imported part's do), so the joined faces meet within their tolerance, not exactly;
/// a mitre split leaves a 0.6 mm strip of the tab's R10 corner. Deleting the strip heals: the tab's
/// slanted side and the mitre plane extend to their sharp corner. The strip's face goes and nothing
/// else (one face fewer, no cylinder left), the body stays closed, and it grows by the strip's
/// section times the tab's 10 mm thickness. In the section (x, z): the arc's centre (60, 10), radius
/// 10, from T = (51.339746, 15) on the slanted side (through (36.904746, −10.00142)) to U where the
/// mitre (through (51.657752, 15.514244), normal (0.76903, 0.63922)) cuts the circle, U = (51.657752,
/// 15.514244); the sides meet at P = (51.645302, 15.529223). The section is triangle T P U, 0.0055827
/// mm², less the circle's segment on chord T U (angle 0.060472 rad), 0.0018425 mm²: 0.0037402 mm²,
/// so 0.037402 mm³. With the tab's sides on the box's sides this healed before; here the heal's
/// new edges from the joined corners took the record's tolerance alone, off by the gap, and their
/// pcurves were refused ("the neighbouring faces do not close the gap").
#[test]
fn a_strip_between_faces_joined_within_their_tolerance_heals() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 95, -60], "length": 100, "width": 10, "height": 60, "body_name": "Angled", "name": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 104.99998129, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Tab"}));
    run(&mut s, "sketch.line", json!({"points": [[70.0, 10.0], [70, -10], [36.904746, -10.00142], [51.339746, 15.0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [60.0, 10.0], "start": [70.0, 10.0], "end": [51.339746, 15.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Tab", "distance": 10, "body_name": "Tab", "name": "Tab"}));
    run(&mut s, "solid.combine", json!({"target": "Angled", "tools": ["Tab"], "operation": "join"}));
    let mitre = json!({"origin": [51.657752, 100, 15.514244], "normal": [0.76903, 0, 0.63922]});
    run(&mut s, "solid.split_body", json!({"body": "Angled", "plane": mitre, "keep_name_at": [20, 100, -30]}));
    let cylinders = |s: &mut Session| {
        let listed = run(s, "model.faces", json!({"body": "Angled"}));
        listed["faces"].as_array().into_iter().flatten().filter(|f| f["surface_type"] == "cylinder").count()
    };
    assert_eq!(cylinders(&mut s), 1, "the strip of the tab's corner");
    let (split, before) = (faces(&s, "Angled"), volume(&mut s, "Angled"));
    run(&mut s, "face.delete", json!({"faces": [[51.494861, 100, 15.259526]], "body": "Angled", "heal": true}));
    assert_eq!(faces(&s, "Angled"), split - 1);
    assert_eq!(cylinders(&mut s), 0, "the strip went");
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Angled"]}));
    assert_eq!(measured["bodies"][0]["closed"], json!(true), "{measured}");
    let grown = volume(&mut s, "Angled") - before;
    assert!((grown - 0.037402).abs() < 1e-4, "{grown}");
}

/// The cylinder faces of `body` with radius `r` that stand upright: their points.
fn upright_rounds(s: &mut Session, body: &str, r: f64) -> Vec<Value> {
    let listed = run(s, "model.faces", json!({"body": body}));
    let upright = |f: &&Value| {
        let of = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
        (of(&f["cylinder"]["radius"]) - r).abs() < 1e-6 && of(&f["cylinder"]["axis"][2]).abs() > 1.0 - 1e-9
    };
    listed["faces"].as_array().into_iter().flatten().filter(upright).map(|f| f["point"].clone()).collect()
}

/// `Part` is closed, of `volume` and with `count` faces.
fn is_part(s: &mut Session, volume: f64, count: usize, what: &str) {
    let measured = run(s, "inspect.measure", json!({"bodies": ["Part"]}));
    assert_eq!(measured["bodies"][0]["closed"], json!(true), "{what}: {measured}");
    let got = measured["bodies"][0]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    assert!((got - volume).abs() < 1e-6 * volume, "{what}: {got}, want {volume}");
    assert_eq!(faces(s, "Part"), count, "{what}");
}

/// What rounds of radius `r` add along inner edges of `length` in all (take off along outer ones),
/// meeting in `corners` sharp square corners: the section (1 - pi/4) r^2 along each edge, less
/// what the two rounds of a corner share there, the integral of the lower of their heights:
/// (5/3 - pi/2) r^3.
fn rounds(r: f64, length: f64, corners: f64) -> f64 {
    use std::f64::consts::PI;
    (1.0 - PI / 4.0) * r * r * length - corners * (5.0 / 3.0 - PI / 2.0) * r * r * r
}

/// #38572: two walls in a T on a plate, a round in each corner between them and later rounds along
/// the floor that run through both. The two corner rounds go in one step and leave what the part
/// is without them: plate, walls and floor rounds that meet at the sharp corners. One corner kept
/// a 3 mm ridge with the old round on its back. The report's sizes and those of its first comment.
#[test]
fn the_corner_rounds_on_both_sides_of_a_wall_come_off_in_one_step() {
    // plate length, width and thickness, wall thickness and height, corner and floor rounds
    for [x, y, p, t, h, corner, floor] in [[100.0, 80.0, 3.0, 2.0, 20.0, 6.0, 3.0], [120.0, 90.0, 4.0, 3.0, 25.0, 8.0, 2.5]] {
        let mut s = crate::session();
        let w = t / 2.0;
        run(&mut s, "solid.box", json!({"length": x, "width": y, "height": p, "corner": [-x / 2.0, -y / 2.0, -p], "body_name": "Part"}));
        for (length, width, corner) in [(x, t, [-x / 2.0, -t, 0.0]), (t, y / 2.0, [-w, 0.0, 0.0])] {
            let wall = json!({"length": length, "width": width, "height": h, "corner": corner, "operation": "join", "targets": ["Part"]});
            run(&mut s, "solid.box", wall);
        }
        run(&mut s, "solid.fillet", json!({"edges": [[w, 0, h / 2.0], [-w, 0, h / 2.0]], "radius": corner, "body": "Part"}));
        let edges = [[w, y / 4.0, 0.0], [x / 4.0, 0.0, 0.0], [-w, y / 4.0, 0.0], [-x / 4.0, 0.0, 0.0]];
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": floor, "body": "Part"}));
        let picks = upright_rounds(&mut s, "Part", corner);
        assert_eq!(picks.len(), 2);
        run(&mut s, "face.delete", json!({"body": "Part", "faces": picks}));
        let sharp = x * y * p + x * t * h + t * (y / 2.0) * h + rounds(floor, x - t + y, 2.0);
        is_part(&mut s, sharp, 18, &format!("corner rounds {corner}"));
    }
}

/// The same (#38572) for the corner rounds of a pocket 60 x 40 x 20 in a block 80 x 60 x 30 whose
/// floor has a later R3 round, and of a boss 60 x 40 x 20 on a plate 80 x 60 x 10 whose top has a
/// later R2 round. Two opposite corners: the pocket kept a ridge, the boss was refused. One corner,
/// and all four, came off before and still do. Each leaves the sharp part with its later round.
#[test]
fn some_or_all_corner_rounds_of_a_pocket_or_boss_come_off_before_a_later_round() {
    let corners = [[10, 10, 20], [70, 50, 20], [70, 10, 20], [10, 50, 20]];
    for boss in [false, true] {
        for n in [1, 2, 4] {
            let mut s = crate::session();
            let (height, z, op) = if boss { (10, 10, "join") } else { (30, 10, "cut") };
            run(&mut s, "solid.box", json!({"length": 80, "width": 60, "height": height, "corner": [0, 0, 0], "body_name": "Part"}));
            let feature = json!({"length": 60, "width": 40, "height": 20, "corner": [10, 10, z], "operation": op, "targets": ["Part"]});
            run(&mut s, "solid.box", feature);
            run(&mut s, "solid.fillet", json!({"edges": corners[..n].to_vec(), "radius": 6, "body": "Part"}));
            let (r, at) = if boss { (2.0, 30) } else { (3.0, 10) };
            run(&mut s, "solid.fillet", json!({"edges": [[40, 10, at], [40, 50, at], [10, 30, at], [70, 30, at]], "radius": r, "body": "Part"}));
            let picks = upright_rounds(&mut s, "Part", 6.0);
            assert_eq!(picks.len(), n);
            run(&mut s, "face.delete", json!({"body": "Part", "faces": picks}));
            let later = rounds(r, 200.0, 4.0);
            let sharp = if boss { 80.0 * 60.0 * 10.0 + 60.0 * 40.0 * 20.0 - later } else { 80.0 * 60.0 * 30.0 - 60.0 * 40.0 * 20.0 + later };
            is_part(&mut s, sharp, 15, &format!("boss {boss}, {n} corners"));
        }
    }
}

/// One corner round between two walls 6 thick and 20 high on a 100 x 80 x 3 plate, with a later R3
/// round along the floor and another, R2, along the top edges of both walls (the pick follows the
/// chain round the corner), both ending in it. It came off with a ridge of the old round left in
/// the corner (#38572), and extending the neighbours leaves its top 2 mm. It is refused, or leaves
/// the part as it is without it: never a body that still holds part of the round. Along the top
/// the edges, 47 and 40 long, turn an inner corner of the walls, where the two rounds run on past
/// each other's edge into the wall: what they share there is taken off once more, not once less.
#[test]
fn a_round_two_later_rounds_end_in_leaves_no_part_of_itself() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 80, "height": 3, "corner": [-50, -40, -3], "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 6, "height": 20, "corner": [-50, -6, 0], "operation": "join", "targets": ["Part"]}));
    run(&mut s, "solid.box", json!({"length": 6, "width": 40, "height": 20, "corner": [-3, 0, 0], "operation": "join", "targets": ["Part"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, 0, 10]], "radius": 6, "body": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, 20, 0], [25, 0, 0]], "radius": 3, "body": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[25, 0, 20]], "radius": 2, "body": "Part"}));
    let picks = upright_rounds(&mut s, "Part", 6.0);
    assert_eq!(picks.len(), 1);
    match s.execute("face.delete", &json!({"body": "Part", "faces": picks})) {
        Ok(_) => {
            let sharp = 100.0 * 80.0 * 3.0 + 100.0 * 6.0 * 20.0 + 6.0 * 40.0 * 20.0 + rounds(3.0, 87.0, 1.0) - rounds(2.0, 87.0, -1.0);
            is_part(&mut s, sharp, 18, "healed");
        }
        Err(e) => assert!(e.to_string().contains("the corner of a round made after it"), "{e}"),
    }
}

/// The corner rounds (R5) on both sides of a wall, walls 6 thick and 20 high on a 100 x 80 x 4
/// plate, before a floor round (R2.5) and a round along the top (R2) on one side, and there a cut
/// 4 x 3 x 8 that opens only in the corner round. With the rounds gone its faces ran on to meet
/// each other: a closed skin of a whole box through both walls, 48574.2948 mm3 in all, that checks
/// valid (#38572). It is refused, or the cut takes just what of the box lies in the walls: all but
/// the 3.5 x 0.75 past both.
#[test]
fn a_cut_that_opens_only_in_a_corner_round_is_not_closed_into_a_box() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 80, "height": 4, "corner": [-50, -40, -4], "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 6, "height": 20, "corner": [-50, -3, 0], "operation": "join", "targets": ["Part"]}));
    run(&mut s, "solid.box", json!({"length": 6, "width": 40, "height": 20, "corner": [-3, 0, 0], "operation": "join", "targets": ["Part"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, 3, 10], [-3, 3, 10]], "radius": 5, "body": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, 25, 0], [25, 3, 0]], "radius": 2.5, "body": "Part"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 3, "height": 8, "corner": [2.5, 0.75, 6], "operation": "cut", "targets": ["Part"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[25, 3, 20]], "radius": 2, "body": "Part"}));
    let picks = upright_rounds(&mut s, "Part", 5.0);
    assert_eq!(picks.len(), 2);
    match s.execute("face.delete", &json!({"body": "Part", "faces": picks})) {
        Ok(_) => {
            let walls = 100.0 * 80.0 * 4.0 + 100.0 * 6.0 * 20.0 + 6.0 * 37.0 * 20.0;
            let sharp = walls + rounds(2.5, 84.0, 1.0) - rounds(2.0, 84.0, -1.0) - (4.0 * 3.0 - 3.5 * 0.75) * 8.0;
            is_part(&mut s, sharp, 24, "healed");
        }
        Err(e) => assert!(e.to_string().contains("the corner of a round made after it"), "{e}"),
    }
}

#[test]
fn a_pick_that_heals_alone_adds_no_faces() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [25, 15, -1], "radius": 4, "height": 12, "body_name": "Drill"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Drill"], "operation": "cut"}));
    let r = run(&mut s, "face.delete", json!({"faces": [[29, 15, 5]], "body": "Plate"}));
    assert!((volume(&mut s, "Plate") - 15000.0).abs() < 1e-3 * 15000.0);
    assert!(r.get("warning").is_none_or(Value::is_null), "{r}");
    let id = r["feature"].as_u64().unwrap();
    assert!(s.model.result(id).is_some_and(|r| r.state.grown_faces(id).is_none()));
}

/// A hex bolt head: a hexagon of circumradius 10 extruded 8, cut to a cone that is as wide as
/// the hexagon's inner circle (radius 10 · √3 / 2) at the top, which leaves six cone faces at the
/// corners and a round top touching all six sides. With the six faces' pick points.
fn chamfered_hex_head() -> (Session, Value) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 10, "sides": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 8, "operation": "new"}));
    let cone = json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 22, "top_radius": 8.660254037844387, "height": 8,
        "operation": "intersect", "targets": ["Body1"]});
    run(&mut s, "solid.cone", cone);
    let picks = json!([
        [8.313844, 4.8, 7.436423],
        [0, 9.6, 7.436423],
        [-8.313844, 4.8, 7.436423],
        [-8.313844, -4.8, 7.436423],
        [0, -9.6, 7.436423],
        [8.313844, -4.8, 7.436423]
    ]);
    (s, picks)
}

/// The sharp hexagonal prism: six triangles of side 10 (area √3 / 4 · 10²), 8 high.
#[allow(clippy::disallowed_methods, reason = "a test's expected value")]
fn hex_prism_volume() -> f64 {
    8.0 * 6.0 * (3.0_f64.sqrt() / 4.0) * 100.0
}

/// #37558: the six cones together hold every edge of the round top, which was refused. They come
/// off together as one by one: the sharp prism, its two ends and six sides.
#[test]
fn a_hex_heads_chamfer_faces_come_off_together() {
    let (mut s, picks) = chamfered_hex_head();
    run(&mut s, "face.delete", json!({"body": "Body1", "faces": picks}));
    assert!((volume(&mut s, "Body1") - hex_prism_volume()).abs() < 1e-3, "{}", volume(&mut s, "Body1"));
    assert_eq!(faces(&s, "Body1"), 8);
}

/// The same head on a 40 × 40 × 4 plate (6400 mm³): the prism's six sides and top, and the
/// plate's six faces.
#[test]
fn a_hex_heads_chamfer_faces_come_off_together_on_a_plate() {
    let (mut s, picks) = chamfered_hex_head();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 4, "center": [0, 0, -2], "body_name": "Plate"}));
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Plate"], "operation": "join"}));
    run(&mut s, "face.delete", json!({"body": "Body1", "faces": picks}));
    assert!((volume(&mut s, "Body1") - hex_prism_volume() - 6400.0).abs() < 1e-3, "{}", volume(&mut s, "Body1"));
    assert_eq!(faces(&s, "Body1"), 13);
}

/// With the top picked too, nothing is left across the sides to close them: still refused.
#[test]
fn a_hex_heads_chamfer_and_top_together_stay_refused() {
    let (mut s, mut picks) = chamfered_hex_head();
    picks.as_array_mut().into_iter().for_each(|p| p.push(json!([0, 0, 8])));
    let n = s.doc.features.len();
    let e = s.execute("face.delete", &json!({"body": "Body1", "faces": picks})).unwrap_err().to_string();
    assert!(e.contains("Delete Face"), "{e}");
    assert_eq!(s.doc.features.len(), n);
}

/// A 100 x 80 x 10 plate under z = 0 and on it a block 30 deep and 20 high, 60 long at its foot
/// and `top` long at its top, its two ends sloping alike, with the block's whole foot rounded 5.
fn block_with_a_rounded_foot(top: f64) -> Session {
    let mut s = crate::session();
    let half = top / 2.0;
    run(&mut s, "solid.box", json!({"corner": [-50, -40, -10], "length": 100, "width": 80, "height": 10, "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 15, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Side"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [30, 0], [half, 20], [-half, 20], [-30, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Side", "distance": 30, "operation": "join", "targets": ["P"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 0, 0], [-30, 0, 0], [0, -15, 0], [0, 15, 0]], "radius": 5}));
    s
}

/// The faces of the body "P" that are cylinders of radius 5.
fn rounds_of_5(s: &mut Session) -> usize {
    let listed = run(s, "model.faces", json!({"body": "P"}));
    let round = |f: &&Value| f["surface_type"] == "cylinder" && f["cylinder"]["radius"].as_f64().is_some_and(|r| (r - 5.0).abs() < 1e-9);
    listed["faces"].as_array().into_iter().flatten().filter(round).count()
}

/// #38553: one of the rounds along the foot of a block with two sloping ends, the one under an
/// end, was refused ("status 1001"), while the same part read from STEP healed. The slope cuts
/// the round of the wall beside it in an arc of an ellipse, which has to run on down to the plate.
///
/// The ends rise 20 over 15, so they are the planes `0.8 |x| + 0.6 z = 24`. The rounds, by the
/// height z, with `c = sqrt(10z - z^2)`: along the 60 long walls the round reaches `5 - c` from
/// the wall, up to z = 5. Under an end its axis is at |x| = 32.5, z = 5, it reaches |x| = 32.5 - c,
/// and it touches the slope at z = 2. Where two rounds meet, the part has what is in both.
///
/// - No end round left: the sharp part, 80000 + (60 + 30) / 2 * 20 * 30 = 107000, and along each
///   wall the round between the slopes, the integral of `2 (30 - 0.75z)(5 - c)` over z from 0 to
///   5. The two walls together: 2687.5 - 656.25 pi.
/// - Each end round adds the integral of `(2.5 + 0.75z - c)(40 - 2c)` over z from 0 to 2:
///   1925/3 - 656.25 atan(4/3), or 33.1292.
#[test]
fn one_round_under_a_sloping_end_of_a_block_comes_off() {
    let walls = 107_000.0 + 2_687.5 - 656.25 * std::f64::consts::PI;
    let end = 1_925.0 / 3.0 - 656.25 * cad_geom::det::atan(4.0 / 3.0);
    // The middle of an end round: from its axis, half way between square to the slope and down.
    let (x, z) = (32.5 - 5.0_f64.sqrt(), 5.0 - 2.0 * 5.0_f64.sqrt());
    let near = |s: &mut Session, want: f64, what: &str| {
        let v = volume(s, "P");
        assert!((v - want).abs() < 1e-8 * want, "{what}: {v} vs {want}");
    };
    for side in [1.0, -1.0] {
        let mut s = block_with_a_rounded_foot(30.0);
        near(&mut s, walls + 2.0 * end, "all four rounds");
        assert_eq!((faces(&s, "P"), rounds_of_5(&mut s)), (15, 4), "side {side}");
        run(&mut s, "face.delete", json!({"faces": [[side * x, 0, z]], "body": "P"}));
        near(&mut s, walls + end, "one end round off");
        assert_eq!((faces(&s, "P"), rounds_of_5(&mut s)), (14, 3), "side {side}: the other rounds stay");
        let measured = run(&mut s, "inspect.measure", json!({"bodies": ["P"]}));
        assert_eq!(measured["bodies"][0]["closed"], json!(true), "{measured}");
        // the other end's round then comes off too
        run(&mut s, "face.delete", json!({"faces": [[-side * x, 0, z]], "body": "P"}));
        near(&mut s, walls, "both end rounds off");
        assert_eq!((faces(&s, "P"), rounds_of_5(&mut s)), (13, 2), "side {side}");
    }
}

/// A pin of radius 4 with a cone joined to each end: Delete Face takes one cone off, then both
/// picked together, and the pin runs on to its full length. The cones came with a Boolean, so
/// each rim is two half circles.
#[test]
fn joined_cones_at_a_pins_ends_come_off() {
    let pi = std::f64::consts::PI;
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 1], "radius": 4, "height": 16, "body_name": "Pin"}));
    run(&mut s, "solid.cone", json!({"base": [0, 0, 0], "radius": 3, "top_radius": 4, "height": 1, "operation": "new", "body_name": "Foot"}));
    run(&mut s, "solid.cone", json!({"base": [0, 0, 17], "radius": 4, "top_radius": 2.5, "height": 1.5, "operation": "new", "body_name": "Tip"}));
    run(&mut s, "solid.combine", json!({"target": "Pin", "tools": ["Foot", "Tip"], "operation": "join"}));
    // the foot's cone frustum, 1 high from radius 3 to 4
    let foot = pi * (9.0 + 12.0 + 16.0) / 3.0;
    run(&mut s, "face.delete", json!({"body": "Pin", "faces": [[3.25, 0, 17.75]], "heal": true}));
    let (v, want) = (volume(&mut s, "Pin"), foot + pi * 16.0 * 17.5);
    assert!((v - want).abs() < 1e-3, "the tip off: {v} vs {want}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "face.delete", json!({"body": "Pin", "faces": [[3.25, 0, 17.75], [3.5, 0, 0.5]], "heal": true}));
    let (v, want) = (volume(&mut s, "Pin"), pi * 16.0 * 18.5);
    assert!((v - want).abs() < 1e-3, "both off: {v} vs {want}");
    assert_eq!(faces(&s, "Pin"), 3);
}

/// Beside #38553, as before it: all four rounds of the sloping block come off together, and one
/// round of a block with upright ends comes off alone. With `c = sqrt(10z - z^2)` a round
/// reaches `5 - c` from its wall at the height z, so the block with three rounds left is
/// the integral of `(60 + 5 - c)(30 + 2 (5 - c))` over z from 0 to 5 and its rest above:
/// 80000 + 36000 + 150 (25 - 25 pi / 4) + 2 (625 / 3 - 62.5 pi).
#[test]
fn all_rounds_of_a_sloping_block_and_one_of_an_upright_block_come_off() {
    let (x, z) = (32.5 - 5.0_f64.sqrt(), 5.0 - 2.0 * 5.0_f64.sqrt());
    let h = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let mut s = block_with_a_rounded_foot(30.0);
    run(&mut s, "face.delete", json!({"faces": [[x, 0, z], [-x, 0, z], [0, 15.0 + h, h], [0, -15.0 - h, h]], "body": "P"}));
    let v = volume(&mut s, "P");
    assert!((v - 107_000.0).abs() < 1e-3, "all four off: {v}");
    assert_eq!((faces(&s, "P"), rounds_of_5(&mut s)), (11, 0));

    let mut s = block_with_a_rounded_foot(60.0);
    run(&mut s, "face.delete", json!({"faces": [[30.0 + h, 0, h]], "body": "P"}));
    let pi = std::f64::consts::PI;
    let want = 116_000.0 + 150.0 * (25.0 - 6.25 * pi) + 2.0 * (625.0 / 3.0 - 62.5 * pi);
    let v = volume(&mut s, "P");
    assert!((v - want).abs() < 1e-3, "upright: {v} vs {want}");
    assert_eq!((faces(&s, "P"), rounds_of_5(&mut s)), (14, 3));
}

/// #40026: Delete Face on an upright corner round when (1) both floor and rim rounds were made
/// after it, or (2) a top round and a window cut flush with the upright round's rail were made
/// after it. Both rebuild cleanly to the exact part without the upright rounds, leaving no flat
/// step behind.
#[test]
fn corner_round_comes_off_under_two_later_rounds_or_a_later_round_and_window() {
    // 1. Pocket with one upright round, then both floor and rim rounds.
    let pocket = |upright: bool| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 160, "width": 140, "height": 38.5, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 54.1, "width": 57.0, "height": 28.5, "operation": "cut", "targets": ["P"]}));
        if upright {
            run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0.0, 0.0, 24.25]], "radius": 7.79}));
        }
        run(
            &mut s,
            "solid.fillet",
            json!({"body": "P", "edges": [[27.05, 0, 10], [27.05, 57.0, 10], [0, 28.5, 10], [54.1, 28.5, 10]], "radius": 4.83}),
        );
        run(
            &mut s,
            "solid.fillet",
            json!({"body": "P", "edges": [[27.05, 0, 38.5], [27.05, 57.0, 38.5], [0, 28.5, 38.5], [54.1, 28.5, 38.5]], "radius": 4.83}),
        );
        s
    };
    let mut want1 = pocket(false);
    let want1_vol = volume(&mut want1, "P");
    let want1_faces = faces(&want1, "P");
    let mut s1 = pocket(true);
    run(&mut s1, "face.delete", json!({"body": "P", "faces": [[2.2816381745567944, 2.2816381745567944, 24.25]]}));
    let got1_vol = volume(&mut s1, "P");
    assert!((got1_vol - want1_vol).abs() < 1e-6 * want1_vol, "case 1 volume {got1_vol:.6} vs {want1_vol:.6}");
    assert_eq!(faces(&s1, "P"), want1_faces, "case 1 face count");
    assert_eq!(want1_faces, 19);

    // 2. Boss with three upright rounds, then a top round and a window cut flush with one upright's rail.
    let boss = |uprights: bool| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 160, "width": 140, "height": 10, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 71.6, "width": 51.7, "height": 20.1, "operation": "join", "targets": ["P"]}));
        if uprights {
            run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[71.6, 0.0, 20.05], [0.0, 51.7, 20.05], [71.6, 51.7, 20.05]], "radius": 3.98}));
        }
        run(
            &mut s,
            "solid.fillet",
            json!({"body": "P", "edges": [[35.8, 0, 30.1], [35.8, 51.7, 30.1], [0, 25.85, 30.1], [71.6, 25.85, 30.1]], "radius": 1.57}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [58.61999999999999, -11, 18.04], "length": 9, "width": 20, "height": 6.03, "operation": "cut", "targets": ["P"]}),
        );
        s
    };
    let mut want2 = boss(false);
    let want2_vol = volume(&mut want2, "P");
    let want2_faces = faces(&want2, "P");
    let mut s2 = boss(true);
    run(
        &mut s2,
        "face.delete",
        json!({"body": "P", "faces": [[70.43428498912246, 1.1657150108775407, 20.05], [1.1657150108775407, 50.53428498912246, 20.05], [70.43428498912246, 50.53428498912246, 20.05]]}),
    );
    let got2_vol = volume(&mut s2, "P");
    assert!((got2_vol - want2_vol).abs() < 1e-6 * want2_vol, "case 2 volume {got2_vol:.6} vs {want2_vol:.6}");
    assert_eq!(faces(&s2, "P"), want2_faces, "case 2 face count");
    assert_eq!(want2_faces, 20);

    // 3. Pocket with two opposite upright rounds, then floor and rim rounds of different radii.
    let opp = |uprights: bool| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 160, "width": 140, "height": 36, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 60, "width": 50, "height": 26, "operation": "cut", "targets": ["P"]}));
        if uprights {
            run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0.0, 0.0, 23.0], [60.0, 50.0, 23.0]], "radius": 6.5}));
        }
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[30, 0, 10], [30, 50, 10], [0, 25, 10], [60, 25, 10]], "radius": 4.2}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[30, 0, 36], [30, 50, 36], [0, 25, 36], [60, 25, 36]], "radius": 3.1}));
        s
    };
    let mut want3 = opp(false);
    let want3_vol = volume(&mut want3, "P");
    let want3_faces = faces(&want3, "P");
    let mut s3 = opp(true);
    let h3 = 6.5 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    run(&mut s3, "face.delete", json!({"body": "P", "faces": [[h3, h3, 23.0], [60.0 - h3, 50.0 - h3, 23.0]]}));
    let got3_vol = volume(&mut s3, "P");
    assert!((got3_vol - want3_vol).abs() < 1e-6 * want3_vol, "case 3 volume {got3_vol:.6} vs {want3_vol:.6}");
    assert_eq!(faces(&s3, "P"), want3_faces, "case 3 face count");

    // 4. Boss where the later foot round (5.45) is larger than the upright round (4.56) and the
    // plate's top face is split by a plane before deleting the upright round.
    let boss_large_foot = |upright: bool| {
        let mut s = crate::session();
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-20, -20, 0], "length": 111.43, "width": 96.8, "height": 10, "operation": "new", "body_name": "P"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 0, 10], "length": 71.43, "width": 56.8, "height": 27.5, "operation": "join", "targets": ["P"]}),
        );
        if upright {
            run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[71.43, 0.0, 23.75]], "radius": 4.56}));
        }
        run(
            &mut s,
            "solid.fillet",
            json!({"body": "P", "edges": [[35.715, 0, 10], [35.715, 56.8, 10], [0, 28.4, 10], [71.43, 28.4, 10]], "radius": 5.45}),
        );
        run(
            &mut s,
            "solid.fillet",
            json!({"body": "P", "edges": [[35.715, 0, 37.5], [35.715, 56.8, 37.5], [0, 28.4, 37.5], [71.43, 28.4, 37.5]], "radius": 2.8}),
        );
        run(&mut s, "solid.split_face", json!({"faces": [[-15, 0, 10]], "plane": {"origin": [-10, 0, 0], "normal": [1, 0, 0]}}));
        s
    };
    let mut want4 = boss_large_foot(false);
    let want4_vol = volume(&mut want4, "P");
    let want4_faces = faces(&want4, "P");
    let mut s4 = boss_large_foot(true);
    run(&mut s4, "face.delete", json!({"body": "P", "faces": [[70.09440692221067, 1.335593077789343, 23.75]]}));
    let got4_vol = volume(&mut s4, "P");
    assert!((got4_vol - want4_vol).abs() < 1e-6 * want4_vol, "case 4 volume {got4_vol:.6} vs {want4_vol:.6}");
    assert_eq!(faces(&s4, "P"), want4_faces, "case 4 face count");
    assert_eq!(want4_faces, 20);
}

/// Regression from PR #40509 review: deleting one straight stretch of a tangent round chain on a
/// STEP-imported block (where corner blends and equal-radius ball corners read back as splines)
/// must still cap both neighbours flat rather than refusing the spline neighbour.
#[test]
fn step_imported_chain_round_and_ball_corner_cap_flat_when_one_stretch_is_deleted() {
    // 1. Block 61.4 x 60.77 x 27.56, upright rounds 7.92, top rounds 6.29, round-tripped via STEP.
    let path1 = std::env::temp_dir().join(format!("solidcraft-delete-face-step-chain-{}.step", std::process::id()));
    let mut s1 = crate::session();
    run(&mut s1, "solid.box", json!({"corner": [0, 0, 0], "length": 61.4, "width": 60.77, "height": 27.56, "operation": "new", "body_name": "B"}));
    run(
        &mut s1,
        "solid.fillet",
        json!({"body": "B", "edges": [[0, 0, 13.78], [61.4, 0, 13.78], [0, 60.77, 13.78], [61.4, 60.77, 13.78]], "radius": 7.92}),
    );
    run(
        &mut s1,
        "solid.fillet",
        json!({"body": "B", "edges": [[30.7, 0, 27.56], [30.7, 60.77, 27.56], [0, 30.385, 27.56], [61.4, 30.385, 27.56]], "radius": 6.29}),
    );
    run(&mut s1, "file.export_step", json!({"path": path1.to_string_lossy(), "bodies": ["B"]}));
    let mut s1 = crate::session();
    run(&mut s1, "file.insert_step", json!({"path": path1.to_string_lossy()}));
    let _ = std::fs::remove_file(&path1);
    run(&mut s1, "face.delete", json!({"body": "B", "faces": [[30.7, 1.8422983463366158, 25.717701653663383]]}));
    let vol1 = volume(&mut s1, "B");
    assert!((vol1 - 99852.711333).abs() < 1e-3, "STEP chain vol={vol1:.6}");
    assert_eq!(faces(&s1, "B"), 19, "STEP chain face count");

    // 2. Block with equal rounds (5.0) and ball corners round-tripped via STEP: deleting one
    // straight stretch caps both ball corners flat. Closed-form volume:
    //   box 40*40*30 = 48000
    //   - 4 upright corners (z in 0..25): 4 * (1 - pi/4) * 5^2 * 25
    //   - 3 remaining top straight rounds (len 30): 3 * (1 - pi/4) * 5^2 * 30
    //   - 4 ball corners (5^3 cube minus r=5 octant each): 4 * (125 - pi/6 * 125)
    //   = 46742.440664 mm³.
    let path2 = std::env::temp_dir().join(format!("solidcraft-delete-face-step-ball-{}.step", std::process::id()));
    let mut s2 = crate::session();
    run(&mut s2, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 30, "operation": "new", "body_name": "B"}));
    run(
        &mut s2,
        "solid.fillet",
        json!({
            "body": "B",
            "edges": [
                [0, 0, 15], [40, 0, 15], [0, 40, 15], [40, 40, 15],
                [20, 0, 30], [20, 40, 30], [0, 20, 30], [40, 20, 30],
            ],
            "radius": 5.0
        }),
    );
    run(&mut s2, "file.export_step", json!({"path": path2.to_string_lossy(), "bodies": ["B"]}));
    let mut s2 = crate::session();
    run(&mut s2, "file.insert_step", json!({"path": path2.to_string_lossy()}));
    let _ = std::fs::remove_file(&path2);
    let h = 5.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    run(&mut s2, "face.delete", json!({"body": "B", "faces": [[20.0, h, 30.0 - h]]}));
    let r = 5.0_f64;
    let want2 = 40.0 * 40.0 * 30.0
        - 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 25.0
        - 3.0 * (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 30.0
        - 4.0 * (r * r * r - std::f64::consts::PI / 6.0 * r * r * r);
    let vol2 = volume(&mut s2, "B");
    assert!((vol2 - want2).abs() < 1e-3, "STEP ball corner vol={vol2:.6} vs {want2:.6}");
    assert_eq!(faces(&s2, "B"), 19, "STEP ball corner face count");
}

/// Regression tests for curved-wall pockets/bosses and partial later rounds (#40026):
/// 1. Deleting an upright round in a curved-wall pocket under a closed floor round (stored as
///    `Surface::Blend` / `Torus`) keeps the exact sharp-corner result (`419,410.963 mm³` / 21 faces
///    and `412,134.265 mm³` / 15 faces).
/// 2. Deleting upright rounds under a partial later round (a triangular boss with `tangent_chain:
///    false`, a 4-sided boss/pocket with 2 of 4 edges rounded) or a curved-wall boss from STEP
///    (`207,144.295 mm³` / 19 faces) either produces the exact sharp-corner result or refuses
///    cleanly, never returning a wrong shape with extra faces.
#[test]
fn deleting_upright_rounds_under_curved_wall_or_partial_later_round_matches_or_refuses() {
    // 1a. Curved-wall pocket, 2 upright rounds (7.7), full floor round (2.18), delete 1 upright.
    {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 130, "width": 120, "height": 30, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "K"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "end": [64, 0], "through": [32.0, -4.18]}));
        run(&mut s, "sketch.line", json!({"points": [[64, 0], [64, 25.51]]}));
        run(&mut s, "sketch.line", json!({"points": [[64, 25.51], [27.4, 25.51]]}));
        run(&mut s, "sketch.line", json!({"points": [[27.4, 25.51], [27.4, 48]]}));
        run(&mut s, "sketch.line", json!({"points": [[27.4, 48], [0, 48]]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 48], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 21, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[27.4, 25.51, 20], [27.4, 48, 20]], "radius": 7.7}));
        run(
            &mut s,
            "solid.fillet",
            json!({"body": "P", "edges": [[32.0, -4.18, 10], [64.0, 12.755, 10], [45.7, 25.51, 10], [27.4, 36.755, 10], [13.7, 48.0, 10], [0.0, 24.0, 10]], "radius": 2.18}),
        );
        run(&mut s, "face.delete", json!({"body": "P", "faces": [[25.144722215136415, 45.74472221513641, 20]]}));
        let v = volume(&mut s, "P");
        assert!((v - 419_410.963).abs() < 1e-2, "1a volume mismatch: got {v:.6}, want 419410.963");
        assert_eq!(faces(&s, "P"), 21, "1a face count mismatch");
    }

    // 1b. Curved-wall pocket, 1 upright round (7.15), full floor round (1.84), delete the upright.
    {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 130, "width": 120, "height": 30, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "K"}));
        run(&mut s, "sketch.line", json!({"points": [[-2.22, 0.32], [56.75, -3.32]]}));
        run(
            &mut s,
            "sketch.arc.three_point",
            json!({"start": [56.75, -3.32], "end": [63.42, 43.02], "through": [68.3795191720217, 18.65611905745825]}),
        );
        run(&mut s, "sketch.line", json!({"points": [[63.42, 43.02], [3.95, 39.5]]}));
        run(&mut s, "sketch.line", json!({"points": [[3.95, 39.5], [-2.22, 0.32]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 21, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[3.95, 39.5, 20]], "radius": 7.15}));
        run(
            &mut s,
            "solid.fillet",
            json!({"body": "P", "edges": [[27.265, -1.5, 10], [68.3795191720217, 18.65611905745825, 10], [33.685, 41.260000000000005, 10], [0.865, 19.91, 10]], "radius": 1.84}),
        );
        run(&mut s, "face.delete", json!({"body": "P", "faces": [[5.313104689288261, 37.99770670896968, 20]]}));
        let v = volume(&mut s, "P");
        assert!((v - 412_134.265).abs() < 1e-2, "1b volume mismatch: got {v:.6}, want 412134.265");
        assert_eq!(faces(&s, "P"), 15, "1b face count mismatch");
    }

    // 2a-chained. Drawn triangular boss, 2 upright rounds (6.93), `solid.fillet` with default
    // `tangent_chain: true` on 2 top edges chains across both uprights onto all 3 top edges;
    // deleting both uprights preserves all 3 top rounds, matching the 3-edge reference
    // (`186,828.525 mm³`, 13 faces).
    {
        let mut s_ref = crate::session();
        run(
            &mut s_ref,
            "solid.box",
            json!({"corner": [-30, -30, 0], "length": 130, "width": 120, "height": 10, "operation": "new", "body_name": "P"}),
        );
        run(&mut s_ref, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "K"}));
        run(&mut s_ref, "sketch.line", json!({"points": [[0, 0], [66.32, 0.08]]}));
        run(&mut s_ref, "sketch.line", json!({"points": [[66.32, 0.08], [40.56, 46.76]]}));
        run(&mut s_ref, "sketch.line", json!({"points": [[40.56, 46.76], [0, 0]]}));
        run(&mut s_ref, "sketch.finish", json!({}));
        run(&mut s_ref, "solid.extrude", json!({"sketch": "K", "distance": 20, "operation": "join", "targets": ["P"]}));
        run(
            &mut s_ref,
            "solid.fillet",
            json!({"body": "P", "edges": [[33.16, 0.04, 30], [53.44, 23.419999999999998, 30], [20.28, 23.38, 30]], "radius": 1.99}),
        );
        let ref_vol = volume(&mut s_ref, "P");
        let ref_faces = faces(&s_ref, "P");

        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 130, "width": 120, "height": 10, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "K"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [66.32, 0.08]]}));
        run(&mut s, "sketch.line", json!({"points": [[66.32, 0.08], [40.56, 46.76]]}));
        run(&mut s, "sketch.line", json!({"points": [[40.56, 46.76], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 20, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[40.56, 46.76, 20], [0, 0, 20]], "radius": 6.93}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[33.16, 0.04, 30], [53.44, 23.419999999999998, 30]], "radius": 1.99}));
        run(
            &mut s,
            "face.delete",
            json!({"body": "P", "faces": [[40.016678301600855, 41.61089467531927, 20], [8.898095874418901, 4.067338589952911, 20]]}),
        );
        let v = volume(&mut s, "P");
        assert!((v - ref_vol).abs() < 1e-2, "2a-chained volume mismatch: got {v:.6}, want {ref_vol:.6}");
        assert_eq!(faces(&s, "P"), ref_faces, "2a-chained face count mismatch");
    }

    // 2a-partial. Same triangular boss with `tangent_chain: false` so only 2 of 3 top edges are
    // rounded: deleting both uprights must match `186,878.857 mm³` / 12 faces or refuse cleanly.
    {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 130, "width": 120, "height": 10, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "K"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [66.32, 0.08]]}));
        run(&mut s, "sketch.line", json!({"points": [[66.32, 0.08], [40.56, 46.76]]}));
        run(&mut s, "sketch.line", json!({"points": [[40.56, 46.76], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 20, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[40.56, 46.76, 20], [0, 0, 20]], "radius": 6.93}));
        run(
            &mut s,
            "solid.fillet",
            json!({"body": "P", "edges": [[33.16, 0.04, 30], [53.44, 23.419999999999998, 30]], "radius": 1.99, "tangent_chain": false}),
        );
        if s.execute(
            "face.delete",
            &json!({"body": "P", "faces": [[40.016678301600855, 41.61089467531927, 20], [8.898095874418901, 4.067338589952911, 20]]}),
        )
        .is_ok()
        {
            let v = volume(&mut s, "P");
            assert!((v - 186_878.857).abs() < 1e-2, "2a-partial volume mismatch: got {v:.6}, want 186878.857");
            assert_eq!(faces(&s, "P"), 12, "2a-partial face count mismatch");
        }
    }

    // 2b. Curved-wall boss from STEP, 3 upright rounds (5.13), full top round (0.84), delete all 3
    // uprights: must match `207,144.295 mm³` / 19 faces or refuse cleanly (never 20 faces).
    {
        let path = std::env::temp_dir().join(format!("solidcraft-delete-face-step-curved-{}.step", std::process::id()));
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 130, "width": 120, "height": 10, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "K"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "end": [64, 0], "through": [32.0, -7.12]}));
        run(&mut s, "sketch.line", json!({"points": [[64, 0], [64, 24.16]]}));
        run(&mut s, "sketch.line", json!({"points": [[64, 24.16], [29.61, 24.16]]}));
        run(&mut s, "sketch.line", json!({"points": [[29.61, 24.16], [29.61, 48]]}));
        run(&mut s, "sketch.line", json!({"points": [[29.61, 48], [0, 48]]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 48], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 20, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[29.61, 24.16, 20], [64, 24.16, 20], [0, 48, 20]], "radius": 5.13}));
        run(
            &mut s,
            "solid.fillet",
            json!({"body": "P", "edges": [[32.0, -7.12, 30], [64.0, 12.08, 30], [46.805, 24.16, 30], [29.61, 36.08, 30], [14.805, 48.0, 30], [0.0, 24.0, 30]], "radius": 0.84}),
        );
        run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "bodies": ["P"]}));
        let mut s = crate::session();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let _ = std::fs::remove_file(&path);
        if s.execute(
            "face.delete",
            &json!({"body": "P", "faces": [[1.5025422125130117, 46.49745778748699, 20], [31.112542212513013, 25.66254221251301, 20], [62.49745778748699, 22.65745778748699, 20]]}),
        )
        .is_ok()
        {
            let v = volume(&mut s, "P");
            assert!((v - 207_144.295).abs() < 1e-2, "2b STEP volume mismatch: got {v:.6}, want 207144.295");
            assert_eq!(faces(&s, "P"), 19, "2b STEP face count mismatch");
        }
    }

    // 2c. Genuine partial later round on a 4-sided boss (2 of 4 top edges rounded, 1 upright
    // deleted) and a 4-sided pocket (2 of 4 floor edges rounded, 1 upright deleted): exact match
    // against the same part drawn without the upright round.
    for (op, height, z_round) in [("join", 10.0, 30.0), ("cut", 30.0, 10.0)] {
        let mut s_ref = crate::session();
        run(
            &mut s_ref,
            "solid.box",
            json!({"corner": [-20, -20, 0], "length": 100, "width": 100, "height": height, "operation": "new", "body_name": "P"}),
        );
        run(&mut s_ref, "solid.box", json!({"corner": [0, 0, 10], "length": 60, "width": 50, "height": 25, "operation": op, "body_name": "P"}));
        run(&mut s_ref, "solid.fillet", json!({"body": "P", "edges": [[30, 0, z_round], [0, 25, z_round]], "radius": 2.0}));
        let ref_vol = volume(&mut s_ref, "P");
        let ref_faces = faces(&s_ref, "P");

        let mut s = crate::session();
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-20, -20, 0], "length": 100, "width": 100, "height": height, "operation": "new", "body_name": "P"}),
        );
        run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 60, "width": 50, "height": 25, "operation": op, "body_name": "P"}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0, 0, 20]], "radius": 6.0}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[30, 0, z_round], [0, 25, z_round]], "radius": 2.0}));
        run(&mut s, "face.delete", json!({"body": "P", "faces": [[1.7573593128807148, 1.7573593128807148, 20]]}));
        let v = volume(&mut s, "P");
        assert!((v - ref_vol).abs() < 1e-2, "2c ({op}) volume mismatch: got {v:.6}, want {ref_vol:.6}");
        assert_eq!(faces(&s, "P"), ref_faces, "2c ({op}) face count mismatch");
    }

    // 3. Triangular boss with a foot round (1.32) and a top round (6.08) larger than the two
    // deleted upright rounds (5.05): deleting the upright rounds must either match the part drawn
    // without them (16 faces, 185,678.446 mm³) or refuse cleanly — never return the 22-face body
    // with the old corner left in place.
    let mut s_large_top = crate::session();
    run(
        &mut s_large_top,
        "solid.box",
        json!({"corner": [-30, -30, 0], "length": 130, "width": 120, "height": 10, "operation": "new", "body_name": "P"}),
    );
    run(&mut s_large_top, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "K"}));
    run(&mut s_large_top, "sketch.line", json!({"points": [[0, 0], [67.95, 2.26]]}));
    run(&mut s_large_top, "sketch.line", json!({"points": [[67.95, 2.26], [31.38, 46.57]]}));
    run(&mut s_large_top, "sketch.line", json!({"points": [[31.38, 46.57], [0, 0]]}));
    run(&mut s_large_top, "sketch.finish", json!({}));
    run(&mut s_large_top, "solid.extrude", json!({"sketch": "K", "distance": 20, "operation": "join", "targets": ["P"]}));
    run(&mut s_large_top, "solid.fillet", json!({"body": "P", "edges": [[0, 0, 20], [31.38, 46.57, 20]], "radius": 5.05}));
    run(
        &mut s_large_top,
        "solid.fillet",
        json!({"body": "P", "edges": [[33.975, 1.13, 30], [49.665, 24.415, 30], [15.69, 23.285, 30]], "radius": 6.08}),
    );
    run(
        &mut s_large_top,
        "solid.fillet",
        json!({"body": "P", "edges": [[33.975, 1.13, 10], [49.665, 24.415, 10], [15.69, 23.285, 10]], "radius": 1.32}),
    );
    assert_eq!(faces(&s_large_top, "P"), 22, "before delete: 22 faces");
    if s_large_top
        .execute(
            "face.delete",
            &json!({"body": "P", "faces": [[5.29353371913734, 2.930142054404866, 20], [31.544414469851983, 43.18441041837119, 20]]}),
        )
        .is_ok()
    {
        let v = volume(&mut s_large_top, "P");
        let f = faces(&s_large_top, "P");
        assert_eq!(f, 16, "large-top delete face count mismatch: got {f}, want 16 (vol={v:.6})");
        assert!((v - 185_678.446).abs() < 1e-2, "large-top delete volume mismatch: got {v:.6}, want 185678.446");
    }
}

/// #38595: `delete-face-bar-without-turning-refused-0.72.0.sc`, saved by the SolidCraft 0.72.0
/// release, is the bar above, swept turning with its path when its root round was taken off. The
/// sweep was then set to keep its section parallel, and 0.72.0 refused to take the round off and
/// saved the part with it. Opened now, it is shown with the sharp corner, the note naming the step
/// that builds now, and Undo shows it as saved.
#[test]
fn the_root_round_0_72_0_refused_on_a_bar_swept_without_turning_comes_off_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-bar-without-turning-refused-0.72.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let (reach, sharp) = (122.01121033499219, 171.0);
    let rounded = (sharp + 25.0 * (1.0 - std::f64::consts::FRAC_PI_4)) * reach;
    let is = |s: &mut Session, want: f64, when: &str| {
        let v = volume(s, "Part");
        assert!((v - want).abs() < 1e-6 * want, "{when}: {v}, want {want}");
    };
    is(&mut opened, rounded, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Part");
    is(&mut opened, rounded, "kept as saved");
    run(&mut opened, "edit.redo", json!({}));
    is(&mut opened, sharp * reach, "rebuilt");
}

/// #25617: the round at the foot of a round boss, opened by cutting both sides of the plate off
/// after it was made. Its two halves mirror each other in x = 0, but the one at x > 0 crosses the
/// seam of the round's surface (39 degrees round the boss from +X), so the body holds it as two
/// faces, and picking it was refused.
///
/// Either half comes off with one pick, and the note says where a face not picked went too. The
/// sharp part is a plate 60 x 24 x 10 and the strip |y| < 12 of the boss's disc over 20, and with
/// one half left on it has half of what the rounds add.
#[test]
fn each_half_of_a_boss_round_opened_by_a_cut_comes_off_with_one_pick() {
    let part = || {
        let mut s = crate::session();
        let block = |x: f64, y: f64, z: f64, size: [f64; 3]| json!({"corner": [x, y, z], "length": size[0], "width": size[1], "height": size[2]});
        let mut plate = block(-30.0, -30.0, -10.0, [60.0, 60.0, 10.0]);
        plate["body_name"] = json!("P");
        run(&mut s, "solid.box", plate);
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "height": 20, "radius": 15, "operation": "join"}));
        run(&mut s, "solid.fillet", json!({"edges": [[-15, 0, 0]], "radius": 4}));
        for y in [12.0, -52.0] {
            let mut side = block(-40.0, y, -20.0, [80.0, 40.0, 60.0]);
            side["operation"] = json!("cut");
            run(&mut s, "solid.box", side);
        }
        s
    };
    let strip = 2.0 * (12.0 * 9.0 + 225.0 * cad_geom::det::asin(12.0 / 15.0));
    let sharp = 60.0 * 24.0 * 10.0 + strip * 20.0;
    let low = 4.0 - 4.0 * std::f64::consts::FRAC_1_SQRT_2;
    // the middle of the round's section, `turn` degrees round the boss from +X
    let on_round = |turn: f64| {
        let (sin, cos) = cad_geom::det::sin_cos(turn.to_radians());
        [(15.0 + low) * cos, (15.0 + low) * sin, low]
    };
    let rest = "Delete Face: also removed 1 face (the rest of the same curved face)";
    let picks: [(&[f64], f64, bool); 5] =
        [(&[180.0], 0.5, false), (&[10.0], 0.5, true), (&[44.0], 0.5, true), (&[10.0, 44.0], 0.5, false), (&[180.0, 10.0], 0.0, true)];
    for (turns, left, grew) in picks {
        let mut s = part();
        let added = volume(&mut s, "P") - sharp;
        assert!(added > 100.0, "the rounds are there: {added}");
        let faces: Vec<[f64; 3]> = turns.iter().map(|&t| on_round(t)).collect();
        let done = run(&mut s, "face.delete", json!({"faces": faces, "body": "P"}));
        let (v, want) = (volume(&mut s, "P"), sharp + left * added);
        assert!((v - want).abs() < 1e-5, "{turns:?}: {v}, want {want}");
        let id = done["feature"].as_u64().unwrap();
        let said = s.model.result(id).and_then(|r| r.state.grown_faces(id).map(|grown| grown.notice()));
        assert_eq!(said.as_deref(), grew.then_some(rest), "{turns:?}");
        let measured = run(&mut s, "inspect.measure", json!({"bodies": ["P"]}));
        assert_eq!(measured["bodies"][0]["closed"], json!(true), "{turns:?}: {measured}");
    }
}
