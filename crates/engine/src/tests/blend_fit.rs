//! #1080: a fillet or chamfer running past the faces beside its edge into an opening is built
//! as if the faces went on and cut by the opening (the blend-overflow decision, 237f0ae74), so it
//! never bridges it; one that stops short builds as it always did.

use std::f64::consts::PI;
use std::path::Path;

use solidcraft_derive::json;

use super::{run, volume};
use crate::Session;

fn open_fixture() -> Session {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cubeish-chamfer-too-large.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    s
}

fn chamfer_error(s: &Session) -> Option<String> {
    s.model.results.iter().find(|r| r.name == "Chamfer1").and_then(|r| r.error.clone())
}

#[test]
fn chamfer_and_fillet_explain_how_to_blend_an_open_rim() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"curves": line["curves"], "axis": "Z"}));

    let rim = [[-10, 0, -5]];
    for (command, params) in [("solid.chamfer", json!({"edges": rim, "distance": 0.1})), ("solid.fillet", json!({"edges": rim, "radius": 0.1}))] {
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains("This open rim belongs to only one face."), "{command}: {error}");
        assert!(error.contains("thicken the surface first"), "{command}: {error}");
    }
}

/// The report's design: a 20 mm cube with a 10 mm square opening into each of three faces,
/// then a 9 mm chamfer on the top edge over one side opening. The openings are 5 mm from the
/// edge, so the chamfer runs over their rims: it is cut by them. Of its section, the triangle
/// y + (20 − z) <= 9 (area 40.5, along 20: 810), the two openings crossing it hold 80 each
/// (the rig's fillets/1080-chamfer-runs-into-openings-cut-by-them): 4000 − (810 − 160) = 3350.
#[test]
fn chamfer_through_the_openings_is_cut_by_them() {
    let mut s = open_fixture();
    assert_eq!(chamfer_error(&s), None);
    assert!((volume(&mut s) - 3350.0).abs() < 1e-6, "{}", volume(&mut s));
}

/// Sizes that stop short of the openings build, and take away exactly the chamfer's triangle
/// along the 20 mm edge.
#[test]
fn chamfer_that_fits_still_builds() {
    let mut s = open_fixture();
    for d in [4.0, 5.0] {
        run(&mut s, "timeline.edit", json!({"feature": "Chamfer1", "set": {"distance": format!("{d} mm")}}));
        assert_eq!(chamfer_error(&s), None, "{d} mm fits");
        let want = 4000.0 - 0.5 * d * d * 20.0;
        assert!((volume(&mut s) - want).abs() < 1e-6, "{d} mm: {} (want {want})", volume(&mut s));
    }
}

/// #199's bar, 14 x 6 x 10, its four upright edges rounded: past a full round of its 6 mm ends
/// the two rounds on each end would cross. Refused, naming 3 mm: the kernel's refusal carries a
/// size and the edge it was found for (`SolidError::FilletRefused`), and the message names the
/// edge.
#[test]
fn a_round_past_a_full_round_is_refused_naming_the_largest_that_fits_and_its_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 14, "width": 6, "height": 10, "corner": [14, 0, 0]}));
    let uprights = json!([[14, 0, 5], [28, 0, 5], [14, 6, 5], [28, 6, 5]]);
    for r in [3.001, 3.5] {
        let e = s.execute("solid.fillet", &json!({"edges": uprights, "radius": r})).unwrap_err().to_string();
        assert!(e.contains("the largest radius that fits is 3 mm"), "{r}: {e}");
        assert!(e.contains("allow, at the edge at ("), "{r}: {e}");
        assert_eq!(e.matches("that fits is").count(), 1, "{r}: {e}");
    }
    assert!((volume(&mut s) - 840.0).abs() < 1e-6, "the part stays as it was");
}

/// A rib 4 mm wide: blends of its two top edges meet in its top's middle at 2 mm and past that
/// would cross each other. Refused as too large, naming the largest size that fits.
#[test]
fn blends_crossing_each_other_are_refused_naming_the_largest_that_fits() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 4, "height": 20}));
    let edges = json!([[20, 0, 20], [20, 4, 20]]);
    let e = s.execute("solid.chamfer", &json!({"edges": edges, "distance": 3})).unwrap_err().to_string();
    assert!(e.contains("the largest distance that fits is 2 mm"), "{e}");
    let e = s.execute("solid.fillet", &json!({"edges": edges, "radius": 3})).unwrap_err().to_string();
    assert!(e.contains("the largest radius that fits is 2 mm"), "{e}");
    assert!((volume(&mut s) - 3200.0).abs() < 1e-6, "the part stays as it was");
}

/// #10849: an oversized `solid.fillet` reports SMLib's largest fitting radius directly in its
/// error payload (without searching by retrying builds), and applying that radius builds cleanly.
#[test]
fn oversized_fillet_reports_smlib_fit_size_that_applies_cleanly() {
    use solidcraft_kernel::BlendFit;

    // 14 x 6 x 10 bar, four upright edges: SMLib reports 3 mm directly, and applying 3 mm builds
    // the full round cleanly.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 14, "width": 6, "height": 10, "corner": [14, 0, 0]}));
    let uprights = json!([[14, 0, 5], [28, 0, 5], [14, 6, 5], [28, 6, 5]]);
    let err = s.execute("solid.fillet", &json!({"edges": uprights, "radius": 3.5})).unwrap_err();
    let Some(BlendFit::Radius(fit)) = err.largest_fit() else {
        panic!("expected a largest fitting radius: {err}");
    };
    assert!((fit - 3.0).abs() < 1e-9, "got {fit}: {err}");
    run(&mut s, "solid.fillet", json!({"edges": uprights, "radius": fit}));
    let full = 840.0 - (4.0 - std::f64::consts::PI) * 9.0 * 10.0;
    assert!((volume(&mut s) - full).abs() / full < 2e-4, "{} vs {full}", volume(&mut s));

    // 80 x 15 x 20 bar, two upright edges on the 15 mm end: SMLib reports the open-margin fit
    // size just below 7.5 mm directly, and applying it builds cleanly.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 15, "height": 20}));
    let end_edges = json!([[80, 0, 10], [80, 15, 10]]);
    let err = s.execute("solid.fillet", &json!({"edges": end_edges, "radius": 10})).unwrap_err();
    let Some(BlendFit::Radius(fit)) = err.largest_fit() else {
        panic!("expected a largest fitting radius: {err}");
    };
    assert!(fit > 7.4 && fit <= 7.5, "got {fit}: {err}");
    run(&mut s, "solid.fillet", json!({"edges": end_edges, "radius": fit}));
    assert!(volume(&mut s) < 24000.0 && volume(&mut s) > 20000.0, "{}", volume(&mut s));
}

/// A 20 x 20 x 2 plate with a 0.3 mm boss, whose foot passes through [4, 0, 2].
fn shallow_boss_on_plate(profile_command: &str, profile: serde_json::Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "operation": "new", "body_name": "Main"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, profile_command, profile);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 0.3, "operation": "join"}));
    s
}

fn shallow_ellipse_boss_on_plate() -> Session {
    shallow_boss_on_plate("sketch.ellipse", json!({"center": [0, 0], "major": [4, 0], "minor_radius": 2}))
}

fn assert_shallow_boss_fillet_refusal(error: &str) {
    assert!(error.contains("the largest radius that fits is 0.3 mm"), "{error}");
    assert!(!error.contains("SMLib"), "{error}");
}

/// The contact line on this vertical wall reaches the top when the radius equals the boss height.
#[test]
fn shallow_ellipse_boss_refuses_a_round_above_its_height() {
    let mut s = shallow_ellipse_boss_on_plate();
    let error = s.execute("solid.fillet", &json!({"edges": [[4, 0, 2]], "radius": 0.6, "tangent_chain": true})).unwrap_err().to_string();
    assert_shallow_boss_fillet_refusal(&error);
}

#[test]
fn shallow_ellipse_boss_round_builds_at_and_below_its_height() {
    for radius in [0.3_f64, 0.29] {
        let mut s = shallow_ellipse_boss_on_plate();
        let reply = run(&mut s, "solid.fillet", json!({"edges": [[4, 0, 2]], "radius": radius, "tangent_chain": true}));
        assert!(reply["warning"].is_null(), "{radius} mm: {reply}");
        let state = s.model.state();
        let body = &state.body("Main").unwrap().body;
        assert_eq!(body.shell_count(), 1, "{radius} mm");
        assert!(body.validity().is_empty(), "{radius} mm: {:?}", body.validity());
        let measured = solidcraft_kernel::measure_mass(body).unwrap();
        assert_eq!(measured.measured_by, "smlib");
        // The ellipse perimeter is 16 E(sqrt(3)/2). At height z above the base, the fillet
        // adds a parallel band of width w = r - sqrt(r² - (r - z)²) and area Lw + πw².
        let perimeter = 19.376_896_441_095_35;
        let added = perimeter * radius.powi(2) * (1.0 - PI / 4.0) + PI * radius.powi(3) * (5.0 / 3.0 - PI / 2.0);
        let expected = 800.0 + 0.3 * PI * 4.0 * 2.0 + added;
        assert!((measured.volume - expected).abs() < 2e-3, "{radius} mm: {} vs {expected}", measured.volume);
    }
}

#[test]
fn shallow_circle_boss_refuses_a_round_above_its_height() {
    let mut s = shallow_boss_on_plate("sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
    let error = s.execute("solid.fillet", &json!({"edges": [[4, 0, 2]], "radius": 0.6, "tangent_chain": true})).unwrap_err().to_string();
    // A circular boss already refused through the rail-misses-edge fit, which keeps a margin of
    // a thousand edge tolerances below the 0.3 mm height, so it names 0.29 mm.
    assert!(error.contains("the largest radius that fits is 0.29 mm"), "{error}");
    assert!(!error.contains("SMLib"), "{error}");
}

#[test]
fn shallow_ellipse_boss_round_keeps_its_fit_through_history() {
    let mut s = shallow_ellipse_boss_on_plate();
    run(&mut s, "parameters.add", json!({"name": "round_radius", "expression": "0.29 mm"}));
    let reply = run(&mut s, "solid.fillet", json!({"edges": [[4, 0, 2]], "radius": "round_radius", "tangent_chain": true}));
    let id = reply["feature"].as_u64().unwrap();
    let fitted = volume(&mut s);

    run(&mut s, "parameters.change", json!({"name": "round_radius", "expression": "0.6 mm"}));
    assert_shallow_boss_fillet_refusal(s.model.result(id).unwrap().error.as_deref().unwrap());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model.result(id).unwrap().error, None);
    assert!((volume(&mut s) - fitted).abs() < 1e-9);
    run(&mut s, "edit.redo", json!({}));
    assert_shallow_boss_fillet_refusal(s.model.result(id).unwrap().error.as_deref().unwrap());

    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut reopened = Session::new(crate::io::read_design(&bytes).unwrap());
    assert_shallow_boss_fillet_refusal(reopened.model.result(id).unwrap().error.as_deref().unwrap());
    run(&mut reopened, "timeline.edit", json!({"feature": id, "set": {"radius": "0.3 mm"}}));
    assert_eq!(reopened.model.result(id).unwrap().error, None);
    let error = reopened.execute("timeline.edit", &json!({"feature": id, "set": {"radius": "0.6 mm"}})).unwrap_err().to_string();
    assert_shallow_boss_fillet_refusal(&error);
    let error = reopened
        .execute(
            "timeline.redefine",
            &json!({"feature": id, "command": "solid.fillet", "params": {"edges": [[4, 0, 2]], "radius": 0.6, "tangent_chain": true}}),
        )
        .unwrap_err()
        .to_string();
    assert_shallow_boss_fillet_refusal(&error);
}

// ---- a concave round taller than its wall: the default carries the wall's plane on and grows
// the top face to meet the round; fit: keep_edge ends it on the wall's top edge, tangent to the
// floor only ----

/// A 20 x 20 plate, 2 thick (z from -2 to 0), with a rib 2 wide (x) and `h` high across it, its
/// ends flush with the plate's. The wall edges at its foot are [1, 0, 0] and [-1, 0, 0].
fn rib_on_plate(h: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10.0, -10.0], "p1": [10.0, 10.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "operation": "new", "direction": "negative", "body_name": "Main"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-1.0, -10.0], "p1": [1.0, 10.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": h, "operation": "join"}));
    s
}

/// What the keep-edge round adds per edge and mm of a wall `h` high at radius `r`: the section
/// between the wall, the floor and the circle of radius r tangent to the floor through the wall's
/// top edge, its centre c = sqrt(r^2 - (r - h)^2) from the wall. Integrated over the height, the
/// width the circle leaves at height z is c - sqrt(r^2 - (r - z)^2), which is
/// c h - (r^2 theta - (r - h) c) / 2 with theta = asin(c / r), the closed form
/// r c - (c (r - h) + r^2 theta) / 2 of the issue's figures.
fn keep_edge_section(r: f64, h: f64) -> f64 {
    let c = (r * r - (r - h) * (r - h)).sqrt();
    r * c - (c * (r - h) + r * r * (c / r).asin()) / 2.0
}

/// What the default round adds (the wall's plane carried on, the top face grown to meet it) per
/// edge and mm: the same region and the strip between the wall and the circle's top, (r - c) h.
fn carried_on_section(r: f64, h: f64) -> f64 {
    let c = (r * r - (r - h) * (r - h)).sqrt();
    keep_edge_section(r, h) + (r - c) * h
}

fn keep_edge(edges: serde_json::Value, r: f64) -> serde_json::Value {
    json!({"edges": edges, "radius": r, "fit": "keep_edge", "tangent_chain": false})
}

/// A constant fillet of `edges` with the default fit, the picked edges only.
fn concave_round(edges: serde_json::Value, r: f64) -> serde_json::Value {
    json!({"edges": edges, "radius": r, "tangent_chain": false})
}

#[test]
fn keep_edge_section_matches_the_issue_figures() {
    assert!((keep_edge_section(1.25, 1.0) - 0.3079642).abs() < 1e-7);
    assert!((carried_on_section(1.25, 1.0) - 0.3332194).abs() < 1e-7);
}

/// A single wall, the radius just over its height and well over it.
#[test]
fn keep_edge_round_on_a_single_wall_adds_the_circle_section() {
    for r in [1.02, 1.25, 2.0, 5.0] {
        let mut s = rib_on_plate(1.0);
        run(&mut s, "solid.fillet", keep_edge(json!([[1, 0, 0]]), r));
        let want = 840.0 + 20.0 * keep_edge_section(r, 1.0);
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-6, "R {r}: {got} vs {want}");
        let state = s.model.state();
        assert!(state.body("Main").unwrap().body.validity().is_empty());
    }
}

/// The same single wall with the default fit and with `reduce`: the round is tangent to the floor
/// and to the wall's plane carried on past its top, and the top face grows to meet it, as 0.54.0
/// built it (#24737 had both build the keep-edge round instead).
#[test]
fn the_default_round_on_a_single_wall_carries_the_wall_on() {
    for r in [1.02, 1.25, 2.0, 5.0] {
        for fit in [None, Some("reduce")] {
            let mut s = rib_on_plate(1.0);
            let mut round = concave_round(json!([[1, 0, 0]]), r);
            if let Some(fit) = fit {
                round["fit"] = json!(fit);
            }
            let out = run(&mut s, "solid.fillet", round);
            assert!(out.get("radius_applied").is_none_or(serde_json::Value::is_null), "R {r} {fit:?}: {out}");
            let want = 840.0 + 20.0 * carried_on_section(r, 1.0);
            let got = volume(&mut s);
            assert!((got - want).abs() < 1e-6, "R {r} {fit:?}: {got} vs {want}");
            assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "R {r} {fit:?}");
        }
    }
}

/// `fillet-low-wall-0.54.0.sc`, saved by 0.54.0: a 40 x 24 x 5 plate with a step 15 long and 1
/// high across it, the concave edge at the step's foot rounded 2 with the default fit. 0.54.0
/// carried the wall on: the round's axis at x = 17, z = 7, the step's top grown to
/// x = 17 - a, a = sqrt(2r - 1). Its section (r - a) + r a - (a (r - 1) + r^2 asin(a / r)) / 2
/// along 24 adds 18.5191 to the part's 5,160 mm3. It opens with that shape.
#[test]
fn a_round_past_a_low_wall_saved_by_0_54_0_opens_with_its_shape() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-low-wall-0.54.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(s.model.results.iter().all(|res| res.error.is_none()), "{:?}", s.model.results);
    let (r, a) = (2.0_f64, 3.0_f64.sqrt());
    let want = 5160.0 + 24.0 * ((r - a) + r * a - (a * (r - 1.0) + r * r * (a / r).asin()) / 2.0);
    assert!((want - 5178.5191).abs() < 1e-4, "{want}");
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
}

/// The same step rounded 2 with `fit: taper`: the round does not fit beside the 1 mm wall
/// without rolling onto its top edge, so it tapers to the room there, as 0.54.0 built it. 0.54.0
/// added 4.171806655787 mm3 (its CLI on `tools/low-wall/low-wall-taper.json`); #24737 had taper
/// take the edge-contact round as fitting and build it whole, 12.0883 mm3.
#[test]
fn a_tapered_round_past_a_low_wall_tapers_to_the_room() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 24, "height": 5, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 5], "length": 15, "width": 24, "height": 1, "operation": "join", "targets": ["Body1"]}));
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[15, 12, 5]], "radius": 2, "tangent_chain": false, "fit": "taper"}));
    let warning = s.model.results.last().and_then(|res| res.warning.clone()).unwrap_or_default();
    assert!(warning.contains("tapers to the room on 1 of 1 edges"), "{warning}");
    let added = volume(&mut s) - before;
    assert!((added - 4.171_806_655_787).abs() < 1e-4, "{added}");
}

/// Both edges of a rib in one fillet, apart: each round carries its side of the rib on as when
/// rounded alone, 840 + 2 * 20 * 0.3332194 mm3, with the default tangent chain too. keep_edge
/// rolls both onto the rib's top edges, 840 + 2 * 20 * 0.3079642 = 852.3185690 mm3, which #24737
/// built for the default too.
#[test]
fn both_edges_of_a_rib_in_one_fillet_carry_its_sides_on() {
    let want = 840.0 + 40.0 * carried_on_section(1.25, 1.0);
    let mut s = rib_on_plate(1.0);
    run(&mut s, "solid.fillet", concave_round(json!([[1, 0, 0], [-1, 0, 0]]), 1.25));
    assert!((volume(&mut s) - want).abs() < 1e-6, "{} vs {want}", volume(&mut s));
    let mut t = rib_on_plate(1.0);
    run(&mut t, "solid.fillet", json!({"edges": [[1, 0, 0], [-1, 0, 0]], "radius": 1.25}));
    assert!((volume(&mut t) - want).abs() < 1e-6, "{} vs {want}", volume(&mut t));
    let mut k = rib_on_plate(1.0);
    run(&mut k, "solid.fillet", keep_edge(json!([[1, 0, 0], [-1, 0, 0]]), 1.25));
    let got = volume(&mut k);
    assert!((got - 852.318_569_0).abs() < 1e-6, "{got}");
    assert!((got - (840.0 + 40.0 * keep_edge_section(1.25, 1.0))).abs() < 1e-9);
}

/// A 60 x 40 x 6 block (`Body1`) with each box `(corner, size)` of `cuts` cut from it.
fn cut_block(cuts: &[([f64; 3], [f64; 3])]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 6, "operation": "new"}));
    for (corner, size) in cuts {
        run(
            &mut s,
            "solid.box",
            json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "cut", "targets": ["Body1"]}),
        );
    }
    s
}

/// `Body1`'s flat faces facing up at `z`, by area, and its cylinders' origins.
fn tops_and_axes(s: &mut Session, z: f64) -> (Vec<f64>, Vec<[f64; 3]>) {
    let faces = run(s, "model.faces", json!({"body": "Body1"}));
    let faces = faces["faces"].as_array().unwrap();
    let up = |f: &serde_json::Value| f["plane_normal"][2].as_f64().is_some_and(|n| (n - 1.0).abs() < 1e-9);
    let at = |f: &serde_json::Value| f["centroid"][2].as_f64().is_some_and(|c| (c - z).abs() < 1e-9);
    let tops = faces.iter().filter(|f| up(f) && at(f)).map(|f| f["area"].as_f64().unwrap()).collect();
    let axes =
        faces.iter().filter(|f| f["surface_type"] == "cylinder").map(|f| [0, 1, 2].map(|i| f["cylinder"]["origin"][i].as_f64().unwrap())).collect();
    (tops, axes)
}

/// The run-over section at r 2 by a 1 mm wall, and the strip it grows the top face by.
fn run_over_2() -> (f64, f64) {
    (carried_on_section(2.0, 1.0), 2.0 - 3.0_f64.sqrt())
}

/// The block's top lowered 1 over its whole length between y = 8 and y = 32 (a slot): the floor
/// edges at its walls rounded 2 in one fillet, as each is alone: each carries its wall on, adds
/// the section along its 60 mm, grows its top face by the strip, and has its axis 2 from the
/// wall and 2 over the floor. With a convex upright corner of the block in the fillet as well,
/// that corner loses (4 - pi) r^2 / 4 along its 6 mm, as alone. #24737 rolled both rounds onto
/// the walls' top edges whenever the fillet held two edges.
#[test]
fn rounds_past_low_walls_in_one_fillet_carry_each_wall_on() {
    let (section, strip) = run_over_2();
    let slot = ([0.0, 8.0, 5.0], [60.0, 24.0, 1.0]);
    let mut s = cut_block(&[slot]);
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", concave_round(json!([[30, 8, 5], [30, 32, 5]]), 2.0));
    let added = volume(&mut s) - before;
    assert!((added - 120.0 * section).abs() < 1e-6, "{added}");
    assert!((added - 92.5956).abs() < 1e-4, "{added}");
    let (tops, axes) = tops_and_axes(&mut s, 6.0);
    assert_eq!(tops.len(), 2, "{tops:?}");
    assert!(tops.iter().all(|a| (a - (480.0 + 60.0 * strip)).abs() < 1e-6), "{tops:?}");
    for y in [10.0, 30.0] {
        assert!(axes.iter().any(|o| (o[1] - y).abs() < 1e-6 && (o[2] - 7.0).abs() < 1e-6), "{y}: {axes:?}");
    }
    assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()));

    let mut m = cut_block(&[slot]);
    let before = volume(&mut m);
    run(&mut m, "solid.fillet", concave_round(json!([[30, 8, 5], [0, 0, 3]]), 2.0));
    let added = volume(&mut m) - before;
    assert!((added - (60.0 * section - 6.0 * (4.0 - PI))).abs() < 1e-6, "{added}");
    assert!((added - 41.1474).abs() < 1e-4, "{added}");
}

/// The wall ends at another 1 mm wall in a concave corner: at one end (the top lowered from
/// x = 0 to 50, a notch) or at both (from x = 10 to 50, a pocket). The round carries its wall on
/// as where the wall ends open, and ends flat on the side walls: they gain no face, and the
/// round takes the place of the wall it covers, so the body keeps its face count. It adds the
/// section along its length, grows the top face by the strip along it, and has its axis 2 from
/// the wall and 2 over the floor. #24737 rolled it onto the wall's top edge; without that SMLib
/// refuses it there, as 0.54.0 did, and the wall carried on alone gives the round nothing to end
/// on above the side walls.
#[test]
fn a_round_past_a_low_wall_ending_at_a_low_wall_ends_flat_on_it() {
    let (section, strip) = run_over_2();
    for (x0, length, top, want) in [(0.0, 50.0, 1200.0, 38.5815), (10.0, 40.0, 1440.0, 30.8652)] {
        let mut s = cut_block(&[([x0, 8.0, 5.0], [length, 24.0, 1.0])]);
        let before = volume(&mut s);
        let faces = s.model.state().body("Body1").unwrap().body.face_count();
        run(&mut s, "solid.fillet", concave_round(json!([[30, 8, 5]]), 2.0));
        let added = volume(&mut s) - before;
        assert!((added - length * section).abs() < 1e-6, "{length}: {added}");
        assert!((added - want).abs() < 1e-4, "{length}: {added}");
        let (tops, axes) = tops_and_axes(&mut s, 6.0);
        assert_eq!(tops.len(), 1, "{length}: {tops:?}");
        assert!((tops[0] - (top + length * strip)).abs() < 1e-6, "{length}: {tops:?}");
        assert!(axes.iter().any(|o| (o[1] - 10.0).abs() < 1e-6 && (o[2] - 7.0).abs() < 1e-6), "{length}: {axes:?}");
        assert_eq!(s.model.state().body("Body1").unwrap().body.face_count(), faces, "{length}");
        assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{length}");
    }
}

/// `fillet-pocket-two-0.55.0.sc`, saved by a 0.55.0 build with #24737: the pocket of
/// [`a_round_past_a_low_wall_ending_at_a_low_wall_ends_flat_on_it`], both its long floor edges
/// rounded 2 in one fillet with the default fit, which that build rolled onto the walls' top
/// edges (40.2945 mm3 on the part's 13,440). It opens with both rounds carried on, the form the
/// default documents: 2 x 40 x 0.7716303 = 61.7304 mm3.
#[test]
fn a_pocket_round_saved_rolled_onto_its_walls_opens_with_them_carried_on() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-pocket-two-0.55.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(s.model.results.iter().all(|res| res.error.is_none()), "{:?}", s.model.results);
    let (section, strip) = run_over_2();
    let added = volume(&mut s) - 13440.0;
    assert!((added - 80.0 * section).abs() < 1e-6, "{added}");
    assert!((added - 61.7304).abs() < 1e-4, "{added}");
    let (tops, _) = tops_and_axes(&mut s, 6.0);
    assert!(tops.len() == 1 && (tops[0] - (1440.0 + 80.0 * strip)).abs() < 1e-6, "{tops:?}");
}

/// A wall as high as the radius, or higher, is rounded tangent to both faces, which adds
/// (1 - pi/4) r^2 per mm; so is it with keep_edge.
#[test]
fn a_wall_as_high_as_the_radius_gets_the_round_tangent_to_both_faces() {
    let want = 840.0 + 40.0 * (1.0 - PI / 4.0);
    for round in [concave_round(json!([[1, 0, 0], [-1, 0, 0]]), 1.0), keep_edge(json!([[1, 0, 0], [-1, 0, 0]]), 1.0)] {
        let mut s = rib_on_plate(1.0);
        run(&mut s, "solid.fillet", round);
        assert!((volume(&mut s) - want).abs() < 1e-6, "{} vs {want}", volume(&mut s));
    }
}

/// `fit: keep_edge` is saved by name and reloaded, undone and redone; without `fit` the fillet
/// saves none.
#[test]
fn keep_edge_is_saved_reloaded_undone_and_redone() {
    let mut s = rib_on_plate(1.0);
    let before = volume(&mut s);
    let out = run(&mut s, "solid.fillet", keep_edge(json!([[1, 0, 0]]), 1.25));
    let id = out["feature"].as_u64().unwrap();
    let after = volume(&mut s);
    assert!((after - (840.0 + 20.0 * keep_edge_section(1.25, 1.0))).abs() < 1e-6, "{after}");
    assert_eq!(saved_fillet(&s)["fit"], "keep_edge");
    assert!(run(&mut s, "timeline.inspect", json!({"feature": id}))["error"].is_null());

    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut reopened = Session::new(crate::io::read_design(&bytes).unwrap());
    assert!((volume(&mut reopened) - after).abs() < 1e-9);
    assert_eq!(saved_fillet(&reopened)["fit"], "keep_edge");

    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - before).abs() < 1e-9);
    run(&mut s, "edit.redo", json!({}));
    assert!((volume(&mut s) - after).abs() < 1e-9);
    let mut plain = rib_on_plate(1.0);
    run(&mut plain, "solid.fillet", concave_round(json!([[1, 0, 0]]), 1.25));
    assert!(saved_fillet(&plain).get("fit").is_none());
}

/// The last feature as saved: the fillet's own object.
fn saved_fillet(s: &Session) -> serde_json::Value {
    let mut saved: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let last = saved["features"].as_array_mut().unwrap().pop().unwrap();
    let fillet = if last.get("type").is_some() { last } else { last["kind"].clone() };
    assert_eq!(fillet["type"], "fillet");
    fillet
}

/// A top face that is curved (a cylinder about the rib's length) with the top edge straight: the
/// round meets the top edge, so the section is the same circle's. The rib's top bulges 0.2 over
/// the chord of 2.
#[test]
fn keep_edge_round_under_a_curved_top_face() {
    let (h, sag, r) = (1.0_f64, 0.2_f64, 1.25_f64);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10.0, -10.0], "p1": [10.0, 10.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "operation": "new", "direction": "negative", "body_name": "Main"}));
    // The rib's section in the plane through y = 10 (x right, z up), run along -y over 20.
    let rc = (1.0 + sag * sag) / (2.0 * sag);
    let zc = h + sag - rc;
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-1.0, 0.0], [1.0, 0.0], [1.0, h]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0.0, zc], "start": [1.0, h], "end": [-1.0, h]}));
    run(&mut s, "sketch.line", json!({"points": [[-1.0, h], [-1.0, 0.0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "join"}));
    let segment = rc * rc * ((rc - sag) / rc).acos() - (rc - sag) * 1.0;
    let rib = (2.0 * h + segment) * 20.0;
    let joined = volume(&mut s);
    assert!((joined - (800.0 + rib)).abs() < 1e-6, "{joined} vs {}", 800.0 + rib);
    run(&mut s, "solid.fillet", keep_edge(json!([[1, 0, 0], [-1, 0, 0]]), r));
    let want = joined + 40.0 * keep_edge_section(r, h);
    assert!((volume(&mut s) - want).abs() < 1e-6, "{} vs {want}", volume(&mut s));
}

/// A ring (radius 13 to 14, 2 thick) with a tab `h` high over 0.8 rad across it, radial side
/// walls, its ends on the ring's own cylinders; the pick on the foot of one side wall.
fn ring_tab(h: f64) -> (Session, [f64; 3]) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 14}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 13}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "operation": "new", "direction": "negative", "body_name": "Main"}));
    let (c4, s4) = (0.4_f64.cos(), 0.4_f64.sin());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[13.0 * c4, 13.0 * s4], [14.0 * c4, 14.0 * s4]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [14.0 * c4, -14.0 * s4], "end": [14.0 * c4, 14.0 * s4]}));
    run(&mut s, "sketch.line", json!({"points": [[14.0 * c4, -14.0 * s4], [13.0 * c4, -13.0 * s4]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [13.0 * c4, -13.0 * s4], "end": [13.0 * c4, 13.0 * s4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": h, "operation": "join"}));
    (s, [13.5 * c4, 13.5 * s4, 0.0])
}

/// What [`ring_tab`]'s round with keep_edge adds: it is cut by the ring's cylinders. At a distance
/// x from the wall's plane, which passes through the ring's axis, the ring is
/// sqrt(14^2 - x^2) - sqrt(13^2 - x^2) long, so the round adds the integral over its section
/// (x from 0 to c - sqrt(r^2 - (r - z)^2) at height z) of that length.
fn ring_tab_keep_edge_added(r: f64, h: f64) -> f64 {
    let c = (r * r - (r - h) * (r - h)).sqrt();
    let prim = |rho: f64, x: f64| 0.5 * (x * (rho * rho - x * x).sqrt() + rho * rho * (x / rho).asin());
    let n = 20000;
    (0..n)
        .map(|i| {
            let z = h * (i as f64 + 0.5) / n as f64;
            let w = c - (r * r - (r - z) * (r - z)).sqrt();
            prim(14.0, w) - prim(13.0, w)
        })
        .sum::<f64>()
        * h
        / n as f64
}

#[test]
fn keep_edge_round_between_curved_ends() {
    let (r, h) = (1.02_f64, 1.0_f64);
    let (mut s, at) = ring_tab(h);
    let joined = volume(&mut s);
    run(&mut s, "solid.fillet", keep_edge(json!([at]), r));
    let added = ring_tab_keep_edge_added(r, h);
    let got = volume(&mut s) - joined;
    assert!((got - added).abs() < 1e-5, "{got} vs {added}");
    let state = s.model.state();
    assert!(state.body("Main").unwrap().body.validity().is_empty());
}

/// [`ring_tab`]'s round with the default fit: the tab's wall ends on the ring's cylinders, so it
/// cannot be carried on, and SMLib builds the round only rolled onto the wall's top edge. That
/// round stands, as keep_edge builds it, and the warning names its edge and keep_edge. 0.54.0
/// refused it; #24737 built it with no warning.
#[test]
fn a_round_past_a_low_wall_that_cannot_be_carried_on_ends_on_its_top_edge_with_a_warning() {
    let (r, h) = (1.02_f64, 1.0_f64);
    let (mut s, at) = ring_tab(h);
    let joined = volume(&mut s);
    run(&mut s, "solid.fillet", concave_round(json!([at]), r));
    let warning = s.model.results.last().and_then(|res| res.warning.clone()).unwrap_or_default();
    assert!(warning.contains("the round of the edge at (12.434323, 5.257148, 0)"), "{warning}");
    assert!(warning.contains("rolls onto the sharp edge of the face beside it"), "{warning}");
    assert!(warning.contains("as fit: keep_edge builds it"), "{warning}");
    let got = volume(&mut s) - joined;
    let added = ring_tab_keep_edge_added(r, h);
    assert!((got - added).abs() < 1e-5, "{got} vs {added}");
    assert!(s.model.state().body("Main").unwrap().body.validity().is_empty());
}

/// the round is cut by an opening in the floor, as the ordinary round is, not added over
/// it. A cut `depth` through the plate (z from -2 to 0) leaves the plate's top with a hole.
fn cut_through(s: &mut Session, sketch: impl FnOnce(&mut Session)) {
    run(s, "sketch.create", json!({"plane": "XY"}));
    sketch(s);
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 5, "operation": "cut", "direction": "negative"}));
}

/// Area of the round's section over x in [x0, x1] from the wall (the wall at x = 0, c as in
/// `keep_edge_section`): the section's height at distance x is the circle's z(x) = r - sqrt(r^2 -
/// (c - x)^2) for x < c.
fn section_between(r: f64, h: f64, x0: f64, x1: f64) -> f64 {
    let c = (r * r - (r - h) * (r - h)).sqrt();
    let n = 200_000;
    (0..n)
        .map(|i| {
            let x = x0 + (x1 - x0) * (i as f64 + 0.5) / n as f64;
            if x >= c { 0.0 } else { r - (r * r - (c - x) * (c - x)).sqrt() }
        })
        .sum::<f64>()
        * (x1 - x0)
        / n as f64
}

#[test]
fn keep_edge_round_is_cut_by_a_hole_in_the_floor() {
    for r in [1.25, 3.0] {
        let h = 1.0;
        // A through hole of radius 0.8 centred 1 mm from the wall (x = 1) at y = 8: the round's
        // section there is x in [1, 1 + c]; the hole removes, per y, the chord of the circle.
        let mut s = rib_on_plate(h);
        cut_through(&mut s, |s| {
            run(s, "sketch.circle.center", json!({"center": [2.0, 8.0], "radius": 0.8}));
        });
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", keep_edge(json!([[1, 0, 0]]), r));
        let added = volume(&mut s) - before;
        // Integrate over y the section area for x in the hole's span at y removed.
        let n = 4000;
        let mut lost = 0.0;
        for i in 0..n {
            let y = 7.2 + 1.6 * (i as f64 + 0.5) / n as f64;
            let half = (0.64_f64 - (y - 8.0) * (y - 8.0)).max(0.0).sqrt();
            lost += section_between(r, h, 2.0 - half - 1.0, 2.0 + half - 1.0).max(0.0) * 1.6 / n as f64;
        }
        let want = 20.0 * keep_edge_section(r, h) - lost;
        assert!((added - want).abs() < 2e-3, "R {r}: {added} vs {want}");
        assert!(added < 20.0 * keep_edge_section(r, h) - 1e-3, "R {r}: the hole is bridged");
    }
}

#[test]
fn keep_edge_round_is_cut_by_a_slot_and_a_partial_hole() {
    let (r, h) = (1.25_f64, 1.0_f64);
    let c = (r * r - (r - h) * (r - h)).sqrt();
    // A slot across the whole round's reach, 2 long in y at x from 1.2 to 3: the round's section
    // beyond x = 1.2 is removed over those 2 mm.
    let mut s = rib_on_plate(h);
    cut_through(&mut s, |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [1.2, 5.0], "p1": [3.0, 7.0]}));
    });
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", keep_edge(json!([[1, 0, 0]]), r));
    let want = 20.0 * keep_edge_section(r, h) - 2.0 * section_between(r, h, 0.2, c);
    assert!((volume(&mut s) - before - want).abs() < 2e-3, "{} vs {want}", volume(&mut s) - before);
    // A slot from x = 1.5 (0.5 from the wall) takes the section beyond 0.5 over its 2 mm.
    let mut s = rib_on_plate(h);
    cut_through(&mut s, |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [1.5, -3.0], "p1": [4.0, -1.0]}));
    });
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", keep_edge(json!([[1, 0, 0]]), r));
    let want = 20.0 * keep_edge_section(r, h) - 2.0 * section_between(r, h, 0.5, c);
    assert!((volume(&mut s) - before - want).abs() < 2e-3, "{} vs {want}", volume(&mut s) - before);
}

/// a plate with a rib whose right wall leans back at `theta` degrees to the floor (inside the
/// rib), `h` high, 20 long, the right wall's foot edge at (1.5, 0, 0).
fn leaning_rib(theta: f64, h: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10.0, -10.0], "p1": [10.0, 10.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "operation": "new", "direction": "negative", "body_name": "Main"}));
    let d = h / theta.to_radians().tan();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-1.5, 0.0], [1.5, 0.0], [1.5 - d, h], [-1.5 + d, h]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "join"}));
    s
}

/// What the ordinary round adds per mm where the faces meet at `alpha` (radians, in the air): the
/// corner's area R^2 (cot(alpha/2) - (pi - alpha)/2).
fn ordinary_section(r: f64, alpha: f64) -> f64 {
    r * r * (1.0 / (alpha / 2.0).tan() - (PI - alpha) / 2.0)
}

/// Where the ordinary round's contact line is on the wall, the round is the ordinary round with
/// the default fit and with keep_edge: the closed form. The wall's height `h` is under R but at least R (1 + cos alpha) (the height of
/// the ordinary round's contact line on the wall, R / tan(alpha/2) along it), so the ordinary round
/// fits. The last case is the contact line at the top edge itself.
#[test]
fn the_round_is_the_ordinary_round_where_that_fits() {
    let r = 2.0;
    // (angle of the wall to the floor inside the rib, height); the faces' angle in the air is
    // 180 - theta degrees.
    for (theta, h) in [(45.0_f64, 1.0), (80.0, 1.8), (85.0, 1.9), (80.0, 2.0 * (1.0 + (100.0_f64).to_radians().cos()))] {
        let alpha = (180.0 - theta).to_radians();
        let mut base = leaning_rib(theta, h);
        let before = volume(&mut base);
        run(&mut base, "solid.fillet", concave_round(json!([[1.5, 0, 0]]), r));
        let ordinary = volume(&mut base);
        let want = before + 20.0 * ordinary_section(r, alpha);
        assert!((ordinary - want).abs() < 1e-6 * want, "{theta} deg: default {ordinary} vs {want}");
        let mut s = leaning_rib(theta, h);
        run(&mut s, "solid.fillet", keep_edge(json!([[1.5, 0, 0]]), r));
        let kept = volume(&mut s);
        assert!((kept - ordinary).abs() < 1e-9, "{theta} deg h {h}: keep_edge {kept} vs default {ordinary}");
    }
}

/// What the keep-edge round adds per mm on a wall leaning back (the faces meet at `alpha` radians
/// in the air, a wall `h` high, its top edge at x = tx = -h / tan(theta) from the foot): the
/// circle of radius r tangent to the floor through (tx, h), centre (tx + c, r),
/// c = sqrt(r^2 - (r - h)^2), and the area between the wall, the floor and the arc: the integral
/// over z from 0 to h of (arc x at z) minus (wall x at z).
fn leaning_keep_edge_section(r: f64, h: f64, theta: f64) -> f64 {
    let tx = -h / theta.to_radians().tan();
    let c = (r * r - (r - h) * (r - h)).sqrt();
    let n = 400_000;
    (0..n)
        .map(|i| {
            let z = h * (i as f64 + 0.5) / n as f64;
            let arc = tx + c - (r * r - (r - z) * (r - z)).sqrt();
            arc + z / theta.to_radians().tan()
        })
        .sum::<f64>()
        * h
        / n as f64
}

/// just below the threshold on a wall leaning back, part of the keep-edge round stands over
/// the wall's foot, beyond the floor's outline; the wall bounds it, not the floor.
#[test]
fn keep_edge_round_on_a_wall_leaning_back_is_whole() {
    let r = 2.0_f64;
    for (theta, h) in [(80.0_f64, 0.4121759_f64), (60.0, 0.249)] {
        let mut s = leaning_rib(theta, h);
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", keep_edge(json!([[1.5, 0, 0]]), r));
        let want = 20.0 * leaning_keep_edge_section(r, h, theta);
        let got = volume(&mut s) - before;
        assert!((got - want).abs() < 2e-3, "{theta} deg: {got} vs {want}");
    }
}

/// a shaft along x (radius 4 for x in [0, 6], radius 2 for x in [-8, 0]) with a flat
/// cutting away everything below y = -d; the inside corner of the shoulder x = 0 is a circle of
/// radius 2 that the flat opens, and the seam of the radius 2 cylinder (at +z) splits what is
/// left in two unequal pieces.
fn flatted_shaft(d: Option<f64>) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[6, 0], [6, 4], [0, 4], [0, 2], [-8, 2], [-8, 0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"axis": {"origin": [0, 0, 0], "dir": [1, 0, 0]}, "angle": "360 deg", "operation": "new", "body_name": "Main"}),
    );
    if let Some(d) = d {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [-9, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [-d, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 16, "direction": "positive", "operation": "cut"}));
    }
    s
}

/// the default round, and keep_edge, match the issue's closed-form table on all of the circle's
/// edges, in every row (to 1e-7).
#[test]
fn the_default_round_on_a_circle_split_by_a_flat_matches_the_closed_form_table() {
    let rows = [
        (None, 403.159_751_6),
        (Some(1.0), 279.847_524_5),
        (Some(1.5), 315.124_776_1),
        (Some(1.8), 333.687_001_2),
        (Some(1.88), 338.122_500_4),
        (Some(1.9), 339.184_922_1),
        (Some(1.95), 341.740_333_7),
    ];
    for (d, want) in rows {
        for pick in [[0.0, 2.0, 0.0], [0.0, 0.0, 2.0]] {
            let mut plain = flatted_shaft(d);
            run(&mut plain, "solid.fillet", json!({"edges": [pick], "radius": 0.6, "tangent_chain": true}));
            let mut kept = flatted_shaft(d);
            run(&mut kept, "solid.fillet", json!({"edges": [pick], "radius": 0.6, "tangent_chain": true, "fit": "keep_edge"}));
            let (p, k) = (volume(&mut plain), volume(&mut kept));
            assert!((p - want).abs() < 1e-6, "d {d:?} pick {pick:?}: default {p} vs {want}");
            assert!((k - want).abs() < 1e-6, "d {d:?} pick {pick:?}: keep_edge {k} vs {want}");
        }
    }
}

/// without the tangent chain, a pick on either piece of the circle rounds the whole circle: the
/// cylinder's seam alone splits it, and the seam is no edge of the part (the d = 1.9 row of the
/// closed-form table above).
#[test]
fn the_default_round_without_the_chain_rounds_the_whole_circle_that_the_seam_alone_splits() {
    for pick in [[0.0, 2.0, 0.0], [0.0, -1.0, 1.732_050_8]] {
        let mut s = flatted_shaft(Some(1.9));
        run(&mut s, "solid.fillet", json!({"edges": [pick], "radius": 0.6, "tangent_chain": false}));
        let got = volume(&mut s);
        assert!((got - 339.184_922_1).abs() < 1e-6, "pick {pick:?}: {got} vs 339.1849221");
    }
}

// ---- chamfer of a rim cut by a torus groove ----

/// A cylinder of radius 10 and height 8 on the XY plane, axis Z.
fn rim_cylinder(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 10, "height": 8, "base": [0, 0, 0], "axis": "Z", "body_name": "B"}));
}

fn step(s: &mut Session, id: &str, p: serde_json::Value) -> Result<(), String> {
    s.execute(id, &p).map(|_| ()).map_err(|e| format!("{id}: {e}"))
}

fn no_feature_error(s: &Session) -> Result<(), String> {
    let err = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect::<Vec<_>>().join("; ");
    if err.is_empty() { Ok(()) } else { Err(err) }
}

/// A torus groove: a circle of radius `tube` at `center` on the YZ plane, revolved a full turn
/// about the line through `[0, 0, axis_z]` along Y.
fn cut_torus_groove(s: &mut Session, tube: f64, center: [f64; 2], axis_z: f64) -> Result<(), String> {
    step(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}))?;
    step(s, "sketch.circle.center", json!({"center": center, "radius": tube}))?;
    step(s, "sketch.finish", json!({}))?;
    step(s, "solid.revolve", json!({"axis": {"origin": [0, 0, axis_z], "dir": [0, 1, 0]}, "angle": "360 deg", "operation": "cut"}))?;
    no_feature_error(s)
}

/// The cylinder of `rim_cylinder` with a torus groove (tube radius 2.5, centre circle of radius
/// 14 about the line x = 0, z = 18 along Y) cut through its top, then the two pieces of top rim
/// on either side of the groove chamfered by `distance` (picks at y = +10 and y = -10).
///
/// The expected volumes below are derived, not read from the kernel or from chamfering the rim
/// first. A chamfer is the cut that takes equal distances along the two faces at the edge, at
/// 45 degrees: with r the distance from the cylinder's axis, it removes the points of the
/// cylinder where r + z > 18 - distance (the cone through (r, z) = (10 - distance, 8) and
/// (10, 8 - distance)). The groove has already removed its own material, and the chamfer
/// removes exactly the cone region that is still there, so the solid is the cylinder less the
/// union of the groove's torus and that cone region.
///
/// Take the vertical line through (x, y). The solid on it is the interval 0 <= z <= zt, with
/// zt = min(8, 18 - distance - r), r = sqrt(x^2 + y^2), less the torus. The torus is the set
/// where (sqrt(x^2 + (18 - z)^2) - 14)^2 + y^2 <= 2.5^2; for |y| < 2.5 put w = sqrt(2.5^2 - y^2)
/// and u = 18 - z, and it is u1 <= u <= u2 with u1 = sqrt((14 - w)^2 - x^2) and
/// u2 = sqrt((14 + w)^2 - x^2) (real over the whole cylinder, |x| <= 10). In u the solid is
/// 18 - zt <= u <= 18, so the length of the line inside the solid is
/// zt - max(0, min(18, u2) - max(18 - zt, u1)), and for |y| >= 2.5 it is zt. The volume is the
/// integral of that length over the disc x^2 + y^2 <= 100, the sum of the slice areas at
/// constant y: each slice is the rectangle |x| <= sqrt(100 - y^2), 0 <= z <= 8 with its top
/// corners cut by the chamfer cone and the band 14 - w <= sqrt(x^2 + (18 - z)^2) <= 14 + w taken
/// out. The band overlaps the chamfer corner near the rim, where the groove leaves it, and
/// that overlap is bounded by a conic and a circle, so the slice area has no elementary closed
/// form and there is one integral that is evaluated numerically, not a formula.
///
/// The integral was evaluated before the kernel was run on this shape, by an adaptive 15-point
/// Gauss-Kronrod rule in each variable, with the places where the line's structure changes
/// (the kinks of the integrand) found by scanning and bisection and used as panel ends, and
/// substitutions (y = 2.5 sin, y = 10 sin) that remove the square-root ends. Done twice, in
/// the two orders (y outside and x inside, then x outside and y inside), the two results
/// agree to 3e-9 mm^3 at every distance; the values are given to 1e-7. Without any chamfer the
/// same integral gives 2126.5202469 (800 pi less the groove, 386.7538760 mm^3), and the
/// chamfer removes from that: the whole corner ring is pi d^2 (10 - d/3) (0.3: 2.79916,
/// 0.6: 11.08354, 1: 30.36873, 2: 117.28613 mm^3), less the part of it the groove had already
/// taken (0.3: 0.45441, 0.6: 1.81469, 1: 5.02007, 2: 19.66133 mm^3), giving the values below.
#[test]
fn groove_then_chamfer_tube_2_5_has_the_derived_volume() {
    // (distance, volume of the grooved cylinder after the rim chamfer)
    let rows = [(0.3, 2_124.175_494_4), (0.6, 2_117.251_394_5), (1.0, 2_101.171_591_2), (2.0, 2_028.895_447_4)];
    let mut lines = Vec::new();
    for (distance, want) in rows {
        let mut s = Session::default();
        rim_cylinder(&mut s);
        let built = cut_torus_groove(&mut s, 2.5, [0.0, 4.0], 18.0).and_then(|()| {
            step(&mut s, "solid.chamfer", json!({"edges": [[0, 10, 8], [0, -10, 8]], "distance": distance}))?;
            no_feature_error(&s)
        });
        match built {
            Err(e) => lines.push(format!("distance {distance}: FAIL {e}")),
            Ok(()) => {
                let got = volume(&mut s);
                // `want` is the integral in the doc comment, known to 1e-7 (its two orders agree to
                // 3e-9). 1e-2 mm^3 is far above that and above rounding in the kernel's own volume,
                // and far below what it must catch: the smallest chamfer, 0.3, removes 2.34475 mm^3
                // in two equal pieces, so a missing piece is off by 1.17.
                if (got - want).abs() < 1e-2 {
                    lines.push(format!("distance {distance}: passed"));
                } else {
                    lines.push(format!("distance {distance}: FAIL volume {got}, derived {want} (difference {})", got - want));
                }
            }
        }
    }
    assert!(!lines.iter().any(|l| l.contains("FAIL")), "{}", lines.join("\n"));
}

/// [T-4812](https://tickets.solidcraft.io/t/4812): a block with its long top edges rounded, cut
/// through by a periodic spline that leaves a sliver ("Body1"), and the sliver's rim rounded 2 mm
/// with Certify geometry off (the design as filed). The rim is one tangent chain of four edges:
/// two straight ones on the flat top, whose rounds are built exactly (an arc in two rational
/// spans), and two along the first rounds, kept as their definitions (an arc in one span). Where
/// an exact round meets the next one, the section they share was trimmed on the exact round by a
/// UV line that lies on the same arc but at other parameters: up to 0.15 mm from the edge's point
/// at the same parameter. The display plan left that face out, so the part showed a hole where
/// the round should be. The rim builds, the body passes the check, and every face meshes.
#[test]
fn a_sliver_rim_rounded_with_certify_off_meshes_every_face() {
    solidcraft_kernel::rigor::following_designs(|| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/t4812-spline-cut-sliver-rim-round.sc");
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
        let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let state = s.model.state();
        let body = &state.body("Body1").unwrap().body;
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        // the sliver's top, its spline wall, the two first rounds and the rim's four rounds
        assert_eq!(body.face_count(), 8);
        let plan = body.mesh_plan(&solidcraft_kernel::display_tolerance(body.size())).unwrap();
        let meshed = plan.faces_with_triangles(body.face_count());
        assert!(meshed.iter().all(|&m| m), "faces left out of the mesh: {meshed:?}");
    });
}
