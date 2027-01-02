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

/// The bar above with other sizes, its path bending each way by 1 and 3 degrees, in the plane of
/// either leg: up and down (XZ, whose second sketch coordinate is -z) and sideways (XY). The bend
/// away from the round was refused: the leg's straight rows run against the path's arc there. The
/// section only moves along the path, so the volume is its area times the path's reach in x,
/// 48 + 33 sin a + 54 cos a. The sharp L is 26 x 4 + 28 x 4 = 216, and the round of 6 adds
/// 6^2 (1 - pi/4).
#[test]
fn a_root_round_on_a_bar_bent_either_way_comes_off() {
    for (plane, degrees) in [("XZ", -3.0_f64), ("XZ", -1.0), ("XZ", 1.0), ("XZ", 3.0), ("XY", -3.0), ("XY", 3.0)] {
        let mut s = crate::session();
        let (angle, side) = (degrees.abs().to_radians(), degrees.signum());
        let on_arc = |a: f64| [48.0 + 33.0 * a.det_sin(), side * 33.0 * (1.0 - a.det_cos())];
        let (bend, end) = (on_arc(angle / 2.0), on_arc(angle));
        let finish = [end[0] + 54.0 * angle.det_cos(), end[1] + side * 54.0 * angle.det_sin()];
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Sec"}));
        run(&mut s, "sketch.line", json!({"points": [[4, 10], [4, 32], [0, 32], [0, 0], [26, 0], [26, 4], [10, 4]]}));
        let middle = 10.0 - 6.0 * std::f64::consts::FRAC_1_SQRT_2;
        run(&mut s, "sketch.arc.three_point", json!({"start": [10, 4], "through": [middle, middle], "end": [4, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "Path"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [48, 0]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [48, 0], "through": bend, "end": end}));
        run(&mut s, "sketch.line", json!({"points": [end, finish]}));
        run(&mut s, "sketch.finish", json!({}));
        let path = json!({"sketch": "Sec", "path_sketch": "Path", "path": ["l1", "a1", "l2"], "body_name": "Part", "orientation": "parallel"});
        run(&mut s, "solid.sweep", path);
        let (reach, sharp) = (finish[0], 216.0);
        let rounded = (sharp + 36.0 * (1.0 - std::f64::consts::FRAC_PI_4)) * reach;
        let before = volume(&mut s, "Part");
        assert!((before - rounded).abs() < 1e-6 * rounded, "{plane} {degrees}: {before}, want {rounded}");
        // Halfway round the round, moved with the path: on each line and in the bend.
        let at = |[x, off]: [f64; 2]| if plane == "XZ" { [x, middle, middle - off] } else { [x, middle + off, middle] };
        let picks = [at([24.0, 0.0]), at(bend), at([(end[0] + finish[0]) / 2.0, (end[1] + finish[1]) / 2.0])];
        run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
        let (v, want) = (volume(&mut s, "Part"), sharp * reach);
        assert!((v - want).abs() < 1e-6 * want, "{plane} {degrees}: {v}, want {want}");
    }
}

/// The same section on a path that bends 3 degrees down and 3 degrees back, so that one removal
/// meets a bend away from the round and a bend towards it. The path ends as it starts, along x: it
/// reaches 48 + 33 sin 3 + 20 cos 3 + 33 sin 3 + 30, and the volume is the section's area times that.
#[test]
fn a_root_round_on_a_bar_bent_away_and_back_comes_off() {
    let mut s = crate::session();
    let angle = 3.0_f64.to_radians();
    let (sin, cos) = (angle.det_sin(), angle.det_cos());
    let (half_sin, half_cos) = ((angle / 2.0).det_sin(), (angle / 2.0).det_cos());
    let bend = [48.0 + 33.0 * half_sin, 33.0 * (1.0 - half_cos)];
    let low = [48.0 + 33.0 * sin, 33.0 * (1.0 - cos)];
    let next = [low[0] + 20.0 * cos, low[1] + 20.0 * sin];
    // The second arc starts at 3 degrees and ends at none: halfway it has turned to 1.5 degrees.
    let back = [next[0] + 33.0 * (sin - half_sin), next[1] + 33.0 * (half_cos - cos)];
    let level = [next[0] + 33.0 * sin, next[1] + 33.0 * (1.0 - cos)];
    let finish = [level[0] + 30.0, level[1]];
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Sec"}));
    run(&mut s, "sketch.line", json!({"points": [[4, 10], [4, 32], [0, 32], [0, 0], [26, 0], [26, 4], [10, 4]]}));
    let middle = 10.0 - 6.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.arc.three_point", json!({"start": [10, 4], "through": [middle, middle], "end": [4, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [48, 0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [48, 0], "through": bend, "end": low}));
    run(&mut s, "sketch.line", json!({"points": [low, next]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": next, "through": back, "end": level}));
    run(&mut s, "sketch.line", json!({"points": [level, finish]}));
    run(&mut s, "sketch.finish", json!({}));
    let path =
        json!({"sketch": "Sec", "path_sketch": "Path", "path": ["l1", "a1", "l2", "a2", "l3"], "body_name": "Part", "orientation": "parallel"});
    run(&mut s, "solid.sweep", path);
    let (reach, sharp) = (finish[0], 216.0);
    let rounded = (sharp + 36.0 * (1.0 - std::f64::consts::FRAC_PI_4)) * reach;
    let before = volume(&mut s, "Part");
    assert!((before - rounded).abs() < 1e-6 * rounded, "{before}, want {rounded}");
    // Halfway round the round on each of the five pieces: XZ's second coordinate is -z.
    let at = |[x, down]: [f64; 2]| [x, middle, middle - down];
    let between = |a: [f64; 2], b: [f64; 2]| at([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
    let picks = [at([24.0, 0.0]), at(bend), between(low, next), at(back), between(level, finish)];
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

/// The part of #40019 sharp, a block 73 x 55 x 40 with a pocket 53 x 35 x 30, and the round of
/// 2.22 along its floor mitred in all four corners: it fills
/// `2 (53 + 35) (1 - pi/4) r^2 - 4 (5/3 - pi/2) r^3`, as in the test above.
fn opposite_corners_off() -> f64 {
    let (pi, r) = (std::f64::consts::PI, 2.22);
    73.0 * 55.0 * 40.0 - 53.0 * 35.0 * 30.0 + 176.0 * (1.0 - pi / 4.0) * r * r - 4.0 * (5.0 / 3.0 - pi / 2.0) * r * r * r
}

/// #40019: two opposite corners of a pocket rounded, then its floor. The floor's round is two
/// rounds then, each from one sharp corner through a rounded one to the other sharp corner. Both
/// stay when the two corners come off, mitred in all four. One was cut off flat short of its corner.
#[test]
fn two_opposite_corner_rounds_come_off_and_the_floor_round_runs_into_both() {
    for corners in [[[53, 0, 25], [0, 35, 25]], [[0, 0, 25], [53, 35, 25]]] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 73, "width": 55, "height": 40, "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 53, "width": 35, "height": 30, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": corners, "radius": 6.49}));
        let floor = [[26.5, 0.0, 10.0], [26.5, 35.0, 10.0], [0.0, 17.5, 10.0], [53.0, 17.5, 10.0]];
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": floor, "radius": 2.22}));
        // Halfway round each: 6.49 (1 - 1/sqrt 2) off both walls.
        let h = 6.49 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let picks = corners.map(|[x, y, _]| [if x == 0 { h } else { 53.0 - h }, if y == 0 { h } else { 35.0 - h }, 25.0]);
        run(&mut s, "face.delete", json!({"body": "P", "faces": picks}));
        let (v, want) = (volume(&mut s, "P"), opposite_corners_off());
        assert!((v - want).abs() < 1e-7 * want, "{corners:?}: {v}, want {want}");
        // the block's 6 faces, the pocket's 5 and the 4 rounds of its floor
        assert_eq!(faces(&s, "P"), 15, "{corners:?}");
    }
}

/// The same on a boss 60 x 40 x 30 on a plate 90 x 70 x 10, two opposite corners rounded with 6 and its
/// foot with 2: refused until both rounds of the foot came off together. The foot's round of `r`, mitred
/// round the four sharp corners, adds `200 (1 - pi/4) r^2 + 4 (5/3 - pi/2) r^3`.
#[test]
fn two_opposite_corner_rounds_of_a_boss_come_off_and_the_round_of_its_foot_runs_into_both() {
    let pi = std::f64::consts::PI;
    let want = 135_000.0 + 200.0 * (1.0 - pi / 4.0) * 4.0 + 4.0 * (5.0 / 3.0 - pi / 2.0) * 8.0;
    for corners in [[[0, 0], [60, 40]], [[60, 0], [0, 40]]] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-15, -15, 0], "length": 90, "width": 70, "height": 10, "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 60, "width": 40, "height": 30, "operation": "join", "targets": ["P"]}));
        let upright = corners.map(|[x, y]| [x, y, 25]);
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": upright, "radius": 6}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[30, 0, 10], [60, 20, 10], [30, 40, 10], [0, 20, 10]], "radius": 2}));
        // 6 (1 - 1/sqrt 2) off both walls
        let h = 6.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let picks = corners.map(|[x, y]| [if x == 0 { h } else { 60.0 - h }, if y == 0 { h } else { 40.0 - h }, 25.0]);
        run(&mut s, "face.delete", json!({"body": "P", "faces": picks}));
        let v = volume(&mut s, "P");
        assert!((v - want).abs() < 1e-7 * want, "{corners:?}: {v}, want {want}");
        // the plate's 6 faces, the boss's 5 and the 4 rounds of its foot
        assert_eq!(faces(&s, "P"), 15, "{corners:?}");
    }
}

/// A pocket 60 x 40 in a block 90 x 70 x 40, 30 deep, `corners` rounded with 6, then its floor and
/// its upper edge; and a point halfway round each corner.
fn rounded_floor_and_upper_edge(corners: &[[i32; 2]], floor: f64, upper: f64) -> (Session, Vec<[f64; 3]>) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-15, -15, 0], "length": 90, "width": 70, "height": 40, "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 60, "width": 40, "height": 30, "operation": "cut", "targets": ["P"]}));
    let upright: Vec<[i32; 3]> = corners.iter().map(|&[x, y]| [x, y, 25]).collect();
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": upright, "radius": 6}));
    for (z, radius) in [(10, floor), (40, upper)] {
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[30, 0, z], [60, 20, z], [30, 40, z], [0, 20, z]], "radius": radius}));
    }
    // 6 (1 - 1/sqrt 2) off both walls
    let h = 6.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let picks = corners.iter().map(|&[x, y]| [if x == 0 { h } else { 60.0 - h }, if y == 0 { h } else { 40.0 - h }, 25.0]).collect();
    (s, picks)
}

/// All four corners of a pocket come off where its floor and its upper edge are rounded, by two
/// radii or by one: both rounds go back on, mitred. A round of `r` along the floor fills
/// `200 (1 - pi/4) r^2 - 4 (5/3 - pi/2) r^3`, and one along the upper edge takes off
/// `200 (1 - pi/4) r^2 + 4 (5/3 - pi/2) r^3`.
#[test]
fn four_corner_rounds_come_off_between_a_rounded_floor_and_a_rounded_upper_edge() {
    let (flat, turn) = (200.0 * (1.0 - std::f64::consts::FRAC_PI_4), 4.0 * (5.0 / 3.0 - std::f64::consts::FRAC_PI_2));
    for (floor, upper) in [(2.0_f64, 1.5_f64), (2.0, 2.0)] {
        let (mut s, picks) = rounded_floor_and_upper_edge(&[[0, 0], [60, 0], [60, 40], [0, 40]], floor, upper);
        run(&mut s, "face.delete", json!({"body": "P", "faces": picks}));
        let want = 180_000.0 + flat * (floor * floor - upper * upper) - turn * (floor * floor * floor + upper * upper * upper);
        let v = volume(&mut s, "P");
        assert!((v - want).abs() < 1e-7 * want, "{floor} {upper}: {v}, want {want}");
        // the block's 6 faces, the pocket's 5 and the 8 rounds
        assert_eq!(faces(&s, "P"), 19, "{floor} {upper}");
    }
}

/// With two opposite corners rounded in such a pocket, floor and upper edge have two rounds each, all
/// ending in the picked corners. They don't come off together yet, so the pick is refused and the part
/// stays: with only some of them off, the others were cut off flat at the corners, 4.092 mm³ short.
#[test]
fn two_opposite_corner_rounds_between_a_rounded_floor_and_a_rounded_upper_edge_are_not_cut_short() {
    for (corners, floor, upper) in [([[0, 0], [60, 40]], 2.0, 1.5), ([[60, 0], [0, 40]], 2.0, 1.5), ([[0, 0], [60, 40]], 2.0, 2.0)] {
        let (mut s, picks) = rounded_floor_and_upper_edge(&corners, floor, upper);
        let before = volume(&mut s, "P");
        let refused = s.execute("face.delete", &json!({"body": "P", "faces": picks})).unwrap_err().to_string();
        assert!(refused.contains("the corner of a round made after it"), "{corners:?} {floor} {upper}: {refused}");
        assert!((volume(&mut s, "P") - before).abs() < 1e-9 * before, "{corners:?} {floor} {upper}");
    }
}

/// An L-shaped pocket with two outer corners and the inner one rounded with 8, then its upper edge with 2
/// and its floor with 2.5. The three corners don't come off together yet, so the pick is refused and the
/// part stays: the floor's round came back in pieces, 19.6 mm³ off, in a body that checked valid.
#[test]
fn an_l_shaped_pockets_corner_rounds_between_two_later_rounds_are_not_built_wrong() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-15, -15, -10], "length": 90, "width": 80, "height": 22, "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 22], [32, 22], [32, 50], [0, 50]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 12, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[60, 0, 6], [32, 22, 6], [0, 50, 6]], "radius": 8}));
    for (z, radius) in [(12, 2.0), (0, 2.5)] {
        let edges = [[30, 0, z], [60, 11, z], [46, 22, z], [32, 36, z], [16, 50, z], [0, 25, z]];
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": edges, "radius": radius}));
    }
    let before = volume(&mut s, "P");
    // 8 (1 - 1/sqrt 2) off both walls
    let h = 8.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let picks = [[60.0 - h, h, 6.0], [32.0 + h, 22.0 + h, 6.0], [h, 50.0 - h, 6.0]];
    let refused = s.execute("face.delete", &json!({"body": "P", "faces": picks})).unwrap_err().to_string();
    assert!(refused.contains("the corner of a round made after it"), "{refused}");
    assert!((volume(&mut s, "P") - before).abs() < 1e-9 * before);
}

/// The same with other sizes and a fourth corner picked, which leaves only two sharp ones. The floor's
/// round was left on along the inner corner, and closed off there 7.794 short of it: 16.718 mm³
/// missing in a body that checked valid.
#[test]
fn an_l_shaped_pockets_floor_round_is_not_closed_off_short_of_its_inner_corner() {
    let (w, h, a, b, r) = (60.181, 43.75, 23.049, 21.919, 7.794);
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-15, -15, -10], "length": 90.181, "width": 73.75, "height": 24.395, "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [w, 0], [w, b], [a, b], [a, h], [0, h]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 14.395, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0, 0, 7], [w, 0, 7], [a, b, 7], [0, h, 7]], "radius": r}));
    for (z, radius) in [(14.395, 2.314), (0.0, 2.667)] {
        let edges = [[w / 2.0, 0.0, z], [w, b / 2.0, z], [41.615, b, z], [a, 32.8345, z], [a / 2.0, h, z], [0.0, h / 2.0, z]];
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": edges, "radius": radius}));
    }
    let before = volume(&mut s, "P");
    // r (1 - 1/sqrt 2) off both walls
    let d = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let picks = [[d, d, 7.0], [w - d, d, 7.0], [a + d, b + d, 7.0], [d, h - d, 7.0]];
    let refused = s.execute("face.delete", &json!({"body": "P", "faces": picks})).unwrap_err().to_string();
    assert!(refused.contains("the corner of a round made after it"), "{refused}");
    assert!((volume(&mut s, "P") - before).abs() < 1e-9 * before);
}

/// One corner of an L-shaped pocket, rounded with 8, off again under two later rounds of 2: refused.
/// The floor's round and the upper edge's were cut off beside the corner, 31 mm³ off by the
/// 131801.864 mm³ of the pocket made without the corner's round, and valid.
#[test]
fn one_corner_round_of_an_l_shaped_pocket_does_not_cut_two_later_rounds_off() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-15, -15, -10], "length": 90, "width": 80, "height": 22, "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 22], [32, 22], [32, 50], [0, 50]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 12, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0, 0, 6]], "radius": 8}));
    for z in [12, 0] {
        let edges = [[30, 0, z], [60, 11, z], [46, 22, z], [32, 36, z], [16, 50, z], [0, 25, z]];
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": edges, "radius": 2}));
    }
    let before = volume(&mut s, "P");
    let h = 8.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let refused = s.execute("face.delete", &json!({"body": "P", "faces": [[h, h, 6.0]]})).unwrap_err().to_string();
    assert!(refused.contains("the corner of a round made after it"), "{refused}");
    assert!((volume(&mut s, "P") - before).abs() < 1e-9 * before);
}

/// #40019: that part saved by the released 0.71.0, 2.721 mm³ short in one corner. Opened now, the
/// rebuild says that it came out differently and keeps it as saved, and Undo shows it whole.
#[test]
fn a_floor_round_0_71_0_left_short_of_a_corner_is_whole_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-opposite-corners-short-floor-round-0.71.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let is = |s: &mut Session, want: f64, when: &str| {
        let v = volume(s, "P");
        assert!((v - want).abs() < 1e-7 * want, "{when}: {v}, want {want}");
    };
    let saved = 105_129.228_602_154;
    is(&mut opened, saved, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    is(&mut opened, saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    is(&mut opened, opposite_corners_off(), "rebuilt");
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

/// The volume rounds of radius 3 along concave edges of length `length` (to the sharp corners) add:
/// `(1 - pi/4) r^2` along each edge, less what `mitres` right-angled corners share, twice the
/// first moment `(5/6 - pi/4) r^3` of the section about its wall.
fn rounds_of_3(length: f64, mitres: f64) -> f64 {
    let quarter = std::f64::consts::FRAC_PI_4;
    (1.0 - quarter) * 9.0 * length - mitres * 2.0 * (5.0 / 6.0 - quarter) * 27.0
}

/// #38573: a block 120 x 74 x 22 with two pockets 40 x 54, one 20 deep and one 19, their floors
/// 1 mm apart, each with a round of 3 along its floor. Both rounds go in one step, as they do one
/// after the other: 120 x 74 x 22 - 40 x 54 x (20 + 19) = 111120. A foot of the deeper pocket's
/// corner was taken up to the other pocket's floor, the nearer plane on the same walls.
#[test]
fn the_floor_rounds_of_two_pockets_of_different_depth_come_off_together() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 120, "width": 74, "height": 22, "corner": [-60, -37, -2], "body_name": "Part"}));
    for (x, z) in [(-50.0, 0.0), (10.0, 1.0)] {
        run(&mut s, "solid.box", json!({"length": 40, "width": 54, "height": 21, "corner": [x, -27, z], "operation": "cut", "targets": ["Part"]}));
        let edges = [[x + 20.0, -27.0, z], [x + 20.0, 27.0, z], [x, 0.0, z], [x + 40.0, 0.0, z]];
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 3, "body": "Part"}));
    }
    let sharp = 120.0 * 74.0 * 22.0 - 40.0 * 54.0 * 39.0;
    let before = volume(&mut s, "Part");
    assert!((before - sharp - 2.0 * rounds_of_3(188.0, 4.0)).abs() < 1e-6 * sharp, "{before}");
    // Halfway round each: 3 (1 - 1/sqrt 2) off the wall and off the floor.
    let h = 3.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let picks: Vec<[f64; 3]> = [(-50.0, 0.0), (10.0, 1.0)]
        .into_iter()
        .flat_map(|(x, z)| [[x + 20.0, h - 27.0, z + h], [x + 20.0, 27.0 - h, z + h], [x + h, 0.0, z + h], [x + 40.0 - h, 0.0, z + h]])
        .collect();
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let v = volume(&mut s, "Part");
    assert!((v - sharp).abs() < 1e-6 * sharp, "{v}, want {sharp}");
}

/// A plate 140 x 120 x 3 with four walls 2 thick and 20 high that meet at a crossing, one of them
/// leaning 6 in 40 off square, and a round of 3 along each of the eight feet (#38574).
fn crossing_with_a_slanted_wall() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 140, "width": 120, "height": 3, "corner": [-70, -60, -3], "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 2, "height": 20, "corner": [-50, -1, 0], "operation": "join", "targets": ["Part"]}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 40, "height": 20, "corner": [-1, -40, 0], "operation": "join", "targets": ["Part"]}));
    // From the origin to (6, 40), 1 to either side: (40, -6) / sqrt(6^2 + 40^2).
    let long = 1636f64.sqrt();
    let (nx, ny) = (40.0 / long, -6.0 / long);
    let outline = [[-nx, -ny], [6.0 - nx, 40.0 - ny], [6.0 + nx, 40.0 + ny], [nx, ny]];
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 0, "name": "Slant Sketch"}));
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "join", "name": "Slant"}));
    let edges = [
        [25.0, 1.0, 0.0],
        [-25.0, 1.0, 0.0],
        [3.0 + nx, 20.0 + ny, 0.0],
        [3.0 - nx, 20.0 - ny, 0.0],
        [25.0, -1.0, 0.0],
        [-25.0, -1.0, 0.0],
        [1.0, -20.0, 0.0],
        [-1.0, -20.0, 0.0],
    ];
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 3, "body": "Part"}));
    s
}

/// The crossing without its rounds: the plate 140 x 120 x 3, the long wall 100 x 2 x 20, the
/// square one 2 x 39 x 20 below it, and the slanted one, sqrt(1636) long and 2 wide, less its part
/// inside the long wall: its middle line reaches y = 1 after sqrt(1636) / 40.
fn sharp_crossing() -> f64 {
    let long = 1636f64.sqrt();
    50400.0 + 4000.0 + 1560.0 + 20.0 * 2.0 * (long - long / 40.0)
}

/// #38574: all eight rounds in one step leave the crossing as it is without them. The feet of the
/// rounds beside the slanted wall were taken to a corner of the walls across it, 2 mm away.
#[test]
fn the_floor_rounds_of_a_crossing_with_a_slanted_wall_come_off_together() {
    let mut s = crossing_with_a_slanted_wall();
    let picks = [
        [4.080806257598544, 4.184341296790646, 0.057600100410701405],
        [4.750285113872351, 3.417369094970643, 0.05712024905796165],
        [-3.667223590017315, 3.4726678610863706, 0.04671017079786477],
        [-2.891681184275883, 4.140306970104842, 0.04649690253515182],
        [-3.0938086839334744, -2.4028685805174455, 0.46047814955223565],
        [-2.4043715607464295, -3.0893225606201256, 0.45953353026551147],
        [3.0938086839334815, -2.4028685805174455, 0.46047814955223565],
        [2.4043715607464295, -3.0893225606201256, 0.4595335302655119],
    ];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let (v, sharp) = (volume(&mut s, "Part"), sharp_crossing());
    assert!((v - sharp).abs() < 1e-7 * sharp, "{v}, want {sharp}");
}

/// #38574: the slanted wall's round on one side and the long wall's on its other side, in one
/// step, leave the six other rounds, the two beside the gaps run on to the walls. It came out
/// 0.107 too small. Below the long wall two pairs of rounds, 49 and 39 long, meet in a mitre each.
/// Above it each of the two left ends on the other wall, leaning by t = 6/40: a round 3 out from
/// its own wall ends t times that distance sooner (the long wall's, 50 - x0 at the wall) or later
/// (the slanted wall's, its length less s0), the first moment of the section.
#[test]
fn two_rounds_beside_a_slanted_wall_come_off_with_the_right_volume() {
    let mut s = crossing_with_a_slanted_wall();
    let picks = [[4.080806257598544, 4.184341296790646, 0.057600100410701405], [-3.667223590017315, 3.4726678610863706, 0.04671017079786477]];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let (long, t) = (1636f64.sqrt(), 6.0 / 40.0);
    // The slanted wall's right side at y = 1, and its left side there, along the wall.
    let (x0, s0) = (long / 40.0 + t, long / 40.0 - t);
    let moment = (5.0 / 6.0 - std::f64::consts::FRAC_PI_4) * 27.0;
    let above = rounds_of_3(50.0 - x0, 0.0) - t * moment + rounds_of_3(long - s0, 0.0) + t * moment;
    let want = sharp_crossing() + 2.0 * rounds_of_3(88.0, 1.0) + above;
    let v = volume(&mut s, "Part");
    assert!((v - want).abs() < 1e-7 * want, "{v}, want {want}");
}

/// #38574: `delete-face-two-rounds-short-0.70.0.sc`, saved by the SolidCraft 0.70.0 release, is the
/// part above with the same two rounds taken off, 0.107 too small. Opened now, it shows as saved until
/// the rebuild ends, which says that the part came out differently. That shape cannot be kept beside
/// the design, which is said too, so the part then has the volume worked out above.
#[test]
fn two_rounds_0_70_0_took_off_too_small_say_so_and_are_right_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-two-rounds-short-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let (saved, want) = (58_042.883_418_794, 58_042.990_429_515);
    let is = |s: &mut Session, want: f64, when: &str| {
        let v = volume(s, "Part");
        assert!((v - want).abs() < 1e-7 * want, "{when}: {v}, want {want}");
    };
    is(&mut opened, saved, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently") && said.contains("its saved shape could not be kept"), "{said}");
    is(&mut opened, want, "rebuilt");
}

/// Two V notches across a block 40 x 20 x 20, one in its top and one in its side at x = 40, go in
/// one step: 16000. On the end faces they share, the tip of each notch has nowhere to go but the
/// line across it; it was taken to the block's corner between the two notched faces.
#[test]
fn two_notches_in_different_faces_come_off_together() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Part"}));
    // On XZ a sketch's second coordinate runs down: (x, -z).
    for (name, outline) in
        [("Top", [[7, -21], [7, -20], [10, -17], [13, -20], [13, -21]]), ("Side", [[41, -7], [40, -7], [37, -10], [40, -13], [41, -13]])]
    {
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -1, "name": name}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "distance": 22, "operation": "cut", "targets": ["Part"]}));
    }
    // Each notch takes a triangle 6 wide and 3 deep: 9 x 20.
    let notched = volume(&mut s, "Part");
    assert!((notched - (16000.0 - 360.0)).abs() < 1e-6, "{notched}");
    let picks = [[8.5, 10.0, 18.5], [11.5, 10.0, 18.5], [38.5, 10.0, 8.5], [38.5, 10.0, 11.5]];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let v = volume(&mut s, "Part");
    assert!((v - 16000.0).abs() < 1e-6, "{v}");
    assert_eq!(faces(&s, "Part"), 6);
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

/// The faces of `body` that `keep` takes, given each one's point and normal (`None`: a curved
/// face), deleted in one step; the number of faces the delete added to the pick.
fn delete_where(s: &mut Session, body: &str, keep: impl Fn([f64; 3], Option<[f64; 3]>) -> bool) -> usize {
    let listed = run(s, "model.faces", json!({"body": body}));
    let xyz = |v: &Value| v.as_array().map(|_| [0, 1, 2].map(|k| v[k].as_f64().unwrap_or(f64::NAN)));
    let picked = |f: &&Value| keep(xyz(&f["point"]).unwrap_or([f64::NAN; 3]), xyz(&f["plane_normal"]));
    let picks: Vec<Value> = listed["faces"].as_array().into_iter().flatten().filter(picked).map(|f| f["point"].clone()).collect();
    assert!(!picks.is_empty(), "{listed}");
    let r = run(s, "face.delete", json!({"body": body, "faces": picks}));
    let id = r["feature"].as_u64().unwrap();
    s.model.result(id).and_then(|r| r.state.grown_faces(id).map(|g| g.faces.len())).unwrap_or(0)
}

/// Every curved face of `body` (its rounds) deleted in one step, which adds no face to the pick.
fn delete_rounds(s: &mut Session, body: &str) {
    assert_eq!(delete_where(s, body, |_, normal| normal.is_none()), 0, "only the picked faces go");
}

/// The body is closed, of `volume` and with `count` faces.
fn is_sharp(s: &mut Session, body: &str, volume: f64, count: usize, what: &str) {
    let measured = run(s, "inspect.measure", json!({"bodies": [body]}));
    let of = &measured["bodies"][0];
    assert_eq!(of["closed"], json!(true), "{what}: {measured}");
    let got = of["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    assert!((got - volume).abs() < 1e-6 * volume, "{what}: {got}, want {volume}");
    assert_eq!(faces(s, body), count, "{what}");
}

/// #38568: a 102 x 82 x 22 block with a 48 x 78 pocket 20 deep, one wall of it only `low` high
/// with a 2 wide ledge on it. The wall's two R6 corner rounds and the R3 round of the floor go
/// together and leave the sharp pocket: 102 * 82 * 22 - 48 * 78 * 20 - 2 * 78 * (20 - low), the
/// block's 6 faces, the pocket's floor, 4 walls and ledge, and the wall over the ledge. Up to
/// twice the floor's round (6) the whole pocket was filled to the ledge, the low wall and the
/// floor deleted with the rounds.
#[test]
fn a_pockets_corner_and_floor_rounds_come_off_together_beside_a_low_wall() {
    for low in [4.0, 6.0, 8.0] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 102, "width": 82, "height": 22, "corner": [-1, -1, -2], "body_name": "Part"}));
        run(&mut s, "solid.box", json!({"length": 48, "width": 78, "height": 21, "corner": [1, 1, 0], "operation": "cut", "targets": ["Part"]}));
        run(&mut s, "solid.box", json!({"length": 2, "width": 78, "height": 21, "corner": [49, 1, low], "operation": "cut", "targets": ["Part"]}));
        run(&mut s, "solid.fillet", json!({"edges": [[49, 1, low / 2.0], [49, 79, low / 2.0]], "radius": 6, "body": "Part"}));
        run(&mut s, "solid.fillet", json!({"edges": [[49, 39, 0]], "radius": 3, "body": "Part"}));
        delete_rounds(&mut s, "Part");
        let sharp = 102.0 * 82.0 * 22.0 - 48.0 * 78.0 * 20.0 - 2.0 * 78.0 * (20.0 - low);
        is_sharp(&mut s, "Part", sharp, 13, &format!("low wall {low}"));
    }
}

/// The same with no low wall (#38568): a 48 x 78 pocket in a 68 x 98 block 10 thick under it, or
/// a 48 x 78 boss on a 68 x 98 x 10 plate, 3.5 or 5 deep or high, with R6 corners and R3 round its
/// floor or top. The rounds go together and leave the sharp pocket or boss, 11 faces. The whole
/// pocket was filled, the whole boss taken away.
#[test]
fn the_rounds_of_a_shallow_pocket_or_boss_come_off_and_leave_it() {
    let (plate, inside) = (68.0 * 98.0, 48.0 * 78.0);
    for h in [3.5, 5.0] {
        for boss in [false, true] {
            let mut s = crate::session();
            // The pocket's floor or the boss's top is at z = 0.
            let (sharp, mid) = if boss { (plate * 10.0 + inside * h, -h / 2.0) } else { (plate * (10.0 + h) - inside * h, h / 2.0) };
            if boss {
                run(&mut s, "solid.box", json!({"length": 68, "width": 98, "height": 10, "corner": [-10, -10, -10.0 - h], "body_name": "Part"}));
                run(
                    &mut s,
                    "solid.box",
                    json!({"length": 48, "width": 78, "height": h, "corner": [0, 0, -h], "operation": "join", "targets": ["Part"]}),
                );
            } else {
                run(&mut s, "solid.box", json!({"length": 68, "width": 98, "height": 10.0 + h, "corner": [-10, -10, -10], "body_name": "Part"}));
                run(
                    &mut s,
                    "solid.box",
                    json!({"length": 48, "width": 78, "height": h + 1.0, "corner": [0, 0, 0], "operation": "cut", "targets": ["Part"]}),
                );
            }
            run(&mut s, "solid.fillet", json!({"edges": [[0, 0, mid], [48, 0, mid], [48, 78, mid], [0, 78, mid]], "radius": 6, "body": "Part"}));
            run(&mut s, "solid.fillet", json!({"edges": [[48, 39, 0]], "radius": 3, "body": "Part"}));
            delete_rounds(&mut s, "Part");
            is_sharp(&mut s, "Part", sharp, 11, &format!("boss {boss}, {h}"));
        }
    }
}

/// A slot 10 wide, narrower than twice the R6 corner rounds at its one rounded end, 78 long and
/// 20 deep in a 30 x 98 x 30 block, with an R3 round at that end's floor (#38568): the sharp slot,
/// 30 * 98 * 30 - 10 * 78 * 20, where the slot was filled.
#[test]
fn the_rounds_of_a_pocket_narrower_than_two_corner_rounds_come_off_and_leave_it() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30, "width": 98, "height": 30, "corner": [-10, -10, -10], "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 78, "height": 21, "corner": [0, 0, 0], "operation": "cut", "targets": ["Part"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 10], [10, 78, 10]], "radius": 6, "body": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 39, 0]], "radius": 3, "body": "Part"}));
    delete_rounds(&mut s, "Part");
    is_sharp(&mut s, "Part", 30.0 * 98.0 * 30.0 - 10.0 * 78.0 * 20.0, 11, "slot");
}

/// Every face of a shallow rounded pocket picked, walls and floor too, still fills it: the plain
/// block, 68 x 98 x 15.
#[test]
fn a_shallow_rounded_pocket_picked_whole_is_still_filled() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 68, "width": 98, "height": 15, "corner": [-10, -10, -10], "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 48, "width": 78, "height": 6, "corner": [0, 0, 0], "operation": "cut", "targets": ["Part"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 2.5], [48, 0, 2.5], [48, 78, 2.5], [0, 78, 2.5]], "radius": 6, "body": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[48, 39, 0]], "radius": 3, "body": "Part"}));
    // The pocket's faces are those with a point off the block's own planes.
    let on_block = |p: [f64; 3]| [(0, -10.0), (0, 58.0), (1, -10.0), (1, 88.0), (2, -10.0), (2, 5.0)].iter().any(|(k, d)| (p[*k] - d).abs() < 1e-9);
    assert_eq!(faces(&s, "Part"), 6 + 4 + 1 + 4 + 8, "the block, the pocket's walls, floor, corner rounds and floor rounds");
    delete_where(&mut s, "Part", |p, _| !on_block(p));
    is_sharp(&mut s, "Part", 68.0 * 98.0 * 15.0, 6, "filled");
}

/// A flat face in the pick keeps it a pick of the pocket or boss (#38568): a wall or a floor
/// between two chamfers that stay has the outline of a chamfer, but is not taken off as one. On a
/// 108 x 138 block or plate with 30 under a pocket or boss of 48 x 78 x 20, the picked faces take
/// the rest along: the plain block, 108 * 138 * 50, or plate, 108 * 138 * 30.
#[test]
fn a_pick_with_a_wall_or_a_floor_in_it_takes_the_whole_chamfered_pocket_or_boss() {
    // Which faces of the 48 x 78 pocket or boss are picked, its floor or top at z = 0.
    let of_it = |p: [f64; 3]| (-1e-6..=48.0 + 1e-6).contains(&p[0]) && (-1e-6..=78.0 + 1e-6).contains(&p[1]);
    let upright = |n: [f64; 3]| n[2].abs() < 1e-9;
    let square = |n: [f64; 3]| n.iter().any(|c| c.abs() > 1.0 - 1e-9);
    // (what, boss, corners chamfered 6, floor or top chamfered 3, walls picked, corners picked, floor picked)
    let cases = [
        ("a boss's walls and top", true, false, true, true, false, true),
        ("a pocket's walls and floor", false, false, true, true, false, true),
        ("a pocket's floor and corner chamfers", false, true, true, false, true, true),
        ("a pocket's four walls", false, true, false, true, false, false),
    ];
    for (what, boss, corners, foot, walls, corner_picks, floor) in cases {
        let mut s = crate::session();
        let mid = if boss { -10.0 } else { 10.0 };
        if boss {
            run(&mut s, "solid.box", json!({"length": 108, "width": 138, "height": 30, "corner": [-30, -30, -50], "body_name": "Part"}));
            run(
                &mut s,
                "solid.box",
                json!({"length": 48, "width": 78, "height": 20, "corner": [0, 0, -20], "operation": "join", "targets": ["Part"]}),
            );
        } else {
            run(&mut s, "solid.box", json!({"length": 108, "width": 138, "height": 50, "corner": [-30, -30, -30], "body_name": "Part"}));
            run(&mut s, "solid.box", json!({"length": 48, "width": 78, "height": 21, "corner": [0, 0, 0], "operation": "cut", "targets": ["Part"]}));
        }
        if corners {
            run(&mut s, "solid.chamfer", json!({"edges": [[0, 0, mid], [48, 0, mid], [48, 78, mid], [0, 78, mid]], "distance": 6, "body": "Part"}));
        }
        if foot {
            let mut edges = vec![[48, 39, 0], [0, 39, 0], [24, 0, 0], [24, 78, 0]];
            if corners {
                edges.extend([[3, 3, 0], [45, 3, 0], [45, 75, 0], [3, 75, 0]]);
            }
            run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": 3, "body": "Part"}));
        }
        let added = delete_where(&mut s, "Part", |p, n| {
            n.is_some_and(|n| {
                let wall = upright(n) && square(n);
                let corner = upright(n) && !square(n);
                of_it(p) && (walls && wall || corner_picks && corner || floor && p[2].abs() < 1e-9 && square(n) && !wall)
            })
        });
        assert!(added > 0, "{what}: the rest goes along");
        is_sharp(&mut s, "Part", 108.0 * 138.0 * if boss { 30.0 } else { 50.0 }, 6, what);
    }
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

/// A 60 x 40 x 10 plate with upright corners rounded at 8 and a 1 mm chamfer all round its top.
fn chamfered_rounded_plate() -> (Session, f64) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5], [60, 0, 5], [60, 40, 5], [0, 40, 5]], "radius": 8}));
    let plain = volume(&mut s, "Plate");
    run(&mut s, "solid.chamfer", json!({"edges": [[30, 0, 10]], "distance": 1, "tangent_chain": true}));
    assert_eq!(faces(&s, "Plate"), 18, "the chamfer runs all the way round");
    (s, plain)
}

/// Every strip of a chamfer round a plate with rounded corners, picked together: the plate as it
/// was before the chamfer.
#[test]
fn a_chamfer_round_rounded_corners_comes_off_in_one_pick() {
    let (mut s, plain) = chamfered_rounded_plate();
    let c = 7.5 * std::f64::consts::FRAC_1_SQRT_2;
    let mut picks = vec![json!([30, 0.5, 9.5]), json!([30, 39.5, 9.5]), json!([0.5, 20, 9.5]), json!([59.5, 20, 9.5])];
    for (x, y) in [(8.0 - c, 8.0 - c), (52.0 + c, 8.0 - c), (52.0 + c, 32.0 + c), (8.0 - c, 32.0 + c)] {
        picks.push(json!([x, y, 9.5]));
    }
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Plate"}));
    assert_eq!(faces(&s, "Plate"), 10);
    let v = volume(&mut s, "Plate");
    assert!((v - plain).abs() < 1e-4, "{v} vs {plain}");
}

/// One flat strip of that chamfer goes alone, its 24 mm of edge sharp again, and the round corners
/// it ran into end in a small flat face each. The next pick takes the round strip past one of them,
/// and that end face with it, which the reply says. The flat strip on its other side needs no end
/// face: it runs on up into the round until it reaches the top.
#[test]
fn a_flat_strip_of_a_chamfer_goes_alone_and_the_round_one_beside_it_next() {
    let (mut s, _) = chamfered_rounded_plate();
    let chamfered = volume(&mut s, "Plate");
    let grown = |s: &Session, r: &serde_json::Value| {
        let id = r["feature"].as_u64().unwrap();
        s.model.result(id).and_then(|r| r.state.grown_faces(id).cloned()).map(|g| g.notice())
    };
    let r = run(&mut s, "face.delete", json!({"faces": [[59.5, 20, 9.5]], "body": "Plate"}));
    assert_eq!((faces(&s, "Plate"), grown(&s, &r)), (19, None));
    let v = volume(&mut s, "Plate");
    assert!((v - chamfered - 12.0).abs() < 1e-4, "{chamfered} {v}");
    let c = 7.5 * std::f64::consts::FRAC_1_SQRT_2;
    let r = run(&mut s, "face.delete", json!({"faces": [[52.0 + c, 8.0 - c, 9.5]], "body": "Plate"}));
    let said = "Delete Face: also removed 1 face (the face left with nothing to close against)";
    assert_eq!((faces(&s, "Plate"), grown(&s, &r).as_deref()), (17, Some(said)));
    // a triangle of 1 x 1 swept a quarter turn round the corner, its middle 1/3 inside the wall
    let bend = 0.5 * (8.0 - 1.0 / 3.0) * std::f64::consts::FRAC_PI_2;
    // The flat strip's plane, run on, cuts off what lies outside it above z 9: x past the round's
    // start, a triangle with legs of sqrt(64 - x^2) - 7, up to x = sqrt(15), where they are 0.
    let up = 15.0_f64.sqrt();
    let cut = 0.5 * (64.0 * up - 5.0 * up - 448.0 * cad_geom::det::atan(up / 7.0));
    let w = volume(&mut s, "Plate");
    assert!((w - v - (bend - cut)).abs() < 1e-4, "{v} {w}");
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

/// #46681: a 48 x 78 boss 20 high on a 108 x 138 x 30 plate, or a pocket as deep in a block with 30
/// (or 10) under its floor, with its top or floor edges, its upright corners or its foot chamfered.
/// Its walls and its top or floor picked, or what of them and the corners leaves nothing but
/// chamfers, take the whole of it: the plate, 108 * 138 * 30 = 447120, or the block, 745200 (or
/// 447120), with 6 faces, and the pick says that more went along. The boss came out as a roof of its
/// four chamfers (589444.667 for the first), the pocket as the same roof upside down, without a
/// word; the picks with corners, a foot or a thin floor were refused.
#[test]
fn the_walls_and_top_of_a_chamfered_boss_take_all_of_it() {
    let inside = |p: [f64; 3]| (-1e-6..=48.0 + 1e-6).contains(&p[0]) && (-1e-6..=78.0 + 1e-6).contains(&p[1]);
    let (walls_and_end, corners_and_end, walls) = ([true, false, true], [false, true, true], [true, false, false]);
    // (what, boss, under it, chamfers: corners, top or floor, foot, picked: walls, corners, top or floor)
    for (what, boss, under, [corners, rim, foot], picked) in [
        ("a boss's walls and top", true, 30, [0, 3, 0], walls_and_end),
        ("the same, chamfered wider", true, 30, [0, 10, 0], walls_and_end),
        ("the same with a chamfered foot", true, 30, [0, 2, 2], walls_and_end),
        ("the same with chamfered corners", true, 30, [6, 3, 0], walls_and_end),
        ("a pocket's walls and floor", false, 30, [0, 3, 0], walls_and_end),
        ("the same over a thin floor", false, 10, [0, 3, 0], walls_and_end),
        ("the same with a chamfered rim", false, 30, [0, 1, 3], walls_and_end),
        ("a pocket's floor and corners", false, 30, [6, 3, 0], corners_and_end),
        ("a pocket's four walls", false, 30, [6, 0, 0], walls),
    ] {
        let mut s = crate::session();
        // The plate's or block's height and its underside; its top is the boss's foot, the pocket's rim.
        let (high, low, op, top) = if boss { (under, -20 - under, "join", -20) } else { (under + 20, -under, "cut", 20) };
        run(&mut s, "solid.box", json!({"length": 108, "width": 138, "height": high, "corner": [-30, -30, low], "body_name": "Part"}));
        let corner = json!([0, 0, top.min(0)]);
        run(&mut s, "solid.box", json!({"length": 48, "width": 78, "height": 20, "corner": corner, "operation": op, "targets": ["Part"]}));
        if corners > 0 {
            let edges: Vec<[i32; 3]> = [[0, 0], [48, 0], [48, 78], [0, 78]].map(|[x, y]| [x, y, top / 2]).to_vec();
            run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": corners, "body": "Part"}));
        }
        for (distance, z) in [(rim, 0), (foot, top)] {
            if distance == 0 {
                continue;
            }
            let mut edges = vec![[48, 39, z], [0, 39, z], [24, 0, z], [24, 78, z]];
            if corners > 0 {
                let c = corners / 2;
                edges.extend([[c, c, z], [48 - c, c, z], [48 - c, 78 - c, z], [c, 78 - c, z]]);
            }
            run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": distance, "body": "Part"}));
        }
        let listed = run(&mut s, "model.faces", json!({"body": "Part"}));
        let xyz = |v: &Value| [0, 1, 2].map(|k| v[k].as_f64().unwrap_or(f64::NAN));
        let kind = |p: [f64; 3], n: [f64; 3]| match (n[2].abs() < 1e-9, n.iter().any(|c| c.abs() > 1.0 - 1e-9)) {
            (true, true) => Some(0),
            (true, false) => Some(1),
            (false, true) => (p[2].abs() < 1e-9).then_some(2),
            (false, false) => None,
        };
        let pick = |f: &&Value| {
            let (p, n) = (xyz(&f["point"]), xyz(&f["plane_normal"]));
            inside(p) && kind(p, n).is_some_and(|k| picked[k])
        };
        let picks: Vec<Value> = listed["faces"].as_array().into_iter().flatten().filter(pick).map(|f| f["point"].clone()).collect();
        assert_eq!(picks.len(), if picked == walls { 4 } else { 5 }, "{what}: the faces picked");
        let r = run(&mut s, "face.delete", json!({"body": "Part", "faces": picks}));
        let want = 108.0 * 138.0 * f64::from(high);
        let got = volume(&mut s, "Part");
        assert!((got - want).abs() < 1e-6 * want, "{what}: {got}, want {want}");
        assert_eq!(faces(&s, "Part"), 6, "{what}");
        let id = r["feature"].as_u64().unwrap();
        let said = s.model.result(id).and_then(|r| r.state.grown_faces(id).map(|g| g.notice())).unwrap_or_default();
        assert!(said.starts_with("Delete Face: also removed") && said.ends_with("(the rest of this boss or pocket)"), "{what}: {said}");
    }
}

/// #46681: picks on a plate 120 x 80 x 30 that no single boss or pocket holds stay refused, where
/// more faces went along than the chamfers of it, without a word:
/// - a pocket's walls and floor with a boss's four walls, its top left out, and two walls and the
///   top of one boss with three walls of another: the plate rose to the boss whose top stayed;
/// - only the walls of two bosses, one with chamfered corners and one with a chamfered top: the
///   first went with its top, the second became a roof;
/// - a rib's two walls with the plate's long sides and the land beside the rib: the plate's own top
///   went, and its sides leaned;
/// - a slot's walls with the plate's side and the land between: the slot's floor went.
#[test]
fn a_pick_on_two_bosses_or_on_the_plate_takes_nothing_else_along() {
    let mid = |x: [f64; 2], y: [f64; 2], z: f64| {
        let (a, b) = ((x[0] + x[1]) / 2.0, (y[0] + y[1]) / 2.0);
        json!([[a, y[0], z], [a, y[1], z], [x[0], b, z], [x[1], b, z]])
    };
    let plate = json!({"corner": [0, 0, 0], "length": 120, "width": 80, "height": 30, "body_name": "P"});
    let chamfer = |edges: Value, d: f64| ("solid.chamfer", json!({"body": "P", "edges": edges, "distance": d}));
    let add = |x: f64, y: f64, z: f64, w: f64, h: f64, op: &str| {
        ("solid.box", json!({"corner": [x, y, z], "length": 40, "width": w, "height": h, "operation": op, "targets": ["P"]}))
    };
    let first = vec![
        add(10.0, 27.5, 22.0, 37.0, 9.0, "cut"),
        chamfer(mid([10.0, 50.0], [27.5, 64.5], 22.0), 0.9),
        add(54.0, 30.5, 30.0, 37.0, 8.0, "join"),
        chamfer(mid([54.0, 94.0], [30.5, 67.5], 38.0), 0.9),
        chamfer(mid([54.0, 94.0], [30.5, 67.5], 30.0), 0.7),
    ];
    let walls =
        json!([[30, 27.5, 26], [30, 64.5, 26], [10, 46, 26], [50, 46, 26], [74, 30.5, 34], [74, 67.5, 34], [54, 49, 34], [94, 49, 34], [30, 46, 22]]);
    let second = vec![
        add(10.0, 17.0, 30.0, 50.0, 15.6, "join"),
        chamfer(mid([10.0, 50.0], [17.0, 67.0], 45.6), 4.2),
        chamfer(mid([10.0, 50.0], [17.0, 67.0], 30.0), 3.4),
        add(54.5, 20.0, 30.0, 50.0, 11.0, "join"),
        chamfer(json!([[54.5, 20, 35.5], [54.5, 70, 35.5], [94.5, 20, 35.5], [94.5, 70, 35.5]]), 1.3),
    ];
    let some = json!([[30, 17, 37], [30, 67, 37], [54.5, 45, 35.5], [94.5, 45, 35.5], [74.5, 70, 35.5], [30, 42, 45.6]]);
    let third = vec![
        add(10.0, 9.0, 30.0, 32.0, 10.2, "join"),
        chamfer(json!([[10, 9, 35], [10, 41, 35], [50, 9, 35], [50, 41, 35]]), 2.5),
        add(54.5, 12.0, 30.0, 32.0, 7.2, "join"),
        chamfer(mid([54.5, 94.5], [12.0, 44.0], 37.2), 0.6),
    ];
    let both = json!([[74.5, 12, 33], [74.5, 44, 33], [54.5, 28, 33], [94.5, 28, 33], [30, 9, 35], [30, 41, 35], [10, 25, 35], [50, 25, 35]]);
    let rib = json!({"corner": [0, 11, 30], "length": 120, "width": 17, "height": 7.3, "operation": "join", "targets": ["P"]});
    let fourth = vec![("solid.box", rib), chamfer(json!([[60, 11, 37.3], [60, 28, 37.3]]), 1.0), chamfer(json!([[60, 11, 30], [60, 28, 30]]), 0.8)];
    let sides = json!([[60, 11, 33.5], [60, 28, 33.5], [60, 0, 13], [60, 80, 13], [60, 5, 30]]);
    let slot = json!({"corner": [-1, 9, 15.4], "length": 122, "width": 24.5, "height": 15.6, "operation": "cut", "targets": ["P"]});
    let fifth = vec![("solid.box", slot), chamfer(json!([[60, 9, 15.4], [60, 33.5, 15.4]]), 3.9), chamfer(json!([[60, 9, 30], [60, 33.5, 30]]), 3.1)];
    let land = json!([[60, 33.5, 23], [60, 9, 23], [60, 80, 13], [60, 55, 30]]);
    for (what, steps, picks) in [
        ("a pocket and a boss's walls", first, walls),
        ("two bosses in part", second, some),
        ("the walls of two bosses", third, both),
        ("a rib and the plate's sides", fourth, sides),
        ("a slot, the plate's side and the land between", fifth, land),
    ] {
        let mut s = crate::session();
        run(&mut s, "solid.box", plate.clone());
        for (command, params) in steps {
            run(&mut s, command, params);
        }
        let before = volume(&mut s, "P");
        let refused = s.execute("face.delete", &json!({"body": "P", "faces": picks}));
        assert!(refused.is_err(), "{what}: {before} became {}", volume(&mut s, "P"));
    }
}
