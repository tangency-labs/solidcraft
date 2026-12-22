//! #1080: a fillet or chamfer running past the faces beside its edge into an opening is built
//! as if the faces went on and cut by the opening (the blend-overflow decision, 237f0ae74), so it
//! never bridges it; one that stops short builds as it always did.

use cad_geom::det::DetMath;
use std::f64::consts::PI;
use std::path::Path;

use solidcraft_derive::json;
#[cfg(feature = "solidcore")]
use solidcraft_kernel::api::DisplayPlan as _;

use super::{rel, run, volume};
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

/// #12906: a window 30 mm wide cut through a wall 3 mm thick. The chamfer of the window's top
/// edge runs across the window's top face, which is as wide as the wall is thick, so 3 mm fits
/// and a wider one would leave the wall through its far side. It failed inside the blend
/// (status 1001), naming no size. It is refused as too large, naming a distance that builds:
/// the wall's 3 mm, or the few micrometres more the kernel's tolerance lets through.
#[test]
fn an_equal_chamfer_wider_than_its_wall_is_refused_naming_the_largest_that_fits() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 3, "height": 180}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 5, "height": 150, "corner": [35, -1, 15], "operation": "cut"}));
    let edge = json!([[50, 0, 165]]);
    let mut fits = 0.0;
    for d in [4.0, 8.0] {
        let e = s.execute("solid.chamfer", &json!({"edges": edge, "distance": d})).unwrap_err().to_string();
        assert!(!e.contains("1001"), "{d}: {e}");
        assert!(e.contains("the chamfer is larger than the faces beside its edges allow"), "{d}: {e}");
        let named: f64 = e
            .split_once("the largest distance that fits is ")
            .and_then(|(_, rest)| rest.split_once(" mm"))
            .and_then(|(n, _)| n.parse().ok())
            .unwrap_or_else(|| panic!("{d}: no distance named: {e}"));
        assert!((3.0..3.01).contains(&named), "{d}: {named}: {e}");
        fits = named;
    }
    // 100 x 3 x 180 less the window's 30 x 3 x 150
    assert!((volume(&mut s) - 40500.0).abs() < 1e-6, "the part stays as it was");
    run(&mut s, "solid.chamfer", json!({"edges": edge, "distance": fits}));
}

/// #25210: a periodic spline plate 1 mm thick shelled to a 0.24 mm wall, the upper rim of its
/// sealed cavity chamfered 0.2 mm, with Certify geometry off. The fast run fails inside the blend
/// (status 1001), and refusing that as too large (#12906) named 0.167 mm and ended the feature
/// before its certified run, which builds the chamfer. The failure is left to that run, for an
/// equal chamfer and a two-sided one alike, and both build as they do with Certify geometry on.
#[test]
fn a_chamfer_the_fast_run_fails_inside_the_blend_builds_in_its_certified_run() {
    let outline = [[500.0, 0.0], [379.0, 75.7], [0.0, 90.0], [-379.0, 75.7], [-500.0, 0.0], [-329.0, -65.7], [0.0, -110.0], [329.0, -65.7]];
    solidcraft_kernel::rigor::following_designs(|| {
        for (scale, want) in [(1.0, 77374.4834), (0.3, 7027.5780), (0.1, 801.0401)] {
            let points: Vec<[f64; 2]> = outline.iter().map(|p| [p[0] * scale, p[1] * scale]).collect();
            let edge = json!([[0.0, -110.0 * scale + 0.24, 0.76]]);
            for two_sided in [false, true] {
                let mut s = Session::default();
                run(&mut s, "document.certify_geometry", json!({"on": false}));
                run(&mut s, "sketch.create", json!({"plane": "XY"}));
                run(&mut s, "sketch.spline.fit_point", json!({"periodic": true, "points": points}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"distance": 1, "operation": "new", "body_name": "Part"}));
                run(&mut s, "solid.shell", json!({"faces": [], "thickness": 0.24, "body": "Part"}));
                let chamfer =
                    if two_sided { json!({"edges": edge, "distance": 0.2, "distance2": 0.2}) } else { json!({"edges": edge, "distance": 0.2}) };
                run(&mut s, "solid.chamfer", chamfer);
                assert_eq!(chamfer_error(&s), None, "scale {scale}, two-sided: {two_sided}");
                let v = volume(&mut s);
                assert!((v - want).abs() < 1e-2, "scale {scale}, two-sided: {two_sided}: {v}, want {want}");
            }
        }
    });
}

/// The same plate beside a 10 x 10 x 1 block, one chamfer on an edge of each: the two bodies are
/// blended on their own threads, and the plate's thread is inside the fast run's certified-retry
/// scope as well, its failure left to the certified run (#25210).
#[test]
fn a_chamfer_over_two_bodies_leaves_the_fast_runs_blend_failure_to_its_certified_run() {
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        run(&mut s, "document.certify_geometry", json!({"on": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 1, "corner": [600, 0, 0]}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(
            &mut s,
            "sketch.spline.fit_point",
            json!({"periodic": true, "points": [[500, 0], [379, 75.7], [0, 90], [-379, 75.7], [-500, 0], [-329, -65.7], [0, -110], [329, -65.7]]}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 1, "operation": "new", "body_name": "Part"}));
        run(&mut s, "solid.shell", json!({"faces": [], "thickness": 0.24, "body": "Part"}));
        run(&mut s, "solid.chamfer", json!({"edges": [[605, 0, 1], [0, -109.76, 0.76]], "distance": 0.2}));
        assert_eq!(chamfer_error(&s), None);
        // The plate's 77374.4834 and the block's 100 less its 0.2 mm chamfer along 10 mm.
        let v = volume(&mut s);
        assert!((v - 77474.2834).abs() < 1e-2, "{v}");
    });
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
        // 3, the full round, a radius solidcore built the rounds at
        assert!(e.contains("it builds at a radius of 3 mm"), "{r}: {e}");
        assert!(e.contains("allow, at the edge at ("), "{r}: {e}");
        assert_eq!(e.matches("it builds at").count(), 1, "{r}: {e}");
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
    assert!(e.contains("it builds at a radius of 2 mm"), "{e}");
    assert!((volume(&mut s) - 3200.0).abs() < 1e-6, "the part stays as it was");
}

/// #15984: a 42.2 x 30.2 plate 4 thick with R4 corners and two 3.2 mm square holes, one by a
/// corner at (-17, -11) and one beside it, its outline and both holes' top edges chamfered
/// together. 0.8 mm was refused with "retained band interval outside exact arithmetic range":
/// the check for parallel bands across the top face squared expansions out of range. It is
/// refused as too large, naming the largest that fits. The corner hole's outer corner is
/// 1.5 √2 from the R4 arc's centre, so 4 − 1.5 √2 from the arc. The hole's mitred chamfer
/// reaches d √2 along that diagonal and the outline's d in from the arc. The two meet at
/// d = (4 − 1.5 √2) / (1 + √2) = 0.77818, named rounded down. Below it the chamfers build.
/// The outline (perimeter P = 2 (42.2 + 30.2) − 32 + 8π, offset inwards with corners whose
/// turning totals 2π) takes off P d²/2 − π d³/3. Each hole (perimeter 12.8, offset outwards
/// with four mitred corners) takes off 12.8 d²/2 + 4 d³/3.
#[test]
fn chamfering_a_plate_and_a_hole_by_its_round_corner_too_far_names_the_largest_that_fits() {
    for neighbour in [[-8.5, -11.0], [-17.0, -5.5]] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
        run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-21.1, -15.1], "p1": [21.1, 15.1], "radius": 4}));
        let mut edges = vec![json!([0, -15.1, 4]), json!([21.1, 0, 4]), json!([0, 15.1, 4]), json!([-21.1, 0, 4])];
        let c = 19.928427;
        edges.extend([[c, -c + 6.0], [c, c - 6.0], [-c, c - 6.0], [-c, -c + 6.0]].map(|[x, y]| json!([x, y, 4])));
        for [x, y] in [[-17.0, -11.0], neighbour] {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x - 1.6, y - 1.6], "p1": [x + 1.6, y + 1.6]}));
            edges.extend([[x, y - 1.6], [x - 1.6, y], [x, y + 1.6], [x + 1.6, y]].map(|[x, y]| json!([x, y, 4])));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 4}));
        let plate = (42.2 * 30.2 - (4.0 - PI) * 16.0 - 2.0 * 3.2 * 3.2) * 4.0;
        assert!((volume(&mut s) - plate).abs() < 1e-6, "{neighbour:?}: {}", volume(&mut s));
        let limit = (4.0 - 1.5 * 2f64.sqrt()) / (1.0 + 2f64.sqrt());
        assert!((limit - 0.77818).abs() < 1e-5, "{limit}");
        let e = s.execute("solid.chamfer", &json!({"edges": edges, "distance": 0.8})).unwrap_err().to_string();
        assert!(e.contains("the largest distance that fits is 0.7781 mm"), "{neighbour:?}: {e}");
        assert!((volume(&mut s) - plate).abs() < 1e-6, "{neighbour:?}: the part stays as it was");
        let d = 0.778;
        run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": d}));
        let perimeter = 2.0 * (42.2 + 30.2) - 32.0 + 8.0 * PI;
        let outline = perimeter * d * d / 2.0 - PI * d * d * d / 3.0;
        let hole = 12.8 * d * d / 2.0 + 4.0 * d * d * d / 3.0;
        let want = plate - outline - 2.0 * hole;
        assert!((volume(&mut s) - want).abs() < 1e-6 * want, "{neighbour:?}: {} vs {want}", volume(&mut s));
    }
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
    assert!(error.contains("it builds at a radius of 0.3 mm"), "{error}");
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
        let added = perimeter * radius.det_powi(2) * (1.0 - PI / 4.0) + PI * radius.det_powi(3) * (5.0 / 3.0 - PI / 2.0);
        let expected = 800.0 + 0.3 * PI * 4.0 * 2.0 + added;
        assert!((measured.volume - expected).abs() < 2e-3, "{radius} mm: {} vs {expected}", measured.volume);
    }
}

#[test]
fn shallow_circle_boss_refuses_a_round_above_its_height() {
    let mut s = shallow_boss_on_plate("sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
    let error = s.execute("solid.fillet", &json!({"edges": [[4, 0, 2]], "radius": 0.6, "tangent_chain": true})).unwrap_err().to_string();
    // A circular boss already refused through the rail-misses-edge fit, whose estimate keeps a
    // margin of a thousand edge tolerances below the 0.3 mm height (0.29 mm). The radius named is
    // the one next under the height that "reduce to fit" takes (it steps by 0.0001 mm for a
    // 0.6 mm round), which builds: 0.2999 mm (#27832: the refusal named 0.29 mm and reduce then
    // built a larger radius).
    assert!(error.contains("it builds at a radius of 0.2999 mm"), "{error}");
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

// ---- a concave round taller than its wall: a new fillet (`overflow: keep_edges`) ends it on the
// wall's top edge, tangent to the floor only (the edge-contact round), as does a fillet saved
// before (`roll_past_keep_wall_edges`); rolling past (`roll_past`), it carries the wall's plane on
// and grows the top face to meet the round, alone in its fillet or with other edges; over an
// opening in the floor, under a curved top, and where the wall can't be carried on otherwise, it
// ends on the wall's top edge, with a warning that names its edge ----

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

/// What the edge-contact round adds per edge and mm of a wall `h` high at radius `r`: the section
/// between the wall, the floor and the circle of radius r tangent to the floor through the wall's
/// top edge, its centre c = sqrt(r^2 - (r - h)^2) from the wall. Integrated over the height, the
/// width the circle leaves at height z is c - sqrt(r^2 - (r - z)^2), which is
/// c h - (r^2 theta - (r - h) c) / 2 with theta = asin(c / r), the closed form
/// r c - (c (r - h) + r^2 theta) / 2 of the issue's figures.
fn edge_contact_section(r: f64, h: f64) -> f64 {
    let c = (r * r - (r - h) * (r - h)).sqrt();
    r * c - (c * (r - h) + r * r * (c / r).det_asin()) / 2.0
}

/// What the carried-on round adds (the wall's plane carried on, the top face grown to meet it) per
/// edge and mm: the same region and the strip between the wall and the circle's top, (r - c) h.
fn carried_on_section(r: f64, h: f64) -> f64 {
    let c = (r * r - (r - h) * (r - h)).sqrt();
    edge_contact_section(r, h) + (r - c) * h
}

/// The area of the polygon `points`, in mm2 counter-clockwise, less what a circle of radius `r`
/// through its second and third corners takes off it.
fn polygon_less_segment(points: &[[f64; 2]], r: f64) -> f64 {
    let after = points.iter().cycle().skip(1);
    let twice: f64 = points.iter().zip(after).map(|(p, q)| p[0] * q[1] - q[0] * p[1]).sum();
    let chord = (points[2][0] - points[1][0]).det_hypot(points[2][1] - points[1][1]);
    let turn = 2.0 * (chord / (2.0 * r)).det_asin();
    twice / 2.0 - r * r * (turn - turn.det_sin()) / 2.0
}

/// What the carried-on round adds per mm beside a wall `h` high at `theta` degrees to the floor
/// (inside the step), its top falling `fall` degrees away from it: the floor out to the contact
/// line, r tan(theta / 2) from the foot, the arc to where the top's plane meets it, the top's
/// plane back to the wall, and the wall.
fn carried_on_leaning_section(r: f64, h: f64, theta: f64, fall: f64) -> f64 {
    let (theta, fall) = (theta.to_radians(), fall.to_radians());
    let on_floor = [r * (theta / 2.0).det_tan(), 0.0];
    let top = [-h / theta.det_tan(), h];
    let to_center = [on_floor[0] - top[0], r - top[1]];
    let towards = to_center[0] * fall.det_cos() + to_center[1] * fall.det_sin();
    let off = to_center[0] * to_center[0] + to_center[1] * to_center[1] - r * r;
    let first = towards - (towards * towards - off).sqrt();
    let meets_top = [top[0] + first * fall.det_cos(), top[1] + first * fall.det_sin()];
    polygon_less_segment(&[[0.0, 0.0], on_floor, meets_top, top], r)
}

/// What the edge-contact round adds per mm beside an upright wall `h` high, the floor rising
/// `rise` degrees from its foot: the floor out to the contact point of the circle of radius `r`
/// tangent to it through the wall's top edge, the arc up to that edge, and the wall.
fn edge_contact_on_a_rising_floor_section(r: f64, h: f64, rise: f64) -> f64 {
    let (sin, cos) = rise.to_radians().det_sin_cos();
    let out = h * sin + (r * r - (r - h * cos) * (r - h * cos)).sqrt();
    polygon_less_segment(&[[0.0, 0.0], [out * cos, out * sin], [0.0, h]], r)
}

/// A 40 x 5 plate 24 long along z with a step 1 high, its foot at (15, 5): the step's wall at
/// `theta` degrees to the floor inside the step, its top falling `fall` degrees away from the
/// wall, the floor rising `rise` degrees from the foot.
fn leaning_step(theta: f64, fall: f64, rise: f64) -> Session {
    let tan = |degrees: f64| degrees.to_radians().det_tan();
    let top = 15.0 - 1.0 / tan(theta);
    let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 5.0 + 25.0 * tan(rise)], [15.0, 5.0], [top, 6.0], [0.0, 6.0 - top * tan(fall)]];
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 24, "operation": "new", "body_name": "Main"}));
    s
}

/// The last fillet's warning names the edges whose rounds, rolling past, end on the walls' top
/// edges.
fn assert_rolled_warning(s: &Session) {
    let warning = s.model.results.last().and_then(|res| res.warning.clone()).unwrap_or_default();
    let ends = ["ends on the top edge of the wall beside it", "end on the top edges of the walls beside them"];
    assert!(ends.iter().any(|e| warning.contains(e)) && warning.contains("can't be carried on"), "{warning}");
}

/// The last fillet's warning as `overflow` builds it: none keeping the edge, and rolling past,
/// the warning that the round ends on the wall's top edge ([`assert_rolled_warning`]).
fn assert_edge_contact_warning(s: &Session, overflow: &str) {
    if overflow == "roll_past" {
        assert_rolled_warning(s);
    } else {
        assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{overflow}: {:?}", s.model.results);
    }
}

/// A constant fillet of `edges` with the default fit, the picked edges only, keeping its edges
/// as a new fillet does.
fn concave_round(edges: serde_json::Value, r: f64) -> serde_json::Value {
    json!({"edges": edges, "radius": r, "tangent_chain": false})
}

/// [`concave_round`] rolling past its edges (`overflow: roll_past`).
fn round_rolling_past(edges: serde_json::Value, r: f64) -> serde_json::Value {
    json!({"edges": edges, "radius": r, "tangent_chain": false, "overflow": "roll_past"})
}

/// [`concave_round`] with `overflow`.
fn concave_round_with(edges: serde_json::Value, r: f64, overflow: &str) -> serde_json::Value {
    json!({"edges": edges, "radius": r, "tangent_chain": false, "overflow": overflow})
}

#[test]
fn edge_contact_section_matches_the_issue_figures() {
    assert!((edge_contact_section(1.25, 1.0) - 0.3079642).abs() < 1e-7);
    assert!((carried_on_section(1.25, 1.0) - 0.3332194).abs() < 1e-7);
}

/// A single wall, the radius just over its height and well over it: a new fillet's round is
/// tangent to the floor and ends on the wall's top edge, which stays.
#[test]
fn edge_contact_round_on_a_single_wall_adds_the_circle_section() {
    for r in [1.02, 1.25, 2.0, 5.0] {
        let mut s = rib_on_plate(1.0);
        run(&mut s, "solid.fillet", concave_round(json!([[1, 0, 0]]), r));
        let want = 840.0 + 20.0 * edge_contact_section(r, 1.0);
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-6, "R {r}: {got} vs {want}");
        assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "R {r}");
        let state = s.model.state();
        assert!(state.body("Main").unwrap().body.validity().is_empty());
    }
}

/// The same walls rolling past: the round is tangent to the floor and to the wall's plane carried
/// on past its top, and the top face grows to meet it.
#[test]
fn a_round_rolling_past_a_single_wall_carries_the_wall_on() {
    for r in [1.02, 1.25, 2.0, 5.0] {
        let mut s = rib_on_plate(1.0);
        run(&mut s, "solid.fillet", round_rolling_past(json!([[1, 0, 0]]), r));
        let want = 840.0 + 20.0 * carried_on_section(r, 1.0);
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-6, "R {r}: {got} vs {want}");
        assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "R {r}");
        let state = s.model.state();
        assert!(state.body("Main").unwrap().body.validity().is_empty());
    }
}

/// A saved low-wall design opened here: the fixture's 40 x 24 x 5 plate (5,160 mm3) with a step
/// 15 long and 1 high across it, the step's foot rounded 2. Its round is the edge-contact round,
/// as main builds it: `edge_contact_section(2, 1)` along 24 adds 12.0883, with no warning. The
/// round's axis is at x = 15 + sqrt(3) (tangent to the floor, through the step's top edge at
/// x = 15, z = 6), z = 7, and the step's top stays 15 long. The fillet states the overflow it
/// was read as.
fn assert_opens_with_the_edge_contact_round(s: &mut Session, overflow: &str) {
    assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{:?}", s.model.results);
    let want = 5160.0 + 24.0 * edge_contact_section(2.0, 1.0);
    assert!((want - 5172.0883).abs() < 1e-4, "{want}");
    let got = volume(s);
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    let faces = run(s, "model.faces", json!({"body": "Body1"}));
    let faces = faces["faces"].as_array().unwrap();
    let axis = faces.iter().filter(|f| f["surface_type"] == "cylinder").map(|f| &f["cylinder"]["origin"]).collect::<Vec<_>>();
    let x = 15.0 + 3.0_f64.sqrt();
    assert!(axis.iter().any(|o| (o[0].as_f64().unwrap() - x).abs() < 1e-6 && (o[2].as_f64().unwrap() - 7.0).abs() < 1e-6), "{axis:?}");
    let z = |v: &serde_json::Value, want: f64| v[2].as_f64().is_some_and(|z| (z - want).abs() < 1e-9);
    let top = faces.iter().filter(|f| z(&f["plane_normal"], 1.0) && z(&f["centroid"], 6.0)).map(|f| f["area"].as_f64().unwrap()).collect::<Vec<_>>();
    assert!(matches!(top.as_slice(), [area] if (area - 24.0 * 15.0).abs() < 1e-6), "{top:?}");
    assert_eq!(saved_fillet(s)["overflow"], overflow);
}

/// `fillet-low-wall-0.54.0.sc`, saved by 0.54.0 (format 78), whose fillet has no `overflow`: it
/// reads `roll_past_keep_wall_edges` (`format/pending/fillet-low-wall-edge-contact.rs`) and opens
/// with the edge-contact round, as every release since 0.56.0 opens it. (0.54.0 itself carried the
/// wall on: 18.5191 added.)
#[test]
fn a_round_past_a_low_wall_saved_by_0_54_0_opens_with_the_edge_contact_round() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-low-wall-0.54.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_opens_with_the_edge_contact_round(&mut s, "roll_past_keep_wall_edges");
}

/// `fillet-low-wall-format-85.sc`: the design of `fillet-low-wall-0.54.0.sc` as main saved it at
/// a46c7cecfc (format 85), with no `overflow`, whose round was the edge-contact round: it reads
/// `roll_past_keep_wall_edges` and reopens with that round, as saved.
#[test]
fn a_round_past_a_low_wall_saved_before_keep_edges_reopens_with_the_edge_contact_round() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-low-wall-format-85.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_opens_with_the_edge_contact_round(&mut s, "roll_past_keep_wall_edges");
}

/// `fillet-low-wall-0.62.0.sc`, saved by the 0.62.0 release with its model from the commands
/// `solid.box` 40 x 24 x 5, `solid.box` 15 x 24 x 1 joined on top and `solid.fillet` of the
/// step's foot, r 2, `overflow: roll_past` (Keep Edges off). 0.62.0 built the edge-contact round,
/// 5,172.0883 mm3, and saved `overflow: roll_past`, which reads `roll_past_keep_wall_edges`. Opened
/// beside a window, the rebuild matches the saved model: nothing is said to have come out
/// differently and nothing is kept as saved. A script's open, which rebuilds before it compares,
/// keeps the timeline as saved too.
#[test]
fn a_round_past_a_low_wall_rolling_past_saved_by_0_62_0_reopens_as_saved() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-low-wall-0.62.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert_opens_with_the_edge_contact_round(&mut opened, "roll_past_keep_wall_edges");
    let mut scripted = Session::default();
    let reply = run(&mut scripted, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(!reply.to_string().contains("came out differently"), "{reply}");
    let names: Vec<&str> = scripted.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Box1", "Box2", "Fillet1"], "nothing kept as saved");
    assert_opens_with_the_edge_contact_round(&mut scripted, "roll_past_keep_wall_edges");
}

/// `fillet-low-wall-0.54.0.sc` with its fillet saved as `fit: keep_edge`, as formats 75 to 78
/// wrote it for a round ending on the wall's top edge: with no `overflow` it reads `keep_edges`
/// (`format/pending/fillet-low-wall-edge-contact.rs`) and keeps the step's top edge; saved again,
/// the fillet has no `fit` and states `keep_edges`. One that states `roll_past` reads
/// `roll_past_keep_wall_edges` and keeps the top edge too.
#[test]
fn a_fit_keep_edge_saved_without_overflow_keeps_the_walls_top_edge() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-low-wall-0.54.0.sc");
    let text = std::fs::read_to_string(path).unwrap();
    let opened = |overflow: Option<&str>| {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let features = v["features"].as_array_mut().unwrap();
        let fillet = features.iter_mut().find(|f| f["type"] == "fillet").unwrap();
        fillet["fit"] = json!("keep_edge");
        if let Some(o) = overflow {
            fillet["overflow"] = json!(o);
        }
        Session::new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap())
    };
    let mut kept = opened(None);
    assert_opens_with_the_edge_contact_round(&mut kept, "keep_edges");
    assert!(saved_fillet(&kept).get("fit").is_none(), "{}", saved_fillet(&kept));
    let mut rolled = opened(Some("roll_past"));
    assert_opens_with_the_edge_contact_round(&mut rolled, "roll_past_keep_wall_edges");
}

/// Both edges of a rib in one fillet keep the rib's top edges:
/// 840 + 2 * 20 * 0.3079642 = 852.3185690 mm3. Rolling past, they carry each of its sides on:
/// 840 + 2 * 20 * 0.3332194 = 853.3287742, with no warning.
#[test]
fn edge_contact_round_on_both_edges_of_a_rib() {
    let mut s = rib_on_plate(1.0);
    run(&mut s, "solid.fillet", concave_round(json!([[1, 0, 0], [-1, 0, 0]]), 1.25));
    let got = volume(&mut s);
    assert!((got - 852.318_569_0).abs() < 1e-6, "{got}");
    assert!((got - (840.0 + 40.0 * edge_contact_section(1.25, 1.0))).abs() < 1e-9);
    // With the default tangent chain the same edges give the same body.
    let mut t = rib_on_plate(1.0);
    run(&mut t, "solid.fillet", json!({"edges": [[1, 0, 0], [-1, 0, 0]], "radius": 1.25}));
    assert!((volume(&mut t) - got).abs() < 1e-9);
    let mut rolled = rib_on_plate(1.0);
    run(&mut rolled, "solid.fillet", round_rolling_past(json!([[1, 0, 0], [-1, 0, 0]]), 1.25));
    let got = volume(&mut rolled);
    assert!((got - 853.328_774_2).abs() < 1e-6, "{got}");
    assert!((got - (840.0 + 40.0 * carried_on_section(1.25, 1.0))).abs() < 1e-6);
    assert!(rolled.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{:?}", rolled.model.results);
    assert!(rolled.model.state().body("Main").unwrap().body.validity().is_empty());
}

/// Of a rib's two edges in one fillet rolling past, the one with a hole in the floor within its
/// round's reach (as in `edge_contact_round_is_cut_by_a_hole_in_the_floor`) can't be carried on:
/// its round is the one it gets alone, ending on the rib's top edge, and the warning names its
/// edge only; the other side is carried on.
#[test]
fn of_two_rounds_rolling_past_low_walls_only_the_one_that_cant_be_carried_on_keeps_its_edge() {
    let holed = || {
        let mut s = rib_on_plate(1.0);
        cut_through(&mut s, |s| {
            run(s, "sketch.circle.center", json!({"center": [2.0, 8.0], "radius": 0.8}));
        });
        s
    };
    let mut alone = holed();
    let before = volume(&mut alone);
    run(&mut alone, "solid.fillet", round_rolling_past(json!([[1, 0, 0]]), 1.25));
    let rolled = volume(&mut alone) - before;
    let mut s = holed();
    run(&mut s, "solid.fillet", round_rolling_past(json!([[1, 0, 0], [-1, 0, 0]]), 1.25));
    let want = before + rolled + 20.0 * carried_on_section(1.25, 1.0);
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    assert_rolled_warning(&s);
    let warning = s.model.results.last().and_then(|res| res.warning.clone()).unwrap_or_default();
    assert!(warning.contains("(1, 0, 0)") && !warning.contains("(-1, 0, 0)"), "{warning}");
    assert!(s.model.state().body("Main").unwrap().body.validity().is_empty());
}

/// The rib of `rib_on_plate(1.0)`, its top level, falling or rising 20 degrees away from its side
/// at x = 1 or rising 30 (so the wall is carried on square to itself, as under the level top), with
/// the whole part's end at y = 10 cut back by a plane that holds the rib's normals and leans 30
/// degrees over the edge, y = 9 - (z + 2) tan 30: the round of the rib's foot at x = 1, rolling
/// past, ends on that plane, as it would on an end square to it, and carries the wall on. At height
/// z its section, below the plane it grows in, reaches r - sqrt(r^2 - (r - z)^2) out from the wall
/// and runs from y = -10 to the plane.
#[test]
fn a_round_past_a_low_wall_ending_on_a_sloped_end_carries_the_wall_on() {
    let (r, t) = (2.0_f64, 30.0_f64.to_radians().det_tan());
    for (fall, grows) in [(0.0_f64, 0.0), (20.0, 20.0), (-20.0, -20.0), (-30.0, 0.0)] {
        let falls = fall.to_radians().det_tan();
        let slope = f64::to_radians(grows).det_tan();
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        let part = [[-10.0, -2.0], [10.0, -2.0], [10.0, 0.0], [1.0, 0.0], [1.0, 1.0], [-1.0, 1.0 - 2.0 * falls], [-1.0, 0.0], [-10.0, 0.0]];
        run(&mut s, "sketch.line", json!({"points": part, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "new", "body_name": "Main"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [-12, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        let cut = [[9.0 + 0.5 * t, -2.5], [12.0, -2.5], [12.0, 2.5], [9.0 - 4.5 * t, 2.5]];
        run(&mut s, "sketch.line", json!({"points": cut, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 24, "operation": "cut"}));
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", round_rolling_past(json!([[1, 0, 0]]), r));
        let n = 400_000;
        let want: f64 = (0..n)
            .map(|i| {
                let z = r * (i as f64 + 0.5) / n as f64;
                let arc = r - (r * r - (r - z) * (r - z)).sqrt();
                // below the plane z = 1 + x tan(grows)
                let (from, to) = match grows.total_cmp(&0.0) {
                    std::cmp::Ordering::Greater => (((z - 1.0) / slope).max(0.0), arc),
                    std::cmp::Ordering::Less => (0.0, arc.min((z - 1.0) / slope)),
                    std::cmp::Ordering::Equal => (0.0, if z < 1.0 { arc } else { 0.0 }),
                };
                (to - from).max(0.0) * (19.0 - (z + 2.0) * t)
            })
            .sum::<f64>()
            * r
            / n as f64;
        let got = volume(&mut s) - before;
        assert!((got - want).abs() < 1e-6 * want, "fall {fall}: {got} vs {want}");
        assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "fall {fall}: {:?}", s.model.results);
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "fall {fall}");
    }
}

/// A low wall need not be square to its top: rolling past, a wall leaning back or over the floor
/// under a level top, or under one that falls or rises away from it, is carried on past the top,
/// which grows in its own plane to meet the round. The round stands in the wall's place, with no
/// face between it and the top.
#[test]
fn a_round_past_a_low_wall_grows_its_top_in_the_tops_plane() {
    for (theta, fall) in
        [(90.0, 0.0), (85.0, 0.0), (80.0, 0.0), (100.0, 0.0), (90.0, 10.0), (90.0, 20.0), (90.0, -10.0), (90.0, -25.0), (75.0, 15.0), (110.0, -5.0)]
    {
        let case = format!("wall {theta}, top falling {fall}");
        let mut s = leaning_step(theta, fall, 0.0);
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", round_rolling_past(json!([[15, 5, 12]]), 2.0));
        let want = 24.0 * carried_on_leaning_section(2.0, 1.0, theta, fall);
        let got = volume(&mut s) - before;
        assert!((got - want).abs() < 1e-6 * want, "{case}: {got} vs {want}");
        assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{case}: {:?}", s.model.results);
        let faces = run(&mut s, "model.faces", json!({"body": "Main"}));
        assert_eq!(faces["faces"].as_array().map(Vec::len), Some(8), "{case}");
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "{case}");
    }
}

/// Where the top's plane falls to the floor short of the round's contact line there, as a chamfered
/// top's does, a round rolling past carries the wall on square to itself instead: the round meets a
/// ledge at the wall's top height, and the top stays as it is. A step 1 high and its top chamfered
/// `wide` at `angle` degrees, or rising at that angle all the way (`wide` 15).
#[test]
fn a_round_past_a_low_wall_with_a_chamfered_top_ends_on_a_ledge() {
    for (radius, wide, angle) in [
        (2.0, 0.25, 45.0),
        (2.0, 0.5, 45.0),
        (2.0, 1.0, 45.0),
        (2.0, 1.0, 30.0),
        (1.5, 0.5, 45.0),
        (1.5, 1.0, 45.0),
        (2.0, 15.0, 30.0),
        (2.0, 15.0, 60.0),
    ] {
        let case = format!("radius {radius}, top chamfered {wide} at {angle}");
        let high = 6.0 + wide * f64::to_radians(angle).det_tan();
        let mut outline = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [15.0, 5.0], [15.0, 6.0], [15.0 - wide, high]];
        outline.extend((wide < 15.0).then_some([0.0, high]));
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 24, "operation": "new", "body_name": "Main"}));
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", round_rolling_past(json!([[15, 5, 12]]), radius));
        let want = 24.0 * carried_on_section(radius, 1.0);
        let got = volume(&mut s) - before;
        assert!((got - want).abs() < 1e-6 * want, "{case}: {got} vs {want}");
        assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{case}: {:?}", s.model.results);
        // the wall's face becomes the round's, and the ledge is new
        let faces = run(&mut s, "model.faces", json!({"body": "Main"}));
        assert_eq!(faces["faces"].as_array().map(Vec::len), Some(outline.len() + 3), "{case}");
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "{case}");
    }
}

/// A wall leaning back 10 degrees under a top chamfered 45 degrees is carried on square to the
/// leaning wall, rolling past, so the ledge rises 10 degrees to the round.
#[test]
fn a_round_past_a_low_leaning_wall_with_a_chamfered_top_ends_square_to_the_wall() {
    let mut s = leaning_step(80.0, -45.0, 0.0);
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", round_rolling_past(json!([[15, 5, 12]]), 2.0));
    let want = 24.0 * carried_on_leaning_section(2.0, 1.0, 80.0, 10.0);
    let got = volume(&mut s) - before;
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
    assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{:?}", s.model.results);
    assert!(s.model.state().body("Main").unwrap().body.validity().is_empty());
}

/// Where the round touches the floor above the plane of the wall's top and above the plane square
/// to the wall at its top edge, no arc of it would be left tangent to the floor: rolling past, the
/// round ends on the wall's top edge, and the warning names it. The floor rises steeply from the
/// wall, under a level top or one that rises away from it.
#[test]
fn a_round_whose_contact_line_lies_above_a_low_walls_top_ends_on_its_top_edge() {
    for (fall, rise) in [(0.0, 25.0), (0.0, 30.0), (0.0, 40.0), (-20.0, 30.0)] {
        let case = format!("top falling {fall}, floor rising {rise}");
        let mut s = leaning_step(90.0, fall, rise);
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", round_rolling_past(json!([[15, 5, 12]]), 2.0));
        let want = 24.0 * edge_contact_on_a_rising_floor_section(2.0, 1.0, rise);
        let got = volume(&mut s) - before;
        assert!((got - want).abs() < 1e-6 * want, "{case}: {got} vs {want}");
        assert_rolled_warning(&s);
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "{case}");
    }
}

/// A 60 x 40 x 6 block with a pocket 1 deep cut into its top, x from `x0` to 50 and y from 8 to
/// 32: walls 1 high, lower than a round of 2's contact line. With `x0` 0 the pocket runs out
/// through the block's end, a notch.
fn pocket(x0: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 6, "body_name": "Main"}));
    let cut = json!({"length": 50.0 - x0, "width": 24, "height": 1, "corner": [x0, 8, 5], "operation": "cut", "targets": ["Main"]});
    run(&mut s, "solid.box", cut);
    s
}

/// The rounds of a pocket's long walls, rolling past, run into its end walls, as low as they are,
/// and stop on the end walls' planes, square to the edges: each carries its wall on and grows the
/// rim's top to meet it, (50 - x0) carried_on_section(2, 1), with no warning. So do one wall alone,
/// both together, both over an opening in the floor 5 mm from each wall (out of the rounds' reach),
/// and a notch's wall, which ends on the block's end face at x = 0.
#[test]
fn rounds_ending_on_low_end_walls_carry_their_walls_on() {
    let opening = json!({"length": 40, "width": 14, "height": 5, "corner": [10, 13, 0], "operation": "cut", "targets": ["Main"]});
    for (x0, edges, floor) in [
        (10.0, json!([[30, 8, 5]]), None),
        (10.0, json!([[30, 8, 5], [30, 32, 5]]), None),
        (10.0, json!([[30, 8, 5], [30, 32, 5]]), Some(&opening)),
        (0.0, json!([[30, 8, 5]]), None),
    ] {
        let mut s = pocket(x0);
        if let Some(cut) = floor {
            run(&mut s, "solid.box", cut.clone());
        }
        let walls = edges.as_array().map_or(0, Vec::len) as f64;
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", round_rolling_past(edges, 2.0));
        let want = before + walls * (50.0 - x0) * carried_on_section(2.0, 1.0);
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-6, "x0 {x0}, {walls} walls: {got} vs {want}");
        assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{:?}", s.model.results);
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "x0 {x0}, {walls} walls");
    }
}

/// A slot 1.5 wide and 3 deep along a plate's underside is no low wall: a round of 2 along its
/// floor, whose contact line lies past the slot's other wall, is refused.
#[test]
fn a_round_wider_than_a_slots_floor_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 24, "height": 5, "body_name": "Main"}));
    run(&mut s, "solid.box", json!({"length": 1.5, "width": 24, "height": 3, "corner": [30, 0, 0], "operation": "cut", "targets": ["Main"]}));
    let refused = s.execute("solid.fillet", &concave_round(json!([[30, 12, 3]]), 2.0)).unwrap_err().to_string();
    assert!(refused.contains("larger than the faces beside its edges allow"), "{refused}");
}

/// `fit: taper` past a wall lower than the round's contact line, rolling past: the round of 2 does
/// not fit the 1 mm wall, so it tapers to the room the wall leaves, 0.9 of its height along the
/// whole edge, 0.81 (1 - pi/4) per mm, and says so. The wall is not carried on: the top stays as
/// it is. Keeping its edges, the edge-contact round fits and nothing tapers: 20
/// edge_contact_section(2, 1) added, with no warning.
#[test]
fn fit_taper_past_a_low_wall_rolling_past_tapers_to_the_wall() {
    for overflow in ["roll_past", "keep_edges"] {
        let mut s = rib_on_plate(1.0);
        run(&mut s, "solid.fillet", json!({"edges": [[1, 0, 0]], "radius": 2, "fit": "taper", "tangent_chain": false, "overflow": overflow}));
        let warning = s.model.results.last().and_then(|res| res.warning.clone()).unwrap_or_default();
        let want = if overflow == "roll_past" {
            assert!(warning.contains("tapers to the room on 1 of 1 edges, down to 0.9 mm"), "{warning}");
            840.0 + 20.0 * 0.81 * (1.0 - PI / 4.0)
        } else {
            assert!(warning.is_empty(), "{warning}");
            840.0 + 20.0 * edge_contact_section(2.0, 1.0)
        };
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-4, "{overflow}: {got} vs {want}");
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "{overflow}");
    }
}

/// A `plate` (x by y) 5 thick from the origin, with a wall 1 high on it: `size` (x by y) from
/// `corner`.
fn low_wall(plate: [f64; 2], corner: [f64; 2], size: [f64; 2]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": plate[0], "width": plate[1], "height": 5, "body_name": "Main"}));
    join_wall(&mut s, corner, size);
    s
}

/// A wall 1 high joined to [`low_wall`]'s plate.
fn join_wall(s: &mut Session, corner: [f64; 2], size: [f64; 2]) {
    let wall =
        json!({"length": size[0], "width": size[1], "height": 1, "corner": [corner[0], corner[1], 5], "operation": "join", "targets": ["Main"]});
    run(s, "solid.box", wall);
}

/// `fit: taper` rolling past where the edge of a low wall takes no taper: ending on an outside
/// corner of the wall (both ends, a free-standing pad's, or one), on an end that leans out over the
/// wall's foot, or on an end slanted outward in plan.
/// The round of 2 stays rolled onto the wall's top edge, so a design saved with it opens with
/// its shape. It is c - sqrt(r^2 - (r - z)^2) wide at height z over the floor, c = sqrt 3, and
/// `length(x, z)` long.
#[test]
fn fit_taper_keeps_the_round_of_a_low_wall_whose_edge_takes_no_taper() {
    let rolled = |mut s: Session, edge: [f64; 3], length: &dyn Fn(f64, f64) -> f64| {
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": 2, "fit": "taper", "tangent_chain": false, "overflow": "roll_past"}));
        let n = 200_000;
        let want: f64 = (0..n)
            .map(|i| {
                let z = (f64::from(i) + 0.5) / f64::from(n);
                let wide = 3.0_f64.sqrt() - (4.0 - (2.0 - z) * (2.0 - z)).sqrt();
                wide * length(edge[0] + wide / 2.0, 5.0 + z)
            })
            .sum::<f64>()
            / f64::from(n);
        let got = volume(&mut s) - before;
        assert!((got - want).abs() < 1e-6, "{edge:?}: {got} vs {want}");
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "{edge:?}");
    };
    let cut_end = |plane: serde_json::Value, outline: [[f64; 2]; 4], distance: f64| {
        let mut s = low_wall([40.0, 24.0], [0.0, 0.0], [15.0, 24.0]);
        run(&mut s, "sketch.create", json!({"plane": plane}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": distance, "operation": "cut"}));
        s
    };
    rolled(low_wall([60.0, 40.0], [10.0, 8.0], [40.0, 24.0]), [50.0, 20.0, 5.0], &|_, _| 24.0);
    rolled(low_wall([40.0, 24.0], [0.0, 0.0], [15.0, 12.0]), [15.0, 6.0, 5.0], &|_, _| 12.0);
    let side = json!({"origin": [-5, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    let leaning = cut_end(side, [[16.0, -1.0], [30.0, -1.0], [30.0, 8.0], [20.0, 8.0]], 60.0);
    rolled(leaning, [15.0, 8.0, 5.0], &|_, z| 16.0 + 4.0 * (z + 1.0) / 9.0);
    let below = json!({"origin": [0, 0, -1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let slanted = cut_end(below, [[-1.0, 14.0], [41.0, 22.0], [41.0, 30.0], [-1.0, 30.0]], 10.0);
    rolled(slanted, [15.0, 8.0, 5.0], &|x, _| 14.0 + 8.0 * (x + 1.0) / 42.0);
}

/// Of two low walls in one `fit: taper` fillet rolling past, the one whose edge takes a taper keeps
/// it where the other's (a free-standing pad's foot) doesn't and stays rolled, in either order of
/// the picks; the warning counts the one. Keeping their edges, both get the edge-contact round,
/// 64 edge_contact_section(2, 1), with no warning.
#[test]
fn fit_taper_tapers_past_one_low_wall_where_anothers_edge_takes_no_taper() {
    let two_walls = || {
        let mut s = low_wall([60.0, 40.0], [0.0, 0.0], [10.0, 40.0]);
        join_wall(&mut s, [30.0, 8.0], [15.0, 24.0]);
        s
    };
    let warning = |s: &Session| s.model.results.last().and_then(|res| res.warning.clone()).unwrap_or_default();
    for edges in [json!([[10, 20, 5], [45, 20, 5]]), json!([[45, 20, 5], [10, 20, 5]])] {
        let mut s = two_walls();
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 2, "fit": "taper", "tangent_chain": false, "overflow": "roll_past"}));
        let want = 40.0 * 0.81 * (1.0 - PI / 4.0) + 24.0 * edge_contact_section(2.0, 1.0);
        let got = volume(&mut s) - before;
        assert!((got - want).abs() < 1e-3, "{edges}: {got} vs {want}");
        assert!(warning(&s).contains("tapers to the room on 1 of 2 edges, down to 0.9 mm"), "{}", warning(&s));
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty());
    }
    let mut s = two_walls();
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[10, 20, 5], [45, 20, 5]], "radius": 2, "fit": "taper", "tangent_chain": false}));
    let want = 64.0 * edge_contact_section(2.0, 1.0);
    let got = volume(&mut s) - before;
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    assert!(warning(&s).is_empty(), "{}", warning(&s));
    assert!(s.model.state().body("Main").unwrap().body.validity().is_empty());
}

/// `fit: reduce` past the rib's 1 mm wall, its floor ending 1.5 out at the foot of a block 3 high:
/// a round of 2 fits neither carried on (its contact line 2 out) nor rolled onto the rib's top
/// edge (sqrt(2r - 1) = 1.73 out). Reduced rolling past, it is the largest round carried on, its
/// contact line at most 1.5 out, adding 20 carried_on_section(r, 1). Keeping its edge, it is the
/// largest round rolled onto the top edge, 1.625, its contact line 1.5 out, adding 20
/// edge_contact_section(r, 1).
#[test]
fn fit_reduce_past_a_low_wall_finds_the_largest_round_that_fits() {
    for overflow in ["roll_past", "keep_edges"] {
        let mut s = rib_on_plate(1.0);
        run(&mut s, "solid.box", json!({"length": 2, "width": 20, "height": 3, "corner": [2.5, -10, 0], "operation": "join", "targets": ["Main"]}));
        let before = volume(&mut s);
        let made =
            run(&mut s, "solid.fillet", json!({"edges": [[1, 0, 0]], "radius": 2, "fit": "reduce", "tangent_chain": false, "overflow": overflow}));
        let r = made["radius_applied"].as_f64().unwrap_or_default();
        let (largest, section) = if overflow == "roll_past" { (1.5, carried_on_section(r, 1.0)) } else { (1.625, edge_contact_section(r, 1.0)) };
        assert!((largest - 0.02..=largest + 1e-9).contains(&r), "{overflow}: {made}");
        let got = volume(&mut s) - before;
        let want = 20.0 * section;
        assert!((got - want).abs() < 1e-6, "{overflow}: {got} vs {want}");
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "{overflow}");
    }
}

/// `fit: reduce` of a low wall's edge and of the foot of a slot 1.5 wide in the plate's underside,
/// which share no face: a round of 2 is too large for the slot's floor only, so the slot's is
/// reduced and the wall's keeps its 2, carried on rolling past as it is alone, and the
/// edge-contact round keeping its edge.
#[test]
fn fit_reduce_for_a_tight_edge_elsewhere_keeps_a_low_walls_round() {
    for overflow in ["roll_past", "keep_edges"] {
        let mut s = low_wall([40.0, 24.0], [0.0, 0.0], [15.0, 24.0]);
        run(&mut s, "solid.box", json!({"length": 1.5, "width": 24, "height": 3, "corner": [30, 0, 0], "operation": "cut", "targets": ["Main"]}));
        let before = volume(&mut s);
        let fillet = json!({"edges": [[15, 12, 5], [30, 12, 3]], "radius": 2, "fit": "reduce", "tangent_chain": false, "overflow": overflow});
        let made = run(&mut s, "solid.fillet", fillet);
        let r = made["radius_applied"].as_f64().unwrap_or_default();
        assert!((1.48..=1.5).contains(&r), "{overflow}: {made}");
        let wall = if overflow == "roll_past" { carried_on_section(2.0, 1.0) } else { edge_contact_section(2.0, 1.0) };
        let got = volume(&mut s) - before;
        let want = 24.0 * (wall + (1.0 - PI / 4.0) * r * r);
        assert!((got - want).abs() < 1e-6, "{overflow}: {got} vs {want}");
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "{overflow}");
    }
}

/// A wall as high as the radius, or higher, is rounded tangent to both faces, which adds
/// (1 - pi/4) r^2 per mm.
#[test]
fn a_wall_as_high_as_the_radius_gets_the_round_tangent_to_both_faces() {
    let mut s = rib_on_plate(1.0);
    run(&mut s, "solid.fillet", concave_round(json!([[1, 0, 0], [-1, 0, 0]]), 1.0));
    let want = 840.0 + 40.0 * (1.0 - PI / 4.0);
    assert!((volume(&mut s) - want).abs() < 1e-6, "{} vs {want}", volume(&mut s));
}

/// A script's `fit: keep_edge`, kept for older scripts, is the exact fit: with a new fillet's
/// `keep_edges` the round past a wall lower than its contact line ends on the wall's top edge,
/// tangent to the floor only, with no warning, as the default does. It saves without `fit`, and
/// builds the same after a save and an open, an undo and a redo.
#[test]
fn a_script_fit_keep_edge_is_the_exact_fit_and_saves_without_fit() {
    let fillet = |fit: &str| json!({"edges": [[1, 0, 0]], "radius": 1.25, "fit": fit, "tangent_chain": false});
    let mut kept = rib_on_plate(1.0);
    let before = volume(&mut kept);
    run(&mut kept, "solid.fillet", fillet("keep_edge"));
    let after = volume(&mut kept);
    let want = before + 20.0 * edge_contact_section(1.25, 1.0);
    assert!((after - want).abs() < 1e-6, "{after} vs {want}");
    assert!(kept.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{:?}", kept.model.results);
    let saved = saved_fillet(&kept);
    assert!(saved.get("fit").is_none(), "{saved}");
    assert_eq!(saved["overflow"], "keep_edges");
    let mut exact = rib_on_plate(1.0);
    run(&mut exact, "solid.fillet", fillet("exact"));
    assert!((volume(&mut exact) - after).abs() < 1e-9);

    let bytes = crate::io::write_design_container(&kept.doc).unwrap();
    let mut reopened = Session::new(crate::io::read_design(&bytes).unwrap());
    assert!((volume(&mut reopened) - after).abs() < 1e-9);
    run(&mut kept, "edit.undo", json!({}));
    assert!((volume(&mut kept) - before).abs() < 1e-9);
    run(&mut kept, "edit.redo", json!({}));
    assert!((volume(&mut kept) - after).abs() < 1e-9);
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
/// the chord of 2. Rolling past, the wall can't be carried on under a curved top, so the round
/// ends on its top edge all the same, and the fillet's warning names the edges.
#[test]
fn edge_contact_round_under_a_curved_top_face() {
    for overflow in ["keep_edges", "roll_past"] {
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
        let segment = rc * rc * ((rc - sag) / rc).det_acos() - (rc - sag) * 1.0;
        let rib = (2.0 * h + segment) * 20.0;
        let joined = volume(&mut s);
        assert!((joined - (800.0 + rib)).abs() < 1e-6, "{joined} vs {}", 800.0 + rib);
        run(&mut s, "solid.fillet", concave_round_with(json!([[1, 0, 0], [-1, 0, 0]]), r, overflow));
        let want = joined + 40.0 * edge_contact_section(r, h);
        assert!((volume(&mut s) - want).abs() < 1e-6, "{} vs {want}", volume(&mut s));
        assert_edge_contact_warning(&s, overflow);
    }
}

/// a ring (radius 13 to 14, 2 thick) with a tab 1 high over 0.8 rad across it, radial side
/// walls, its ends on the ring's own cylinders. The round on one wall is cut by those cylinders:
/// at a distance x from the wall's plane, which passes through the ring's axis, the ring is
/// sqrt(14^2 - x^2) - sqrt(13^2 - x^2) long, so the round adds the integral over its section
/// (x from 0 to c - sqrt(r^2 - (r - z)^2) at height z) of that length. Rolling past, the wall
/// can't be carried on past ends that are not flat, so the round ends on its top edge all the
/// same, and the fillet's warning names the edge.
#[test]
fn edge_contact_round_between_curved_ends() {
    for overflow in ["keep_edges", "roll_past"] {
        let (r, h) = (1.02_f64, 1.0_f64);
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 14}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 13}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 2, "operation": "new", "direction": "negative", "body_name": "Main"}));
        let (c4, s4) = (0.4_f64.det_cos(), 0.4_f64.det_sin());
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[13.0 * c4, 13.0 * s4], [14.0 * c4, 14.0 * s4]]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [14.0 * c4, -14.0 * s4], "end": [14.0 * c4, 14.0 * s4]}));
        run(&mut s, "sketch.line", json!({"points": [[14.0 * c4, -14.0 * s4], [13.0 * c4, -13.0 * s4]]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [13.0 * c4, -13.0 * s4], "end": [13.0 * c4, 13.0 * s4]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": h, "operation": "join"}));
        let joined = volume(&mut s);
        let at = [13.5 * c4, 13.5 * s4, 0.0];
        run(&mut s, "solid.fillet", concave_round_with(json!([at]), r, overflow));
        // sum over the round's section of the ring's length at each distance from the wall
        let c = (r * r - (r - h) * (r - h)).sqrt();
        let prim = |rho: f64, x: f64| 0.5 * (x * (rho * rho - x * x).sqrt() + rho * rho * (x / rho).det_asin());
        let n = 20000;
        let added: f64 = (0..n)
            .map(|i| {
                let z = h * (i as f64 + 0.5) / n as f64;
                let w = c - (r * r - (r - z) * (r - z)).sqrt();
                prim(14.0, w) - prim(13.0, w)
            })
            .sum::<f64>()
            * h
            / n as f64;
        let got = volume(&mut s) - joined;
        assert!((got - added).abs() < 1e-5, "{got} vs {added}");
        assert_edge_contact_warning(&s, overflow);
        let state = s.model.state();
        assert!(state.body("Main").unwrap().body.validity().is_empty());
    }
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
/// `edge_contact_section`): the section's height at distance x is the circle's z(x) = r - sqrt(r^2 -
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
fn edge_contact_round_is_cut_by_a_hole_in_the_floor() {
    for overflow in ["keep_edges", "roll_past"] {
        for r in [1.25, 3.0] {
            let h = 1.0;
            // A through hole of radius 0.8 centred 1 mm from the wall (x = 1) at y = 8: the round's
            // section there is x in [1, 1 + c]; the hole removes, per y, the chord of the circle.
            let mut s = rib_on_plate(h);
            cut_through(&mut s, |s| {
                run(s, "sketch.circle.center", json!({"center": [2.0, 8.0], "radius": 0.8}));
            });
            let before = volume(&mut s);
            run(&mut s, "solid.fillet", concave_round_with(json!([[1, 0, 0]]), r, overflow));
            let added = volume(&mut s) - before;
            // Integrate over y the section area for x in the hole's span at y removed.
            let n = 4000;
            let mut lost = 0.0;
            for i in 0..n {
                let y = 7.2 + 1.6 * (i as f64 + 0.5) / n as f64;
                let half = (0.64_f64 - (y - 8.0) * (y - 8.0)).max(0.0).sqrt();
                lost += section_between(r, h, 2.0 - half - 1.0, 2.0 + half - 1.0).max(0.0) * 1.6 / n as f64;
            }
            let want = 20.0 * edge_contact_section(r, h) - lost;
            assert!((added - want).abs() < 2e-3, "R {r}: {added} vs {want}");
            assert!(added < 20.0 * edge_contact_section(r, h) - 1e-3, "R {r}: the hole is bridged");
            assert_edge_contact_warning(&s, overflow);
        }
    }
}

#[test]
fn edge_contact_round_is_cut_by_a_slot_and_a_partial_hole() {
    for overflow in ["keep_edges", "roll_past"] {
        let (r, h) = (1.25_f64, 1.0_f64);
        let c = (r * r - (r - h) * (r - h)).sqrt();
        // A slot across the whole round's reach, 2 long in y at x from 1.2 to 3: the round's section
        // beyond x = 1.2 is removed over those 2 mm.
        let mut s = rib_on_plate(h);
        cut_through(&mut s, |s| {
            run(s, "sketch.rectangle.two_point", json!({"p0": [1.2, 5.0], "p1": [3.0, 7.0]}));
        });
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", concave_round_with(json!([[1, 0, 0]]), r, overflow));
        let want = 20.0 * edge_contact_section(r, h) - 2.0 * section_between(r, h, 0.2, c);
        assert!((volume(&mut s) - before - want).abs() < 2e-3, "{} vs {want}", volume(&mut s) - before);
        assert_edge_contact_warning(&s, overflow);
        // A slot from x = 1.5 (0.5 from the wall) takes the section beyond 0.5 over its 2 mm.
        let mut s = rib_on_plate(h);
        cut_through(&mut s, |s| {
            run(s, "sketch.rectangle.two_point", json!({"p0": [1.5, -3.0], "p1": [4.0, -1.0]}));
        });
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", concave_round_with(json!([[1, 0, 0]]), r, overflow));
        let want = 20.0 * edge_contact_section(r, h) - 2.0 * section_between(r, h, 0.5, c);
        assert!((volume(&mut s) - before - want).abs() < 2e-3, "{} vs {want}", volume(&mut s) - before);
    }
}

/// a plate with a rib whose right wall leans back at `theta` degrees to the floor (inside the
/// rib), `h` high, 20 long, the right wall's foot edge at (1.5, 0, 0).
fn leaning_rib(theta: f64, h: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10.0, -10.0], "p1": [10.0, 10.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "operation": "new", "direction": "negative", "body_name": "Main"}));
    let d = h / theta.to_radians().det_tan();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-1.5, 0.0], [1.5, 0.0], [1.5 - d, h], [-1.5 + d, h]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "join"}));
    s
}

/// What the ordinary round adds per mm where the faces meet at `alpha` (radians, in the air): the
/// corner's area R^2 (cot(alpha/2) - (pi - alpha)/2).
fn ordinary_section(r: f64, alpha: f64) -> f64 {
    r * r * (1.0 / (alpha / 2.0).det_tan() - (PI - alpha) / 2.0)
}

/// Where the ordinary round's contact line is on the wall, the round is the ordinary round: the
/// closed form. The wall's height `h` is under R but at least R (1 + cos alpha) (the height of
/// the ordinary round's contact line on the wall, R / tan(alpha/2) along it), so the ordinary round
/// fits. The last case is the contact line at the top edge itself.
#[test]
fn the_round_is_the_ordinary_round_where_that_fits() {
    let r = 2.0;
    // (angle of the wall to the floor inside the rib, height); the faces' angle in the air is
    // 180 - theta degrees.
    for (theta, h) in [(45.0_f64, 1.0), (80.0, 1.8), (85.0, 1.9), (80.0, 2.0 * (1.0 + (100.0_f64).to_radians().det_cos()))] {
        let alpha = (180.0 - theta).to_radians();
        let mut base = leaning_rib(theta, h);
        let before = volume(&mut base);
        run(&mut base, "solid.fillet", concave_round(json!([[1.5, 0, 0]]), r));
        let ordinary = volume(&mut base);
        let want = before + 20.0 * ordinary_section(r, alpha);
        assert!((ordinary - want).abs() < 1e-6 * want, "{theta} deg: default {ordinary} vs {want}");
    }
}

/// What the edge-contact round adds per mm on a wall leaning back (the faces meet at `alpha` radians
/// in the air, a wall `h` high, its top edge at x = tx = -h / tan(theta) from the foot): the
/// circle of radius r tangent to the floor through (tx, h), centre (tx + c, r),
/// c = sqrt(r^2 - (r - h)^2), and the area between the wall, the floor and the arc: the integral
/// over z from 0 to h of (arc x at z) minus (wall x at z).
fn leaning_edge_contact_section(r: f64, h: f64, theta: f64) -> f64 {
    let tx = -h / theta.to_radians().det_tan();
    let c = (r * r - (r - h) * (r - h)).sqrt();
    let n = 400_000;
    (0..n)
        .map(|i| {
            let z = h * (i as f64 + 0.5) / n as f64;
            let arc = tx + c - (r * r - (r - z) * (r - z)).sqrt();
            arc + z / theta.to_radians().det_tan()
        })
        .sum::<f64>()
        * h
        / n as f64
}

/// just below the threshold on a wall leaning back, part of the edge-contact round stands over
/// the wall's foot, beyond the floor's outline; the wall bounds it, not the floor. A new fillet
/// builds it; rolling past, the round carries the wall on past its level top.
#[test]
fn edge_contact_round_on_a_wall_leaning_back_is_whole() {
    let r = 2.0_f64;
    for (theta, h) in [(80.0_f64, 0.4121759_f64), (60.0, 0.249)] {
        let mut kept = leaning_rib(theta, h);
        let before = volume(&mut kept);
        run(&mut kept, "solid.fillet", concave_round(json!([[1.5, 0, 0]]), r));
        let want = 20.0 * leaning_edge_contact_section(r, h, theta);
        let got = volume(&mut kept) - before;
        assert!((got - want).abs() < 2e-3, "{theta} deg: {got} vs {want}");

        let mut carried = leaning_rib(theta, h);
        run(&mut carried, "solid.fillet", round_rolling_past(json!([[1.5, 0, 0]]), r));
        let want = 20.0 * carried_on_leaning_section(r, h, theta, 0.0);
        let got = volume(&mut carried) - before;
        assert!((got - want).abs() < 1e-6 * want, "{theta} deg carried on: {got} vs {want}");
        for s in [&kept, &carried] {
            assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{theta} deg: {:?}", s.model.results);
        }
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

/// the default round matches the issue's closed-form table on all of the circle's edges, in every
/// row (to 1e-7).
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
            let p = volume(&mut plain);
            assert!((p - want).abs() < 1e-6, "d {d:?} pick {pick:?}: default {p} vs {want}");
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

/// #26589: a 20 x 40 x 3 plate with 2 mm plan corners, its top edge rounded r 1 (cylinders
/// along the sides, tori at the corners), then cut flat at z 2.4. The crease between the flat
/// top and the narrow strip of the r 1 round left below it (z 2.0 to 2.4) takes a round only
/// while the ball touching the top at z 2.4 touches the strip above its lower edge: r <= 0.4.
fn plate_with_cut_round_top() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-10, -20], "p1": [10, 20], "radius": "2"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "3", "operation": "new", "body_name": "plate"}));
    run(&mut s, "solid.fillet", json!({"body": "plate", "radius": "1", "edges": [[0, 20, 3]]}));
    run(
        &mut s,
        "solid.box",
        json!({"length": "30", "width": "50", "height": "2.4", "corner": [-15, -25, 0], "operation": "intersect", "targets": ["plate"]}),
    );
    s
}

/// A round of the crease just too large for the strip is refused naming the radius that fits,
/// not failed with SMLib's corner error (status 1001).
#[test]
fn crease_round_too_large_for_a_narrow_round_names_the_fit() {
    let mut s = plate_with_cut_round_top();
    let error = s.execute("solid.fillet", &json!({"body": "plate", "radius": "0.5", "edges": [[-9.9165, 0, 2.4]]})).unwrap_err().to_string();
    assert!(error.contains("larger than the faces beside its edges allow"), "{error}");
    assert!(error.contains("it builds at a radius of 0.3"), "{error}");
    assert!(!error.contains("status 1001"), "{error}");
    let named: f64 = error.split_once("it builds at a radius of ").and_then(|(_, r)| r.split(' ').next()).and_then(|r| r.parse().ok()).unwrap();
    assert!(named > 0.38 && named < 0.4, "{error}");
}

/// The material the crease's round of `radius` takes off the plate (`fit` as the fillet's),
/// after checking the result is one closed valid body.
fn crease_round_removes(radius: &str, fit: Option<&str>) -> f64 {
    let mut s = plate_with_cut_round_top();
    let before = volume(&mut s);
    let mut params = json!({"body": "plate", "radius": radius, "edges": [[-9.9165, 0, 2.4]]});
    if let Some(fit) = fit {
        params["fit"] = json!(fit);
    }
    run(&mut s, "solid.fillet", params);
    {
        let state = s.model.state();
        let body = &state.body("plate").unwrap().body;
        assert_eq!(body.shell_count(), 1, "{radius} {fit:?}");
        assert!(body.validity().is_empty(), "{radius} {fit:?}: {:?}", body.validity());
    }
    before - volume(&mut s)
}

/// Below the limit the crease's round builds, one closed valid body, taking material off.
#[test]
fn crease_round_that_fits_the_narrow_round_builds() {
    let removed = crease_round_removes("0.39", None);
    assert!(removed > 0.0, "{removed}");
}

/// With `fit: reduce` the same round is reduced to a radius that builds: the search for the
/// largest that builds starts from the fit named (between 0.38 and 0.4 mm) and may end a
/// little past it, short of 0.41 mm, which the report found failing. The section a round takes
/// grows as its radius squared, so it takes off between 0.38²/0.39² and 0.41²/0.39² of what
/// the 0.39 mm round does.
#[test]
fn crease_round_too_large_for_a_narrow_round_reduces_to_fit() {
    let reduced = crease_round_removes("0.5", Some("reduce"));
    let at_039 = crease_round_removes("0.39", None);
    let ratio = reduced / at_039;
    assert!(ratio > 0.94 && ratio < 1.11, "{reduced} vs {at_039}");
}

#[cfg(feature = "solidcore")]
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

/// [T-4812](https://tickets.solidcraft.io/t/4812) with Certify geometry on: the rim's rounds along
/// the r 10 round (Fillet3, Fillet4) are certified on the r 10 round's definition. That round's
/// feet cross its spline wall's old end (u = 1, where the wall's tangent extension starts: `C^1`),
/// and the rim's crossing station sits there; the definition's enclosure over a box across that
/// line was refused at the order the certificate needs, at every budget, so both rounds failed
/// "not certified". The box is now taken on the wall's piece the feet are in. Every feature
/// builds and every body passes the check.
///
/// Before that, the rim's round along the first round, where the sliver runs down to its lowest,
/// was refused as cutting the part in pieces: at one of its 32 sections the plane solve had found
/// a ball touching the faces' extensions about 32 mm from the edge, whose section lies wholly
/// outside the part. No feature failing covers that refusal too.
#[test]
fn a_sliver_rim_along_a_round_on_an_extended_spline_wall_is_certified() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/t4812-spline-cut-sliver-rim-round.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let names: Vec<&str> = s.model.results.iter().map(|r| r.name.as_str()).collect();
    assert!(names.contains(&"Fillet3") && names.contains(&"Fillet4"), "{names:?}");
    let state = s.model.state();
    for b in &state.bodies {
        assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
    }
}

/// #851's knife-edge part, its three edges at the arc's front corner (the front's top edge, the
/// arc's top edge and the front upright at the arc) rounded R1000: no corner where the rounds
/// meet is found ("Unable to Compute Geometry"), which solidcore refuses as too large naming no
/// size. The exact fit is refused saying so; `fit: reduce` searches down and builds (the rounds
/// build at 2, 5 and 9 and fail from 10), where before it failed with the corner's bare status.
#[test]
fn a_huge_round_whose_corner_fails_is_reduced_to_one_that_builds() {
    let mut s = Session::default();
    let x0 = 41.166666666666664;
    run(&mut s, "solid.box", json!({"length": x0, "width": 21, "height": 10, "corner": [0, -21, 0], "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 21, "width": 21, "height": 10, "corner": [x0, -21, 0], "body_name": "Corner"}));
    run(&mut s, "solid.cylinder", json!({"radius": 21, "height": 10, "base": [x0 + 21.0, -21, 0], "body_name": "Round"}));
    run(&mut s, "solid.combine", json!({"target": "Corner", "tools": ["Round"], "operation": "cut"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Corner"], "operation": "join"}));
    let before = volume(&mut s);
    let edges = json!([[20, -21, 10], [47.3174, -6.1508, 10], [41.1667, -21, 5]]);
    let e = s.execute("solid.fillet", &json!({"edges": edges, "radius": 1000})).unwrap_err().to_string();
    assert!(e.contains("no corner where its rounds meet could be built at this size"), "{e}");
    assert!(!e.contains("status 1001"), "{e}");
    let out = run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1000, "fit": "reduce"}));
    let applied = out["radius_applied"].as_f64().unwrap_or_else(|| panic!("{out}"));
    assert!(applied > 2.0 && applied < 10.0, "{out}");
    // Each round takes at most its square corner less the ball's quarter disc, (1 - π/4) r², along
    // its edge: the front top edge 41.17 long, the front upright 10, and the arc's top edge a
    // quarter of the 21 mm wall (the material lies outside the wall, so at most (21 + r) / 21 of
    // the arc's length); the corner they meet in is counted twice over.
    let removed = before - volume(&mut s);
    let most = (1.0 - PI / 4.0) * applied * applied * (41.17 + 10.0 + PI / 2.0 * (21.0 + applied));
    assert!(removed > 0.0 && removed < most, "removed {removed} at r {applied}, at most {most}");
}

/// #27832's shape, made here: a block 60 x 20 (z 15 to 30) with a ridged prism joined in front
/// of its wall z = 15, the ridge along z at x = 25, rising 2 per mm to it and falling 0.3 per
/// mm past it, its top `low` below the block's top (y = 20). With `low` 0 the ridge just
/// reaches the top face: the wall has no height at (25, 20, 15), and its top edge is in two
/// pieces that run on into each other there.
fn ridge_before_a_wall(low: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let profile = [[16.0, 2.0 - low], [50.0, 2.0 - low], [50.0, 12.5 - low], [25.0, 20.0 - low]];
    run(&mut s, "sketch.line", json!({"points": profile, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 15, "operation": "new", "body_name": "Main"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 15, "operation": "join"}));
    s
}

/// #27832: a 2 mm round along the wall's top edge, picked on one side of the point where the
/// ridge touches the top face and taken through it by its tangent chain, builds. Each side's
/// round ends at the point on the ridge's face on its side, carried on behind the wall, so the
/// round takes off its section (1 - π/4) r² along the 60 mm edge less what the two ridge faces
/// keep, r³ (5/6 - π/4) / m for a face falling m per mm (the section's first moment in depth).
#[test]
fn a_round_builds_through_the_point_where_a_ridge_touches_its_face() {
    let mut s = ridge_before_a_wall(0.0);
    let before = volume(&mut s);
    let reply = run(&mut s, "solid.fillet", json!({"edges": [[10, 20, 15]], "radius": 2}));
    assert!(reply["warning"].is_null(), "{reply}");
    let state = s.model.state();
    let body = &state.body("Main").unwrap().body;
    assert_eq!(body.shell_count(), 1);
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let r: f64 = 2.0;
    let expected = (1.0 - PI / 4.0) * r * r * 60.0 - r.det_powi(3) * (5.0 / 6.0 - PI / 4.0) * (1.0 / 2.0 + 1.0 / 0.3);
    let removed = before - volume(&mut s);
    assert!((removed - expected).abs() < 1e-3, "removed {removed}, expected {expected}");
}

/// #27832: with the ridge's top 1.0043 mm below the block's top, the wall is 1.0043 mm high at
/// its lowest. A 2 mm round there was refused as too large (naming 1.004 mm, the size
/// `fit: reduce` built); since tangency-labs/solidcore#3466 it builds: the round keeps its
/// radius and the ridge's faces, carried on behind the wall, cut it off. It takes off its
/// section (1 - π/4) r² along the 60 mm edge less what each ridge face falling m per mm keeps:
/// at the depth h below the top (h past h0 = 1.0043, the ridge's top) the face keeps the
/// length (h - h0) / m of the round's width r - sqrt(r² - (r - h)²) behind the wall, so
/// (1 / m) times its integral over h in [h0, r] (Simpson, 2000 intervals).
#[test]
fn a_round_past_a_ridge_just_below_the_top_is_cut_off_by_its_faces() {
    let low = 1.0043;
    let mut s = ridge_before_a_wall(low);
    let before = volume(&mut s);
    let reply = run(&mut s, "solid.fillet", json!({"edges": [[10, 20, 15]], "radius": 2}));
    assert!(reply["warning"].is_null(), "{reply}");
    let state = s.model.state();
    let body = &state.body("Main").unwrap().body;
    assert_eq!(body.shell_count(), 1);
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let r: f64 = 2.0;
    let n = 2000_u32;
    let step = (r - low) / f64::from(n);
    let mut moment = 0.0;
    for i in 0..=n {
        let h = low + step * f64::from(i);
        let width = r - (r * r - (r - h) * (r - h)).max(0.0).sqrt();
        let w = if i == 0 || i == n {
            1.0
        } else if i % 2 == 1 {
            4.0
        } else {
            2.0
        };
        moment += w * (h - low) * width;
    }
    moment *= step / 3.0;
    let expected = (1.0 - PI / 4.0) * r * r * 60.0 - moment * (1.0 / 2.0 + 1.0 / 0.3);
    let removed = before - volume(&mut s);
    assert!((removed - expected).abs() < 1e-3, "removed {removed}, expected {expected}");
}

#[cfg(feature = "solidcore")]
/// #29960: a slab between two S-shaped spline sides, its four long edges rounded (5, 4, 4 and
/// 3 mm), then the edges round its flat end rounded 1.75 mm. Where the end's round turns from a
/// spline side onto an earlier round, the section the two rounds share ends on a corner of the
/// second round's parameter domain. Its trim on that round was the line joining the section's
/// ends, slipping along the arc by up to 0.14 mm, because the foot of the section's end on the
/// round was not found there. The display plan refuses a trim farther from its edge than 10
/// chords, so at the Ultra quality (a 0.0073 mm chord on this 73 mm part) it left the faces beside
/// the section out of the mesh. Built as the app builds a design without Certify geometry (a few
/// seconds; certified, these rounds take minutes), every face meshes at Ultra.
#[test]
fn a_round_ending_on_an_earlier_round_meshes_every_face_at_ultra() {
    use crate::doc::display_quality::DisplayQuality;
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [20, 20], [40, 0], [60, 20]]}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 20], [20, 40], [40, 20], [60, 40]]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]]}));
        run(&mut s, "sketch.line", json!({"points": [[60, 20], [60, 40]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10}));
        for (edge, radius) in [([20, 20, 10], 5), ([20, 40, 10], 4), ([20, 40, 0], 4), ([20, 20, 0], 3)] {
            run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": radius}));
        }
        run(&mut s, "solid.fillet", json!({"faces": [[60, 30, 5]], "radius": 1.75}));
        let state = s.model.state();
        let body = &state.bodies.first().unwrap().body;
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let ultra = DisplayQuality::Ultra;
        let tolerance = solidcraft_kernel::MeshTolerance { chord: ultra.chord(body.size()), angle: Some(ultra.angle()) };
        let plan = body.mesh_plan(&tolerance).unwrap();
        let meshed = plan.faces_with_triangles(body.face_count());
        assert!(meshed.iter().all(|&m| m), "faces left out of the mesh: {meshed:?}");
    });
}

/// The design of `rounded-rim-over-a-hole-0.67.1.sc` (#33635): a disc of radius 20, 10 thick,
/// a hole of radius 0.5 at (18.5, 0) cut 2 down from the top, and the top rim rounded 3. The
/// hole stands inside the round's band (the round's face reaches 17 from the axis), and its
/// floor, at z 8, lies below the round (at 18.5 from the axis the round is at
/// z = 7 + sqrt(9 - 1.5^2) = 9.598), so part of its void is the part's.
fn rim_round_over_a_hole(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Disc", "distance": 10, "operation": "new", "body_name": "Part"}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Hole"}));
    run(s, "sketch.circle.center", json!({"center": [18.5, 0], "radius": 0.5}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Hole", "distance": -2, "operation": "cut"}));
}

/// The feature `name`'s error, if it failed.
fn feature_error(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// #33635: SolidCraft 0.67.1 saved `rounded-rim-over-a-hole-0.67.1.sc` from the design above
/// when the round dropped the hole's void without a word: its volume then was the rounded disc's
/// with no hole at all, `4000 pi - 2 pi (20 - k r) (1 - pi/4) r^2` at r 3, k the spandrel's
/// centroid factor `(10 - 3 pi) / (3 (4 - pi))` (12331.79366516 mm3). This build refuses that
/// round, naming the hole (the blend family's pending result version,
/// `blend-band-feature-lost.txt`). Opened, the design is shown as saved, the rebuild says the
/// part came out differently and keeps it as saved with the round's refusal on its feature, and
/// Undo shows the rebuild: the round refused, the part as before it, hole and all. Rounded
/// fresh, the round is refused the same way.
#[test]
fn a_rim_round_that_lost_a_hole_saved_by_0_67_1_reopens_to_its_refusal() {
    let r = 3.0;
    let k = (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI));
    let saved_volume = 4000.0 * PI - 2.0 * PI * (20.0 - k * r) * (1.0 - PI / 4.0) * r * r;
    let unrounded = 4000.0 * PI - PI * 0.25 * 2.0;
    let refused = |e: &str| e.contains("hole inside its band");

    let mut fresh = Session::default();
    rim_round_over_a_hole(&mut fresh);
    let e = fresh.execute("solid.fillet", &json!({"edges": [[-20, 0, 10]], "radius": 3})).unwrap_err().to_string();
    assert!(refused(&e), "{e}");
    assert!((volume(&mut fresh) - unrounded).abs() < 1e-6 * unrounded, "the part stays as it was");

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rounded-rim-over-a-hole-0.67.1.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(feature_error(&s, "Rim"), None, "0.67.1 built it");
    assert!((volume(&mut s) - saved_volume).abs() < 1e-6 * saved_volume, "shown as 0.67.1 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(feature_error(&s, "Rim").is_some_and(|e| refused(&e)), "the rebuild's refusal is reported: {:?}", feature_error(&s, "Rim"));
    assert!((volume(&mut s) - saved_volume).abs() < 1e-6 * saved_volume, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(feature_error(&s, "Rim").is_some_and(|e| refused(&e)), "{:?}", feature_error(&s, "Rim"));
    assert!((volume(&mut s) - unrounded).abs() < 1e-6 * unrounded, "the rebuild keeps the hole: {}", volume(&mut s));
}

/// #4782 (the rig's `4782-fillet-two-end-verticals-past-a-full-round-reduce-fit`): both vertical
/// edges of an 80 x 15 x 20 box's end rounded 10 with fit reduce. The faces beyond the 15 wide
/// end are the box's parallel sides, so the end is not swallowed (no corner past it for a ball to
/// roll onto) and the rounds past the full round are refused, as before: reduce gives the full
/// round, 7.5, half the width, taking 2 (1 - pi/4) 7.5^2 off the end along the 20.
#[test]
fn a_box_end_past_its_full_round_reduces_to_the_full_round() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 80, "width": 15, "height": 20}));
    let out = run(&mut s, "solid.fillet", json!({"edges": [[80, 0, 10], [80, 15, 10]], "radius": 10, "fit": "reduce"}));
    assert_eq!(out["radius_applied"].as_f64(), Some(7.5), "{out}");
    let want = 24000.0 - 2.0 * (1.0 - PI / 4.0) * 7.5 * 7.5 * 20.0;
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
}

/// `ski-holder-slot-rounds-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save --allow-errors`): the slotted plate of tangency-labs/solidcore#3750 as a STEP import
/// from the same release, with a fillet of 0.1 mm along every edge of the top face. The release
/// refused it where a convex and a concave round meet as their common face narrows to zero width.
/// The file keeps the plate as it was before the rounds, at 279974.2430 mm³.
///
/// Opening shows the plate as saved with the refusal. The rebuild now builds the rounds and
/// reports the difference while keeping the saved plate. Undo shows the rebuilt plate at
/// 279971.766 mm³. That change is consistent with the rounds: (1 - π/4) r² ≈ 0.0021 mm³ per mm
/// removed at a square convex edge and added at a concave one. Rolling back to the Import shows
/// the same plate 0.69.0 saved.
#[test]
fn slot_mouth_rounds_0_69_0_refused_build_when_opened_and_keep_the_saved_plate() {
    let saved = 279974.2429869067;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ski-holder-slot-rounds-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path, "reuse_import": false}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    let refused = feature_error(&s, "Slot rounds");
    assert!(refused.as_deref().is_some_and(|e| e.contains("narrows to zero width")), "0.69.0 refused it: {refused:?}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("ski_holder came out differently"), "{said}");
    assert!(s.doc.find_feature("ski_holder Saved Model").is_some(), "{said}");
    assert_eq!(feature_error(&s, "Slot rounds"), None, "the rounds build now");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(feature_error(&s, "Slot rounds"), None);
    let rounded = volume(&mut s);
    assert!((rounded - 279971.766).abs() < 5e-3, "the rebuild's rounds: {rounded} against 279971.766 ({saved} saved)");
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "the plate before the rounds is as saved: {}", volume(&mut s));
}

/// The design of `cut-corner-top-round-reduce-0.67.1.sc`: a 20 cube whose front-right upright
/// edge is chamfered 0.5, its top front, chamfer and right edges then rounded 2 with fit reduce.
fn cut_corner_top_round(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(s, "solid.chamfer", json!({"edges": [[20, 0, 10]], "distance": 0.5}));
    run(s, "solid.fillet", json!({"edges": [[10, 0, 20], [19.75, 0.25, 20], [20, 10, 20]], "radius": 2, "fit": "reduce", "name": "Top round"}));
}

/// SolidCraft 0.67.1 saved `cut-corner-top-round-reduce-0.67.1.sc` from the design above. It
/// refused the rounds of 2 (the chamfer's band is crossed whole by the front's and the right's)
/// and reduced them to 0.853 (the block's volume then 7991.349178109803). This build swallows the
/// chamfer's short top edge (the blend family's pending result version,
/// `blend-chain-swallows-short-edge.txt`), so 2 builds as asked: the mitre of the three rounds,
/// 8000 - 0.5^2 / 2 x 20 less what the three prisms take off together, nothing reduced. Opened,
/// the saved block is shown as saved, the rebuild says it came out differently and keeps it, and
/// Undo shows it rebuilt, as the design built fresh here.
#[test]
fn a_reduced_top_round_saved_by_0_67_1_says_it_came_out_differently() {
    let saved_volume = 7991.349178109803;
    let mut fresh = Session::default();
    cut_corner_top_round(&mut fresh);
    let now = volume(&mut fresh);
    assert!(now < saved_volume - 20.0, "built at the radius asked, the rounds take more: {now} vs {saved_volume}");
    let round = fresh.model.results.iter().find(|r| r.name == "Top round").expect("the round");
    assert!(round.error.is_none() && round.warning.is_none(), "nothing reduced: {:?}", round.warning);

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cut-corner-top-round-reduce-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.1 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}

/// The design of `cut-corner-consume-reduce-0.67.1.sc`: a 20 cube whose front-right upright
/// edge is chamfered 0.2, its top front, chamfer and right edges and the chamfer's two uprights
/// then rounded 1 with fit reduce.
fn cut_corner_consume(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(s, "solid.chamfer", json!({"edges": [[20, 0, 10]], "distance": 0.2}));
    run(
        s,
        "solid.fillet",
        json!({"edges": [[10, 0, 20], [19.9, 0.1, 20], [20, 10, 20], [19.8, 0, 10], [20, 0.2, 10]], "radius": 1, "fit": "reduce", "name": "Corner round"}),
    );
}

/// SolidCraft 0.67.1 saved `cut-corner-consume-reduce-0.67.1.sc` from the design above. It
/// refused the corner of rounds 1 over the chamfer's face and reduced all five to 0.341 (the
/// block's volume then 7998.5084078332175). This build swallows the chamfer's face (the blend
/// family's pending result version, `blend-consume-small-faces.txt`): the ball, 1 in from the
/// front and the right, is clear of a cut of 0.2 (1 >= 0.2 / (2 - sqrt 2)), so 1 builds as
/// asked, the cube's corner rounded as if the chamfer were not there (solidcore-ops
/// `blend_room.rs::a_corner_of_rounds_swallows_a_small_cut_of_its_upright_edge`): 8000 less the
/// chamfer's prism 0.2^2 / 2 x 20, less three rounds (1 - pi/4) r^2 over 20 - r and the
/// corner's cube r^3 less its ball's eighth (pi/6) r^3, the chamfer's prism given back. Opened,
/// the saved block is shown as saved, the rebuild says it came out differently and keeps it, and
/// Undo shows it rebuilt at that closed form.
#[test]
fn a_reduced_corner_over_a_cut_saved_by_0_67_1_says_it_came_out_differently() {
    let saved_volume = 7998.5084078332175;
    let (l, c, r) = (20.0, 0.2, 1.0);
    let taken = 3.0 * (1.0 - PI / 4.0) * r * r * (l - r) + r * r * r * (1.0 - PI / 6.0) - 0.5 * c * c * l;
    let want = l * l * l - 0.5 * c * c * l - taken;
    let mut fresh = Session::default();
    cut_corner_consume(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - want).abs() < 1e-9 * want, "built at the radius asked, the cut swallowed: {now} vs {want}");
    let round = fresh.model.results.iter().find(|r| r.name == "Corner round").expect("the round");
    assert!(round.error.is_none() && round.warning.is_none(), "nothing reduced: {:?}", round.warning);

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cut-corner-consume-reduce-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.1 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let undone = volume(&mut opened);
    assert!((undone - want).abs() < 1e-9 * want, "rebuilt at the closed form: {undone} vs {want}");
}

/// The design of `strip-round-reduce-0.69.0.sc`: a 20 cube whose back-left upright edge is
/// chamfered 0.2, the chamfer's two upright edges (the 0.2828 wide strip's) then rounded 0.4 with
/// fit reduce.
fn strip_round(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(s, "solid.chamfer", json!({"edges": [[0, 20, 10]], "distance": 0.2}));
    run(s, "solid.fillet", json!({"edges": [[0.2, 20, 10], [0, 19.8, 10]], "radius": 0.4, "fit": "reduce", "name": "Strip round"}));
}

/// SolidCraft 0.69.0 saved `strip-round-reduce-0.69.0.sc` from the design above. It refused the
/// rounds of 0.4 (their bands on the 135 degree edges, 0.4 tan(pi/8) = 0.1657 each, together pass
/// the strip's 0.2828) and reduced them to 0.3414, two separate rounds: the block then
/// 8000 - 20 (0.2^2 / 2 + 2 x 0.3414^2 (tan(pi/8) - pi/8)) = 7999.4997. This build swallows the
/// strip (the blend family's pending result version, `blend-strip-swallowed-by-both-edges.txt`):
/// 0.4 is past 0.2 / (2 - sqrt 2) = 0.3414, so the ball clears the strip and 0.4 builds as asked,
/// the round of the cube's corner as if the strip were not there, 8000 - 20 (1 - pi/4) 0.4^2,
/// nothing reduced. Opened, the saved block is shown as saved, the rebuild says it came out
/// differently and keeps it, and Undo shows it rebuilt, as the design built fresh here.
#[test]
fn a_reduced_strip_round_saved_by_0_69_0_says_it_came_out_differently() {
    let saved_volume = 7999.499696083204;
    let reduced = 0.3414_f64;
    let saved_want = 8000.0 - 20.0 * (0.2 * 0.2 / 2.0 + 2.0 * reduced * reduced * ((PI / 8.0).det_tan() - PI / 8.0));
    assert!((saved_volume - saved_want).abs() < 1e-9, "0.69.0's body is the two reduced rounds: {saved_want}");

    let mut fresh = Session::default();
    strip_round(&mut fresh);
    let now = volume(&mut fresh);
    let want = 8000.0 - 20.0 * (1.0 - PI / 4.0) * 0.4 * 0.4;
    assert!((now - want).abs() < 1e-9, "the corner's round of 0.4: {now} vs {want}");
    let round = fresh.model.results.iter().find(|r| r.name == "Strip round").expect("the round");
    assert!(round.error.is_none() && round.warning.is_none(), "nothing reduced: {:?}", round.warning);

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/strip-round-reduce-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
    let round = opened.model.results.iter().find(|r| r.name == "Strip round").expect("the round");
    assert!(round.error.is_none() && round.warning.is_none(), "rebuilt with nothing reduced: {:?}", round.warning);
}
