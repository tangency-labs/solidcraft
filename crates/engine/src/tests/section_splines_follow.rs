use super::*;
use std::f64::consts::PI;

/// An exact section (`Intersect` of a body) whose curves are splines keeps their ids when the body
/// changes size, though each spline comes back with another number of points, so what was offset
/// from it or picked by it follows the body (#41430).
///
/// The rod leans `tilt` degrees across the sketch, which cuts it in an ellipse with half axes
/// `radius / cos(tilt)` and `radius`.
fn axes(radius: f64, tilt: f64) -> (f64, f64) {
    (radius / tilt.to_radians().det_cos(), radius)
}

/// The area inside the curve 1 outside the ellipse: its own, plus its length, plus a circle of 1.
fn offset_area((a, b): (f64, f64)) -> f64 {
    let steps = 4096;
    let turn = std::f64::consts::TAU / f64::from(steps);
    let length: f64 = (0..steps).map(|i| f64::from(i) * turn).map(|t| (a * t.det_sin()).det_hypot(b * t.det_cos())).sum::<f64>() * turn;
    PI * a * b + length + PI
}

fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

fn axis(tilt: f64) -> Value {
    json!([tilt.to_radians().det_sin(), 0.0, tilt.to_radians().det_cos()])
}

fn rod(tilt: f64) -> Session {
    let mut s = Session::default();
    let at = tilt.to_radians();
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 8, "height": 100, "axis": axis(tilt), "base": [-50.0 * at.det_sin(), 0.0, -50.0 * at.det_cos()], "body_name": "Rod"}),
    );
    s
}

/// The body's section on XY, offset 1 towards `side`, as a plate of 2.
fn offset_plate(s: &mut Session, side: [f64; 2]) {
    run(s, "sketch.create", json!({"plane": "XY"}));
    let cut = run(s, "sketch.intersect", json!({"refs": [{"body": "Rod"}]}));
    let curves: Vec<Value> =
        cut["links"].as_array().into_iter().flatten().flat_map(|l| l["curves"].as_array().cloned().unwrap_or_default()).collect();
    assert!(!curves.is_empty(), "{cut}");
    run(s, "sketch.construction", json!({"curves": curves, "value": true}));
    run(s, "sketch.offset", json!({"curves": curves, "distance": 1, "side": side}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 2, "body_name": "Plate"}));
}

/// Every feature builds; the volume of the body `Plate`.
fn plate(s: &mut Session, when: &str) -> f64 {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
    let bodies = run(s, "inspect.measure", json!({}));
    let plates: Vec<f64> =
        bodies["bodies"].as_array().into_iter().flatten().filter(|b| b["name"] == "Plate").filter_map(|b| b["volume_mm3"].as_f64()).collect();
    assert_eq!(plates.len(), 1, "{when}: {bodies}");
    plates[0]
}

fn plate_is(s: &mut Session, volume: f64, when: &str) {
    let got = plate(s, when);
    assert!((got - volume).abs() < 1e-4 * volume.max(100.0) / 100.0, "{when}: {got}, not {volume}");
}

fn section_ids(s: &Session) -> Vec<String> {
    let sketch = s.doc.features.iter().find(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Sketch { sketch, .. } if !sketch.links.is_empty()));
    let sketch = s.model.state().sketch(sketch.expect("the section's sketch").id).expect("evaluated").sketch.clone();
    sketch.links.iter().flat_map(|l| sketch.link_curves(&l.id)).map(|c| sketch.curves[c].id.clone()).collect()
}

fn set(s: &mut Session, feature: u64, set: Value) {
    run(s, "timeline.edit", json!({"feature": feature, "set": set}));
}

#[test]
fn an_offset_of_a_leaning_rods_section_follows_its_radius_and_its_lean() {
    for (side, outside) in [([40.0, 0.0], true), ([0.0, 0.0], false)] {
        let mut s = rod(5.0);
        offset_plate(&mut s, side);
        let ids = section_ids(&s);
        // Inwards: the ellipse less its length, plus the circle of 1, as long as no bend is tighter than 1.
        let area = |radius: f64, tilt: f64| {
            let (a, b) = axes(radius, tilt);
            if outside { offset_area((a, b)) } else { 2.0 * PI * a * b + 2.0 * PI - offset_area((a, b)) }
        };
        plate_is(&mut s, 2.0 * area(4.0, 5.0), "as made");
        for radius in [4.01, 4.5, 5.0, 8.0, 3.0, 4.0] {
            set(&mut s, 1, json!({"radius": radius.to_string()}));
            plate_is(&mut s, 2.0 * area(radius, 5.0), &format!("radius {radius}"));
            assert_eq!(section_ids(&s), ids, "radius {radius}");
        }
        for tilt in [6.0, 10.0, 5.0] {
            set(&mut s, 1, json!({"axis": axis(tilt)}));
            plate_is(&mut s, 2.0 * area(4.0, tilt), &format!("tilt {tilt}"));
        }
    }
}

/// A ring whose hole is the section, picked by its curves.
#[test]
fn a_profile_picked_by_a_sections_splines_follows_the_rod() {
    let mut s = rod(5.0);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Rod"}]}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 15}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "body_name": "Plate"}));
    let ring = |radius: f64| {
        let (a, b) = axes(radius, 5.0);
        2.0 * PI * (225.0 - a * b)
    };
    let first = plate(&mut s, "as made");
    // Which of the two regions the extrusion took is its own choice; it keeps to it.
    let is_ring = (first - ring(4.0)).abs() < 1.0;
    for radius in [4.0, 4.01, 5.0, 8.0, 4.0] {
        set(&mut s, 1, json!({"radius": radius.to_string()}));
        let (a, b) = axes(radius, 5.0);
        plate_is(&mut s, if is_ring { ring(radius) } else { 2.0 * PI * a * b }, &format!("radius {radius}"));
    }
}

/// Saved by 0.73.0, which kept no name for a section's splines.
#[test]
fn an_offset_of_splines_saved_by_0_73_0_follows_the_rod() {
    let mut s = opened("section-splines-0.73.0.sc");
    for radius in [5.0, 4.01, 4.0] {
        set(&mut s, 1, json!({"radius": radius.to_string()}));
        plate_is(&mut s, 2.0 * offset_area(axes(radius, 5.0)), &format!("radius {radius}"));
    }
}

/// A cone leaning across the sketch, its section picked as the region to extrude by 2, saved by
/// 0.73.0. The section's splines come back with another number of points today, and the plate was
/// lost by opening the design. The cone is `6 u` wide at the base and closes `80 u` along its axis,
/// from 20 u below the sketch, so its section is an ellipse of area
/// `pi h^2 t^2 / (cos^2 - sin^2 t^2)^(3/2)`, `h` the tip's height and `t = 6 / 80`.
#[test]
fn a_region_of_a_leaning_cones_section_saved_by_0_73_0_is_still_there() {
    for (u, tilt) in [(0.5, 10.0), (1.0, 5.0), (5.0, 1.0), (20.0, 3.0)] {
        let (sin, cos) = (f64::to_radians(tilt).det_sin(), f64::to_radians(tilt).det_cos());
        let (h, t) = (80.0 * u * cos - 20.0 * u, 6.0 / 80.0);
        let volume = 2.0 * PI * h * h * t * t / (cos * cos - sin * sin * t * t).det_powf(1.5);
        let mut s = opened(&format!("section-cone-x{u}-{tilt}deg-0.73.0.sc"));
        plate_is(&mut s, volume, &format!("x{u}, {tilt} degrees, opened"));
        run(&mut s, "timeline.compute_all", json!({}));
        plate_is(&mut s, volume, &format!("x{u}, {tilt} degrees, computed again"));
        assert_eq!(section_ids(&s), ["s1", "s2"], "x{u}, {tilt} degrees");
    }
}

/// A rod widened from 4 to 5 in 0.73.0, which gave its section's splines new ids, and only then
/// extruded: the extrusion picks its region by those ids, or a fillet names the side one of them
/// swept. The file holds the section as it was before, with the old ids, but these steps were made
/// with the new ones and keep them. The rounded plate has the volume 0.73.0 gives it:
/// what a round of 0.5 takes off its rim, by hand 0.5^2 (1 - pi/4) times 30.77, is 1.651.
#[test]
fn what_was_built_on_new_ids_in_0_73_0_keeps_them() {
    let (a, b) = axes(5.0, 5.0);
    for (fixture, volume) in
        [("section-resized-then-extruded-0.73.0.sc", 2.0 * PI * a * b), ("section-resized-then-rounded-0.73.0.sc", 156.028_533_166)]
    {
        let mut s = opened(fixture);
        plate_is(&mut s, volume, &format!("{fixture}, opened"));
        run(&mut s, "timeline.compute_all", json!({}));
        plate_is(&mut s, volume, &format!("{fixture}, computed again"));
        assert_eq!(section_ids(&s), ["s3", "s4"], "{fixture}");
    }
}

/// Five leaning pins on one plate, each a little wider than the last, one of them suppressed while
/// the region of another is extruded. The one brought back adds two splines and widens the section,
/// at either end of the row: the plate stays on its own pin.
#[test]
fn a_region_of_one_pin_stays_on_it_when_another_pin_comes_back() {
    let radius = |pin: usize| 3.0 + 0.25 * pin as f64;
    let (sin, cos) = (3f64.to_radians().det_sin(), 3f64.to_radians().det_cos());
    for (hidden, picked) in [(0usize, 1usize), (0, 4), (4, 0), (4, 3)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -20, -30], "length": 80, "width": 40, "height": 5, "body_name": "Rod"}));
        for pin in 0..5 {
            let join =
                json!({"base": [8 * pin, 0, -28], "radius": radius(pin), "height": 60, "axis": axis(3.0), "operation": "join", "targets": ["Rod"]});
            run(&mut s, "solid.cylinder", join);
        }
        run(&mut s, "timeline.suppress", json!({"feature": hidden + 2, "suppressed": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Rod"}]}));
        run(&mut s, "sketch.finish", json!({}));
        let at = [8.0 * picked as f64 + 28.0 * sin / cos, 0.0];
        run(&mut s, "solid.extrude", json!({"distance": 2, "body_name": "Plate", "profiles": [{"point": at}]}));
        let volume = 2.0 * PI * radius(picked) * radius(picked) / cos;
        plate_is(&mut s, volume, &format!("pin {picked}, as made"));
        run(&mut s, "timeline.suppress", json!({"feature": hidden + 2, "suppressed": false}));
        plate_is(&mut s, volume, &format!("pin {picked}, pin {hidden} back"));
    }
}

/// Two leaning cones cut in one sketch, the second widened in 0.73.0 and its region extruded after
/// that, or a rod widened by only 0.005 and extruded. The extrusion names ids that no section in the
/// file holds: they are the changed section's, not those of the cone beside it. The volumes are
/// 0.73.0's.
#[test]
fn ids_made_by_a_resize_in_0_73_0_stay_with_the_section_that_was_resized() {
    let (a, b) = axes(4.005, 5.0);
    for (fixture, volume) in [("section-two-second-resized-0.73.0.sc", 120.559), ("section-resized-a-little-0.73.0.sc", 2.0 * PI * a * b)] {
        let mut s = opened(fixture);
        for when in ["opened", "computed again"] {
            let got = plate(&mut s, when);
            assert!((got - volume).abs() < 1e-3, "{fixture}, {when}: {got}, not {volume}");
            run(&mut s, "timeline.compute_all", json!({}));
        }
    }
}

/// A cone leaning 1 degree, widened at its base from 30 to 37.5 in 0.73.0 and its region extruded
/// after that by the new ids `s3` and `s4`. The wider section has as many points today as the one
/// the file holds, which would keep `s1` and `s2` and lose the plate. The volume is by the formula
/// for the other cones: 37.5 wide at 100 below the sketch, 15 at 200 along the axis from there.
#[test]
fn a_resized_cones_section_with_as_many_points_gets_the_ids_a_later_step_names() {
    let (sin, cos) = (1f64.to_radians().det_sin(), 1f64.to_radians().det_cos());
    let t = 22.5 / 200.0;
    let h = 37.5 / t * cos - 100.0;
    let volume = 2.0 * PI * h * h * t * t / (cos * cos - sin * sin * t * t).det_powf(1.5);
    let mut s = opened("section-resized-same-points-0.73.0.sc");
    for when in ["opened", "computed again"] {
        plate_is(&mut s, volume, when);
        assert_eq!(section_ids(&s), ["s3", "s4"], "{when}");
        run(&mut s, "timeline.compute_all", json!({}));
    }
}

/// The region of the resized rod is extruded by the ids `s3` and `s4`, which only that extrusion
/// names. Without it the section keeps the ids the file holds; with it again after Undo, it gets the
/// named ones back, also when everything was computed in between.
#[test]
fn a_section_gets_the_named_ids_back_when_the_step_that_names_them_is_undone() {
    let (a, b) = axes(5.0, 5.0);
    let mut s = opened("section-resized-then-extruded-0.73.0.sc");
    plate_is(&mut s, 2.0 * PI * a * b, "opened");
    let extrude = s.doc.features.iter().rfind(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { .. })).expect("the plate").id;
    for compute in [false, true] {
        run(&mut s, "timeline.delete", json!({"feature": extrude}));
        if compute {
            run(&mut s, "timeline.compute_all", json!({}));
        }
        assert_eq!(section_ids(&s), ["s1", "s2"], "without the extrusion, computed {compute}");
        run(&mut s, "edit.undo", json!({}));
        plate_is(&mut s, 2.0 * PI * a * b, &format!("undone, computed {compute}"));
        assert_eq!(section_ids(&s), ["s3", "s4"], "undone, computed {compute}");
    }
}

/// A box with a row of leaning pins, `radii` their radii and `pitch` between them, the pin `hidden`
/// suppressed; the region of the pin `picked` extruded by 2 from the box's section.
fn row_of_pins(radii: &[f64], pitch: f64, hidden: Option<usize>, picked: usize) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, -30], "length": 220, "width": 40, "height": 5, "body_name": "Rod"}));
    for (pin, radius) in radii.iter().enumerate() {
        let place = json!([pitch * pin as f64, 0, -28]);
        let join = json!({"base": place, "radius": radius, "height": 60, "axis": axis(3.0), "operation": "join", "targets": ["Rod"]});
        run(&mut s, "solid.cylinder", join);
    }
    if let Some(pin) = hidden {
        run(&mut s, "timeline.suppress", json!({"feature": pin + 2, "suppressed": true}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Rod"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let at = [pitch * picked as f64 + 28.0 * 3f64.to_radians().det_sin() / 3f64.to_radians().det_cos(), 0.0];
    run(&mut s, "solid.extrude", json!({"distance": 2, "body_name": "Plate", "profiles": [{"point": at}]}));
    s
}

/// The volume of the plate on a pin of `radius`.
fn pin_plate(radius: f64) -> f64 {
    let (a, b) = axes(radius, 3.0);
    2.0 * PI * a * b
}

/// A whole row moved by one place, or its pitch halved or doubled, puts pins where others stood:
/// a region stays on its own pin.
#[test]
fn a_region_of_one_pin_stays_on_it_when_the_row_moves() {
    let radii = [3.0, 3.2, 3.4, 3.6];
    for to in [[16.0, 32.0, 48.0, 64.0], [0.0, 8.0, 16.0, 24.0], [0.0, 32.0, 64.0, 96.0]] {
        for picked in 0..radii.len() {
            let mut s = row_of_pins(&radii, 16.0, None, picked);
            plate_is(&mut s, pin_plate(radii[picked]), "as made");
            // The far pins go first where the row moves out, so none lands on another.
            let mut moves: Vec<(usize, f64)> = to.into_iter().enumerate().collect();
            if to[3] > 48.0 {
                moves.reverse();
            }
            for (pin, x) in moves {
                set(&mut s, pin as u64 + 2, json!({"base": [x, 0, -28]}));
            }
            plate_is(&mut s, pin_plate(radii[picked]), &format!("pin {picked}, the row at {to:?}"));
        }
    }
}

/// One pin comes back and the picked one goes: the region goes with its pin, and the step says so.
/// A pin much wider or thinner than it was is still the same pin.
///
/// The radii give the exchanged pins sections with different numbers of points. Two with the same
/// number are paired point by point, before the splines are looked at.
#[test]
fn a_region_does_not_go_to_a_pin_that_comes_back_for_its_own() {
    let radii = [3.0, 3.2, 3.4, 3.6];
    for (hidden, picked) in [(3, 2), (0, 1), (3, 0), (3, 1)] {
        let mut s = row_of_pins(&radii, 16.0, Some(hidden), picked);
        plate_is(&mut s, pin_plate(radii[picked]), "as made");
        run(&mut s, "timeline.suppress", json!({"feature": hidden + 2, "suppressed": false}));
        run(&mut s, "timeline.suppress", json!({"feature": picked + 2, "suppressed": true}));
        assert!(s.model.results.iter().any(|r| r.error.is_some()), "pin {picked} is gone, pin {hidden} is there");
    }
    for (hidden, gone, picked) in [(3, 2, 0), (0, 1, 3), (3, 0, 1)] {
        let mut s = row_of_pins(&radii, 16.0, Some(hidden), picked);
        run(&mut s, "timeline.suppress", json!({"feature": hidden + 2, "suppressed": false}));
        run(&mut s, "timeline.suppress", json!({"feature": gone + 2, "suppressed": true}));
        plate_is(&mut s, pin_plate(radii[picked]), &format!("pin {picked}, pin {gone} gone and pin {hidden} there"));
    }
    for (picked, radius) in [(0, 5.0), (3, 6.0), (1, 1.75)] {
        let mut s = row_of_pins(&radii, 16.0, None, picked);
        set(&mut s, picked as u64 + 2, json!({"radius": radius}));
        plate_is(&mut s, pin_plate(radius), &format!("pin {picked}, radius {radius}"));
    }
}

/// Two pins trade places, or the row moves one place on while its first pin goes and a hidden one
/// comes back at its end. Every pin then stands where one stood, but with another's radius: the
/// step says that its region is gone. The regions of pins that stay put are kept.
#[test]
fn a_region_does_not_go_to_a_pin_that_takes_its_place() {
    let radii = [3.0, 3.2, 3.4, 3.6];
    let place = |s: &mut Session, pin: usize, at: f64| set(s, pin as u64 + 2, json!({"base": [16.0 * at, 0, -28]}));
    for (one, other, picked) in [(1, 2, 1), (1, 2, 2), (0, 3, 0), (1, 2, 0), (1, 2, 3)] {
        let mut s = row_of_pins(&radii, 16.0, None, picked);
        place(&mut s, one, other as f64);
        place(&mut s, other, one as f64);
        if picked == one || picked == other {
            assert!(s.model.results.iter().any(|r| r.error.is_some()), "pins {one} and {other} traded places, pin {picked}");
        } else {
            plate_is(&mut s, pin_plate(radii[picked]), &format!("pin {picked}, pins {one} and {other} traded places"));
        }
    }
    for picked in 0..3 {
        let mut s = row_of_pins(&radii, 16.0, Some(3), picked);
        run(&mut s, "timeline.suppress", json!({"feature": 2, "suppressed": true}));
        for pin in 1..4 {
            place(&mut s, pin, pin as f64 - 1.0);
        }
        run(&mut s, "timeline.suppress", json!({"feature": 5, "suppressed": false}));
        assert!(s.model.results.iter().any(|r| r.error.is_some()), "pin {picked}, every place taken by the next pin");
    }
}
