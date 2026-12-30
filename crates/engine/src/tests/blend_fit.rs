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

/// `fillet-low-wall-0.70.0.sc`, saved by the 0.70.0 release (format 99) from the same three commands
/// as `fillet-low-wall-0.62.0.sc`. 0.70.0 built the edge-contact round too and saved
/// `overflow: roll_past`, so the format step must read it as well: the design opens as saved,
/// nothing is said to have come out differently, and a wider plate keeps that round.
#[test]
fn a_round_past_a_low_wall_rolling_past_saved_by_0_70_0_reopens_as_saved() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-low-wall-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert_opens_with_the_edge_contact_round(&mut s, "roll_past_keep_wall_edges");
    run(&mut s, "timeline.edit", json!({"feature": "Box1", "set": {"length": "50 mm"}}));
    let (got, want) = (volume(&mut s), 5160.0 + 1200.0 + 24.0 * edge_contact_section(2.0, 1.0));
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
}

/// Rolling past, every copy of a fillet beside a low wall carries its wall on as the original does,
/// and so does the round on every body of one fillet over two (#27370): a step 24 long and 1 high right
/// across its plate, its foot rounded 2, adds `carried_on_section(2, 1)` along 24 wherever it is built. With the other
/// choices each keeps its wall's top edge.
#[test]
fn every_copy_of_a_round_past_a_low_wall_carries_its_wall_on() {
    let choices = [
        ("roll_past", 24.0 * carried_on_section(2.0, 1.0)),
        ("roll_past_keep_wall_edges", 24.0 * edge_contact_section(2.0, 1.0)),
        ("keep_edges", 24.0 * edge_contact_section(2.0, 1.0)),
    ];
    for (overflow, round) in choices {
        for (copy, params) in [
            ("solid.pattern.rectangular", json!({"features": ["Step", "Round"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 50})),
            ("solid.mirror", json!({"features": ["Step", "Round"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}})),
        ] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 100, "width": 24, "height": 5, "body_name": "Main"}));
            let step = json!({"length": 15, "width": 24, "height": 1, "corner": [0, 0, 5], "operation": "join", "targets": ["Main"], "name": "Step"});
            run(&mut s, "solid.box", step);
            run(&mut s, "solid.fillet", json!({"edges": [[15, 12, 5]], "radius": 2, "overflow": overflow, "name": "Round"}));
            run(&mut s, copy, params);
            let (got, want) = (volume(&mut s), 12_000.0 + 2.0 * (360.0 + round));
            assert!((got - want).abs() < 1e-6, "{overflow}, {copy}: {got} vs {want}");
        }
        let mut s = Session::default();
        for (body, x) in [("A", 0), ("B", 100)] {
            run(&mut s, "solid.box", json!({"length": 40, "width": 24, "height": 5, "corner": [x, 0, 0], "operation": "new", "body_name": body}));
            let step = json!({"length": 15, "width": 24, "height": 1, "corner": [x, 0, 5], "operation": "join", "targets": [body]});
            run(&mut s, "solid.box", step);
        }
        run(&mut s, "solid.fillet", json!({"edges": [[15, 12, 5], [115, 12, 5]], "radius": 2, "overflow": overflow}));
        for body in ["A", "B"] {
            let got = solidcraft_kernel::measure(&s.model.state().body(body).unwrap().body).unwrap().volume;
            assert!((got - 5160.0 - round).abs() < 1e-6, "{overflow}, body {body}: {got}");
        }
    }
}

/// Every copy of a round reduced to fit beside a low wall is the round the original got, blended with
/// the other copies (a pattern of 4) or alone: rolling past it carries the wall on, and with the
/// other choices, or at a radius given for the edge, it ends on the wall's top edge. A block 1.5 from
/// the wall limits the round.
#[test]
fn every_copy_of_a_reduced_round_past_a_low_wall_is_the_originals() {
    let reduced = json!({"radius": 2, "fit": "reduce"});
    let given = json!({"radius": 2, "edge_radii": [1.25]});
    for (overflow, size, section) in [
        ("roll_past", &reduced, carried_on_section as fn(f64, f64) -> f64),
        ("roll_past_keep_wall_edges", &reduced, edge_contact_section),
        ("keep_edges", &reduced, edge_contact_section),
        ("roll_past", &given, edge_contact_section),
    ] {
        let sources = ["Step", "Block", "Round"];
        for (copies, copy, params) in [
            (2.0, "solid.pattern.rectangular", json!({"features": sources, "dir1": [1, 0, 0], "count1": 2, "spacing1": 50})),
            (4.0, "solid.pattern.rectangular", json!({"features": sources, "dir1": [1, 0, 0], "count1": 4, "spacing1": 50})),
            (2.0, "solid.mirror", json!({"features": sources, "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}})),
        ] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 200, "width": 24, "height": 5, "body_name": "Main"}));
            for (name, length, height, x) in [("Step", 15.0, 1.0, 0.0), ("Block", 2.0, 3.0, 16.5)] {
                let size = json!({"length": length, "width": 24, "height": height, "corner": [x, 0, 5], "operation": "join", "targets": ["Main"], "name": name});
                run(&mut s, "solid.box", size);
            }
            let mut fillet = json!({"edges": [[15, 12, 5]], "tangent_chain": false, "overflow": overflow, "name": "Round"});
            fillet.as_object_mut().unwrap().extend(size.as_object().unwrap().clone());
            let sharp = volume(&mut s);
            let reply = run(&mut s, "solid.fillet", fillet);
            let r = if size == &given { 1.25 } else { reply["radius_applied"].as_f64().unwrap() };
            let round = volume(&mut s) - sharp;
            assert!(r > 1.0 && r < 2.0 && (round - 24.0 * section(r, 1.0)).abs() < 1e-6, "{overflow}, {size}: {round} at {r}");
            run(&mut s, copy, params);
            let (got, want) = (volume(&mut s), 24_000.0 + copies * (360.0 + 144.0 + round));
            assert!((got - want).abs() < 1e-6, "{overflow}, {size}, {copy} to {copies}: {got} vs {want}");
        }
    }
}

/// `fillet-keep-edge-convex-0.55.0.sc`, saved by the 0.55.0 release (format 78) with its model from
/// the commands `solid.box` 40 x 30 x 10 and `solid.fillet` of the top front edge (20, 0, 10), r 15,
/// `fit: keep_edge`. The round is bigger than the 10 mm front face; 0.55.0 rolled past it and saved
/// 10,125.1038 mm3, with `fit: keep_edge` and no `overflow`, and 0.69.0 opens it the same. In the
/// section (y, z) the rolling ball is tangent to the top and to the front continued below the box,
/// its centre (r, -5); it crosses the bottom at xm = r - sqrt(r² - (r - 10)²) and the section loses
/// `10 xm + r (r - xm) - ∫₀^(r-xm) sqrt(r² - u²) du`, over the edge's 40. (Keeping the edge would
/// give 10,468.2496.) The fillet reads `roll_past_keep_wall_edges`
/// (`format/pending/fillet-low-wall-edge-contact.rs`), which rolls past this edge, so the rebuild
/// matches the saved model: opened beside a window nothing is said to have come out differently,
/// and a script's open keeps the timeline as saved.
#[test]
fn a_keep_edge_fillet_past_a_short_face_saved_by_0_55_0_reopens_as_saved() {
    let r: f64 = 15.0;
    let q = |u: f64| (u * (r * r - u * u).sqrt() + r * r * (u / r).det_asin()) / 2.0;
    let xm = r - (r * r - (r - 10.0) * (r - 10.0)).sqrt();
    let roll = 12000.0 - 40.0 * (10.0 * xm + r * (r - xm) - q(r - xm));
    assert!((roll - 10_125.103_8).abs() < 1e-4, "{roll}");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-keep-edge-convex-0.55.0.sc");
    let check = |s: &mut Session| {
        assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{:?}", s.model.results);
        let got = volume(s);
        assert!((got - roll).abs() < 1e-6, "{got} vs roll_past {roll}");
        assert_eq!(saved_fillet(s)["overflow"], "roll_past_keep_wall_edges");
    };
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    check(&mut opened);
    let mut scripted = Session::default();
    let reply = run(&mut scripted, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(!reply.to_string().contains("came out differently"), "{reply}");
    let names: Vec<&str> = scripted.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Box1", "Fillet1"], "nothing kept as saved");
    check(&mut scripted);
}

/// `fillet-low-wall-0.54.0.sc` with its fillet saved as `fit: keep_edge`, as formats 75 to 78
/// wrote it for a round ending on the wall's top edge: with no `overflow` it reads
/// `roll_past_keep_wall_edges` (`format/pending/fillet-low-wall-edge-contact.rs`) and keeps the
/// step's top edge; saved again, the fillet has no `fit` and states that. One that states
/// `roll_past` reads `roll_past_keep_wall_edges` and keeps the top edge too.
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
    assert_opens_with_the_edge_contact_round(&mut kept, "roll_past_keep_wall_edges");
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

/// The same with a hole in the low wall: it can't be carried on either, so rolling past, the round
/// is the one that keeps the wall's top edge, and the warning names it.
#[test]
fn a_round_that_cant_carry_a_low_wall_with_a_hole_on_says_so() {
    let built = |overflow: &str| {
        let mut s = leaning_step(90.0, 0.0, 25.0);
        let hole = json!({"radius": 0.2, "height": 10, "base": [5, 5.5, 12], "axis": [1, 0, 0], "operation": "cut", "targets": ["Main"]});
        run(&mut s, "solid.cylinder", hole);
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", concave_round_with(json!([[15, 5, 5]]), 2.0, overflow));
        assert_edge_contact_warning(&s, overflow);
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty(), "{overflow}");
        volume(&mut s) - before
    };
    let (kept, rolled) = (built("keep_edges"), built("roll_past"));
    assert!(kept > 1.0 && (kept - rolled).abs() < 1e-6, "{kept} against {rolled}");
}

/// Of two rounds in one fillet beside low walls with holes, the warning names the one that can't
/// be carried on: a rib 1 high with a blind bore in each side, its floor level on the left and rising
/// 25 degrees on the right. Each round is the one it gets alone.
#[test]
fn of_two_rounds_beside_low_walls_with_holes_the_warning_names_the_one_not_carried_on() {
    let added = |edges: serde_json::Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let up = 5.0 + 19.0 * 25.0_f64.to_radians().det_tan();
        let outline = [[-20.0, 0.0], [20.0, 0.0], [20.0, up], [1.0, 5.0], [1.0, 6.0], [-1.0, 6.0], [-1.0, 5.0], [-20.0, 5.0]];
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 24, "operation": "new", "body_name": "Main"}));
        for x in [-1.0, 0.4] {
            let bore = json!({"radius": 0.2, "height": 0.6, "base": [x, 5.5, 12], "axis": [1, 0, 0], "operation": "cut", "targets": ["Main"]});
            run(&mut s, "solid.cylinder", bore);
        }
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", round_rolling_past(edges, 2.0));
        assert!(s.model.state().body("Main").unwrap().body.validity().is_empty());
        (volume(&mut s) - before, s)
    };
    let (left, carried) = added(json!([[-1, 5, 5]]));
    assert!(carried.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{:?}", carried.model.results);
    let (right, kept) = added(json!([[1, 5, 5]]));
    assert_rolled_warning(&kept);
    let (both, s) = added(json!([[-1, 5, 5], [1, 5, 5]]));
    assert!((both - left - right).abs() < 1e-6, "{both} vs {left} and {right}");
    assert_rolled_warning(&s);
    let warning = s.model.results.last().and_then(|res| res.warning.clone()).unwrap_or_default();
    assert!(warning.contains("(1, 5, 5)") && !warning.contains("(-1, 5, 5)"), "{warning}");
}

/// A rib 1 high with a blind bore of radius 0.2 in each side: rounds of 1.25 along both, in one
/// fillet rolling past, carry both sides on as without them, less each bore's column: the round
/// stands r - sqrt(r^2 - (r - z)^2) before the wall at height z.
#[test]
fn rounds_carry_both_sides_of_a_rib_with_blind_bores_on() {
    let mut s = rib_on_plate(1.0);
    for (x, y) in [(-5.0, -3.0), (0.4, 3.0)] {
        let bore = json!({"radius": 0.2, "height": 4.6, "base": [x, y, 0.5], "axis": [1, 0, 0], "operation": "cut", "targets": ["Main"]});
        run(&mut s, "solid.cylinder", bore);
    }
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", round_rolling_past(json!([[1, 5, 0], [-1, 5, 0]]), 1.25));
    let (r, n) = (1.25_f64, 20_000);
    let column: f64 = (0..n)
        .map(|i| {
            let a = std::f64::consts::PI * (i as f64 + 0.5) / n as f64;
            let down = r - (0.5 - 0.2 * a.det_cos());
            (r - (r * r - down * down).sqrt()) * 2.0 * (0.2 * a.det_sin()).det_powi(2) * std::f64::consts::PI / n as f64
        })
        .sum();
    let (got, want) = (volume(&mut s) - before, 40.0 * carried_on_section(r, 1.0) - 2.0 * column);
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{:?}", s.model.results);
    assert!(s.model.state().body("Main").unwrap().body.validity().is_empty());
}

/// A step `h` high along x, 30 long, its wall at y = 0 over the floor at z = 0.
fn step_along_x(h: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    let outline = [[-40.0, -12.0], [12.0, -12.0], [12.0, h], [0.0, h], [0.0, 0.0], [-40.0, 0.0]];
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "operation": "new", "body_name": "Main"}));
    s
}

/// A low wall's foot and its top edge in one fillet rolling past: the top edge's round takes the
/// wall away and moves the foot, so the two are rounded together, as with the wall's edge kept. Made
/// after it, the foot's round went to the edge now nearest the pick, the floor's end edge.
#[test]
fn a_low_walls_foot_and_top_edge_in_one_fillet_round_no_other_edge() {
    for (h, r) in [(1.0, 5.0), (1.0, 10.0), (6.0, 10.0)] {
        for x in [2.0, 15.0, 28.0] {
            let built = |overflow: &str| {
                let mut s = step_along_x(h);
                let before = volume(&mut s);
                let made = s.execute("solid.fillet", &concave_round_with(json!([[x, 0, 0], [x, 0, h]]), r, overflow));
                made.map(|_| volume(&mut s) - before).ok()
            };
            let (rolled, kept) = (built("roll_past"), built("roll_past_keep_wall_edges"));
            let same = match (rolled, kept) {
                (Some(a), Some(b)) => (a - b).abs() < 1e-6,
                (a, b) => a.is_none() && b.is_none(),
            };
            assert!(same, "wall {h}, round {r}, picked at {x}: {rolled:?} against {kept:?}");
        }
    }
}

/// A wall 6 high whose top edge has a round of 1: a round of 10 along its foot is tangent to that
/// round and the floor, so no warning says that it ends on the wall's top edge. By hand: its centre
/// is 10 up and sqrt(11^2 - 5^2) from the top round's axis, and it adds the polygon of the two
/// centres, the floor's contact, the foot and the wall's end less both circles' sectors.
#[test]
fn a_round_tangent_to_a_low_walls_rounded_top_has_no_warning() {
    let mut s = step_along_x(6.0);
    run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 6]], "radius": 1}));
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", round_rolling_past(json!([[2, 0, 0]]), 10.0));
    let across = 96.0_f64.sqrt();
    let turn = (5.0 / 11.0_f64).det_asin();
    let polygon = (across - 1.0) * 10.0 - (across - 1.0) * 5.0 / 2.0 + 5.0 / 2.0;
    let want = 30.0 * (polygon - 100.0 * (std::f64::consts::FRAC_PI_2 - turn) / 2.0 - turn / 2.0);
    let got = volume(&mut s) - before;
    assert!((got - want).abs() < 1e-4, "{got} vs {want}");
    assert!(s.model.results.iter().all(|res| res.error.is_none() && res.warning.is_none()), "{:?}", s.model.results);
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

/// #42380: a boss exactly as wide as the flat between a plate's two rounded or chamfered long edges
/// parts that flat into two pieces that meet only at the two points it touches. A round at its foot
/// rolls over the edges beside the flat there. Finished on the flat alone it was 4 to 13 % off with
/// nothing said: it is refused, or has the volume a ball rolled round the foot leaves. By hand: the
/// space under that ball, by quadrature round the boss (`right`, mm³, for the radii 1, 2 and 4). A
/// boss a hundredth of a mm narrower touches neither edge, and its round of 2 builds.
#[test]
fn a_round_at_the_foot_of_a_boss_as_wide_as_the_flat_is_right_or_refused() {
    let foot = |command: &str, size: &str, r: f64, radius: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 80, "height": 20, "operation": "new", "body_name": "A"}));
        run(&mut s, command, json!({"body": "A", "edges": [[60, 40, 20], [0, 40, 20]], size: 5}));
        run(&mut s, "solid.cylinder", json!({"base": [30, 40, 20], "radius": radius, "height": 15, "operation": "join", "targets": ["A"]}));
        let before = volume(&mut s);
        let made = s.execute("solid.fillet", &json!({"body": "A", "edges": [[30, 40.0 + radius, 20]], "radius": r}));
        made.map(|_| volume(&mut s) - before).map_err(|e| e.to_string())
    };
    for (command, size, right) in [("solid.fillet", "radius", [33.16, 129.43, 493.6]), ("solid.chamfer", "distance", [30.33, 116.47, 441.3])] {
        for (r, right) in [1.0, 2.0, 4.0].into_iter().zip(right) {
            if let Ok(added) = foot(command, size, r, 25.0) {
                assert!(rel(added, right) < 1e-3, "{command}, round {r}: {added} for {right}");
            }
        }
    }
    let narrower = foot("solid.fillet", "radius", 2.0, 24.99).unwrap();
    assert!(rel(narrower, 129.43) < 5e-3, "{narrower}");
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

/// A 20 mm cube with all twelve edges filleted at 10.001 mm, reduced to fit. SolidCraft 0.69.0
/// saved it as `reduced-cube-half-side-0.69.0.sc` with the radius 9.99, the size its refusal
/// named: the cube rounded so has the volume a^3 + 6 a^2 r + 3 pi a r^2 + 4/3 pi r^3, a = 20 - 2 r
/// (its core, six slabs, twelve quarter rounds and eight corners of a ball). The search for the
/// largest radius that fits now goes on to 10, half the side, where a = 0 and only the ball is left:
/// it was refused, and builds (the blend family's pending result version,
/// `blend-ball-filled-part.txt`). The saved rounds keep their size until they are given another.
#[test]
fn a_cube_reduced_to_fit_saved_by_0_69_0_keeps_its_size() {
    let rounded = |r: f64| {
        let a = 20.0 - 2.0 * r;
        a * a * a + 6.0 * a * a * r + 3.0 * PI * a * r * r + 4.0 / 3.0 * PI * r * r * r
    };
    let mut fresh = Session::default();
    run(&mut fresh, "solid.box", json!({"length": 20, "width": 20, "height": 20, "center": [0, 0, 0], "body_name": "Cube"}));
    let mut edges = Vec::new();
    for (a, b) in [(10, 10), (10, -10), (-10, 10), (-10, -10)] {
        edges.extend([json!([0, a, b]), json!([a, 0, b]), json!([a, b, 0])]);
    }
    run(&mut fresh, "solid.fillet", json!({"edges": edges, "radius": 10.001, "fit": "reduce"}));
    assert!((volume(&mut fresh) - rounded(10.0)).abs() < 1e-6, "built here: {}", volume(&mut fresh));

    stays_as_saved_until_its_size_changes("reduced-cube-half-side-0.69.0.sc", "Round", 9.99, rounded(9.99), rounded(10.0));
}

/// A 10 x 25 x 9.9 bar with its four long edges asked at 6, reduced to fit, as SolidCraft 0.69.0
/// saved it (`reduced-bar-long-edges-0.69.0.sc`): reduced to 4.95, so `(4 - pi) 4.95^2` is gone along
/// 25. A refusal's suggestion may name another size than it did, but a reduced radius is still
/// searched from the size it was: made new the bar comes out as 0.69.0 made it, and the saved file
/// opens and rechecks with nothing to say.
#[test]
fn a_bar_s_round_reduced_to_fit_comes_out_as_0_69_0_reduced_it() {
    let want = 25.0 * (10.0 * 9.9 - (4.0 - PI) * 4.95 * 4.95);
    let mut fresh = Session::default();
    run(&mut fresh, "solid.box", json!({"length": 10, "width": 25, "height": 9.9, "corner": [0, 0, 0]}));
    let along = json!([[0, 12.5, 0], [10, 12.5, 0], [0, 12.5, 9.9], [10, 12.5, 9.9]]);
    run(&mut fresh, "solid.fillet", json!({"edges": along, "radius": 6, "fit": "reduce"}));
    let made = volume(&mut fresh);
    assert!((made - want).abs() < 1e-6, "made here: {made} vs {want}");

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reduced-bar-long-edges-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let kept = volume(&mut opened);
    assert!((kept - want).abs() < 1e-6, "opened: {kept} vs {want}");
}

/// The radius a refusal suggests builds, as it is shown: read back off the words, as the Fillet
/// dialog's button reads it, on widths whose half has more decimals than are shown and on a
/// pentagon's prism. Each is half the width to the decimals shown.
#[test]
fn a_radius_a_refusal_suggests_builds_as_it_is_shown() {
    let read = |s: &mut Session, edges: &serde_json::Value, r: f64, what: &str| -> f64 {
        let refused = s.execute("solid.fillet", &json!({"edges": edges, "radius": r})).map(|_| ()).expect_err(what);
        match refused.largest_fit() {
            Some(solidcraft_kernel::BlendFit::Radius(named)) => named,
            other => panic!("{what}: {other:?} in {refused}"),
        }
    };
    for w in [20.0, 20.0 / 3.0, 7.123_456_789, 13.333_333_4, 333.33] {
        for long in [1.0, 2.5] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": w, "width": w * long, "height": w, "corner": [0, 0, 0]}));
            let mid = w * long / 2.0;
            let edges = json!([[0, mid, 0], [w, mid, 0], [0, mid, w], [w, mid, w]]);
            for over in [1.001, 1.2] {
                let what = format!("{w} x {long}, asked {over} of half");
                let named = read(&mut s, &edges, w / 2.0 * over, &what);
                assert!((named - w / 2.0).abs() < 2e-6, "{what}: {named}");
                run(&mut s, "solid.fillet", json!({"edges": edges, "radius": named}));
                let (got, want) = (volume(&mut s), w * long * (w * w - (4.0 - PI) * named * named));
                assert!((got - want).abs() < 1e-9 * want, "{what}, at {named}: {got} vs {want}");
                run(&mut s, "edit.undo", json!({}));
            }
        }
    }
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let at: Vec<[f64; 2]> = (0..5).map(|i| (0.3 + f64::from(i) * PI * 0.4).det_sin_cos()).map(|(y, x)| [7.7 * x, 7.7 * y]).collect();
    run(&mut s, "sketch.line", json!({"points": at, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 31}));
    let rim: Vec<[f64; 3]> = (0..5).map(|i| [(at[i][0] + at[(i + 1) % 5][0]) / 2.0, (at[i][1] + at[(i + 1) % 5][1]) / 2.0, 31.0]).collect();
    let named = read(&mut s, &json!(rim), 7.0, "a pentagon's prism");
    run(&mut s, "solid.fillet", json!({"edges": rim, "radius": named}));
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

/// The two rounds meet at the end of the bar, removing two square corners less
/// their quarter circles. Moving a wall changes both radii, even after reopening.
#[test]
fn full_round_tracks_the_spacing_of_the_picked_walls() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":6,"height":10,"name":"Bar"}));
    let out = run(&mut s, "solid.fillet", json!({"type":"full_round","faces":[[20,0,5],[40,3,5],[20,6,5]],"name":"End"}));
    let expected = |width: f64| (40.0 * width - 2.0 * (1.0 - PI / 4.0) * (width / 2.0).det_powi(2)) * 10.0;
    assert_eq!(out["radius_applied"], 3.0, "{out}");
    assert!(rel(volume(&mut s), expected(6.0)) < 1e-8);
    let feature = s.doc.find_feature("End").unwrap();
    assert_eq!(feature.face_names.len(), 3);
    assert!(feature.kind.inputs().is_empty(), "the walls set the radius");
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut s, "timeline.edit", json!({"feature":"Bar","set":{"width":"8 mm"}}));
    assert!(rel(volume(&mut s), expected(8.0)) < 1e-8);
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), expected(6.0)) < 1e-8);
}

/// A feature mirror only has edge picks at the destination. It cannot verify
/// that the walls survive and the selected end disappears there.
#[test]
fn full_round_refuses_edge_only_feature_replay() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":6,"height":10,"corner":[0,10,0]}));
    run(&mut s, "solid.fillet", json!({"type":"full_round","faces":[[20,10,5],[40,13,5],[20,16,5]],"name":"End"}));
    let before = s.doc.to_json();
    let err = s.execute("solid.mirror", &json!({"features":["End"],"plane":"XZ"})).unwrap_err().to_string();
    assert!(err.contains("a full round needs its three faces"), "{err}");
    assert_eq!(s.doc.to_json(), before);
}

/// The sloping end is 10 mm wide, but the sides are 6 mm apart. Their midplane
/// x = 3 meets the inward offset of 3y - 4x = 48 at y = 15. What remains is
/// the 6 x 15 rectangle and a semicircle of radius 3, extruded 10.
#[test]
fn full_round_is_tangent_to_a_sloping_end_in_either_side_order() {
    for sides in [[0, 6], [6, 0]] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.line", json!({"points":[[0,0],[6,0],[6,24],[0,16]],"closed":true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":10}));
        let out = run(&mut s, "solid.fillet", json!({"type":"full_round","faces":[[sides[0],8,5],[3,20,5],[sides[1],8,5]]}));
        assert_eq!(out["radius_applied"], 3.0, "{out}");
        assert!(rel(volume(&mut s), (90.0 + 4.5 * PI) * 10.0) < 1e-8);
        assert!(s.model.state().bodies[0].body.validity().is_empty());
    }
}

#[test]
fn full_round_refuses_ambiguous_faces_or_a_manual_size_without_changing_the_bar() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":6,"height":10}));
    let faces = [[20, 0, 5], [40, 3, 5], [20, 6, 5]];
    for params in [
        json!({"type":"full_round","faces":[faces[0],faces[1]]}),
        json!({"type":"full_round","faces":[faces[0],faces[1],faces[0]]}),
        json!({"type":"full_round","faces":[faces[0],faces[1],[20,3,10]]}),
        json!({"type":"full_round","faces":faces,"radius":3}),
        json!({"type":"full_round","faces":faces,"edges":[[40,0,5]]}),
        json!({"type":"full_round","faces":faces,"fit":"reduce"}),
    ] {
        let error = s.execute("solid.fillet", &params).unwrap_err().to_string();
        assert!(error.contains("full round"), "{error}");
        assert_eq!(s.doc.features.len(), 1);
        assert!(rel(volume(&mut s), 2400.0) < 1e-8);
    }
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

/// What a round of radius `r` along the foot of a square-walled boss adds, the walls `perimeter`
/// long and meeting at `corners` equal turns: at a distance x from the wall it stands
/// `h = r - sqrt(r² - (r - x)²)` high along `perimeter + 2 x corners tan(turn / 2)`, so
/// `(1 - π/4) r² perimeter + 2 corners tan(turn / 2) (5/6 - π/4) r³`.
fn round_at_a_boss_foot(r: f64, perimeter: f64, corners: f64) -> f64 {
    let turn = 2.0 * PI / corners;
    (1.0 - PI / 4.0) * r * r * perimeter + 2.0 * corners * (turn / 2.0).det_tan() * (5.0 / 6.0 - PI / 4.0) * r * r * r
}

/// A chord round goes round the outside corners of a square boss on a plate at any size: the
/// walls stand square to the plate, so a chord of `r` sqrt 2 is the round of radius `r`.
#[test]
fn a_chord_round_goes_round_the_foot_of_a_square_boss() {
    for r in [0.2, 0.5, 1.0, 2.0, 2.5, 5.0] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 10], "length": 20, "width": 20, "height": 10, "operation": "join"}));
        let before = volume(&mut s);
        assert!((before - 40_000.0).abs() < 1e-6, "{before}");
        let foot = [[10, 0, 10], [0, 10, 10], [-10, 0, 10], [0, -10, 10]];
        run(&mut s, "solid.fillet", json!({"edges": foot, "radius": r * 2f64.sqrt(), "type": "chord"}));
        let (added, want) = (volume(&mut s) - before, round_at_a_boss_foot(r, 80.0, 4.0));
        assert!((added - want).abs() < 1e-4 * want, "radius {r}: {added} against {want}");
    }
}

/// `chord-round-hexagon-boss-0.69.0.sc` was saved by SolidCraft 0.69.0 (`solidcraft-cli run --save
/// --allow-errors`): a hexagonal boss, 10 on a side and 10 high, on a 60 x 60 x 10 plate, with a
/// chord round ("Base round") round its foot whose width is a parameter. At 2 sqrt 2 the release
/// builds it; at 0.5 sqrt 2, as saved, it refused the corners and kept the body without the round.
/// The round builds now, so the body is said to have come out differently and is kept as saved,
/// and Undo shows it with the round.
#[test]
fn a_chord_round_saved_refused_by_0_69_0_builds_when_opened() {
    let bare = 36_000.0 + 1500.0 * 3f64.sqrt();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chord-round-hexagon-boss-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused = feature_error(&s, "Base round");
    assert!(refused.as_deref().is_some_and(|e| e.contains("Fillet Corner Error")), "0.69.0 refused it: {refused:?}");
    assert!(rel(volume(&mut s), bare) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert_eq!(feature_error(&s, "Base round"), None, "the round builds now");
    assert!(rel(volume(&mut s), bare) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let (added, want) = (volume(&mut s) - bare, round_at_a_boss_foot(0.5, 60.0, 6.0));
    assert!((added - want).abs() < 1e-3 * want, "{added} against {want}");
}

/// The design of `cut-corner-top-round-reduce-0.67.1.sc`: a 20 cube whose front-right upright
/// edge is chamfered 0.5, its top front, chamfer and right edges then rounded 2 with fit reduce.
fn cut_corner_top_round(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(s, "solid.chamfer", json!({"edges": [[20, 0, 10]], "distance": 0.5}));
    run(s, "solid.fillet", json!({"edges": [[10, 0, 20], [19.75, 0.25, 20], [20, 10, 20]], "radius": 2, "fit": "reduce", "name": "Top round"}));
}

/// The design in `src/tests/fixtures/<name>`, opened as a window opens it, with what its recheck says.
fn opened_as_saved(name: &str) -> (Session, String) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// The radii `name` was rounded with, when it was reduced.
fn radii(s: &Session, name: &str) -> Option<Vec<f64>> {
    let id = s.doc.find_feature(name)?.id;
    Some(s.model.state().fitted_edges(id)?.into_iter().map(|(_, r)| r).collect())
}

fn warning(s: &Session, name: &str) -> String {
    s.model.results.iter().find(|r| r.name == name).and_then(|r| r.warning.clone()).unwrap_or_default()
}

/// The reduced fillet `name` of the design in `file`, saved by an older version at `radius` with a
/// volume of `saved` though this version builds more, stays as it was: opened, rebuilt from the
/// design alone, saved and opened again, renamed, and with an edit elsewhere in the design. An
/// edit that asks for the same round keeps it too; one of its size gets `now`, and says so.
fn stays_as_saved_until_its_size_changes(file: &str, name: &str, radius: f64, saved: f64, now: f64) {
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6;
    assert!((saved - now).abs() > 1e-3, "this version builds another size");
    let (mut s, said) = opened_as_saved(file);
    assert!(!said.contains("differently"), "{said}");
    assert!(near(volume(&mut s), saved), "rebuilt as saved: {}", volume(&mut s));
    let as_saved = |s: &Session| radii(s, name).is_some_and(|used| !used.is_empty() && used.iter().all(|r| (r - radius).abs() < 1e-12));
    assert!(as_saved(&s), "{:?}", radii(&s, name));
    assert!(warning(&s, name).contains("as it was saved"), "{}", warning(&s, name));

    // From the design alone, twice, and the ways a file is read.
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(as_saved(&again) && near(volume(&mut again), saved), "{}", volume(&mut again));
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let mut again = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    assert!(as_saved(&again) && near(volume(&mut again), saved), "{}", volume(&mut again));

    // An edit elsewhere: a block beside it, before it in the timeline.
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    run(&mut s, "solid.box", json!({"corner": [500, 0, 0], "length": 1, "width": 1, "height": 1, "body_name": "Beside"}));
    let end = s.doc.features.len();
    run(&mut s, "timeline.roll_to", json!({"position": end}));
    assert!(as_saved(&s) && near(volume(&mut s), saved + 1.0), "{}", volume(&mut s));

    // The same round again, by both commands that edit it.
    run(&mut s, "timeline.rename", json!({"feature": name, "name": "Renamed"}));
    run(&mut s, "timeline.rename", json!({"feature": "Renamed", "name": name}));
    let f = serde_json::to_value(s.doc.find_feature(name).unwrap()).unwrap();
    let asked = f["radius"].as_str().unwrap().to_string();
    let same = run(&mut s, "timeline.edit", json!({"feature": name, "set": {"radius": format!("{asked} mm")}}));
    assert!(same.get("note").is_none() && as_saved(&s), "{same}");
    let params =
        |radius: &str| json!({"edges": f["edges"], "radius": radius, "fit": "reduce", "turn": f.get("turn").cloned().unwrap_or(json!("mitre"))});
    let same = run(&mut s, "timeline.redefine", json!({"feature": name, "command": "solid.fillet", "params": params(&asked)}));
    assert!(same.get("note").is_none() && as_saved(&s), "{same}");
    assert!(near(volume(&mut s), saved + 1.0), "{}", volume(&mut s));

    // Another size, then the one it asked for: this version's.
    let smaller = format!("{}", radius / 2.0);
    let said = run(&mut s, "timeline.redefine", json!({"feature": name, "command": "solid.fillet", "params": params(&smaller)}));
    assert!(said["note"].as_str().is_some_and(|n| n.contains("the size this version builds")), "{said}");
    run(&mut s, "timeline.edit", json!({"feature": name, "set": {"radius": asked}}));
    assert!((volume(&mut s) - now - 1.0).abs() < 1e-6, "{} vs {now}", volume(&mut s));
}

/// SolidCraft 0.67.1 saved `cut-corner-top-round-reduce-0.67.1.sc` from the design above. It
/// refused the rounds of 2 (the chamfer's band is crossed whole by the front's and the right's)
/// and reduced them to 0.853 (the block's volume then 7991.349178109803). This build swallows the
/// chamfer's short top edge (the blend family's pending result version,
/// `blend-chain-swallows-short-edge.txt`), so 2 builds as asked: the mitre of the three rounds,
/// 8000 - 0.5^2 / 2 x 20 less what the three prisms take off together, nothing reduced. The saved
/// round keeps its size ([`solidcraft_doc::SavedRadii`]) until it is given another.
#[test]
fn a_reduced_top_round_saved_by_0_67_1_keeps_its_size() {
    let saved_volume = 7991.349178109803;
    let mut fresh = Session::default();
    cut_corner_top_round(&mut fresh);
    let now = volume(&mut fresh);
    assert!(now < saved_volume - 20.0, "built at the radius asked, the rounds take more: {now} vs {saved_volume}");
    let round = fresh.model.results.iter().find(|r| r.name == "Top round").expect("the round");
    assert!(round.error.is_none() && round.warning.is_none(), "nothing reduced: {:?}", round.warning);
    stays_as_saved_until_its_size_changes("cut-corner-top-round-reduce-0.67.1.sc", "Top round", 0.853, saved_volume, now);
}

/// `mitred-end-round-0.69.0.sc` was saved by SolidCraft 0.69.0: a bar lofted under a top that
/// bends inside one smooth face, its end mitred 20 degrees, and a 1 mm round along the end's top
/// edge. The ball's contact on the top turns where the top starts to bend, and 0.69.0 refused the
/// round for that kink ("SMLib's result is not a closed solid"). Opened now, the round is split
/// there and builds: the rebuild says the body came out differently, keeps it as saved, and Undo
/// shows the rounded one with the round's two faces, 5.637 mm3 smaller (as
/// `a_round_is_split_where_a_mitred_end_turns_its_rail` in solidcore measures it).
#[test]
fn a_round_kinked_by_a_mitred_end_saved_by_0_69_0_now_builds() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mitred-end-round-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    let saved = volume(&mut opened);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("6 faces saved, 8 rebuilt"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let round = opened.model.results.iter().find(|r| r.name == "End round").expect("the round");
    // (a warning is left: the parameter that mitred the end moved the edge picked, so it was found
    // by its geometry)
    assert!(round.error.is_none(), "{:?}", round.error);
    let state = opened.model.state();
    assert_eq!(state.bodies.len(), 1);
    assert!(state.bodies[0].body.validity().is_empty(), "{:?}", state.bodies[0].body.validity());
    drop(state);
    let taken = saved - volume(&mut opened);
    assert!((taken - 5.636797).abs() < 1e-3, "{taken}");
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
/// corner's cube r^3 less its ball's eighth (pi/6) r^3, the chamfer's prism given back. The saved
/// round, by 0.67.1 and by 0.69.0, keeps its size until it is given another.
#[test]
fn a_reduced_corner_over_a_cut_saved_by_0_67_1_and_0_69_0_keeps_its_size() {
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

    for file in ["cut-corner-consume-reduce-0.67.1.sc", "cut-corner-consume-reduce-0.69.0.sc"] {
        stays_as_saved_until_its_size_changes(file, "Corner round", 0.341, saved_volume, want);
    }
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
/// nothing reduced. The saved rounds keep their size until they are given another.
#[test]
fn a_reduced_strip_round_saved_by_0_69_0_keeps_its_size() {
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

    stays_as_saved_until_its_size_changes("strip-round-reduce-0.69.0.sc", "Strip round", 0.3414, saved_volume, now);
}

/// `boss-foot-round-reduce-0.69.0.sc`, saved by SolidCraft 0.69.0: an 80 x 80 x 20 block with a
/// boss of radius 10 on it and one of radius 4 joined 7 from its middle, 1 mm past its side, the
/// foot of the first rounded 1.5 with fit reduce, which gave 0.999. This version runs the round on
/// behind the small boss, so a new one of 1.5 builds whole, and only one higher than the 10 mm boss
/// is reduced, to 10. The saved round keeps its size beside both. The volumes are the exact ones:
/// the round's section integrated round the big boss, less what lies inside the small one.
#[test]
fn a_reduced_foot_round_saved_by_0_69_0_keeps_its_size_though_a_new_one_is_reduced_too() {
    let (mut s, said) = opened_as_saved("boss-foot-round-reduce-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    let saved = volume(&mut s);
    assert_eq!(radii(&s, "Foot round"), Some(vec![0.999, 0.999]));
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::Fillet { saved_radii, .. } = &mut f.kind {
            let [saved] = std::mem::take(saved_radii).try_into().unwrap();
            assert_eq!((saved.asked, saved.edges.iter().map(|e| e.radius).collect::<Vec<_>>()), (1.5, vec![0.999, 0.999]));
        }
    }
    let mut fresh = Session::new(doc);
    let now = volume(&mut fresh);
    has_volume(&mut fresh, 131214.783408, "a new round of 1.5");
    assert_eq!((radii(&fresh, "Foot round"), warning(&fresh, "Foot round").as_str()), (None, ""), "nothing reduced");
    run(&mut fresh, "timeline.edit", json!({"feature": "Foot round", "set": {"radius": "12"}}));
    has_volume(&mut fresh, 132802.816098, "a new round of 12, reduced to 10");
    assert!(radii(&fresh, "Foot round").is_some_and(|r| !r.is_empty() && r.iter().all(|r| *r == 10.0)), "{:?}", radii(&fresh, "Foot round"));
    let said = warning(&fresh, "Foot round");
    assert!(said.contains("the radius is reduced to 10 mm") && said.contains("the largest that fits"), "{said}");
    stays_as_saved_until_its_size_changes("boss-foot-round-reduce-0.69.0.sc", "Foot round", 0.999, saved, now);
}

/// `narrow-strip-round-reduce-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`): a
/// strip 32 x 7 x 5, a long top edge asked for 40 with fit reduce (#38866). 0.70.0 took the largest
/// radius that builds, 20.36, which cuts across the strip and leaves 0.0002 mm³ of it. A new one is
/// reduced to 4.99, the largest that stays on both faces beside the edge, and takes its section
/// (1 - pi/4) r^2 off along the 32. The saved round keeps its size until it is given another, and
/// 20.36 asked for itself, with or without reduce, is still built.
#[test]
fn a_reduced_round_that_left_a_sliver_is_kept_as_saved_by_0_70_0() {
    let strip = |round: serde_json::Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 32, "width": 7, "height": 5, "body_name": "Strip"}));
        let out = run(&mut s, "solid.fillet", round);
        (volume(&mut s), out)
    };
    let saved = 0.00023753184141362467;
    let want = 1120.0 - 32.0 * (1.0 - PI / 4.0) * 4.99 * 4.99;
    let (now, out) = strip(json!({"edges": [[8, 0, 5]], "radius": 40, "fit": "reduce"}));
    assert_eq!(out["radius_applied"].as_f64(), Some(4.99), "{out}");
    assert!((now - want).abs() < 1e-6, "made new: {now} vs {want}");
    for fit in ["exact", "reduce"] {
        let (asked, out) = strip(json!({"edges": [[8, 0, 5]], "radius": 20.36, "fit": fit}));
        assert!((asked - saved).abs() < 1e-8, "asked for itself, {fit}: {asked}, {out}");
    }
    stays_as_saved_until_its_size_changes("narrow-strip-round-reduce-0.70.0.sc", "Top round", 20.36, saved, now);
}

/// `boss-foot-round-reduce-turned-0.70.0.sc`, saved by SolidCraft 0.70.0: the body of
/// `boss-foot-round-reduce-0.69.0.sc` with the small boss at 45 degrees and the foot picked opposite
/// it, asked for 1.5 and rounded 0.999. The foot is then one edge whose round meets itself behind
/// the small boss. Given 1.6 it builds whole, with its tangent chain and without, and still does
/// with the big boss 2 mm taller, which adds pi 10^2 x 2.
#[test]
fn a_reduced_foot_round_saved_by_0_70_0_builds_at_another_radius_and_height() {
    let (mut s, said) = opened_as_saved("boss-foot-round-reduce-turned-0.70.0.sc");
    assert!(!said.contains("differently"), "{said}");
    assert_eq!(radii(&s, "Foot round"), Some(vec![0.999]));
    let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
    let mut taller = opened_as_saved("boss-foot-round-reduce-turned-0.70.0.sc").0;
    run(&mut taller, "timeline.edit", json!({"feature": "Boss", "set": {"height": "12"}}));
    assert_eq!(errors(&taller), Vec::<String>::new(), "a taller boss");
    has_volume(&mut taller, 131214.783408 + 200.0 * PI, "a taller boss, 1.5 whole");

    let whole = 131218.901882;
    run(&mut s, "timeline.edit", json!({"feature": "Foot round", "set": {"radius": "1.6"}}));
    assert_eq!(errors(&s), Vec::<String>::new());
    has_volume(&mut s, whole, "1.6, whole");
    assert!(!warning(&s, "Foot round").contains("the radius is reduced to"), "{}", warning(&s, "Foot round"));
    run(&mut s, "timeline.edit", json!({"feature": "Foot round", "set": {"tangent_chain": false}}));
    has_volume(&mut s, whole, "1.6 without its tangent chain");
    run(&mut s, "timeline.edit", json!({"feature": "Boss", "set": {"height": "12"}}));
    assert_eq!(errors(&s), Vec::<String>::new(), "a taller boss at 1.6");
    has_volume(&mut s, whole + 200.0 * PI, "a taller boss at 1.6");
}

/// `three-boss-foot-round-reduce-0.70.0.sc`, saved by SolidCraft 0.70.0: a big boss on a plate with
/// two bosses of 4 and one of 2 standing out of it by 1.5, 1 and 1. The big boss's seam parts one
/// arc of its foot in two, and one of the two pieces is picked with the other two arcs, without
/// their tangent chain, asked for 1.425 and rounded 1. The round run on behind a small boss does not
/// build there, so it is still reduced: made anew, and with the saved design edited. The big boss
/// 1 mm taller adds what the small ones leave of its top, 80 x 20 x 2 of plate its own volume, and
/// another radius past 1 nothing.
#[test]
fn a_reduced_round_of_part_of_a_foot_saved_by_0_70_0_is_still_reduced_when_edited() {
    let saved = 136_550.049_627;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"operation": "new", "body_name": "Part", "corner": [-40, -40, 0], "length": 80, "width": 80, "height": 20}));
    for (radius, height, x, y) in [
        (10.0, 26.0, 0.0, 0.0),
        (4.0, 26.0, -0.030301023286968813, 7.4999387896160705),
        (4.0, 31.0, -6.260130352976669, -3.132214546250017),
        (2.0, 31.0, 6.932813797003222, -5.738997548011478),
    ] {
        run(&mut s, "solid.cylinder", json!({"radius": radius, "height": height, "base": [x, y, 19], "operation": "join"}));
    }
    let edges = json!([
        [-7.2133776363908675, 6.925834467760264, 20],
        [-2.3912597732908343, -9.709885514085173, 20],
        [9.604637409681699, 2.784051046324908, 20],
    ]);
    run(&mut s, "solid.fillet", json!({"name": "Foot round", "edges": edges, "radius": 1.425, "fit": "reduce", "tangent_chain": false}));
    has_volume(&mut s, saved, "made anew");
    assert!(warning(&s, "Foot round").contains("the radius is reduced to"), "{}", warning(&s, "Foot round"));

    for (feature, set, want) in [
        ("Boss", json!({"height": "27"}), 136_808.453_406),
        ("Plate", json!({"length": "82"}), saved + 80.0 * 20.0 * 2.0),
        ("Foot round", json!({"radius": "1.3"}), saved),
        ("Foot round", json!({"radius": "2"}), saved),
    ] {
        let what = format!("{feature} {set}");
        let (mut s, said) = opened_as_saved("three-boss-foot-round-reduce-0.70.0.sc");
        assert!(!said.contains("differently"), "{said}");
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": set}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert_eq!(errors, Vec::<String>::new(), "{what}");
        has_volume(&mut s, want, &what);
    }
}

/// `strip-round-reduce-mirrored-0.69.0.sc`, saved by SolidCraft 0.69.0: the block of
/// `strip-round-reduce-0.69.0.sc` with both back uprights chamfered and the rounds mirrored onto
/// the other one. The copies keep the saved size with their source.
#[test]
fn the_mirrored_copy_of_a_reduced_round_saved_by_0_69_0_keeps_its_size() {
    let (mut s, said) = opened_as_saved("strip-round-reduce-mirrored-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    let r = 0.3414_f64;
    let want = 8000.0 - 40.0 * (0.2 * 0.2 / 2.0 + 2.0 * r * r * ((PI / 8.0).det_tan() - PI / 8.0));
    assert!((volume(&mut s) - want).abs() < 1e-9 * want, "{} vs {want}", volume(&mut s));
    // Both sides again from the design alone.
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&mut again) - want).abs() < 1e-9 * want, "{} vs {want}", volume(&mut again));
}

/// `strip-round-reduce-patterned-0.69.0.sc`, saved by SolidCraft 0.69.0: the chamfer and rounds of
/// `strip-round-reduce-0.69.0.sc` patterned about the block's middle onto its four uprights. Every
/// copy keeps the saved size.
#[test]
fn the_patterned_copies_of_a_reduced_round_saved_by_0_69_0_keep_its_size() {
    let (mut s, said) = opened_as_saved("strip-round-reduce-patterned-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    let r = 0.3414_f64;
    let want = 8000.0 - 80.0 * (0.2 * 0.2 / 2.0 + 2.0 * r * r * ((PI / 8.0).det_tan() - PI / 8.0));
    assert!((volume(&mut s) - want).abs() < 1e-9 * want, "{} vs {want}", volume(&mut s));
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&mut again) - want).abs() < 1e-9 * want, "{} vs {want}", volume(&mut again));
}

/// `reduced-prism-*-0.69.0.sc`, saved by SolidCraft 0.69.0: a prism of n sides, its corners on a
/// circle of radius R, 31 high, its uprights rounded with fit reduce (a hexagon on 10 asked 9 and
/// got 8.66, a pentagon on 7.7 asked 6.3 and got 6.229), then its top moved out 1. This version
/// builds what was asked. Opened, the design is live
/// (no saved body stands in for it) and has the saved size; a taller prism has other edges and
/// faces, so its round is worked out again, and says so; undone, it has the saved size again. The
/// section is n R^2 sin(2 pi / n) / 2 - r^2 (n tan(pi / n) - pi).
#[test]
fn reduced_uprights_of_a_prism_saved_by_0_69_0_keep_their_size_while_it_is_the_same() {
    for (file, n, circle, r) in [("6-sides-asked-9", 6.0_f64, 10.0_f64, 8.66_f64), ("5-sides-asked-6.3", 5.0, 7.7, 6.229)] {
        let (mut s, said) = opened_as_saved(&format!("reduced-prism-{file}-offset-top-0.69.0.sc"));
        assert!(!said.contains("differently"), "{file}: {said}");
        let name = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Fillet { .. })).unwrap().name.clone();
        let section = n / 2.0 * circle * circle * (2.0 * PI / n).det_sin() - r * r * (n * (PI / n).det_tan() - PI);
        let as_saved = |s: &mut Session, when: &str| {
            let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
            assert!(failed.is_empty(), "{file}, {when}: {failed:?}");
            let (got, want) = (volume(s), section * 32.0);
            assert!((got - want).abs() < 1e-9 * want, "{file}, {when}: {got} vs {want}");
        };
        assert!(s.doc.features.iter().all(|f| !f.name.contains("Saved Model")), "{file}");
        as_saved(&mut s, "opened");
        run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent.distance": "40"}}));
        assert!(warning(&s, &name).contains("worked out again"), "{file}: {}", warning(&s, &name));
        run(&mut s, "edit.undo", json!({}));
        as_saved(&mut s, "undone");
    }
}

/// The volume of a 20 mm cube with its upright chamfered `cut` and both edges of that rounded `r`,
/// each round taking 20 r^2 (tan(pi/8) - pi/8) off twice over.
fn cut_cube(cut: f64, r: f64) -> f64 {
    8000.0 - 20.0 * (cut * cut / 2.0 + 2.0 * r * r * ((PI / 8.0).det_tan() - PI / 8.0))
}

fn has_volume(s: &mut Session, want: f64, when: &str) {
    let got = volume(s);
    assert!((got - want).abs() < 1e-9 * want, "{when}: {got} vs {want}");
}

/// `s`'s design written and read again.
fn read_again(s: &Session) -> Session {
    Session::new(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap())
}

/// `reduced-strip-round-two-rows-0.69.0.sc`, saved by SolidCraft 0.69.0 with its row Small active:
/// [`cut_cube`] with a cut of 1, asked for 3 and rounded 1.707. The row Large has a cut of 2, where
/// 3 fits. The saved size is for the row it was saved in only, there and back, however often the
/// design is saved and read again and whichever row is active then.
#[test]
fn a_reduced_round_saved_by_0_69_0_keeps_its_size_in_its_own_configuration_row_only() {
    let (small, large) = (cut_cube(1.0, 1.707), cut_cube(2.0, 3.0));
    let (mut s, said) = opened_as_saved("reduced-strip-round-two-rows-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    let both = |s: &mut Session, when: &str| {
        for (row, want) in [("Small", small), ("Large", large), ("Small", small)] {
            run(s, "config.activate", json!({"row": row}));
            has_volume(s, want, &format!("{when}, {row}"));
        }
    };
    has_volume(&mut s, small, "opened");
    both(&mut s, "opened");
    let mut again = read_again(&s);
    both(&mut again, "saved with Small active");
    run(&mut again, "config.activate", json!({"row": "Large"}));
    let mut again = read_again(&again);
    has_volume(&mut again, large, "saved with Large active");
    both(&mut again, "saved with Large active");
}

/// `reduced-strip-round-parameter-0.69.0.sc`: the same body with the cut a parameter. Changing it
/// works the size out again and says so; undone, or changed back, the round is the saved one. A
/// hole on the far side leaves the rounded edges and the faces beside them alone, and the size too.
#[test]
fn a_reduced_round_saved_by_0_69_0_follows_a_parameter_and_comes_back() {
    let (mut s, said) = opened_as_saved("reduced-strip-round-parameter-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    let (small, large) = (cut_cube(1.0, 1.707), cut_cube(2.0, 3.0));
    let name = s.doc.features.last().unwrap().name.clone();
    has_volume(&mut s, small, "opened");
    run(&mut s, "parameters.change", json!({"name": "c", "expression": "2"}));
    has_volume(&mut s, large, "a cut of 2");
    let said = warning(&s, &name);
    assert!(said.contains("from 3 mm to 1.707 mm") && said.contains("worked out again, now 3 mm"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    has_volume(&mut s, small, "undone");
    run(&mut s, "parameters.change", json!({"name": "c", "expression": "2"}));
    run(&mut s, "parameters.change", json!({"name": "c", "expression": "1"}));
    has_volume(&mut s, small, "a cut of 1 again");

    // A hole of radius 2, 3 deep, in the face opposite the cut, before the round is made.
    let before = s.doc.features.len() - 1;
    run(&mut s, "timeline.roll_to", json!({"position": before}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 8, 10], "axis": [-1, 0, 0], "radius": 2, "height": 3, "operation": "cut"}));
    let end = s.doc.features.len();
    run(&mut s, "timeline.roll_to", json!({"position": end}));
    has_volume(&mut s, small - 12.0 * PI, "a hole on the far side");
    assert!(warning(&s, &name).contains("as it was saved"), "{}", warning(&s, &name));
}

/// `boss-foot-round-reduce-radius-parameter-0.69.0.sc`: the body of `boss-foot-round-reduce-0.69.0.sc`
/// with the radius a parameter. Another radius asked for is built as a new fillet's is, 1.6 whole
/// and 12 reduced to 10 with the usual message, and says what size the round was saved with.
#[test]
fn a_reduced_round_saved_by_0_69_0_whose_radius_parameter_changes_says_so() {
    let (mut s, said) = opened_as_saved("boss-foot-round-reduce-radius-parameter-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    let saved = volume(&mut s);
    assert_eq!(radii(&s, "Foot round"), Some(vec![0.999, 0.999]));
    run(&mut s, "parameters.change", json!({"name": "rr", "expression": "1.6"}));
    has_volume(&mut s, 131218.901882, "1.6, whole");
    let said = warning(&s, "Foot round");
    assert!(!said.contains("the radius is reduced to"), "{said}");
    assert!(said.contains("from 1.5 mm to 0.999 mm") && said.contains("worked out again, now 1.6 mm"), "{said}");
    run(&mut s, "parameters.change", json!({"name": "rr", "expression": "12"}));
    has_volume(&mut s, 132802.816098, "12, reduced to 10");
    let said = warning(&s, "Foot round");
    assert!(said.contains("the radius is reduced to 10 mm") && said.contains("the largest that fits"), "{said}");
    assert!(said.contains("from 1.5 mm to 0.999 mm") && said.contains("worked out again, now 10 mm"), "{said}");
    run(&mut s, "parameters.change", json!({"name": "rr", "expression": "1.5"}));
    assert_eq!(radii(&s, "Foot round"), Some(vec![0.999, 0.999]));
    has_volume(&mut s, saved, "1.5 again");
}

/// `reduced-two-strips-unequal-0.69.0.sc`, saved by SolidCraft 0.69.0: [`cut_cube`] with a second
/// upright cut 2, all four edges in one fillet of 3, which got 1.707 on two and 3 on the others.
/// Each edge keeps its own radius, in whatever order they are picked.
#[test]
fn the_unequal_radii_of_a_reduced_fillet_saved_by_0_69_0_stay_with_their_edges() {
    let (mut s, said) = opened_as_saved("reduced-two-strips-unequal-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    let want = cut_cube(1.0, 1.707) + cut_cube(2.0, 3.0) - 8000.0;
    has_volume(&mut s, want, "opened");
    let f = s.doc.features.last().unwrap().clone();
    let v = serde_json::to_value(&f).unwrap();
    let mut edges = v["edges"].as_array().unwrap().clone();
    edges.rotate_left(1);
    edges.reverse();
    let params = json!({"edges": edges, "radius": "3", "fit": "reduce", "turn": v.get("turn").cloned().unwrap_or(json!("mitre"))});
    let out = run(&mut s, "timeline.redefine", json!({"feature": f.name, "command": "solid.fillet", "params": params}));
    assert!(out.get("note").is_none(), "{out}");
    has_volume(&mut s, want, "picked in another order");
}

/// `reduced-bar-round-0.69.0.sc`, saved by SolidCraft 0.69.0: a 10 x 25 x 9.9 bar with its four
/// long edges asked for 6 and rounded 4.95. Made 40 x 25 x 20 it has the 6, as in 0.69.0:
/// 20000 - (4 - pi) 36 x 25.
#[test]
fn a_reduced_round_saved_by_0_69_0_grows_with_its_part() {
    let (mut s, said) = opened_as_saved("reduced-bar-round-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    has_volume(&mut s, 25.0 * (99.0 - (4.0 - PI) * 4.95 * 4.95), "opened");
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"length": "40", "height": "20"}}));
    has_volume(&mut s, 25.0 * (800.0 - (4.0 - PI) * 36.0), "a bigger bar");
}

/// `reduced-round-narrow-end-0.69.0.sc` and the same with a 1 mm shell, saved by SolidCraft 0.69.0:
/// a 20 thick tab, 60 x 20, then two 45 degree bevels 3 long down to a 2 x 14 end, 25580 mm³. Its
/// two long bottom edges asked for 8 and were rounded r = 5.018. A round takes
/// `A(t) = r q - (q sqrt(r² - q²) + r² asin(q / r)) / 2`, `q = r - t`, of the section at a depth `t`
/// into the bevel. 0.69.0 let the bevel's plane run on into the narrow end, `t` from 0 to r, 0.28
/// too much in all; the round stops where the bevel does (#33634), `t` from 0 to 3:
/// 25580 - 2 (60 A(0) + ∫ A) = 24919.717129. So the size is kept, the body opens as saved and
/// says that it came out differently, and Undo takes the right one.
///
/// The 1 mm wall is exactly half the 2 mm end, which the shell refuses on any such step, so Undo
/// shows its error; at 0.9 it builds, the same closed form with the cavity's round of r - 0.9.
#[test]
fn a_reduced_round_at_a_narrow_end_saved_by_0_69_0_keeps_its_size_and_ends_at_the_bevel() {
    let round = 24_919.717_128_6;
    for (file, saved, shelled) in
        [("reduced-round-narrow-end", 24_919.437_062_87, None), ("reduced-round-narrow-end-shell", 4_117.931_706_4, Some(3_725.0640575))]
    {
        let (mut s, said) = opened_as_saved(&format!("{file}-0.69.0.sc"));
        assert!(said.contains("came out differently"), "{file}: {said}");
        assert!((volume(&mut s) - saved).abs() < 1e-6, "{file} is kept as saved: {}", volume(&mut s));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(radii(&s, "Fillet1"), Some(vec![5.018, 5.018]), "{file}");
        let want = if let Some(want) = shelled {
            run(&mut s, "timeline.edit", json!({"feature": "Shell1", "set": {"thickness": "0.9"}}));
            want
        } else {
            round
        };
        let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.is_empty(), "{file}: {failed:?}");
        assert!((volume(&mut s) - want).abs() < 1e-6, "{file} rebuilt: {} vs {want}", volume(&mut s));
    }
}

/// `reduced-tunnel-round-*-0.69.0.sc`, saved by SolidCraft 0.69.0: the block of
/// `tunnel-rim-round-0.69.0.sc` with its rim rounded 0.3 mm (0.7 in one) with fit reduce, which
/// 0.69.0 cut down to 0.0039, then a face moved in 0.01 or the block shelled to 0.1. This version
/// builds the 0.3 whole, and the last step did not build on that. The round keeps its size, so
/// every step builds and the body is the one that was saved.
#[test]
fn a_reduced_tunnel_round_saved_by_0_69_0_keeps_its_size_and_the_steps_after_it() {
    for file in ["offset-bottom", "offset-side", "offset-top", "shell-wall", "0.7-offset-top"] {
        let (mut s, said) = opened_as_saved(&format!("reduced-tunnel-round-{file}-0.69.0.sc"));
        assert!(!said.contains("differently"), "{file}: {said}");
        let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.is_empty(), "{file}: {failed:?}");
        let v = volume(&mut s);
        let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(again.model.results.iter().all(|r| r.error.is_none()), "{file}, from the design alone");
        assert!((volume(&mut again) - v).abs() < 1e-9 * v, "{file}: {} vs {v}", volume(&mut again));
    }
}

/// The designs above made 3.675 wide, so the round's size is worked out again and is the 0.3 asked
/// for. The step after it builds on the whole round: a face moved in 0.01 takes its area times that.
/// - top: a trapezium 4.2 long, 1.83222 wide at one end and 1.675 - 0.06289 at the other.
/// - side: the 5 high wall opposite, 1.83222 wide, less the sliver the slanted wall beside it leaves.
/// - bottom: five corners about the floor and the round's circular segment.
///
/// The shell's 0.1 walls were measured on its mesh (chord 0.001): every inner point is 0.1 from the
/// outside within 0.001, and the mesh's own volume agrees with 4.10562 to 7e-5.
#[test]
fn the_steps_after_a_whole_tunnel_round_build() {
    let taper = 0.157_223_337_849_123_9 + 0.062_889_335_139_649_12;
    let top = (1.832_223_337_849_124 + 1.675 - 0.062_889_335_139_649_12) / 2.0 * 4.2;
    let side = 5.0 * 1.832_223_337_849_124 - 0.005 * 5.0 * taper / 4.2;
    let bottom = 3.542_553_946_343_4;
    for (file, area) in [("offset-top", top), ("offset-side", side), ("offset-bottom", bottom)] {
        let (mut s, _) = opened_as_saved(&format!("reduced-tunnel-round-{file}-0.69.0.sc"));
        run(&mut s, "parameters.change", json!({"name": "d1", "expression": "3.675"}));
        let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.is_empty(), "{file}: {failed:?}");
        let moved = volume(&mut s);
        run(&mut s, "timeline.suppress", json!({"feature": "OffsetFace1", "suppressed": true}));
        let taken = volume(&mut s) - moved;
        assert!((taken - 0.01 * area).abs() < 1e-6, "{file}: {taken} vs {}", 0.01 * area);
    }
    let (mut s, _) = opened_as_saved("reduced-tunnel-round-shell-wall-0.69.0.sc");
    run(&mut s, "parameters.change", json!({"name": "d1", "expression": "3.675"}));
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "shell: {failed:?}");
    assert!((volume(&mut s) - 4.105_62).abs() < 1e-4, "shell: {}", volume(&mut s));
}

/// `reduced-round-over-{bore,blind-bore}-0.69.0.sc`, saved by SolidCraft 0.69.0: a 40 x 20 x 20
/// block with a bore of radius 1 along it, `p` in from both faces of an edge asked for 9: 7.828 fits
/// over the bore at 3, all 9 at 6. The bore touches neither face beside the edge in the blind one,
/// yet it is what the size came from, so moving it works the size out again.
#[test]
fn a_reduced_round_saved_by_0_69_0_follows_a_bore_it_reached() {
    for (file, bored) in [("bore", 40.0), ("blind-bore", 30.0)] {
        let (mut s, said) = opened_as_saved(&format!("reduced-round-over-{file}-0.69.0.sc"));
        assert!(!said.contains("differently"), "{file}: {said}");
        let with = |r: f64| 16000.0 - PI * bored - (1.0 - PI / 4.0) * r * r * 40.0;
        has_volume(&mut s, with(7.828), &format!("{file}, opened"));
        run(&mut s, "parameters.change", json!({"name": "p", "expression": "6"}));
        has_volume(&mut s, with(9.0), &format!("{file}, moved away"));
        assert!(warning(&s, "R").contains("from 9 mm to 7.828 mm"), "{file}: {}", warning(&s, "R"));
        run(&mut s, "parameters.change", json!({"name": "p", "expression": "3"}));
        has_volume(&mut s, with(7.828), &format!("{file}, moved back"));
    }
}

/// `reduced-round-two-bodies-0.69.0.sc`, saved by SolidCraft 0.69.0: two of [`cut_cube`], cut `c` =
/// 1 and `k` = 2, all four edges in one fillet of 3 that got 1.707 on the first and 3 on the second.
/// Each body keeps its own, and only a body with a reduced round is spoken of, once.
#[test]
fn a_reduced_fillet_over_two_bodies_saved_by_0_69_0_speaks_of_the_reduced_one() {
    let (mut s, said) = opened_as_saved("reduced-round-two-bodies-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    let saved = cut_cube(1.0, 1.707) + cut_cube(2.0, 3.0);
    has_volume(&mut s, saved, "opened");
    let said = warning(&s, "R");
    assert_eq!((said.matches("reduced to 1.707 mm").count(), said.matches("the radius is reduced").count()), (1, 1), "{said}");
    run(&mut s, "parameters.change", json!({"name": "c", "expression": "2"}));
    has_volume(&mut s, 2.0 * cut_cube(2.0, 3.0), "the first cut 2");
    let said = warning(&s, "R");
    assert_eq!((said.matches("worked out again").count(), said.matches("the radius is reduced").count()), (1, 0), "{said}");
    run(&mut s, "parameters.change", json!({"name": "c", "expression": "1"}));
    has_volume(&mut s, saved, "the first cut 1 again");

    // `-both`: the same saved by 0.69.0 with `k` = 1.2, so both were reduced, to 1.707 and 2.048.
    // Whichever body changes, its own round is told, not the other's.
    let (mut s, said) = opened_as_saved("reduced-round-two-bodies-both-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    let saved = cut_cube(1.0, 1.707) + cut_cube(1.2, 2.048);
    for (name, to, back, want, from) in [
        ("k", "2", "1.2", cut_cube(1.0, 1.707) + cut_cube(2.0, 3.0), "from 3 mm to 2.048 mm"),
        ("c", "2", "1", cut_cube(2.0, 3.0) + cut_cube(1.2, 2.048), "from 3 mm to 1.707 mm"),
    ] {
        has_volume(&mut s, saved, "as saved");
        assert!(!warning(&s, "R").contains("worked out again"), "{}", warning(&s, "R"));
        run(&mut s, "parameters.change", json!({"name": name, "expression": to}));
        has_volume(&mut s, want, name);
        let said = warning(&s, "R");
        assert!(said.contains(from) && said.ends_with("worked out again, now 3 mm"), "{name}: {said}");
        run(&mut s, "parameters.change", json!({"name": name, "expression": back}));
    }
    has_volume(&mut s, saved, "back");
}

/// The design in `src/tests/fixtures/<name>`, its parts put through `part`: `None` leaves one out.
fn read_with(name: &str, part: impl Fn(&str, Vec<u8>) -> Option<Vec<u8>>) -> solidcraft_doc::Document {
    use std::io::{Read as _, Write as _};
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut from = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut to = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..from.len() {
        let mut file = from.by_index(i).unwrap();
        let name = file.name().unwrap().to_string();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        if let Some(bytes) = part(&name, bytes) {
            to.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            to.write_all(&bytes).unwrap();
        }
    }
    solidcraft_io::read_design(&to.finish().unwrap().into_inner()).unwrap()
}

/// A design saved without its model, or with a model that lacks the body its reduced round was
/// made on, has nothing to keep the round's size by: it is built as this version builds it, and
/// opening says so, with the size where the file has it.
#[test]
fn a_reduced_round_saved_without_its_model_says_its_size_is_not_known() {
    let file = "strip-round-reduce-0.69.0.sc";
    let bare = read_with(file, |name, bytes| (!name.starts_with("cache/")).then_some(bytes));
    let no_body = read_with(file, |name, bytes| {
        if name != "cache/model.json" {
            return Some(bytes);
        }
        let mut manifest: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(manifest["model"]["features"][1].as_object_mut().unwrap().remove("state").is_some());
        Some(serde_json::to_vec(&manifest).unwrap())
    });
    for (doc, what) in [(bare, "without its model"), (no_body, "`Strip round` (reduced from 0.4 mm to 0.3414 mm then)")] {
        let told = |w: &String| w.contains("`Strip round`") && w.contains("not known") && w.contains(what);
        assert!(doc.load_warnings.iter().any(told), "{what}: {:?}", doc.load_warnings);
        let mut s = Session::new(doc);
        let want = 8000.0 - 20.0 * (1.0 - PI / 4.0) * 0.4 * 0.4;
        assert!((volume(&mut s) - want).abs() < 1e-9 * want, "{} vs {want}", volume(&mut s));
    }
}

/// `strip-round-suppressed-0.69.0.sc` is `strip-round-reduce-0.69.0.sc` saved again by 0.69.0 with
/// its round suppressed, so its model holds no size for it. Opening says so; unsuppressed the
/// round gets all of the 0.4 it asks for, and the design saved by this version says nothing.
#[test]
fn a_reduced_round_saved_suppressed_says_its_size_is_not_known() {
    let told =
        |doc: &solidcraft_doc::Document| -> Vec<String> { doc.load_warnings.iter().filter(|w| w.contains("`Strip round`")).cloned().collect() };
    let doc = read_with("strip-round-suppressed-0.69.0.sc", |_, bytes| Some(bytes));
    let said = told(&doc);
    assert!(matches!(&said[..], [w] if w.contains("suppressed when the file was saved") && w.contains("larger than it was")), "{said:?}");
    let mut s = Session::new(doc);
    run(&mut s, "timeline.suppress", json!({"feature": "Strip round", "suppressed": false}));
    let want = 8000.0 - 20.0 * (1.0 - PI / 4.0) * 0.4 * 0.4;
    assert!((volume(&mut s) - want).abs() < 1e-9 * want, "{} vs {want}", volume(&mut s));
    run(&mut s, "timeline.suppress", json!({"feature": "Strip round", "suppressed": true}));
    let again = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
    assert_eq!(told(&again), Vec::<String>::new());

    // The one saved with its round built has its size, and says nothing.
    let built = read_with("strip-round-reduce-0.69.0.sc", |_, bytes| Some(bytes));
    assert_eq!(told(&built), Vec::<String>::new());
}

/// The design of `round-into-void-reduce-0.69.0.sc`: a 40 cube with a ball of 1.5 taken out
/// wholly inside it, 3.5 behind the front and 3.5 below the top, its top front edge then rounded
/// 10 with the fit given (the file, reduce).
fn round_into_void(s: &mut Session, fit: &str) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 40, "body_name": "Block"}));
    run(s, "solid.sphere", json!({"center": [20, 3.5, 36.5], "radius": 1.5, "operation": "cut"}));
    run(s, "solid.fillet", json!({"edges": [[20, 0, 40]], "radius": 10, "fit": fit, "name": "Void round"}));
}

/// The part of a ball of `big` past the round's cylinder of `r`, the ball's centre `d` off its
/// axis (#34666): across each section the ball's disc less its overlap with the round's circle.
fn ball_past_round(r: f64, d: f64, big: f64) -> f64 {
    let outside = |rho: f64| {
        if d + rho <= r {
            return 0.0;
        }
        let a = ((d * d + rho * rho - r * r) / (2.0 * d * rho)).clamp(-1.0, 1.0);
        let b = ((d * d + r * r - rho * rho) / (2.0 * d * r)).clamp(-1.0, 1.0);
        let k = (-d + rho + r) * (d + rho - r) * (d - rho + r) * (d + rho + r);
        PI * rho * rho - (rho * rho * a.det_acos() + r * r * b.det_acos() - 0.5 * k.max(0.0).sqrt())
    };
    let half = (big * big - (r - d) * (r - d)).sqrt();
    let n = 200_000;
    let h = 2.0 * half / f64::from(n);
    let at = |i: i32| {
        let s = -half + f64::from(i) * h;
        let w = if i == 0 || i == n { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
        w * outside((big * big - s * s).max(0.0).sqrt())
    };
    (0..=n).map(at).sum::<f64>() * h / 3.0
}

/// SolidCraft 0.69.0 saved `round-into-void-reduce-0.69.0.sc` from the design above, the round of
/// 10 reduced to 8.32, short of the ball. A round reduced to fit still stops there: made here it
/// is the same, and the saved file opens and rechecks with nothing to say. Asked exactly, the
/// round of 10 builds, with the void opening into it.
#[test]
fn a_reduced_round_beside_a_void_saved_by_0_69_0_stays_and_an_exact_one_opens_it() {
    let voided = 64000.0 - 4.0 / 3.0 * PI * 1.5_f64.det_powi(3);
    let taken = |r: f64| 40.0 * (1.0 - PI / 4.0) * r * r;
    let reduced = voided - taken(8.32);
    let mut fresh = Session::default();
    round_into_void(&mut fresh, "reduce");
    let now = volume(&mut fresh);
    assert!((now - reduced).abs() < 1e-6, "reduced here: {now} vs {reduced}");

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-into-void-reduce-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let kept = volume(&mut opened);
    assert!((kept - reduced).abs() < 1e-6, "as saved: {kept} vs {reduced}");

    let past = ball_past_round(10.0, 6.5 * 2.0_f64.sqrt(), 1.5);
    assert!(past > 1.0, "the round reaches the ball: {past}");
    let want = voided - taken(10.0) + past;
    let mut exact = Session::default();
    round_into_void(&mut exact, "exact");
    let open = volume(&mut exact);
    assert!((open - want).abs() < 1e-5, "the round of 10, open into the void: {open} vs {want}");
    assert_eq!(feature_error(&exact, "Void round"), None);
}

/// A 40 x 20 x 20 block with a closed cavity 8 x 16 x 8 in it, 2 in from the block's top and its
/// x = 40 face, the edge between them rounded 7, and then a feature on the cavity's own faces: its
/// floor moved up 1, the bottom edge of its x = 30 wall rounded 1, or its x = 38 wall moved in 0.5.
/// SolidCraft 0.69.0 saved the three with the round's fit reduce, 6.828, just short of the cavity's
/// edge (it touches at `2 √2 / (√2 - 1)`). They open and recheck with nothing to say.
///
/// Asked exactly, 7 builds open into the cavity, and the cavity's faces keep their names through
/// it: the floor's features are made on the open one too.
///
/// The round takes `(1 - π/4) r²` along the block's 20. At 7 its axis is 5 below and 5 in from
/// the cavity's edge, so in each of the cavity's 16 the part of that section past the circle in
/// `[√24, 5]²`, `∫ 5 - √(49 - x²) dx`, was cavity already. Neither floor feature meets the round,
/// whose lowest point is 13: the floor adds `8 · 16 · 1`, the inner round `(1 - π/4) 16`; the wall
/// adds `8 · 16 · 0.5`.
#[test]
fn a_feature_on_a_cavity_beside_a_round_saved_by_0_69_0_stays_and_finds_its_face_in_an_open_one() {
    let corner = 1.0 - PI / 4.0;
    let under = |x: f64| (x * (49.0 - x * x).sqrt() + 49.0 * (x / 7.0).det_asin()) / 2.0;
    let low = 24f64.sqrt();
    let cavity_already = 16.0 * (5.0 * (5.0 - low) - (under(5.0) - under(low)));
    let hollow = 16000.0 - 1024.0;
    let floor = ("solid.offset_face", json!({"faces": [[34, 10, 10]], "distance": 1, "name": "Later"}), 128.0);
    let floor_round = ("solid.fillet", json!({"edges": [[30, 10, 10]], "radius": 1, "name": "Later"}), 16.0 * corner);
    for (file, adds, on_the_open_one) in [
        ("round-into-cavity-floor-offset-0.69.0.sc", 128.0, Some(floor)),
        ("round-into-cavity-floor-round-0.69.0.sc", 16.0 * corner, Some(floor_round)),
        ("round-into-cavity-wall-offset-0.69.0.sc", 64.0, None),
    ] {
        let saved_want = hollow + adds - 20.0 * corner * 6.828 * 6.828;
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
        let said = opened.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{file}: {said}");
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", opened.model.results);
        let kept = volume(&mut opened);
        assert!((kept - saved_want).abs() < 1e-6, "{file}, as saved: {kept} vs {saved_want}");

        let Some((command, params, adds)) = on_the_open_one else { continue };
        let mut exact = Session::default();
        run(&mut exact, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 20}));
        run(&mut exact, "solid.box", json!({"corner": [30, 2, 10], "length": 8, "width": 16, "height": 8, "operation": "cut"}));
        run(&mut exact, "solid.fillet", json!({"edges": [[40, 10, 20]], "radius": 7, "fit": "exact", "name": "Round"}));
        run(&mut exact, command, params);
        for name in ["Round", "Later"] {
            assert_eq!(feature_error(&exact, name), None, "{file}: {name}");
        }
        let (open, want) = (volume(&mut exact), hollow + adds - 20.0 * corner * 49.0 + cavity_already);
        assert!((open - want).abs() < 1e-6, "{file}, open into the cavity: {open} vs {want}");
    }
}

/// A 7.2 x 20 x 20 block with a closed cavity 3.2 x 16 x 8 in it, 2 in from the block's top and its
/// x = 7.2 face, the edge between them rounded 7 with fit taper, and then nothing or a feature on
/// the cavity's own faces, as in the test above. SolidCraft 0.69.0 saved the four.
///
/// A round of 7 reaches the cavity (from `2 √2 / (√2 - 1)` = 6.828 on), and a taper leaves a tenth
/// of each face it runs on, so the round comes down to `0.9 · 7.2` = 6.48 all along: clear of the
/// cavity, taking `(1 - π/4) 6.48²` along the block's 20. Opened into the cavity at 7 it would take
/// 30 mm³ more. The tapered round is fitted, so the volumes are taken to 1e-3.
#[test]
fn a_tapered_round_beside_a_cavity_saved_by_0_69_0_stays_clear_of_it() {
    let corner = 1.0 - PI / 4.0;
    let alone = 7.2 * 400.0 - 3.2 * 128.0 - 20.0 * corner * 6.48 * 6.48;
    let floor = ("solid.offset_face", json!({"faces": [[3.6, 10, 10]], "distance": 1, "name": "Later"}));
    let wall = ("solid.offset_face", json!({"faces": [[5.2, 10, 14]], "distance": 0.5, "name": "Later"}));
    let floor_round = ("solid.fillet", json!({"edges": [[2, 10, 10]], "radius": 1, "name": "Later"}));
    for (file, later, adds) in [
        ("taper-beside-cavity-0.69.0.sc", None, 0.0),
        ("taper-beside-cavity-floor-offset-0.69.0.sc", Some(floor), 3.2 * 16.0),
        ("taper-beside-cavity-wall-offset-0.69.0.sc", Some(wall), 64.0),
        ("taper-beside-cavity-floor-round-0.69.0.sc", Some(floor_round), 16.0 * corner),
    ] {
        let want = alone + adds;
        let mut fresh = Session::default();
        run(&mut fresh, "solid.box", json!({"corner": [0, 0, 0], "length": 7.2, "width": 20, "height": 20}));
        run(&mut fresh, "solid.box", json!({"corner": [2, 2, 10], "length": 3.2, "width": 16, "height": 8, "operation": "cut"}));
        let made = run(&mut fresh, "solid.fillet", json!({"edges": [[7.2, 10, 20]], "radius": 7, "fit": "taper", "name": "Round"}));
        let said = made["feature"].as_u64().and_then(|id| fresh.model.result(id)).and_then(|r| r.warning.clone()).unwrap_or_default();
        assert!(said.contains("tapers to the room on 1 of 1 edges, down to 6.48 mm"), "{file}: {said}");
        if let Some((command, params)) = later {
            run(&mut fresh, command, params);
            assert_eq!(feature_error(&fresh, "Later"), None, "{file}");
        }
        let now = volume(&mut fresh);
        assert!((now - want).abs() < 1e-3, "{file}, made here: {now} vs {want}");

        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
        let said = opened.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{file}: {said}");
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", opened.model.results);
        let kept = volume(&mut opened);
        assert!((kept - want).abs() < 1e-3, "{file}, as saved: {kept} vs {want}");
    }
}

/// A design saved by the 0.69.0 release (#36478): a 20 cube's corner cut 1 x 3, both edges of the
/// cut rounded 5. 0.69.0 rounded one of them and left the other as it was, saying nothing. The
/// ball rolls off the cut onto the faces beyond it, so the round is the uncut corner's:
/// 8000 - 20 (1 - pi/4) 5^2. The design opens as saved, the rebuild says it came out differently
/// and keeps it, and Undo gives the right round.
#[test]
fn an_uneven_strip_round_saved_by_0_69_0_says_it_came_out_differently() {
    let saved_volume = 7921.930171068047;
    let want = 8000.0 - 20.0 * (1.0 - PI / 4.0) * 25.0;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/uneven-strip-round-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - want).abs() < 1e-6, "rebuilt: {} vs {want}", volume(&mut opened));
}

/// Blends of a strip's two edges that a release built wrong and that are refused now. A corner cut
/// 1 x 3 with a boss of radius 0.3 sqrt(10) standing 3 out of it, both edges rounded 5: 0.69.0
/// rounded one edge and left the other, 0.70.0 left material standing round the boss's foot. A corner cut
/// 1 x 2 with a bore of 0.4 through the part near it, rounded 4.9193: 0.70.0 left one edge sharp. A corner
/// cut 3 x 3 with a boss of radius 0.4 standing 2.5 on the end face at (3.5, 19.4), both edges chamfered 3:
/// 0.70.0 took the boss away with all it stood on. Each design
/// opens as saved, the rebuild says it came out differently and keeps it, and Undo gives the part
/// before the blend, the blend's error on it.
#[test]
fn strip_blends_saved_wrong_and_refused_now_are_kept_and_say_so() {
    let boss = 8000.0 - 20.0 * 1.5 + PI * 0.9 * 3.0;
    let hole = 8000.0 - 20.0 - PI * 0.16 * 20.0;
    let end_boss = 8000.0 - 20.0 * 4.5 + PI * 0.16 * 2.5;
    let (large, sharp) = ("larger than the faces beside its edges allow", "leave this edge out, or use a smaller radius");
    for (file, saved, before, why) in [
        ("uneven-strip-boss-round-0.69.0.sc", 7931.70494683819, boss, large),
        ("uneven-strip-boss-round-0.70.0.sc", 7904.528999979615, boss, large),
        ("strip-over-hole-round-0.70.0.sc", 7937.989053637766, hole, sharp),
        ("strip-boss-chamfer-0.70.0.sc", 7789.116882454315, end_boss, "take away all the material under the boss"),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
        assert!((volume(&mut opened) - saved).abs() < 1e-6, "{file}: shown as saved at first: {}", volume(&mut opened));
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{file}: {said}");
        assert!((volume(&mut opened) - saved).abs() < 1e-6, "{file}: kept as saved: {}", volume(&mut opened));
        run(&mut opened, "edit.undo", json!({}));
        assert!((volume(&mut opened) - before).abs() < 1e-6, "{file}: rebuilt: {} vs {before}", volume(&mut opened));
        let said: Vec<_> = opened.model.results.iter().filter_map(|r| r.error.as_ref()).map(|e| e.to_string()).collect();
        assert!(matches!(said.as_slice(), [e] if e.contains(why)), "{file}: {said:?}");
    }
}

/// A corner cut 1 x 1 with a slot across one edge, that edge picked below the slot only and the other
/// whole, rounded 2.872 and saved by 0.70.0. The two run over different lengths, so each has its own
/// round, and they meet in a crease below the slot. The slotted part, 7987.849991945, loses
/// the round's section `r^2 (tan(pi/8) - pi/8)` over 20 and over 5.06, less what the two share over
/// 5.06 and what the slot had already taken of the first: 7983.469598705. The design opens and
/// rebuilds as saved.
#[test]
fn a_strip_round_beside_a_slot_saved_by_0_70_0_stays_as_saved() {
    let want = 7983.469598705;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/strip-beside-slot-round-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - want).abs() < 1e-6, "as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - want).abs() < 1e-6, "rebuilt: {}", volume(&mut opened));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{said}");
}

/// #39329: a boss of 30 on a disc of 40, 12 high, its top edge rounded 9 and then its foot 10.5, a
/// little wider than the ledge, saved by 0.71.0. The foot's round touches the top's and rests on the
/// ledge: 134161.263353 by the integral of `a_boss_foot_round_that_touches_the_top_s_round_rests_on_its_ledge`
/// in the kernel's tests. The design opens and rebuilds as saved.
#[test]
fn a_boss_foot_round_beside_a_rounded_top_saved_by_0_71_0_stays_as_saved() {
    let want = 134_161.263_353;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boss-foot-round-0.71.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - want).abs() < 1e-5, "as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - want).abs() < 1e-5, "rebuilt: {}", volume(&mut opened));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{said}");
}

/// A corner cut 3 x 3 with a slot across one edge, both edges chamfered 2.6 with every piece picked,
/// then a hole drilled clear of them, saved by 0.70.0. 0.70.0 cut the interrupted edge's chamfer on
/// through the material beside the slot (the strip chamfered whole, then slotted: 7670.252043944).
/// Each chamfer now runs over its own edge's length: 7671.149851841, both by the sections' areas. The
/// design opens as saved, the rebuild says it came out differently and keeps it with the hole, and
/// Undo gives the new shape, the hole still in it.
#[test]
fn a_strip_chamfer_beside_a_slot_saved_by_0_70_0_is_kept_and_says_so() {
    let (saved, now) = (7670.252043944, 7671.149851841);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/strip-beside-slot-chamfer-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt: {}", volume(&mut opened));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "the hole still builds");
}

/// A strip's end edge picked besides its two sides (#36478: a 20 cube's upright edge chamfered 1,
/// strip width `sqrt(2) = 1.4142`). For `r > 2 + sqrt(2) = 3.4142` (e.g. `3.5`), each side round's
/// reach `r (sqrt(2) - 1)` exceeds the strip width so the chain construction cannot keep its bands
/// on the strip; taking the strip out takes its end edge with it, and the corner's round alone
/// (`8000 - 20 (1 - pi/4) 3.5^2 = 7947.420`) would leave that pick out without a word, so the
/// round is refused, the part as it was. For `r = 1.722` (`1 + sqrt(2)/2 < r <= 2 + sqrt(2)`), the
/// chain construction builds all three rounds (the two upright cylinders cross `1.105e-5` behind
/// the chamfer, #37090), matching the exact 3-prism volume `7986.211538` rather than the
/// single-round `7987.273` that dropped the end edge.
#[test]
fn a_strip_s_end_edge_rounded_with_its_sides_is_not_left_out() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 20, 10]], "distance": 1}));
    let before = volume(&mut s);
    assert!((before - 7990.0).abs() < 1e-6, "{before}");
    let too_wide = json!({"edges": [[1, 20, 10], [0, 19, 10], [0.5, 19.5, 20]], "radius": 3.5});
    let e = s.execute("solid.fillet", &too_wide).unwrap_err().to_string();
    assert!(e.contains("a blend past its faces"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part stays as it was");

    let fits_chain = json!({"edges": [[1, 20, 10], [0, 19, 10], [0.5, 19.5, 20]], "radius": 1.722});
    run(&mut s, "solid.fillet", fits_chain);
    let got = volume(&mut s);
    assert!((got - 7986.211538257752).abs() < 1e-6, "all three rounds built, not 7987.273: {got}");
}

/// Designs saved by the 0.69.0 release (#36478): a 20 cube's upright edge chamfered 3, the strip's
/// two edges kept only where they do not face each other (one from z = 0 to 8, the other from 12
/// to 20), both blended wider than half the strip. Each blend stops at its edge's ends: a chamfer
/// `d` of a 135 degree edge takes `d^2 sin(135) / 2` a length, a round `r` `r^2 (tan(pi/8) -
/// pi/8)`, off the 7703 of the notched part. The chamfered one then has the strip moved out by
/// 0.2, whose saved volume is 0.69.0's own. They open and rebuild to the same shape.
#[test]
fn blends_of_strip_edges_apart_saved_by_0_69_0_rebuild_as_saved() {
    let round = 7703.0 - 16.0 * 5.2 * 5.2 * ((PI / 8.0).det_tan() - PI / 8.0);
    let chamfer = 7703.0 - 16.0 * 0.5 * 2.2 * 2.2 * 0.5_f64.sqrt();
    for (file, saved, later) in
        [("strip-edges-apart-chamfer-0.69.0.sc", 7680.9047272912785, true), ("strip-edges-apart-round-0.69.0.sc", round, false)]
    {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
        assert!((volume(&mut opened) - saved).abs() < 1e-6, "{file}: shown as saved: {}", volume(&mut opened));
        let said = opened.settle_recheck(true).join(" ");
        assert!(!said.contains("differently"), "{file}: {said}");
        assert!((volume(&mut opened) - saved).abs() < 1e-6, "{file}: rebuilt as saved: {}", volume(&mut opened));
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{file}");
        if later {
            run(&mut opened, "timeline.delete", json!({"feature": "Later"}));
            assert!((volume(&mut opened) - chamfer).abs() < 1e-6, "{file}: without the move: {}", volume(&mut opened));
        }
    }
}

/// A design saved by the 0.69.0 release (#36654): a loft from a circle of 10 to a hexagon, joined to a
/// plate, its whole foot rounded 1. The volume is held against the round's sections in solidcore-ops
/// `a_circle_to_hexagon_loft_s_foot_is_rounded`. It opens and rebuilds as saved.
#[test]
fn a_round_of_a_lofted_foot_saved_by_0_69_0_rebuilds_as_saved() {
    let saved = 48672.627963041676;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hexagon-foot-round-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - saved).abs() < 1e-3, "shown as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()));
    assert!((volume(&mut opened) - saved).abs() < 1e-3, "rebuilt as saved: {}", volume(&mut opened));
}

/// `pole-arcs-round-0.69.0.sc` was saved by SolidCraft 0.69.0 (#36945): the sphere of 50 joined
/// with the box turned towards -X, the two arcs that meet at the pole rounded 4, which 0.69.0
/// built 1.08 mm3 short. It opens as saved and is said to have come out differently; Undo shows
/// the rebuilt body. The sphere is the same all round, so that body has the volume of the same
/// corner turned towards +X, where the box's side lies on the sphere's seam.
#[test]
fn a_round_of_two_arcs_at_a_spheres_pole_saved_by_0_69_0_rebuilds_as_the_turned_one() {
    let mut twin = Session::default();
    run(&mut twin, "solid.sphere", json!({"radius": 50}));
    run(&mut twin, "solid.box", json!({"length": 20, "width": 20, "height": 75, "operation": "join"}));
    run(&mut twin, "solid.fillet", json!({"edges": [[8, 0, 49.35585071701227], [0, 8, 49.35585071701227]], "radius": 4}));
    let want = volume(&mut twin);

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pole-arcs-round-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    let saved = volume(&mut opened);
    assert!(want - saved > 1.0, "0.69.0 saved it short: {saved} vs {want}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let got = volume(&mut opened);
    assert!((got - want).abs() <= 1e-7 * want, "rebuilt: {got} vs {want}");
}

/// A design saved by the 0.69.0 release (#36573): a sphere of 50 joined with a 20 x 20 x 75 box from
/// its centre, one upright edge leaving the sphere at its pole, the three edges there rounded 4. The
/// same corner on the sphere's equator has the same volume (solidcore-ops
/// `a_corner_on_the_spheres_pole_rounds_as_one_on_its_equator`). It opens and rebuilds as saved.
#[test]
fn a_round_at_a_spheres_pole_saved_by_0_69_0_rebuilds_as_saved() {
    let saved = 534750.2515719859;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pole-corner-round-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - saved).abs() < 1e-3, "shown as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()));
    let mut fresh = Session::default();
    run(&mut fresh, "solid.sphere", json!({"radius": 50}));
    run(&mut fresh, "solid.box", json!({"length": 20, "width": 20, "height": 75, "operation": "join"}));
    run(&mut fresh, "solid.fillet", json!({"edges": [[8, 0, 49.35585071701227], [0, 8, 49.35585071701227], [0, 0, 60]], "radius": 4}));
    assert!((volume(&mut fresh) - saved).abs() < 1e-3, "built fresh: {}", volume(&mut fresh));
}

/// The design of `top-round-ridge-reduce-0.69.0.sc` (at 10, half the width) and of
/// `top-round-just-under-ridge-reduce-0.69.0.sc` (at 9.999999): a 30 x 20 x 15 block's four top
/// edges rounded, with fit reduce.
fn top_round_ridge(s: &mut Session, radius: f64) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 15, "body_name": "Block"}));
    run(
        s,
        "solid.fillet",
        json!({"edges": [[15, 0, 15], [15, 20, 15], [0, 10, 15], [30, 10, 15]], "radius": radius, "fit": "reduce", "name": "Top round"}),
    );
}

/// SolidCraft 0.69.0 saved both files of the design above. It refused the rounds (each long side's
/// round takes the top whole) and reduced 10 to 9.99 (the block then 7240.603590157383) and
/// 9.999999 to 9.999 (7237.777142770156). This build builds the limit, and a radius within the
/// part's tolerance of it as the limit (the blend family's pending result versions,
/// `blend-exact-fit-limit.txt` and `blend-exact-fit-just-under.txt`): the top is gone, the long
/// rounds meet along a ridge and the end rounds mitre into it, nothing reduced. Above z = 5 the
/// section across the length is a half disc of 10 over the middle 10 and, at each end, the common
/// part of two crossed cylinders, 2 (100 - t^2) at height t: 600 x 5 + 50 pi x 10 + 2 x 4000 / 3.
/// The saved rounds keep their size until they are given another.
#[test]
fn a_reduced_top_round_at_half_the_width_saved_by_0_69_0_keeps_its_size() {
    let ridge = 30.0 * 20.0 * 5.0 + 50.0 * PI * 10.0 + 2.0 * 4000.0 / 3.0;
    for (file, radius, reduced, saved_volume) in [
        ("top-round-ridge-reduce-0.69.0.sc", 10.0, 9.99, 7240.603590157383),
        ("top-round-just-under-ridge-reduce-0.69.0.sc", 9.999999, 9.999, 7237.777142770156),
    ] {
        let mut fresh = Session::default();
        top_round_ridge(&mut fresh, radius);
        let now = volume(&mut fresh);
        assert!((now - ridge).abs() < 1e-6 * ridge, "{file}, the ridge: {now} vs {ridge}");
        let round = fresh.model.results.iter().find(|r| r.name == "Top round").expect("the round");
        assert!(round.error.is_none() && round.warning.is_none(), "{file}, nothing reduced: {:?}", round.warning);

        stays_as_saved_until_its_size_changes(file, "Top round", reduced, saved_volume, now);
    }
}

/// `top-round-ridge-reduce-then-*-0.69.0.sc`, saved by SolidCraft 0.69.0: the design of
/// `top-round-ridge-reduce-0.69.0.sc` with one more step on its reduced round, none of which
/// builds on the ridge: Delete Face on all four rounds (the plain block again), Offset Face 0.2
/// on one long round (0.69.0's volume), and Offset Face 0.5 on the strip of top 0.02 wide that
/// the ridge has not (the block 0.5 higher, 30 x 20 x 0.5 more). The round keeps its size, so
/// each builds as saved: opened, from the design alone, and after an edit elsewhere.
#[test]
fn the_steps_after_a_reduced_top_round_saved_by_0_69_0_still_build() {
    for (then, want) in [("delete", 9000.0), ("long", 7260.3491761701725), ("strip", 7240.603590157383 + 300.0)] {
        let (mut s, said) = opened_as_saved(&format!("top-round-ridge-reduce-then-{then}-0.69.0.sc"));
        assert!(!said.contains("differently"), "{then}: {said}");
        let is = |s: &mut Session, when: &str, want: f64| {
            let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
            assert!(failed.is_empty(), "{then}, {when}: {failed:?}");
            assert!((volume(s) - want).abs() < 1e-6, "{then}, {when}: {} vs {want}", volume(s));
        };
        is(&mut s, "opened", want);
        let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        is(&mut again, "from the design alone", want);
        run(&mut s, "timeline.roll_to", json!({"position": 1}));
        run(&mut s, "solid.box", json!({"corner": [500, 0, 0], "length": 1, "width": 1, "height": 1, "body_name": "Beside"}));
        let end = s.doc.features.len();
        run(&mut s, "timeline.roll_to", json!({"position": end}));
        is(&mut s, "after an edit elsewhere", want + 1.0);
    }
}

fn drafted_tray_fixture(name: &str) -> String {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name).to_string_lossy().into_owned()
}

/// `drafted-tray-chamfer-round-0.69.0.sc` was saved by SolidCraft 0.69.0 (#14073's tray): a
/// 100 x 70 rectangle extruded 10 with a 5 deg taper ("Tray"), its four uprights rounded R10
/// ("Uprights"), the bottom loop chamfered 3 ("Bottom") and a 1 mm round along the chamfer's top
/// chain ("Top"). It was saved at taper 0, where 0.69.0 builds the round, and the taper then set
/// to 5, where 0.69.0 refuses it ("the blend failed (status 1001) ... CalcFilletIntSideFace"), so
/// it saved the tray without the round, 69,236.6374 mm3, 18 faces. Opened now (the blend and
/// offset pending files make the saved refusal recompute), the round builds where it turns at the
/// walls' seams with the uprights, so Body1 is said to have come out differently and is kept as
/// saved; Undo shows the rebuilt body, the same as a script that builds the tray at 5 deg directly.
///
/// The round's section on a straight side: the chamfer's top edge has an interior angle
/// θ = 180 - (180 - 95) / 2 = 137.5 deg (the drafted wall meets the bottom at 95 deg, and the
/// equal-distance chamfer cuts that corner's isosceles triangle), so a round of r takes
/// `r² (cot(θ/2) - (π - θ)/2)` = 0.0179963 mm2 of it. The chain runs between the four straight runs
/// (2 (100.52 - 20) + 2 (70.52 - 20) = 262.1 at the edge's height) and the full drafted
/// rectangle's perimeter (342.1), so the round takes between 4.72 and 6.16 mm3. Measured at the
/// head: 5.7885 (69,230.8489 mm3, 26 faces, 64 edges, 40 vertices), the same body a script
/// that builds the tray at 5 deg directly gives.
#[test]
fn a_round_along_a_chamfer_on_a_drafted_tray_saved_refused_by_0_69_0_now_builds() {
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": drafted_tray_fixture("drafted-tray-chamfer-round-0.69.0.sc")}));
    let unrounded = 69_236.637_420_831_09;
    assert!((volume(&mut opened) - unrounded).abs() < 1e-6, "shown as 0.69.0 saved it");
    assert!(opened.rechecking(), "the saved refusal must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(
        said.contains("Body1 came out differently") && said.contains("18 faces saved, 26 rebuilt") && said.contains("Undo shows the rebuilt one"),
        "{said}"
    );
    assert!((volume(&mut opened) - unrounded).abs() < 1e-6, "kept as 0.69.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    let top = run(&mut opened, "timeline.inspect", json!({"feature": "Top"}));
    assert!(top["error"].is_null(), "{top}");
    let state = opened.model.state();
    assert_eq!(state.bodies.len(), 1);
    assert!(state.bodies[0].body.validity().is_empty(), "{:?}", state.bodies[0].body.validity());
    drop(state);
    let m = run(&mut opened, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    assert_eq!(body["closed"], true, "{m}");
    assert_eq!((body["faces"].as_u64(), body["edges"].as_u64(), body["vertices"].as_u64()), (Some(26), Some(64), Some(40)), "{m}");
    let taken = unrounded - m["total"]["volume_mm3"].as_f64().unwrap();
    let theta = 137.5_f64.to_radians();
    let section = 1.0 / (theta / 2.0).det_tan() - (PI - theta) / 2.0;
    assert!((section - 0.017_996_3).abs() < 1e-6, "{section}");
    assert!(taken > section * 262.1 && taken < section * 342.1, "{taken}");
    assert!((taken - 5.7885).abs() < 1e-3, "{taken}");
}

/// `tray-bottom-in-beside-chamfer-round-0.69.0.sc` was saved by SolidCraft 0.69.0: the same
/// tray untapered (0.69.0 builds its round), then its bottom face offset 1 mm in ("Bottom in"),
/// so the put-back reblends the chamfer and the round along it one higher. 0.69.0 saved
/// 61,583.2098 mm3. Opened now, it rebuilds as saved, with no "came out differently" note.
///
/// The volume, all closed form: the 100 x 70 x 10 prism with R10 uprights,
/// `10 (7000 - (4 - π) 100)`; less the chamfer, its 4.5 mm2 triangle swept along the loop
/// through its centroid 1 in from the wall (Pappus: straight runs `2 (80 + 50)` and corners
/// `2π (10 - 1)`); less the round, its section `cot(67.5°) - π/8` swept through its centroid
/// `u` in from the wall (corners `2π (10 - u)`), `u` = 0.0601652; less the bottom 1 mm the
/// offset takes, the section at height z, `(94 + 2z)(64 + 2z) - (4 - π)(7 + z)²`, from 0 to 1:
/// `6175 + 1/3 - (4 - π) 169/3`.
#[test]
fn a_bottom_offset_beside_a_chamfer_round_saved_by_0_69_0_opens_unchanged() {
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": drafted_tray_fixture("tray-bottom-in-beside-chamfer-round-0.69.0.sc")}));
    let saved = volume(&mut opened);
    assert!(opened.rechecking(), "the saved offset must be rechecked");
    let before_recheck = opened.model.recomputed;
    let said = opened.settle_recheck(true).join(" ");
    assert!(opened.model.recomputed > before_recheck, "the release offset must rebuild");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(opened.model.results.iter().all(|res| res.error.is_none()), "{:?}", opened.model.results);
    let runs = 2.0 * (80.0 + 50.0);
    let prism = 10.0 * (7000.0 - (4.0 - PI) * 100.0);
    let chamfer = 4.5 * (runs + 2.0 * PI * (10.0 - 1.0));
    let section = 1.0 / 67.5_f64.to_radians().det_tan() - PI / 8.0;
    let round = section * (runs + 2.0 * PI * (10.0 - 0.060_165_217_744_366));
    let slab = 6175.0 + 1.0 / 3.0 - (4.0 - PI) * 169.0 / 3.0;
    let want = prism - chamfer - round - slab;
    assert!((want - 61_583.209_8).abs() < 1e-4, "{want}");
    assert!((saved - want).abs() < 1e-6, "{saved} vs {want}");
    let got = volume(&mut opened);
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
}

/// A floor 20 x 20 x 2 and a wall 2 thick and 20 long at one side of it, 12 high at its ends and
/// 10 at its middle under a degree 4 spline (#16948): the wall's profile drawn in a sketch and
/// extruded, the spline from y = 20 to 0, or from 0 to 20 where `reversed`. The edge at the
/// wall's foot runs through (2, 10, 2).
fn dipping_wall(s: &mut Session, reversed: bool) {
    let mut points = [[20.0, 12.0], [15.0, 12.0], [10.0, 12.0 - 16.0 / 3.0], [5.0, 12.0], [0.0, 12.0]];
    let mut foot = [[0, 0], [20, 0]];
    if reversed {
        points.reverse();
        foot.reverse();
    }
    run(s, "sketch.create", json!({"plane": "YZ"}));
    run(s, "sketch.spline.control_point", json!({"points": points, "degree": 4}));
    run(s, "sketch.line", json!({"points": ["s1.end", foot[0], foot[1], "s1.start"]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 2, "body_name": "Wall"}));
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 2, "operation": "join"}));
}

/// The one body's faces, edges, vertices and volume, after checking that it is closed.
fn closed_counts(s: &mut Session) -> ([u64; 3], f64) {
    let m = run(s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    assert_eq!(body["closed"], true, "{m}");
    (["faces", "edges", "vertices"].map(|n| body[n].as_u64().unwrap()), body["volume_mm3"].as_f64().unwrap())
}

/// #16948: a round at the foot of [`dipping_wall`], whose top dips under the round's contact line,
/// keeps the result 0.69.0 gives it: the wall's flat side carried on, 11 faces. The round rolling
/// on the wall's top edge is only for rounds refused otherwise (the maintainers on #35264), so a
/// design saved before it opens as it was. The volumes are 0.69.0's own, measured with its
/// released command line program: what is held here is that result, not a geometric truth.
#[test]
fn a_round_past_a_dipping_wall_that_0_69_0_builds_keeps_its_result() {
    for reversed in [false, true] {
        for (radius, saved) in [(9.0, 1_504.901_549_350_891_4), (8.5, 1_467.424_974_169_936_4)] {
            let mut s = Session::default();
            dipping_wall(&mut s, reversed);
            run(&mut s, "solid.fillet", json!({"edges": [[2, 10, 2]], "radius": radius, "name": "Foot round"}));
            let (counts, volume) = closed_counts(&mut s);
            assert_eq!(counts, [11, 25, 16], "R{radius}, reversed {reversed}");
            assert!((volume - saved).abs() < 1e-6, "R{radius}, reversed {reversed}: {volume} vs {saved}");
        }
    }
}

/// #16948: [`dipping_wall`] with its two ends cut askew, along y = x / 10 and y = 20 - x / 10. The
/// wall's side cannot be carried on there (its ends are not square to the edge), so 0.69.0
/// refuses the R9 round at its foot: its contact line, 11 high, leaves the wall where the wall is
/// lower, between y = 4.59 and 15.41. It now rolls on the wall's top edge there.
///
/// Each count is the bracket's 8 faces, 18 edges and 12 vertices with what the round adds (4, 10
/// and 6), as `a_round_past_a_dipping_arch_partway_rolls_on_its_edge_there` in solidcore-ops
/// counts them on the square bracket. The volume is worked out from the arch and the radius alone:
///
/// - the square bracket is the floor's part beside the wall, 18 x 20 x 2, and the wall,
///   2 (20 x 12 - 32 x 20 / 30), under its top 12 - 32 (t (1 - t))^2 at y = 20 t;
/// - each cut takes 40 off the floor and 2 off the wall over it, less 1.0539e-4, the dip there
///   (32 (t (1 - t))^2 integrated over y < x / 10 and x < 2);
/// - the round fills the space under the balls, 345.0854945367 between square ends (`dip_fill`
///   in solidcore-ops' `tangent_rollover.rs`, the same to 1e-9 at 48 x 32 and at 72 x 48 Gauss
///   nodes), and each cut takes off the part of it over y < x / 10, where the ball still touches the
///   wall and the round is a cylinder: (11 x 81 (1 - pi / 4) - 121.5) / 10.
#[test]
fn a_round_refused_past_a_dipping_wall_with_skewed_ends_rolls_on_its_top_edge() {
    let square = 18.0 * 20.0 * 2.0 + 2.0 * (20.0 * 12.0 - 32.0 * 20.0 / 30.0);
    let bracket = square - 2.0 * (40.0 + 2.0 - 1.0539e-4);
    let fill = 345.085_494_536_7 - 2.0 * (11.0 * 81.0 * (1.0 - std::f64::consts::FRAC_PI_4) - 121.5) / 10.0;
    for reversed in [false, true] {
        let mut s = Session::default();
        dipping_wall(&mut s, reversed);
        for cut in [[[-1.0, -1.0], [21.0, -1.0], [21.0, 2.1], [-1.0, -0.1]], [[-1.0, 21.0], [21.0, 21.0], [21.0, 17.9], [-1.0, 20.1]]] {
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            run(&mut s, "sketch.line", json!({"points": [cut[0], cut[1], cut[2], cut[3], cut[0]]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 30, "operation": "cut"}));
        }
        let (counts, volume) = closed_counts(&mut s);
        assert_eq!(counts, [8, 18, 12]);
        assert!((volume - bracket).abs() < 1e-6, "{volume} vs {bracket}");
        run(&mut s, "solid.fillet", json!({"edges": [[2, 10, 2]], "radius": 9, "name": "Foot round"}));
        let (counts, volume) = closed_counts(&mut s);
        assert_eq!(counts, [12, 28, 18], "reversed {reversed}");
        // the solver's fit (1e-5) over the round's face of about 20 x 14
        assert!((volume - bracket - fill).abs() < 20.0 * 14.0 * 1e-5, "reversed {reversed}: {volume} vs {}", bracket + fill);
        let round = s.model.results.iter().find(|r| r.name == "Foot round").expect("the round");
        assert!(round.error.is_none() && round.warning.is_none(), "{:?} {:?}", round.error, round.warning);
    }
}

/// `dipping-wall-round-0.69.0.sc` was saved by SolidCraft 0.69.0 from
/// `a_round_past_a_dipping_wall_that_0_69_0_builds_keeps_its_result`'s design at R9: 11 faces,
/// 1504.9015 mm³. Opened now, the round is built again (the blend family's pending file) and
/// comes out as saved, with no "came out differently" note.
#[test]
fn a_round_past_a_dipping_wall_saved_by_0_69_0_opens_unchanged() {
    let saved = 1_504.901_549_350_891_4;
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": drafted_tray_fixture("dipping-wall-round-0.69.0.sc")}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.69.0 saved it");
    assert!(opened.rechecking(), "the saved round must be rechecked");
    let before = opened.model.recomputed;
    let said = opened.settle_recheck(true).join(" ");
    assert!(opened.model.recomputed > before, "the round must be built again");
    assert!(!said.contains("came out differently"), "{said}");
    assert_eq!(feature_error(&opened, "Foot round"), None);
    let (counts, volume) = closed_counts(&mut opened);
    assert_eq!(counts, [11, 25, 16]);
    assert!((volume - saved).abs() < 1e-6, "{volume} vs {saved}");
}

/// `dipping-wall-round-refused-0.69.0.sc` was saved by SolidCraft 0.69.0 from
/// `a_round_refused_past_a_dipping_wall_with_skewed_ends_rolls_on_its_top_edge`'s bracket, its
/// foot rounded by the parameter R, set from 7.5 to 9 after: the release refused that, so it saved
/// the bracket without the round, 1073.3335 mm³. Opened now, it is shown and kept as saved, the
/// rebuild says it came out differently, and Undo shows the round built.
#[test]
fn a_round_refused_past_a_dipping_wall_saved_by_0_69_0_now_builds() {
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": drafted_tray_fixture("dipping-wall-round-refused-0.69.0.sc")}));
    let refused = feature_error(&opened, "Foot round");
    assert!(refused.as_deref().is_some_and(|e| e.contains("a contact line leaves the face it rolls on")), "0.69.0 refused it: {refused:?}");
    let (counts, saved) = closed_counts(&mut opened);
    assert_eq!(counts, [8, 18, 12]);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-9 * saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(feature_error(&opened, "Foot round"), None);
    let (counts, volume) = closed_counts(&mut opened);
    assert_eq!(counts, [12, 28, 18]);
    let fill = 345.085_494_536_7 - 2.0 * (11.0 * 81.0 * (1.0 - std::f64::consts::FRAC_PI_4) - 121.5) / 10.0;
    assert!((volume - saved - fill).abs() < 20.0 * 14.0 * 1e-5, "{volume} vs {}", saved + fill);
}

/// Two blocks 10 wide and 10 high, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save
/// --allow-errors`), their upright edge at the origin and top edge along x = 0 chamfered 0.8 and
/// then the long top edge along y = 0 by the parameter `bevel`, raised from 0.3 to 2, which the
/// release refused as too large for the faces beside it, keeping the block without it:
/// - `chamfer-under-a-post-refused-0.69.0.sc`: 20 long, a 0.3 mm square post 5 high on the band;
/// - `chamfer-across-a-slot-refused-0.69.0.sc`: 30 long, a slot 3 wide and 0.5 deep across it from
///   x = 20, past the edge's end.
///
/// Cutting the chamfer's plane right through would leave the post floating, or take the edge past
/// the slot too. The rebuild refuses both as the release did: nothing came out differently, and
/// the block is as saved. The two earlier chamfers take 3.2 each, less the 0.8^3 / 3 they share.
#[test]
fn a_chamfer_0_69_0_refused_under_a_post_or_across_a_slot_stays_refused_when_opened() {
    let corner = 6.4 - 0.512 / 3.0;
    for (file, saved) in
        [("chamfer-under-a-post-refused-0.69.0.sc", 2000.0 - corner + 0.45), ("chamfer-across-a-slot-refused-0.69.0.sc", 3000.0 - corner - 15.0)]
    {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let refused = |s: &Session| feature_error(s, "Front bevel").is_some_and(|e| e.contains("larger than the faces beside its edges"));
        assert!(refused(&s), "{file}: 0.69.0 refused it: {:?}", feature_error(&s, "Front bevel"));
        assert!(rel(volume(&mut s), saved) < 1e-9, "{file}: shown as saved: {}", volume(&mut s));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{file}: {said}");
        run(&mut s, "parameters.change", json!({"name": "bevel", "expression": "1.9 mm"}));
        assert!(refused(&s), "{file}: still refused: {:?}", feature_error(&s, "Front bevel"));
        assert!(rel(volume(&mut s), saved) < 1e-9, "{file}: the same at 1.9, built afresh: {}", volume(&mut s));
    }
}

/// The two chamfers reported on tangency-labs/solidcraft#35074, on a 60 x 20 x 20 block whose
/// earlier chamfers run into the picked edge's end, both refused by SolidCraft 0.69.0: of 5 under a
/// pin of radius 0.8 on the band, which came loose from the block, and of 5 before a slot 2 deep
/// from x = 40 to 48, past the edge's end, which also cut the edge beyond the slot (22410.58 mm³).
/// Both are refused and leave the block as it was.
#[test]
fn a_chamfer_that_would_free_a_pin_or_cut_past_a_slot_is_refused() {
    let pin = ("solid.cylinder", json!({"radius": 0.8, "height": 6, "base": [30, 18, 20], "axis": [0, 0, 1], "operation": "join"}));
    let slot = ("solid.box", json!({"corner": [40, -1, 18], "length": 8, "width": 22, "height": 4, "operation": "cut"}));
    for (what, (command, params), earlier, last) in [
        ("pin", pin, vec![json!({"edges": [[0, 20, 10]], "distance": 3})], json!({"edges": [[40, 20, 20]], "distance": 5})),
        (
            "slot",
            slot,
            vec![json!({"edges": [[0, 20, 10]], "distance": 6}), json!({"edges": [[0, 8, 20]], "distance": 6})],
            json!({"edges": [[25, 20, 20]], "distance": 5, "tangent_chain": false}),
        ),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 20}));
        run(&mut s, command, params);
        for c in earlier {
            run(&mut s, "solid.chamfer", c);
        }
        let before = volume(&mut s);
        let made = s.execute("solid.chamfer", &last);
        let after = volume(&mut s);
        let e = made.expect_err(&format!("{what}: built, {before} to {after}")).to_string();
        assert!(e.contains("larger than the faces beside its edges"), "{what}: {e}");
        assert!(rel(after, before) < 1e-12, "{what}: {after} vs {before}");
    }
}

/// `fillet-pin-on-low-step-0.69.0.sc` was saved by SolidCraft 0.69.0 (#36291): a step 10 x 10 and
/// 0.2 high on a 20 x 10 x 20 block, a pin 0.4 x 0.4 x 3 on it 0.5 to 0.9 from its top edge, and
/// that edge rounded 1. The round rolls past the step's foot and took all the material under the
/// pin, which was saved floating, a second solid. Opened now (the blend family's pending result
/// version), Body1 is said to have come out differently and is kept as saved; Undo shows the
/// rebuilt one, in one piece.
///
/// The volume: at `u` past where the round leaves the step's top it has dropped `1 - sqrt(1 - u^2)`,
/// down to the floor at `u = 0.6`, and from there to the side it takes the step's 0.2. So a bare
/// step loses `(int_0^0.6 + 0.4 x 0.2) x 10`, and the column kept under the pin, `u` from 0.1 to
/// 0.5, is `0.4 int_0.1^0.5`.
#[test]
fn a_pin_left_floating_by_a_round_saved_by_0_69_0_is_said_and_rebuilds_joined() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-pin-on-low-step-0.69.0.sc");
    let pieces = |s: &Session| s.model.state().bodies.iter().find(|b| b.name == "Body1").map(|b| b.body.material_region_count());
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(pieces(&opened), Some(2), "shown as 0.69.0 saved it");
    assert!(opened.rechecking(), "the saved round must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert_eq!(pieces(&opened), Some(2), "kept as 0.69.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(pieces(&opened), Some(1), "the pin stands on the round");
    let dropped = |u: f64| u - 0.5 * (u * (1.0 - u * u).sqrt() + u.det_asin());
    let want = 4020.48 - 10.0 * (dropped(0.6) + 0.4 * 0.2) + 0.4 * (dropped(0.5) - dropped(0.1));
    let got = volume(&mut opened);
    assert!((got - want).abs() < 1e-6, "{got}, not {want}");
}

/// `fillet-past-step-peg-0.70.0.sc` was saved by SolidCraft 0.70.0 (#36434): a step 10 x 10 and
/// 0.2 high on a 20 x 10 x 20 block, a peg 0.6 x 1 x 0.1 through its side wall, 0.05 clear of the
/// floor, and the step's top edge rounded 1, rolled past the foot. The round's tool also took a
/// notch out of the peg's foot past the wall. Opened now, Body1 is said to have come out
/// differently and is kept as saved; Undo shows the rebuilt one, with the peg whole past the wall.
///
/// The volume: the block, the step and the 0.5 of the peg past the wall make 4020.05, less what
/// the round takes off a bare step, `(int_0^0.6 + 0.4 x 0.2) x 10` where `int` is of the drop
/// `1 - sqrt(1 - u^2)`: 4018.867506. The notch was the triangle past the wall between the floor's
/// 0.05 clearance and the line at 45 degrees out 0.1 from the foot, and up: 0.007678 more.
#[test]
fn a_round_saved_by_0_70_0_that_notched_a_peg_is_said_and_rebuilds_whole() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-past-step-peg-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    assert!((saved - 4_018.859_828).abs() < 1e-5, "shown as 0.70.0 saved it: {saved}");
    assert!(opened.rechecking(), "the saved round must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    run(&mut opened, "edit.undo", json!({}));
    let dropped = |u: f64| u - 0.5 * (u * (1.0 - u * u).sqrt() + u.det_asin());
    let want = 4020.05 - 10.0 * (dropped(0.6) + 0.4 * 0.2);
    let got = volume(&mut opened);
    assert!((got - want).abs() < 1e-6, "{got}, not {want}");
}

/// #36291: a peg on the side of a step 0.2 high, 0.05 clear of the floor, is held by nothing but
/// the side wall. A round of 1 on the step's top edge takes that whole wall, so the peg comes
/// loose whatever is kept: the round is built, and its reply says Body1 is in two pieces. The same
/// round without the peg leaves one piece and says nothing of it.
#[test]
fn a_round_that_cuts_a_peg_loose_is_built_and_says_so() {
    for (peg, pieces) in [(true, 2), (false, 1)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 20, "corner": [0, 0, 0]}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 0.2, "corner": [0, 0, 20]}));
        let mut tools = vec!["Body2"];
        if peg {
            run(&mut s, "solid.box", json!({"length": 2, "width": 0.4, "height": 0.1, "corner": [10, 5, 20.05]}));
            tools.push("Body3");
        }
        run(&mut s, "solid.combine", json!({"target": "Body1", "tools": tools, "operation": "join"}));
        let reply = run(&mut s, "solid.fillet", json!({"edges": [[10, 2, 20.2]], "radius": 1}));
        let state = s.model.state();
        assert_eq!(state.body("Body1").unwrap().body.material_region_count(), pieces, "{reply}");
        let warning = reply["warning"].as_str().unwrap_or_default();
        assert_eq!(warning.contains("Body1 is now 2 separate pieces"), peg, "{reply}");
    }
}

/// `curvature-rounds-uneven-sheet-0.69.0.sc` was saved by SolidCraft 0.69.0: two walls 10 tall,
/// mirror images about x = 0 with a 1 deg turn between them (x from 20 to 0 to -20), trimmed with
/// and stitched to a flat floor, and both floor edges rounded curvature-continuously at 2 in one
/// call. The two rounds are mirror images, but 0.69.0 let one run on past the corner: 62.9088 and
/// 94.3794 mm2, with no error. Opened now (the blend pending files make the saved result
/// recompute), W is said to have come out differently and is kept as saved; Undo shows the
/// rebuilt sheet, its two rounds of one area.
#[test]
fn uneven_curvature_rounds_saved_by_0_69_0_are_said_and_rebuild_even() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/curvature-rounds-uneven-sheet-0.69.0.sc");
    let rounds = |s: &mut Session| -> Vec<f64> {
        let faces = run(s, "model.faces", json!({"body": "W"}));
        let mut areas: Vec<f64> =
            faces["faces"].as_array().unwrap().iter().filter(|f| f["surface_type"] != "plane").map(|f| f["area"].as_f64().unwrap()).collect();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 2, "{faces}");
        areas
    };
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = rounds(&mut opened);
    assert!((saved[0] - 62.9088).abs() < 1e-3 && (saved[1] - 94.3794).abs() < 1e-3, "shown as 0.69.0 saved it: {saved:?}");
    assert!(opened.rechecking(), "the saved rounds must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("W came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert_eq!(rounds(&mut opened), saved, "kept as 0.69.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = rounds(&mut opened);
    assert!((rebuilt[0] - rebuilt[1]).abs() < 1e-6 * rebuilt[1], "mirror images: {rebuilt:?}");
    assert!((rebuilt[0] - saved[0]).abs() < 1e-3, "the even one was right: {rebuilt:?}");
}

/// The volume a round along the top chain of [`stand_in`]'s plate takes off, by its radius: what
/// the round removes as its radius grows from nothing, integrated along the path of the rolling
/// ball's centre. Growing the radius by dr sinks the round's point at the angle a from the
/// bisector of its two faces by (cos a / cos h - 1) dr, 2h the angle between the faces' normals,
/// and the path is the plate's outline moved in by the radius at the height of its top moved
/// down by it. The integral is worked out in solidcore's case
/// `20018-round-past-a-short-edge-of-its-tangent-chain` and computed by `chain_round_volume` in
/// solidcore-ops' `tests/tangent_rollover.rs`.
const CHAIN_ROUND_REMOVES: [(f64, f64); 4] = [(1.0, 17.446_114_520), (1.199, 25.074_343_053), (1.6, 44.628_853_357), (2.0, 69.698_360_575)];

/// [`CHAIN_ROUND_REMOVES`] at `radius`.
fn chain_round_removes(radius: f64) -> f64 {
    CHAIN_ROUND_REMOVES.iter().find(|(r, _)| *r == radius).expect("a radius worked out").1
}

/// #20018: a plate with a 7 x 11 mm chamfered corner, an 8 x 3 mm bevel along its back, a 20 mm
/// round between the bevel and the top, and 6 and 25 mm rounds at the chamfer's two sides,
/// rounded along the smooth chain of its top edges. The chamfer face meets the 20 mm round along
/// a short edge, from y = 65.1419 to 65.3958.
///
/// The ball of 2 mm fits there: rolling along that edge it touches the chamfer face from the
/// face's start, y = 65.1419, to 65.3958 + 2 (0.5369 - 0.3511) = 65.767 (the y of the chamfer's
/// and of the bevel's normal), and the face runs on to 67.221. In the sections square to the edge
/// at its own points, though, the ball touches the chamfer's plane 0.21 mm behind for each mm of
/// radius, so above 1.199 mm before the face starts in every one of them. The round was then taken
/// to roll on the 25 mm round beside the face and refused as larger than its faces.
#[test]
fn a_round_past_a_short_edge_of_its_chain_is_built() {
    let sharp = volume(&mut stand_in(None));
    // below and above the 1.199 mm where the refusal began
    for radius in [1.0, 2.0] {
        let mut rounded = stand_in(Some(json!({"radius": radius})));
        assert_one_sound_chain_round(&rounded, "Plate", 18);
        let (removed, expected) = (sharp - volume(&mut rounded), chain_round_removes(radius));
        assert!((removed - expected).abs() < 1e-6, "{radius}: {removed} != {expected}");
    }
}

/// The 40 x 70 x 25 plate of [`a_round_past_a_short_edge_of_its_chain_is_built`], then, with
/// `round`, the round along its top chain with those parameters.
fn stand_in(round: Option<serde_json::Value>) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 59], [33, 70], [0, 70]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 25, "operation": "new", "body_name": "Plate"}));
    let bevel = json!({"body": "Plate", "edges": [[16.5, 70, 25]], "type": "two_distances", "distance": 8, "distance2": 3});
    run(&mut s, "solid.chamfer", bevel);
    for (edge, r) in [([5, 62, 25], 20.0), ([33, 70, 5], 6.0), ([40, 59, 5], 25.0)] {
        run(&mut s, "solid.fillet", json!({"body": "Plate", "edges": [edge], "radius": r}));
    }
    if let Some(mut params) = round {
        params["body"] = json!("Plate");
        params["edges"] = json!([[40, 10, 25]]);
        run(&mut s, "solid.fillet", params);
    }
    s
}

/// One closed valid body of `faces` faces: the plate's 11 (top, bottom, four walls, the chamfer's
/// face, the bevel and three rounds) and the round's along the 7 edges of its top chain, one an
/// edge at the small radii of [`a_round_past_a_short_edge_of_its_chain_is_built`].
fn assert_one_sound_chain_round(s: &Session, name: &str, faces: usize) {
    let state = s.model.state();
    let body = &state.body(name).unwrap().body;
    assert_eq!(body.shell_count(), 1, "{name}");
    assert!(body.validity().is_empty(), "{name}: {:?}", body.validity());
    assert_eq!(body.face_count(), faces, "{name}");
}

/// A round of 4.25 on a plate as [`stand_in`]'s that also touches its own face at the joint,
/// but has to roll onto the next face all the same: kept on its own face it is refused as larger
/// than the faces beside its edges, so it is then built with that side rolled over (#20018).
/// It takes off 322.256695 mm3, the integral of [`CHAIN_ROUND_REMOVES`] for this plate's sizes,
/// computed in solidcore-ops' `a_chain_round_that_has_to_roll_over_at_a_joint_builds`, which also
/// derives the 19 faces: 8 of the round, on 7 pairs of faces the ball touches, one of the pairs
/// cut in two at a joint of the chain.
#[test]
fn a_round_that_has_to_roll_over_at_a_joint_of_its_chain_is_built() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 58.32], [32.99, 70], [0, 70]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 25, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.chamfer", json!({"body": "P", "edges": [[16.495, 70, 25]], "distance": 9.36, "distance2": 2.93}));
    for (edge, r) in [([5.0, 60.64, 25.0], 16.08), ([32.99, 70.0, 5.0], 6.05), ([40.0, 58.32, 5.0], 8.22)] {
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [edge], "radius": r}));
    }
    let sharp = volume(&mut s);
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[40, 10, 25]], "radius": 4.25}));
    assert_one_sound_chain_round(&s, "P", 19);
    let (removed, expected) = (sharp - volume(&mut s), 322.256_694_821);
    assert!((removed - expected).abs() < 1e-6, "{removed} != {expected}");
}

/// `chain-round-reduce-0.69.0.sc` was saved by SolidCraft 0.69.0: the plate of [`stand_in`]
/// with a round of 1.6 along its top chain, `fit: reduce`, which 0.69.0 refused above 1.199 and
/// saved at that. The whole 1.6 builds now in a new design. The saved one keeps its 1.199, as
/// every reduced round keeps the size it was saved with, and nothing is said to have changed.
#[test]
fn a_reduced_chain_round_saved_by_0_69_0_keeps_its_size() {
    let sharp = volume(&mut stand_in(None));
    let saved = sharp - chain_round_removes(1.199);
    let want = sharp - chain_round_removes(1.6);
    let mut fresh = stand_in(Some(json!({"radius": 1.6, "fit": "reduce", "name": "F"})));
    assert!((volume(&mut fresh) - want).abs() < 1e-6, "{} vs {want}", volume(&mut fresh));
    let round = fresh.model.results.iter().find(|r| r.name == "F").expect("the round");
    assert!(round.error.is_none() && round.warning.is_none(), "nothing reduced: {:?}", round.warning);

    let (mut opened, said) = opened_as_saved("chain-round-reduce-0.69.0.sc");
    assert!(!said.contains("differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "as saved: {} vs {saved}", volume(&mut opened));
    let used = radii(&opened, "F").expect("still reduced");
    assert!(!used.is_empty() && used.iter().all(|r| (r - 1.199).abs() < 1e-12), "{used:?}");
    assert!(warning(&opened, "F").contains("as it was saved"), "{}", warning(&opened, "F"));
}

/// `chain-round-refused-0.69.0.sc` was saved by SolidCraft 0.69.0: the plate of [`stand_in`]
/// with a round along its top chain whose radius is the parameter `r`, built at 1 and then set to
/// 2, which 0.69.0 refused, so it saved the plate without the round. The 2 mm round builds now.
/// Opened, the plate is shown as saved, the rebuild says it came out differently and keeps it, and
/// Undo shows it rounded (#20018).
#[test]
fn a_chain_round_saved_refused_by_0_69_0_now_builds() {
    let sharp = volume(&mut stand_in(None));
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chain-round-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!((volume(&mut opened) - sharp).abs() < 1e-6, "shown as 0.69.0 saved it: {} vs {sharp}", volume(&mut opened));
    assert!(opened.rechecking(), "the saved refusal must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((volume(&mut opened) - sharp).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert_one_sound_chain_round(&opened, "Plate", 18);
    let (removed, expected) = (sharp - volume(&mut opened), chain_round_removes(2.0));
    assert!((removed - expected).abs() < 1e-6, "{removed} != {expected}");
}

/// `chamfer-into-a-slanted-rounded-end-0.69.0.sc` was saved by SolidCraft 0.69.0 (#36730): a bar 16
/// wide, its top one spline that is flat for the first 8.8 and then bends up, its end cut 3 degrees
/// off square and rounded 2 along the top, and the straight edge beside the flat part chamfered 0.4,
/// running on round the end. 0.69.0 took the offset the end's upright edge needs all along it and
/// cut 0.444 deep, 2.285 mm3 in all. Opened now (the blend family's pending result version), B is
/// said to have come out differently and is kept as saved; Undo shows the rebuilt one.
///
/// Its chamfer takes what the same chamfer takes from the same bar with its top drawn as two
/// curves, a line and the spline's second half (its Bezier points from the knot at 0.5, the middle
/// of its second and third points): the face beside the edge is flat there, and 0.69.0 sized that
/// one right, 2.1207.
#[test]
fn a_chamfer_into_a_slanted_rounded_end_saved_too_big_by_0_69_0_is_said_and_rebuilds_to_size() {
    let mut two = Session::default();
    let lean = 30.0 * 3.0_f64.to_radians().det_tan();
    for (command, params) in [
        ("sketch.create", json!({"plane": {"origin": [-20, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S0"})),
        ("sketch.line", json!({"points": [[-8, 8], [0.7925, 8]]})),
        ("sketch.spline.control_point", json!({"points": [[0.7925, 8], [5.271, 8], [8, 11]], "degree": 2})),
        ("sketch.line", json!({"points": [[8, 11], [8, 0], [-8, 0], [-8, 8]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S0", "distance": 40, "operation": "new", "body_name": "B"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, -5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "E"})),
        ("sketch.line", json!({"points": [[-lean, -30], [60, -30], [60, 30], [lean, 30], [-lean, -30]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "E", "distance": 40, "operation": "cut"})),
        ("solid.fillet", json!({"edges": [[-0.19102, -3.644875, 8.0]], "radius": 2})),
    ] {
        run(&mut two, command, params);
    }
    let before = volume(&mut two);
    run(&mut two, "solid.chamfer", json!({"edges": [[-10, -8, 8]], "distance": 0.4}));
    let want = volume(&mut two);
    assert!((before - want - 2.1207).abs() < 1e-3, "the two curves' chamfer takes {}", before - want);

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-into-a-slanted-rounded-end-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 2672.3572841679143;
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as 0.69.0 saved it");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-5, "{got}, not {want}");
}

/// The bar of #36730 with its end leaning `degrees`, rounded 2 along the top, and its straight top
/// edge chamfered 0.4 on round the end, its top drawn as one spline or as a line and a spline.
fn slanted_rounded_bar(degrees: f64, two_curves: bool) -> Session {
    let mut s = Session::default();
    let lean = 30.0 * degrees.to_radians().det_tan();
    let mut steps = vec![("sketch.create", json!({"plane": {"origin": [-20, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S0"}))];
    if two_curves {
        steps.push(("sketch.line", json!({"points": [[-8, 8], [0.7925, 8]]})));
        steps.push(("sketch.spline.control_point", json!({"points": [[0.7925, 8], [5.271, 8], [8, 11]], "degree": 2})));
    } else {
        steps.push(("sketch.spline.control_point", json!({"points": [[-8, 8], [-3.686, 8], [5.271, 8], [8, 11]], "degree": 2})));
    }
    steps.extend([
        ("sketch.line", json!({"points": [[8, 11], [8, 0], [-8, 0], [-8, 8]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S0", "distance": 40, "operation": "new", "body_name": "B"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, -5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "E"})),
        ("sketch.line", json!({"points": [[-lean, -30], [60, -30], [60, 30], [lean, 30], [-lean, -30]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "E", "distance": 40, "operation": "cut"})),
        ("solid.fillet", json!({"edges": [[lean * -3.644875 / 30.0, -3.644875, 8.0]], "radius": 2})),
        ("solid.chamfer", json!({"edges": [[-10, -8, 8]], "distance": 0.4})),
    ]);
    for (command, params) in steps {
        run(&mut s, command, params);
    }
    s
}

/// The features that follow the chamfer of [`slanted_rounded_bar`]: a small fillet on its upper
/// edge, and a shell open at the bar's other end.
fn after_the_chamfer() -> [(&'static str, &'static str, serde_json::Value); 2] {
    [
        ("fillet", "solid.fillet", json!({"edges": [[-10, -7.6, 8]], "radius": 0.1})),
        ("shell", "solid.shell", json!({"faces": [[-10, 0, 0]], "thickness": 0.5})),
    ]
}

/// The tube of #37905, bore 35 and outer radius 45, 40 tall about Y, with `count` equal lugs in
/// its bore: 20 degrees each, their top meeting the bore at y = 37.5, turned about Y from
/// the +X side (the tube's own start) or, `aside`, from the Z axis.
fn tube_with_lugs(count: u32, aside: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[35, 0], [45, 0], [45, 40], [35, 40]], "closed": true}));
    run(&mut s, "solid.revolve", json!({"axis": "Y", "body_name": "Tube"}));
    let lug = [[35.0, 37.5], [32.6, 36.0], [32.6, 32.7], [35.0, 30.3]];
    let (plane, lug) = if aside { ("YZ", lug.map(|[x, y]| [y, x])) } else { ("XY", lug) };
    run(&mut s, "sketch.create", json!({"plane": plane}));
    run(&mut s, "sketch.line", json!({"points": lug, "closed": true}));
    run(&mut s, "solid.revolve", json!({"axis": "Y", "angle": "20", "operation": "join", "name": "Lug"}));
    if count > 1 {
        run(&mut s, "solid.pattern.circular", json!({"features": ["Lug"], "axis": "Y", "count": count}));
    }
    s
}

/// The volume of [`tube_with_lugs`] with its bore's rim sharp: the tube, 40 pi (45^2 - 35^2), and
/// each lug, a trapezium 7.2 tall on the bore and 3.3 tall at radius 32.6, turned through 20
/// degrees: 2.4 / 6 (35 x 7.2 + 4 x 33.8 x 5.25 + 32.6 x 3.3) x pi / 9 (Simpson's rule, exact for r
/// times a height linear in r).
fn sharp_tube_with_lugs(count: u32) -> f64 {
    let lug = 0.4 * (35.0 * 7.2 + 4.0 * 33.8 * 5.25 + 32.6 * 3.3) * PI / 9.0;
    40.0 * PI * (45.0 * 45.0 - 35.0 * 35.0) + f64::from(count) * lug
}

/// What a chamfer `d` of the bore's rim takes: a triangle of area d^2 / 2, its centroid d / 3
/// outside the bore, once round (Pappus).
fn mouth_chamfer(d: f64) -> f64 {
    2.0 * PI * (35.0 + d / 3.0) * d * d / 2.0
}

/// #37905: a 2.5 mm chamfer of the bore's rim ends just where the lugs' tops meet the bore. It was
/// refused, naming 2.499 mm, for every lug clear of the bore's seam (a pattern's copies, or one lug
/// turned aside), and built for the one lug on it. Three lugs: 32000 pi - 703.586 + 447.941 =
/// 100275.320, the volume of the part chamfered before its lugs are joined.
#[test]
fn a_chamfer_that_ends_on_the_tops_of_lugs_in_its_bore_builds() {
    let want3 = sharp_tube_with_lugs(3) - mouth_chamfer(2.5);
    assert!((want3 - 100275.320).abs() < 1e-3, "{want3}");
    let rim = json!([[-35, 40, 0]]);
    for (count, aside) in [(1, false), (1, true), (2, false), (3, false)] {
        // 2.4 stops short of the lugs, 2.5 touches them
        for d in [2.4, 2.5] {
            let mut s = tube_with_lugs(count, aside);
            run(&mut s, "solid.chamfer", json!({"edges": rim, "distance": d}));
            let want = sharp_tube_with_lugs(count) - mouth_chamfer(d);
            let v = volume(&mut s);
            assert!((v - want).abs() < 1e-3, "{count} lugs, aside {aside}, {d}: {v}, want {want}");
            let bad = s.model.state().bodies[0].body.validity();
            assert!(bad.is_empty(), "{count} lugs, aside {aside}, {d}: {bad:?}");
        }
        // a chamfer that runs in under the lugs is refused as before
        let mut s = tube_with_lugs(count, aside);
        let e = s.execute("solid.chamfer", &json!({"edges": rim, "distance": 2.6})).unwrap_err().to_string();
        assert!(e.contains("the chamfer is larger than the faces beside its edges allow"), "{count} lugs, aside {aside}: {e}");
    }
}

/// `chamfer-touching-lugs-refused-0.69.0.sc`, saved by 0.69.0: [`tube_with_lugs`] with three lugs, its
/// rim's chamfer set by a parameter to 2.4 and the parameter then changed to 2.5, which 0.69.0
/// refused, so the tube was saved with its rim sharp. This build makes the chamfer
/// (`blend-chamfer-touching-a-lug.txt`). Opened, the tube is shown as saved, the rebuild says it came
/// out differently and keeps it, and Undo shows it chamfered.
#[test]
fn a_chamfer_touching_lugs_refused_by_0_69_0_builds_when_opened() {
    let sharp = sharp_tube_with_lugs(3);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-touching-lugs-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - sharp).abs() < 1e-3, "as 0.69.0 saved it: {} against {sharp}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Tube came out differently") && said.contains("Undo"), "{said}");
    assert!((volume(&mut opened) - sharp).abs() < 1e-3, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    let want = sharp - mouth_chamfer(2.5);
    assert!((volume(&mut opened) - want).abs() < 1e-3, "chamfered: {} against {want}", volume(&mut opened));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// What follows the chamfer of #36730 builds, on the bar whose top is one spline as on the one
/// whose top is a line and a spline, the same shape: the same volume. Not
/// the shell at 1 degree: its corners at the joint of the chamfer's two faces lie 0.007 apart, and
/// it is refused on the first bar.
#[test]
fn a_fillet_and_a_shell_after_a_chamfer_into_a_slanted_rounded_end_build() {
    for degrees in [-3.0, 1.0, 3.0] {
        for (what, command, params) in after_the_chamfer() {
            if what == "shell" && degrees == 1.0 {
                continue;
            }
            let after = |two_curves: bool| {
                let mut s = slanted_rounded_bar(degrees, two_curves);
                let before = volume(&mut s);
                run(&mut s, command, params.clone());
                let after = volume(&mut s);
                assert!(after < before - 1e-3, "{what} at {degrees} degrees: {before} to {after}");
                after
            };
            let (one, two) = (after(false), after(true));
            assert!((one - two).abs() < 1e-4, "{what} at {degrees} degrees: {one}, not {two}");
        }
    }
}

/// The 3 degree bar with the fillet, and with the shell, saved by SolidCraft 0.69.0: each opens as
/// saved, and once rebuilt (Undo) still has its fillet or its shell, on the chamfer of the right
/// size.
#[test]
fn a_fillet_and_a_shell_after_that_chamfer_saved_by_0_69_0_rebuild() {
    for ((what, command, params), saved) in after_the_chamfer().into_iter().zip([2672.3517058068987, 452.336510887979]) {
        let mut two = slanted_rounded_bar(3.0, true);
        run(&mut two, command, params);
        let want = volume(&mut two);
        let file = format!("src/tests/fixtures/chamfer-into-a-slanted-rounded-end-then-{what}-0.69.0.sc");
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!(rel(volume(&mut s), saved) < 1e-9, "{what}: shown as 0.69.0 saved it");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("B came out differently"), "{what}: {said}");
        assert!(rel(volume(&mut s), saved) < 1e-9, "{what}: kept as 0.69.0 saved it");
        run(&mut s, "edit.undo", json!({}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-4, "{what}: rebuilt {got}, not {want}");
    }
}

/// `distance-angle-chamfer-into-a-slanted-rounded-end-0.69.0.sc` was saved by SolidCraft 0.69.0
/// (#37076): the 3 degree bar of [`slanted_rounded_bar`], its top one spline, its straight edge
/// chamfered 0.4 and 30 degrees on round the end. 0.69.0 took the end's upright edge's offsets all
/// along it and removed 1.379 mm3. It opens as saved and is said to have come out differently; Undo
/// shows the rebuilt one, 0.4 along the top and 30 degrees to it everywhere.
///
/// Before the chamfer the bar is 2674.6423992 mm3. At a wedge `w` the chamfer's other setback is
/// `e = 0.4 sin 30 / sin(w + 30)` and its triangle `0.4 e sin(w) / 2`: 0.0461880 mm2 along the top
/// (`w` 90) and 0.0476268 along the upright (93). Integrated along the 20 of straight top less the
/// round and the lean, the arc (the solid between the faces and the lines from foot to foot) and
/// the 6 of upright, that is 1.2402132 mm3.
#[test]
fn a_distance_and_angle_chamfer_into_a_slanted_rounded_end_saved_by_0_69_0_rebuilds_to_size() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/distance-angle-chamfer-into-a-slanted-rounded-end-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 2673.263014148348;
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as 0.69.0 saved it");
    run(&mut s, "edit.undo", json!({}));
    let taken = 2674.6423992422006 - volume(&mut s);
    assert!((taken - 1.2402132).abs() < 1e-5, "the chamfer takes {taken}");
}

/// #29740: the mouth of a slanted, rounded pocket through a block, chamfered by a distance and 45
/// degrees along the picked wall (`flip`: along the block's bottom) and on round the mouth, whose
/// four flat walls meet the bottom at three different angles. Every wall gets the distance and the
/// angle asked, and nothing is said.
#[test]
fn distance_angle_chamfer_builds_around_a_slanted_rounded_pocket_mouth() {
    use solidcraft_kernel::api::record::Vec3;
    for (distance, flip) in [(0.4, false), (0.005, false), (0.4, true)] {
        let what = format!("distance {distance}, flip {flip}");
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [-20, 0, 0], "operation": "new", "body_name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 16.431062, -4.823142], "x_dir": [1, 0, 0], "y_dir": [0, 0.803857, -0.594823]}}));
        run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-7.5, -7.5], "p1": [7.5, 7.5], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        // The sketch lies far enough below the block that the low wall reaches the mouth.
        run(&mut s, "solid.extrude", json!({"distance": 26, "operation": "cut", "targets": ["Block"]}));
        let before = volume(&mut s);
        let reply =
            run(&mut s, "solid.chamfer", json!({"edges": [[7.5, 20, 0]], "distance": distance, "angle": "45 deg", "flip": flip, "body": "Block"}));
        assert!(reply["warning"].is_null(), "{what}: {reply}");
        assert_eq!(chamfer_error(&s), None, "{what}");
        {
            let state = s.model.state();
            let body = &state.body("Block").unwrap().body;
            assert_eq!(body.shell_count(), 1);
            assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
            assert!(body.topology().open_face_shells().is_empty());

            let query = solidcraft_kernel::query::Query::of(body);
            let tolerance = distance * 1e-9;
            // Both rails are on the chamfer's face and on the face beside it, and its normal makes
            // the angle with the bottom's whose cosine is given.
            let section = |bottom: Vec3, wall: Vec3, cosine: f64| {
                let middle = Vec3::new((bottom.x + wall.x) / 2.0, (bottom.y + wall.y) / 2.0, wall.z / 2.0);
                let face = (0..query.face_count())
                    .find(|&f| query.face_contains(f, middle, tolerance))
                    .unwrap_or_else(|| panic!("{what}: no chamfer at {middle:?}"));
                for rail in [bottom, wall] {
                    assert!(query.face_contains(face, rail, tolerance), "{what}: {rail:?}");
                    assert!(query.faces_at(rail, tolerance).iter().any(|&(_, f)| f != face), "{what}: {rail:?}");
                }
                let uv = query.face_uv(face, middle, tolerance).unwrap();
                let normal = query.face_normal(face, uv).unwrap();
                assert!((normal.z.abs() - cosine).abs() <= 1e-9, "{what}: {normal:?}, not {cosine}");
            };

            // The mouth's centre: the line through the sketch's centre along the cut, at z = 0.
            let y = 17.025885 + 4.019285 * 0.594823 / 0.803857;
            let half = 0.5_f64.sqrt();
            // The picked wall x = 7.5 is square to the bottom: both setbacks are the distance.
            section(Vec3::new(7.5 + distance, y, 0.0), Vec3::new(7.5, y, distance), half);

            // The two slanted walls run up along (b, c) in y and z, at y = centre -/+ 7.5 / c, so
            // their wedges have cos w = -/+ b and sin w = c. The setback on the face the angle is
            // not measured from is d sin 45 / sin(w + 45) = d / (sin w + cos w). The chamfer
            // makes 45 degrees with the face it is measured from, so with the bottom
            // 180 - w - 45 when that is the wall, whose cosine is (sin w - cos w) / sqrt 2.
            let length = (0.803857_f64 * 0.803857 + 0.594823 * 0.594823).sqrt();
            let (c, b) = (0.803857 / length, 0.594823 / length);
            for sign in [-1.0, 1.0] {
                let edge_y = y + sign * 7.5 / c;
                let other = distance / (c + sign * b);
                let (along_bottom, up_wall, cosine) = if flip { (distance, other, half) } else { (other, distance, (c - sign * b) * half) };
                section(Vec3::new(0.0, edge_y + sign * along_bottom, 0.0), Vec3::new(0.0, edge_y + b * up_wall, c * up_wall), cosine);
            }
        }
        let after = volume(&mut s);
        assert!(after > 0.0 && after < before, "{what}: {before} -> {after}");
    }
}

/// `chamfer-slanted-hole-mouth-0.69.0.sc` was saved by the 0.69.0 release: a 40 x 40 x 20 block
/// with a radius 6 hole through it, tilted 30 degrees, and a 0.5 mm, 45 degree chamfer round the
/// hole's oval mouth. No wall there is a plane, so the angle is measured where the wall is
/// narrowest, wherever the oval's vertices lie (#25530), and is not held along the edge as
/// beside flat walls (#29740): the design rebuilds as it was saved.
#[cfg(feature = "solidcore")]
#[test]
fn a_distance_angle_chamfer_on_an_oval_mouth_saved_by_0_69_0_rebuilds_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-slanted-hole-mouth-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    // The same mouth chamfered afresh, so the comparison does not rest on the saved result.
    run(&mut opened, "timeline.delete", json!({"feature": "Chamfer1"}));
    let point = [3.0, 6.0, 0.0];
    let reply = run(&mut opened, "solid.chamfer", json!({"edges": [point], "distance": 0.5, "angle": "45 deg", "body": "Block"}));
    assert!(reply["warning"].is_null(), "{reply}");
    let fresh = volume(&mut opened);
    assert!((fresh - saved).abs() <= saved * 1e-9, "{fresh} vs {saved}");
}

/// A radius 10 ball cut flat at z = 6, its rim (radius 8) chamfered 8 mm at 70 degrees: the chamfer
/// runs to the middle of the flat, a cone with its apex at (0, 0, 6). It is built a way of its own,
/// apart from the chamfer held along its edge (#29740), and is kept as 0.69.0 builds it.
///
/// The cone z = 6 - r tan 70 meets the ball at r^2 + (6 - r tan 70)^2 = 100. What is left is the
/// cone above that circle, pi r^2 (r tan 70) / 3, and the ball's cap below it, of height
/// h = 16 - r tan 70: pi h^2 (30 - h) / 3. Together 490.0767 mm^3.
#[cfg(feature = "solidcore")]
#[test]
fn a_distance_angle_chamfer_that_runs_to_an_apex_is_kept() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 10, "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 6], "length": 40, "width": 40, "height": 20, "operation": "cut", "targets": ["B"]}));
    let reply = run(&mut s, "solid.chamfer", json!({"edges": [[8, 0, 6]], "distance": 8, "angle": "70 deg", "body": "B"}));
    assert!(reply["warning"].is_null(), "{reply}");
    assert_eq!(chamfer_error(&s), None);
    let slope = 70.0_f64.to_radians().det_tan();
    let r = (6.0 * slope + (36.0 * slope * slope + 64.0 * (1.0 + slope * slope)).sqrt()) / (1.0 + slope * slope);
    let deep = r * slope;
    let h = 16.0 - deep;
    let expected = std::f64::consts::PI * (r * r * deep + h * h * (30.0 - h)) / 3.0;
    let got = volume(&mut s);
    assert!((got - expected).abs() < 1e-5, "{got}, expected {expected}");
}

/// Thin shells after the chamfer of #36730 on the bar whose end leans -4.5 degrees, as the
/// application builds them ("Certify geometry" off): the chamfer turns by a degree where the edge
/// runs on into the arc, the shell's inner faces come apart there, and the gap is closed only where
/// the straight chamfer is a plane, as on the bar whose top is a line and a spline. Half of these
/// were refused on the first bar while its straight chamfer was a spline face.
#[test]
fn thin_shells_after_a_chamfer_into_a_leaning_rounded_end_build() {
    solidcraft_kernel::rigor::following_designs(|| {
        for wall in [0.1, 0.2, 0.3] {
            let shelled = |two_curves: bool| {
                let mut s = slanted_rounded_bar(-4.5, two_curves);
                run(&mut s, "solid.shell", json!({"faces": [[-10, 0, 0]], "thickness": wall}));
                volume(&mut s)
            };
            let (one, two) = (shelled(false), shelled(true));
            assert!((one - two).abs() < 1e-3, "a wall of {wall}: {one}, not {two}");
        }
    });
}

/// The bar with its end at -5 degrees and a 0.2 mm shell, saved by SolidCraft 0.69.0: it opens as
/// saved, and its chamfer can still be edited: the shell builds on the new one, of the right size.
#[test]
fn a_thin_shell_after_that_chamfer_saved_by_0_69_0_rebuilds() {
    solidcraft_kernel::rigor::following_designs(|| {
        let shelled = |s: &mut Session| {
            run(s, "timeline.edit", json!({"feature": "Chamfer1", "set": {"distance": "0.41 mm"}}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
            volume(s)
        };
        let mut two = slanted_rounded_bar(-5.0, true);
        run(&mut two, "solid.shell", json!({"faces": [[-10, 0, 0]], "thickness": 0.2}));
        let want = shelled(&mut two);
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-into-a-slanted-rounded-end-then-thin-shell-0.69.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!(rel(volume(&mut s), 187.13072936646157) < 1e-9, "shown as 0.69.0 saved it");
        let got = shelled(&mut s);
        assert!((got - want).abs() < 1e-3, "rebuilt {got}, not {want}");
    });
}

/// #12030: exercise the leaning-slot curvature limit through commands, rather than
/// mistaking an old preview for a successful round. In a section normal to the
/// rulings, the end wall is an ellipse with axes R and R sin(alpha); its minimum
/// curvature radius is R sin²(alpha), alpha = atan(height / lean).
#[test]
fn leaning_slot_round_reports_its_curvature_limit_through_commands() {
    let lean = 98.67;
    let height = 40.0;
    let tip = 4.5 * height * height / (height * height + lean * lean);
    assert!(0.63 < tip && tip < 0.65);
    let make = || {
        let mut s = Session::default();
        for (name, x, z) in [("Bottom", 0.0, 0.0), ("Top", lean, height)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
            run(&mut s, "sketch.slot.center_to_center", json!({"p0": [x, -10], "p1": [x, 10], "width": 9}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}], "operation": "new"}));
        s
    };
    // Translation of a constant section: V = h (20 * 9 + pi * 4.5²).
    let want = height * (180.0 + PI * 4.5 * 4.5);
    // Select only the end arc, as in the kernel regression: expanding the tangent
    // chain also rounds the straight sides and the other end, a different operation
    // that may build by removing those edges. Its success must remain a success.
    for radius in [2.0, 0.65] {
        let mut s = make();
        assert!((volume(&mut s) - want).abs() < want * 1e-6);
        let error = s.execute("solid.fillet", &json!({"edges": [[lean, 14.5, height]], "radius": radius, "tangent_chain": false})).unwrap_err();
        // The curvature bound is geometric; the named buildable size may include
        // the kernel's fit margin, so do not demand a radius above that margin.
        let Some(solidcraft_kernel::BlendFit::Radius(fit)) = error.largest_fit() else {
            panic!("no radius that fits: {error}");
        };
        assert!(fit > 0.0 && fit <= tip * (1.0 + 1e-6), "{fit}, bound {tip}");
        let error = error.to_string();
        assert!(error.contains("larger than the faces beside its edges allow"), "{error}");
        assert!(error.contains("radius"), "{error}");
        assert!(error.contains("fits") || error.contains("builds at"), "{error}");
    }
    let mut s = make();
    run(&mut s, "solid.fillet", json!({"edges": [[lean, 14.5, height]], "radius": 0.63, "tangent_chain": false}));
    let state = s.model.state();
    let body = &state.bodies.first().unwrap().body;
    assert_eq!(body.shell_count(), 1);
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let after = volume(&mut s);
    assert!(after > 0.0 && after < want, "{after}, original exact volume {want}");
}

/// The volume of a block 40 square and 20 high whose walls slope out 30 degrees downwards, one
/// upright corner an arc of radius 4 at the top, once the two top edges beside that arc are
/// rounded by 4 and each round ends where its own ball stops touching the wall.
///
/// At a depth `z` the block is a square of side `s = 40 + 2 z tan 30` with a corner of radius
/// `c = 4 + z tan 30`. The ball stands `4 tan 30` in from the edge and leaves the wall at a depth
/// of `4 (1 - sin 30) = 2`; above that a round takes a strip `d = c' - sqrt(4² - (4 - z)²)` wide,
/// `c' = (4 + z) tan 30`. Both strips leave a square of side `s - d`, less what the arc still
/// cuts off its corner: the points within `a = c - d` of the arc's centre each way and farther
/// than `c` from it. Below, the slice is `s² - (1 - π/4) c²`.
fn sloped_block_with_two_rounds() -> f64 {
    let slope = 1.0 / 3f64.sqrt();
    // The part of a circle of radius `c` between 0 and `x`, under the arc.
    let under = |c: f64, x: f64| 0.5 * (x * (c * c - x * x).max(0.0).sqrt() + c * c * (x / c).min(1.0).det_asin());
    let slice = |z: f64| {
        let (side, c) = (40.0 + 2.0 * z * slope, 4.0 + z * slope);
        if z >= 2.0 {
            return side * side - (1.0 - PI / 4.0) * c * c;
        }
        let d = (4.0 + z) * slope - (16.0 - (4.0 - z) * (4.0 - z)).sqrt();
        let a = (c - d).min(c);
        let from = (c * c - a * a).max(0.0).sqrt();
        let cut = if a > from { a * (a - from) - (under(c, a) - under(c, from)) } else { 0.0 };
        (side - d) * (side - d) - cut
    };
    // Midpoints in the angle `u` of `z = low + (high - low) sin² u`, which evens out the square root.
    let integral = |low: f64, high: f64| {
        let step = PI / 2.0 / 20_000.0;
        let term = |i: u32| {
            let u = (f64::from(i) + 0.5) * step;
            slice(low + (high - low) * u.det_sin() * u.det_sin()) * (2.0 * u).det_sin()
        };
        (0..20_000).map(term).sum::<f64>() * (high - low) * step
    };
    integral(0.0, 2.0) + integral(2.0, 20.0)
}

/// #35675: `rounds-beside-a-short-arc-on-a-sloped-wall-0.69.0.sc`, saved by SolidCraft 0.69.0
/// (`solidcraft-cli run --save`), is the block of [`sloped_block_with_two_rounds`]. The rounds
/// reach `4 (1 - cos 60) = 2` from the walls, and the arc runs `4 cos 30 = 3.46` from them. 0.69.0
/// compared that with the radius, 4, and rounded the arc too: one face more and 2.17 mm³ less.
///
/// The design opens as saved, the note says Block came out differently and keeps it, and Undo
/// shows the rounds ending by the wall's own angle.
#[test]
fn rounds_0_69_0_ran_over_a_short_arc_on_a_sloped_wall_end_by_the_walls_angle() {
    #[track_caller]
    fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "Block" && bodies[0]["faces"] == faces, "{when}: {m}");
        let got = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, volume) < 1e-8, "{when}: {got} against {volume}");
    }
    let saved = 53505.67886879592;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rounds-beside-a-short-arc-on-a-sloped-wall-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    holds(&mut s, "shown as saved", saved, 10);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved, 10);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", sloped_block_with_two_rounds(), 9);
}

/// `distance-angle-chamfer-into-a-slanted-rounded-end-then-fillet-0.69.0.sc` was saved by SolidCraft
/// 0.69.0 (#37076): the 3 degree bar, its straight edge chamfered 0.4 and 45 degrees on round the
/// end, the distance along the side, and the chamfer's upper edge rounded 0.1. There the chamfer
/// was the wrong size; at the right one its upper edge turns slightly where the end's round begins.
/// The design opens as saved and is said to have come out differently, and Undo shows it rebuilt.
///
/// Where the chamfer turns the surface by `t` the round takes `r^2 (tan(t / 2) - t / 2)` by the mm.
/// The chamfer is 45 degrees to the side all along: `t` is 45 degrees over the 17.6 of top, and 42
/// over the 6 of upright, whose faces meet at 93. The quarter turn of radius 2 between them is
/// taken at their mean.
#[test]
fn a_fillet_after_a_distance_and_angle_chamfer_saved_by_0_69_0_rebuilds() {
    let file = "src/tests/fixtures/distance-angle-chamfer-into-a-slanted-rounded-end-then-fillet-0.69.0.sc";
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 2672.222288762264;
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as 0.69.0 saved it");
    run(&mut s, "edit.undo", json!({}));
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(failed.is_empty(), "{failed:?}");
    let rounded = volume(&mut s);
    run(&mut s, "timeline.delete", json!({"feature": "Fillet2"}));
    let taken = volume(&mut s) - rounded;
    let by_mm = |degrees: f64| {
        let half = degrees.to_radians() / 2.0;
        0.01 * (half.det_tan() - half)
    };
    let want = 17.6 * by_mm(45.0) + 6.0 * by_mm(42.0) + PI * (by_mm(45.0) + by_mm(42.0)) / 2.0;
    assert!((taken - want).abs() < 0.01 * want, "the round takes {taken}, not about {want}");
}

/// #37602: a 24 × 24 × 18 block with a hole of radius 1.7 through it, 3 from the front, its back
/// face taken off, and a round of 2.5 on the front bottom edge, which reaches into the hole
/// (y from 1.3). Trimming that round took every face of the body. It is refused, and the sheet
/// keeps its six faces: front, left and right 24 × 18 each, top and bottom 24 × 24 less the hole,
/// and the hole's wall 2π·1.7 × 18, together 3·432 + 2·(576 − 2.89π) + 61.2π = 2448 + 55.42π.
#[test]
fn a_sheet_round_cutting_into_a_hole_keeps_the_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 24, "width": 24, "height": 18, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [12, 3, -1], "radius": 1.7, "height": 20, "operation": "cut", "targets": ["A"]}));
    run(&mut s, "surface.unstitch", json!({"body": "A", "faces": [[12, 24, 9]]}));
    assert!(s.execute("solid.fillet", &json!({"edges": [[2, 0, 0]], "radius": 2.5, "body": "A"})).is_err());
    let found = run(&mut s, "model.select", json!({"kind": "face"}));
    let areas: Vec<f64> = found["matches"].as_array().unwrap().iter().filter(|f| f["body"] == "A").map(|f| f["area"].as_f64().unwrap()).collect();
    assert_eq!(areas.len(), 6, "{found}");
    let total: f64 = areas.iter().sum();
    assert!(rel(total, 2448.0 + 55.42 * PI) < 1e-6, "{total}");
}

/// `sheet-round-into-a-hole-0.70.0.sc` was saved by SolidCraft 0.70.0 (`solidcraft-cli run
/// --save`) from the sheet and the round above, `A` the sheet and `Body1` the face taken off it:
/// the release built the round and kept nothing of the sheet but its two faces. Opened now (the
/// blend family's pending result version), it is shown as saved, the rebuild says the sheet came
/// out differently and keeps it, and Undo shows the round failed and the sheet's six faces,
/// summed as above: 3 faces of 24 × 18 = 1296, 2 of 576 − π·1.7² = 1152 − 5.78π, and the hole's
/// wall 61.2π, together 2448 + 55.42π.
#[test]
fn a_sheet_round_into_a_hole_saved_by_0_70_0_is_said_and_refused_when_rebuilt() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-round-into-a-hole-0.70.0.sc");
    let areas = |s: &mut Session| -> Vec<f64> {
        let found = run(s, "model.select", json!({"kind": "face"}));
        found["matches"].as_array().unwrap().iter().filter(|f| f["body"] == "A").map(|f| f["area"].as_f64().unwrap()).collect()
    };
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = areas(&mut opened);
    assert_eq!(saved.len(), 2, "shown as 0.70.0 saved it: {saved:?}");
    assert!(opened.rechecking(), "the saved round must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert_eq!(areas(&mut opened), saved, "kept as 0.70.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    assert!(feature_error(&opened, "Fillet1").is_some(), "{:?}", opened.model.results);
    let rebuilt = areas(&mut opened);
    assert_eq!(rebuilt.len(), 6, "{rebuilt:?}");
    let total: f64 = rebuilt.iter().sum();
    assert!(rel(total, 2448.0 + 55.42 * PI) < 1e-6, "{total}");
}

/// #37602: a bar of radius 12 and height 24 with a blind hole of radius 0.24, 1.06 deep, in its
/// bottom, 6.22 from the axis. Rounds of 12 on both rims make the bar a ball centred 12 up, whose
/// surface is at least 1.9 above the bottom as far out as the hole reaches (6.46:
/// 12 − √(144 − 6.46²)), so the hole goes with what the rounds take off. Every face of the bar is
/// used up, rightly, and the solid left is the ball, 4/3·π·12³ = 2304π.
#[test]
fn rounds_that_make_a_bar_a_ball_take_a_blind_hole_with_them() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 12, "height": 24, "operation": "new", "body_name": "A"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [3.431672368149989, 5.186705272574194, -1], "radius": 0.24, "height": 2.06, "operation": "cut", "targets": ["A"]}),
    );
    run(&mut s, "solid.fillet", json!({"body": "A", "edges": [[-12, 0, 0], [-12, 0, 24]], "radius": 12}));
    let v = volume(&mut s);
    assert!(rel(v, 2304.0 * PI) < 1e-6, "{v}");
}

/// The volume of a 60 x 30 x 10 block with a slot of `width` round the line `p0` to `p1` (x, z)
/// cut through along y, its top front edge rounded or chamfered by `size` beside the slot. At
/// height z the part is as long as the block less the slot's chord there, and as deep as the
/// block less what the blend takes at the depth 10 - z: `size - sqrt(size² - (size - d)²)` for a
/// round, `size - d` for a chamfer. Summed over z by the midpoint rule.
fn slotted_block_volume(p0: [f64; 2], p1: [f64; 2], width: f64, size: f64, round: bool) -> f64 {
    let half = width / 2.0;
    let (dx, dz) = (p1[0] - p0[0], p1[1] - p0[1]);
    let len = (dx * dx + dz * dz).sqrt();
    let (nx, nz) = (-dz / len * half, dx / len * half);
    let corners = [[p0[0] + nx, p0[1] + nz], [p1[0] + nx, p1[1] + nz], [p1[0] - nx, p1[1] - nz], [p0[0] - nx, p0[1] - nz]];
    // the slot is its two round ends and the rectangle between them: a convex shape, so its chord
    // runs from the least x to the greatest of the three at that height
    let chord = |z: f64| {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for c in [p0, p1] {
            let h2 = half * half - (z - c[1]) * (z - c[1]);
            if h2 >= 0.0 {
                lo = lo.min(c[0] - h2.sqrt());
                hi = hi.max(c[0] + h2.sqrt());
            }
        }
        for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            if (a[1] - z) * (b[1] - z) <= 0.0 && a[1] != b[1] {
                let x = a[0] + (z - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
        (hi - lo).max(0.0)
    };
    let taken = |d: f64| match (d < size, round) {
        (false, _) => 0.0,
        (true, true) => size - (size * size - (size - d) * (size - d)).sqrt(),
        (true, false) => size - d,
    };
    let steps = 400_000;
    let h = 10.0 / f64::from(steps);
    (0..steps)
        .map(|i| {
            let z = (f64::from(i) + 0.5) * h;
            (60.0 - chord(z)) * (30.0 - taken(10.0 - z)) * h
        })
        .sum()
}

/// #38050: a slanted slot cuts a block's top edge in two, and the edge's far piece ends on the
/// slot's round end just above where that runs smoothly into its flat side. The blend's edge on the
/// front face passes that point and leaves the face into the slot, whose round end, carried on,
/// it never meets. The end check took that for a round overflowing its end face and refused both
/// pieces picked together ("larger than the faces beside its edges allow"); an end face that goes
/// on smoothly is the corner's to end the round on. A chamfer there is built as that overflow
/// (0.70.0 refused it), and must stay so.
#[test]
fn both_pieces_of_an_edge_cut_by_a_slanted_slot_are_blended() {
    for (p0, p1, width, size) in
        [([27.879, 6.879], [32.121, 11.121], 4.0, 1.0), ([26.17, 4.786], [33.83, 11.214], 4.0, 2.0), ([26.17, 4.786], [33.83, 11.214], 6.0, 2.0)]
    {
        for (command, key) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 30, "height": 10, "operation": "new", "body_name": "P"}));
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 40, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "H"}));
            run(&mut s, "sketch.slot.center_to_center", json!({"p0": p0, "p1": p1, "width": width}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "H", "distance": 50, "operation": "cut", "targets": ["P"]}));
            let mut blend = json!({"edges": [[2, 0, 10], [58, 0, 10]]});
            blend[key] = json!(size);
            run(&mut s, command, blend);
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{command} {size}: {:?}", s.model.results);
            let state = s.model.state();
            let body = &state.bodies.first().unwrap().body;
            assert_eq!(body.shell_count(), 1, "{command} {size}");
            assert!(body.validity().is_empty(), "{command} {size}: {:?}", body.validity());
            let want = slotted_block_volume(p0, p1, width, size, command == "solid.fillet");
            let got = volume(&mut s);
            assert!(rel(got, want) < 1e-7, "{command} {size} beside a slot {width} wide: {got}, expected {want}");
        }
    }
}

/// A block cut to a boss that leans 30 degrees, its rounded rectangle's edge chamfered by a
/// distance and 30 degrees, too large: refused naming the largest distance that fits. The search
/// for it samples the sizes it tries (each proved, it took up to 84 s), so the size named is
/// built again and proved: it builds, and one 6% above is refused.
#[test]
fn a_distance_angle_chamfer_too_large_for_a_leaning_boss_names_one_that_builds() {
    let mut s = Session::default();
    let (sin, cos) = (0.5, 0.75_f64.sqrt());
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 14, "operation": "new", "body_name": "B"}));
    let plane = json!({"origin": [0.0, -15.0 * sin, -15.0 * cos], "x_dir": [1, 0, 0], "y_dir": [0.0, cos, -sin]});
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "S"}));
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-7, -6], "p1": [7, 6], "radius": 2.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 60, "operation": "intersect", "targets": ["B"]}));
    let before = volume(&mut s);
    let chamfer = |d: f64| json!({"edges": [[7, 0, 0]], "distance": d, "angle": "30 deg"});
    let e = s.execute("solid.chamfer", &chamfer(1.5)).unwrap_err().to_string();
    let named: f64 = e
        .split_once("the largest distance that fits is ")
        .and_then(|(_, rest)| rest.split_once(" mm"))
        .and_then(|(n, _)| n.parse().ok())
        .unwrap_or_else(|| panic!("no distance named: {e}"));
    assert!(named > 0.0 && named < 1.5, "{e}");
    assert!(s.execute("solid.chamfer", &chamfer(1.06 * named)).is_err(), "{named} is the largest");
    run(&mut s, "solid.chamfer", chamfer(named));
    assert!(volume(&mut s) < before, "the chamfer of {named} takes from the boss");
}

/// A rounded rectangle's prism leaning 30 degrees towards 200 degrees, cut square to a boss 10
/// high or standing on a slab as a post; one of its walls' edges at the height 10 is chamfered.
fn leaning_prism(half: [f64; 2], corner: f64, post: bool) -> Session {
    let mut s = Session::default();
    let slab = |operation: &str| {
        let mut slab = json!({"corner": [-60, -60, 0], "length": 120, "width": 120, "height": 10, "operation": operation});
        if operation == "new" {
            slab["body_name"] = json!("B");
        }
        slab
    };
    if post {
        run(&mut s, "solid.box", slab("new"));
    }
    let plane = json!({
        "origin": [18.793852415718167, 6.840402866513372, -34.64101615137755],
        "x_dir": [0.878973312975219, 0.0, 0.4768709627114736],
        "y_dir": [-0.08154973750721388, 0.9852692806486317, 0.15031328924161108],
    });
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "S"}));
    let [x, y] = half;
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-x, -y], "p1": [x, y], "radius": corner}));
    run(&mut s, "sketch.finish", json!({}));
    if post {
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 70, "operation": "join", "targets": ["B"]}));
    } else {
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 120, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.box", slab("intersect"));
    }
    s
}

/// The kernel's estimate of the largest distance by an angle was named without building it: 0.737
/// here, which is refused. The distance named builds.
#[test]
fn a_distance_angle_chamfer_refused_by_an_estimate_names_a_distance_that_builds() {
    let mut s = leaning_prism([8.135399825651906, 9.079344604011641], 1.0, false);
    let chamfer = |d: f64| json!({"edges": [[-5.42531787566249, 7.240435283078837, 10.0]], "distance": d, "angle": "45 deg"});
    let e = s.execute("solid.chamfer", &chamfer(0.8)).unwrap_err().to_string();
    let named: f64 = e
        .split_once("the largest distance that fits is ")
        .and_then(|(_, rest)| rest.split_once(" mm"))
        .and_then(|(n, _)| n.parse().ok())
        .unwrap_or_else(|| panic!("no distance named: {e}"));
    assert!(named > 0.0 && named < 0.8, "{e}");
    run(&mut s, "solid.chamfer", chamfer(named));
}

/// A boss leaning 17.7 degrees, its edge chamfered 0.59 at 70 degrees from the wall. The kernel's
/// estimate, 0.5811, does not build; the largest distance tried that does is 0.1746 (0.296 of the
/// size asked). 1 and 2% below it the proof ran for minutes on two cores and failed. The distance
/// named lies 5 to 6% below it, and builds.
#[test]
fn a_distance_angle_chamfer_refused_near_its_limit_names_a_distance_a_little_below() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 14, "operation": "new", "body_name": "B"}));
    let plane =
        json!({"origin": [0, -4.566802803982754, -14.2879078996729], "x_dir": [1, 0, 0], "y_dir": [0, 0.9525271933115267, -0.3044535202655169]});
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "P"}));
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-7, -6], "p1": [7, 6], "radius": 1.5125907908354883}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": 60, "operation": "intersect", "targets": ["B"]}));
    let chamfer = |d: f64| json!({"edges": [[7, 0, 0]], "distance": d, "angle": "70 deg", "flip": true});
    let e = s.execute("solid.chamfer", &chamfer(0.5899104084258404)).unwrap_err().to_string();
    let named: f64 = e
        .split_once("the largest distance that fits is ")
        .and_then(|(_, rest)| rest.split_once(" mm"))
        .and_then(|(n, _)| n.parse().ok())
        .unwrap_or_else(|| panic!("no distance named: {e}"));
    assert!(named > 0.94 * 0.1746 && named < 0.1746, "{e}");
    run(&mut s, "solid.chamfer", chamfer(named));
}

/// At the foot of a post leaning 30 degrees the wedge reaches 120 degrees on a round, though it is
/// narrower on every flat wall: 60 degrees leaves no room there, and 59.9 a section longer than
/// the slab. Both are refused for the angle (it took minutes to refuse them for the distance); 57
/// builds.
#[test]
fn a_chamfer_angle_past_the_other_face_only_on_a_round_is_refused_for_the_angle() {
    let mut s = leaning_prism([6.979380892335488, 4.727409559127796], 3.0, true);
    let chamfer = |angle: &str| json!({"edges": [[-5.425317875662491, 2.8234346413671245, 10.0]], "distance": 0.4, "angle": angle, "flip": true});
    for angle in ["60 deg", "59.9 deg"] {
        let e = s.execute("solid.chamfer", &chamfer(angle)).unwrap_err().to_string();
        assert!(e.contains("runs past the other face: below 59.8"), "{angle}: {e}");
    }
    run(&mut s, "solid.chamfer", chamfer("57 deg"));
}

/// A pocket cut in a block, its four upright edges rounded a hair wider than its floor (#38397).
struct KnifeEdgePocket {
    /// The pocket's low corner, its size and the block's wall beside and below it.
    corner: [f64; 3],
    size: [f64; 3],
    wall: f64,
    /// How the block is turned about the pocket's corner before the rounds.
    axis: [f64; 3],
    degrees: f64,
    /// The upright rounds' radius and the floor's.
    upright: f64,
    floor: f64,
}

impl KnifeEdgePocket {
    /// `p`, from the pocket's corner, as the turned block has it (Rodrigues' formula).
    fn turned(&self, p: [f64; 3]) -> [f64; 3] {
        let n = self.axis.iter().map(|x| x * x).sum::<f64>().sqrt();
        let u = self.axis.map(|x| x / n);
        let (s, c) = self.degrees.to_radians().det_sin_cos();
        let along: f64 = u.iter().zip(&p).map(|(a, b)| a * b).sum();
        let across = [u[1] * p[2] - u[2] * p[1], u[2] * p[0] - u[0] * p[2], u[0] * p[1] - u[1] * p[0]];
        std::array::from_fn(|i| self.corner[i] + p[i] * c + across[i] * s + u[i] * along * (1.0 - c))
    }

    /// The block's volume, in closed form. The pocket takes `w l - (4 - pi) R^2` over its height.
    /// The floor round of `r` leaves `(1 - pi / 4) r^2` along the floor's outline moved in by its
    /// section's centroid: along the straight walls and the corners' arcs of `R` that is
    /// `(2 (w + l) - 2 (4 - pi) R) (1 - pi / 4) r^2 - pi (5 / 3 - pi / 2) r^3` (Pappus).
    fn volume(&self) -> f64 {
        let ([w, l, h], m, r, big) = (self.size, self.wall, self.floor, self.upright);
        let pocket = (w * l - (4.0 - PI) * big * big) * h;
        let left = (2.0 * (w + l) - 2.0 * (4.0 - PI) * big) * (1.0 - PI / 4.0) * r * r - PI * (5.0 / 3.0 - PI / 2.0) * r * r * r;
        (w + 2.0 * m) * (l + 2.0 * m) * (h + m) - pocket + left
    }

    fn build(&self, s: &mut Session) {
        let ([w, l, h], m, o) = (self.size, self.wall, self.corner);
        run(
            s,
            "solid.box",
            json!({"corner": o.map(|x| x - m), "length": w + 2.0 * m, "width": l + 2.0 * m, "height": h + m, "operation": "new", "body_name": "A"}),
        );
        run(s, "solid.box", json!({"corner": o, "length": w, "width": l, "height": h + 5.0, "operation": "new", "body_name": "B"}));
        run(s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut"}));
        run(s, "solid.move", json!({"bodies": ["A"], "origin": o, "axis": self.axis, "angle": format!("{} deg", self.degrees)}));
        let uprights = [[0.0, 0.0], [0.0, l], [w, 0.0], [w, l]].map(|[x, y]| self.turned([x, y, h / 2.0]));
        run(s, "solid.fillet", json!({"edges": uprights, "radius": self.upright}));
        run(s, "solid.fillet", json!({"edges": [self.turned([w / 2.0, 0.0, 0.0])], "radius": self.floor, "tangent_chain": true}));
    }
}

/// #38397: a pocket's floor rounded a hair smaller than its upright edges. The floor round goes
/// round each corner on a torus whose inner circle has the difference as its radius; a gap within
/// rounding there is a large turn about it, and closing the gap tilted the section beside it a
/// micron off its edge. The first is the report's; 0.70.0 refused the others too.
#[test]
fn a_floor_round_a_hair_smaller_than_the_upright_ones_builds() {
    let report = KnifeEdgePocket {
        corner: [-255.78, -624.56, -351.07],
        size: [204.59, 216.13, 361.1],
        wall: 48.5263796227905,
        axis: [0.2, 0.08, 0.17],
        degrees: 138.68044858869473,
        upright: 11.4879638,
        floor: 11.48789,
    };
    let pockets = [
        report,
        KnifeEdgePocket {
            corner: [534.094, -574.276, -472.775],
            size: [219.78, 222.941, 260.313],
            wall: 68.853,
            axis: [0.58, -0.13, 0.3],
            degrees: 56.714844,
            upright: 43.997196,
            floor: 43.996996,
        },
        KnifeEdgePocket {
            corner: [-401.071, -56.104, 549.394],
            size: [257.231, 304.838, 126.368],
            wall: 72.552,
            axis: [-0.99, 0.4, -0.69],
            degrees: 11.092447,
            upright: 28.9166941,
            floor: 28.91662,
        },
        KnifeEdgePocket {
            corner: [-207.109, -562.639, -31.745],
            size: [205.923, 320.999, 401.355],
            wall: 38.059,
            axis: [0.03, 0.39, -0.74],
            degrees: 16.429377,
            upright: 21.561585,
            floor: 21.561485,
        },
    ];
    for pocket in pockets {
        let mut s = Session::default();
        pocket.build(&mut s);
        let what = format!("{} beside {}", pocket.floor, pocket.upright);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", s.model.results);
        let state = s.model.state();
        let body = &state.bodies.first().unwrap().body;
        assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
        let (got, want) = (volume(&mut s), pocket.volume());
        assert!(rel(got, want) < 1e-9, "{what}: {got}, expected {want}");
    }
}

/// The first two pockets above (#38397) in smaller blocks, shelled open at the bottom: the wall
/// runs round the pocket and its corners, whose tori end in circles of 1e-4. The surface kept past
/// such a circle's end was too short to tell from a pole, and the check refused the shell. The
/// cavity is the block smaller by the wall at its sides and top less the pocket larger by it.
#[test]
fn a_pocket_whose_floor_round_is_a_hair_smaller_is_shelled() {
    for (corner, size, wall, upright, floor, thickness, degrees) in [
        ([422.365, -43.95, -341.868], [104.255, 170.301, 68.377], 50.378, 19.528_189_6, 19.528, 1.0, 0.0),
        ([-176.555, 17.591, 465.689], [174.217, 221.658, 208.329], 30.418, 33.687_055_8, 33.687, 2.0, 7.643_709_1),
    ] {
        let axis = [-0.87, -0.95, -0.29];
        let pocket = KnifeEdgePocket { corner, size, wall, axis, degrees, upright, floor };
        let mut s = Session::default();
        pocket.build(&mut s);
        let bottom = pocket.turned([size[0] / 2.0, size[1] / 2.0, -wall]);
        run(&mut s, "solid.shell", json!({"faces": [bottom], "thickness": thickness, "body": "A"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{floor}: {:?}", s.model.results);
        let state = s.model.state();
        let body = &state.bodies.first().unwrap().body;
        assert!(body.validity().is_empty(), "{floor}: {:?}", body.validity());
        // the cavity as such a block: the pocket's walls and floor out by the thickness, the
        // block's sides and top in by it, its open bottom where it was
        let cavity = KnifeEdgePocket {
            size: [size[0] + 2.0 * thickness, size[1] + 2.0 * thickness, size[2]],
            wall: wall - 2.0 * thickness,
            upright: upright + thickness,
            floor: floor + thickness,
            ..pocket
        };
        let ([w, l, _], m) = (cavity.size, cavity.wall);
        let want = pocket.volume() - cavity.volume() - (w + 2.0 * m) * (l + 2.0 * m) * thickness;
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-8, "{floor}: {got}, expected {want}");
    }
}

/// The pocket of #32353 at 1000 times the size, turned and moved 230 m off, its uprights rounded
/// 0.0001 wider than its floor. At one corner the straight round's end lies 1.5e-3 off the section
/// of the torus beside it, which only the blend's second, looser try takes, its trims meeting at
/// the vertex as the releases up to 0.70.0 had them (#38397).
#[test]
fn a_huge_pocket_whose_rounds_miss_each_other_still_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 80000, "width": 60000, "height": 30000, "operation": "new", "body_name": "A"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [15000, 15000, 12000], "length": 50000, "width": 30000, "height": 18000, "operation": "cut", "targets": ["A"]}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["A"], "origin": [0, 0, 0], "axis": [0.3, 0.5, 0.8], "angle": "33.7 deg"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [100000.0, -200000.0, 50000.0]}));
    let uprights = [
        [113120.14289805247, -181856.72080743624, 69740.39691787798],
        [100440.32188795453, -155612.03175166322, 76842.39913680655],
        [155489.4882396917, -158151.55500688925, 57786.16378942138],
        [142809.6672295938, -131906.86595111623, 64888.16600834997],
    ];
    run(&mut s, "solid.fillet", json!({"edges": uprights, "radius": 4000.0001, "body": "A"}));
    let floor = [131412.27994003939, -169108.1600176684, 55287.995033527965];
    run(&mut s, "solid.fillet", json!({"edges": [floor], "radius": 4000, "tangent_chain": true, "body": "A"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    // as `KnifeEdgePocket::volume`, the pocket and floor rounds the same, in a block of 80 x 60 x 30 m
    let (w, l, h, r, big) = (50000.0_f64, 30000.0_f64, 18000.0_f64, 4000.0_f64, 4000.0001_f64);
    let pocket = (w * l - (4.0 - PI) * big * big) * h;
    let left = (2.0 * (w + l) - 2.0 * (4.0 - PI) * big) * (1.0 - PI / 4.0) * r * r - PI * (5.0 / 3.0 - PI / 2.0) * r * r * r;
    let want = 1.44e14 - pocket + left;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-9, "{got}, expected {want}");
}

/// `floor-round-beside-wider-rounds-0.70.0.sc`, the report's pocket (#38397) saved by SolidCraft
/// 0.70.0, which built it: it opens and rebuilds as saved.
#[test]
fn a_floor_round_a_hair_smaller_saved_by_0_70_0_rebuilds_as_saved() {
    let saved = 22793712.47264317;
    let (mut opened, said) = opened_as_saved("floor-round-beside-wider-rounds-0.70.0.sc");
    assert!(!said.contains("differently"), "{said}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert!((volume(&mut opened) - saved).abs() < 1e-3, "opened: {}", volume(&mut opened));
    let mut again = Session::new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
    assert!((volume(&mut again) - saved).abs() < 1e-3, "from the design alone: {}", volume(&mut again));
}

/// #36152: a wall 2 mm thick, from radius 20 to 22 about Y, over 80 degrees and 50 high, its top
/// corners at the angles of `corners` (degrees) rounded by 10, then both edges of its upper rim
/// rounded by 1, half the wall.
fn full_round_past_rounded_corners(corners: &[f64]) -> f64 {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-22, 0], "p1": [-20, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "Y", "angle": "80 deg", "operation": "new"}));
    // on the middle of the wall, radius 21
    let picks: Vec<[f64; 3]> = corners.iter().map(|a| [-21.0 * a.to_radians().det_cos(), 50.0, 21.0 * a.to_radians().det_sin()]).collect();
    run(&mut s, "solid.fillet", json!({"edges": picks, "radius": 10}));
    let (sin, cos) = (40f64.to_radians().det_sin(), 40f64.to_radians().det_cos());
    run(&mut s, "solid.fillet", json!({"edges": [[-20.0 * cos, 50.0, 20.0 * sin], [-22.0 * cos, 50.0, 22.0 * sin]], "radius": 1}));
    let state = s.model.state();
    let body = &state.bodies.first().unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    volume(&mut s)
}

/// The wall is (80/360)·π·(22² − 20²)·50 = 2932.153.
///
/// A corner round, at distance s from the end face, takes h(s) = 10 − √(100 − (10 − s)²) off the
/// height, across the wall's run along that face's radius, w(s) = √(484 − s²) − √(400 − s²):
/// ∫₀¹⁰ h·w ds = 43.356.
///
/// The rim's full round takes two corners of radius 1 along the middle of the wall (r = 21).
/// - Over the top arc the walls meet the top square: 2·(1 − π/4) = 0.42920 per mm (Pappus,
///   centroid at r = 21).
/// - Down an end face the walls are circles of 22 and 20: 0.23086 + 0.19910 = 0.42996 per mm,
///   over 40.
/// - Over a corner round the spine is (s, y) = (10 − 9 sin a, 40 + 9 cos a) on r = 21, 14.533
///   long, and the walls meet the round's face at 90° ∓ asin(s/21 · sin a). A corner of angle θ
///   loses cot(θ/2) − (π − θ)/2; the two summed along the spine are 6.369. The section's
///   centroid is 0.2234 inside the face, so 0.777 further from the corner's axis than the
///   spine: 0.777·π/2 more path at 0.44, 0.54.
///
/// The top arc runs from asin(10/21) = 28.437° off a rounded end: 21 mm of radius times that
/// angle's rest.
#[test]
fn a_full_round_of_a_curved_rim_runs_past_its_rounded_corners() {
    let wall = 80.0 / 360.0 * PI * 84.0 * 50.0;
    let (corner, down_the_end, over_the_round) = (43.356, 40.0 * 0.429_96, 6.369 + 0.54);
    // both corners: the arc left between them is 80 − 2 · 28.437 degrees, 8.476 mm
    let both = wall - 2.0 * (corner + down_the_end + over_the_round) - 8.476 * 0.429_204;
    let got = full_round_past_rounded_corners(&[0.0, 80.0]);
    assert!((got - both).abs() < 0.3, "both corners: {got}, want {both}");
    // one corner: the arc runs on to the square end at 80 degrees, 18.897 mm, and nothing is
    // rounded down that end
    let one = wall - (corner + down_the_end + over_the_round) - 18.897 * 0.429_204;
    let got = full_round_past_rounded_corners(&[0.0]);
    assert!((got - one).abs() < 0.3, "one corner: {got}, want {one}");
}

/// #38009: a 20 mm cube with a hole of radius 2 through it, 3 from the front, its top, left and
/// right faces taken off, and a round of 1.5 on the front bottom edge, which reaches into the hole
/// (y from 1). The hole's wall was taken as falling away from the round, patched over and then
/// trimmed off, with the bottom and the back behind it: 416.335 mm² of 3 faces were left. It is
/// refused, and the sheet keeps its four faces: front and back 20 × 20 each, the bottom 20 × 20
/// less the hole, and the hole's wall 2π·2 × 20, together 1200 − 4π + 80π = 1200 + 76π.
#[test]
fn a_sheet_round_into_a_hole_with_three_faces_off_keeps_the_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [10, 3, -1], "radius": 2, "height": 22, "operation": "cut", "targets": ["A"]}));
    run(&mut s, "surface.unstitch", json!({"body": "A", "faces": [[1, 19, 20], [0, 18, 18], [20, 18, 18]]}));
    assert!(s.execute("solid.fillet", &json!({"edges": [[1, 0, 0]], "radius": 1.5, "body": "A"})).is_err());
    let found = run(&mut s, "model.select", json!({"kind": "face"}));
    let areas: Vec<f64> = found["matches"].as_array().unwrap().iter().filter(|f| f["body"] == "A").map(|f| f["area"].as_f64().unwrap()).collect();
    assert_eq!(areas.len(), 4, "{found}");
    let total: f64 = areas.iter().sum();
    assert!(rel(total, 1200.0 + 76.0 * PI) < 1e-6, "{total}");
}

/// Beside #38009: a round that rightly uses up a small face still builds. A block 20 × 3 × 20 with
/// its back face taken off, its front bottom edge rounded by the block's full depth of 3: the
/// bottom (20 × 3) goes. Left are the front 20 × 17, the top 20 × 3, the two ends 3 × 20 less the
/// corner 9 − 9π/4 each, and the round 20 × 3π/2: 340 + 60 + 102 + 4.5π + 30π = 502 + 34.5π.
#[test]
fn a_sheet_round_that_uses_up_a_narrow_face_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 3, "height": 20, "operation": "new", "body_name": "A"}));
    run(&mut s, "surface.unstitch", json!({"body": "A", "faces": [[1, 3, 18]]}));
    run(&mut s, "solid.fillet", json!({"edges": [[1, 0, 0]], "radius": 3, "body": "A"}));
    let found = run(&mut s, "model.select", json!({"kind": "face"}));
    let areas: Vec<f64> = found["matches"].as_array().unwrap().iter().filter(|f| f["body"] == "A").map(|f| f["area"].as_f64().unwrap()).collect();
    assert_eq!(areas.len(), 5, "{found}");
    let total: f64 = areas.iter().sum();
    assert!(rel(total, 502.0 + 34.5 * PI) < 1e-6, "{total}");
}

/// `open-block-round-by-hole-0.71.0.sc` was saved by SolidCraft 0.71.0 (`solidcraft-cli run
/// --save`) from the cube and the round of #38009 above: the release built the round and kept
/// three faces, 416.335 mm². Opened now, it is shown as saved, the rebuild says the sheet came out
/// differently and keeps it, and Undo shows the round failed and the sheet's four faces, together
/// 1200 + 76π as above.
#[test]
fn a_sheet_round_with_three_faces_off_saved_by_0_71_0_is_said_and_refused_when_rebuilt() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/open-block-round-by-hole-0.71.0.sc");
    let areas = |s: &mut Session| -> Vec<f64> {
        let found = run(s, "model.select", json!({"kind": "face"}));
        found["matches"].as_array().unwrap().iter().filter(|f| f["body"] == "A").map(|f| f["area"].as_f64().unwrap()).collect()
    };
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = areas(&mut opened);
    assert_eq!(saved.len(), 3, "shown as 0.71.0 saved it: {saved:?}");
    assert!(rel(saved.iter().sum(), 416.335) < 1e-5, "{saved:?}");
    assert!(opened.rechecking(), "the saved round must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert_eq!(areas(&mut opened), saved, "kept as 0.71.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    assert!(feature_error(&opened, "Fillet1").is_some(), "{:?}", opened.model.results);
    let rebuilt = areas(&mut opened);
    assert_eq!(rebuilt.len(), 4, "{rebuilt:?}");
    let total: f64 = rebuilt.iter().sum();
    assert!(rel(total, 1200.0 + 76.0 * PI) < 1e-6, "{total}");
}

/// #41078's trough: a floor 6 long (y from 2 to 8) of a wall at x = −4 from z = 1 down to a flat at
/// z = −2.5√3, 1.5 wide, and an arc of radius 5 about the y axis from there round the bottom to
/// 10°; and a sheet across it sloping 1 in 3, z = −1 at y = 2 to z = −3 at y = 8, from 0.2 short
/// of the wall to 0.6 short of the arc at its two ends.
fn sheet_across_a_trough(s: &mut Session) {
    run(s, "sketch.create", json!({"name": "S1", "plane": {"origin": [0, 8, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(s, "sketch.line", json!({"points": [[-4.0, 1], [-4.0, -4.330127019], [-2.5, -4.330127019]]}));
    run(s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [-2.5, -4.330127019], "sweep": 130, "id": "arc1"}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "S1", "curves": ["l1", "l2", "arc1"], "distance": 6.0, "body_name": "Floor"}));
    run(s, "sketch.create", json!({"name": "SS", "plane": {"origin": [0, 2, -1.0], "x_dir": [1, 0, 0], "y_dir": [0, 0.948683298, -0.316227766]}}));
    run(s, "sketch.line", json!({"points": [[-3.8, 0], [4.298979486, 0], [3.4, 6.32455532], [-3.8, 6.32455532]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.patch", json!({"sketch": "SS", "profiles": [0], "body_name": "Sheet"}));
}

/// The trough's faces under the sheet sewn to it at the wall, the sheet grown to the wall (L = √40,
/// the seam's length, along the sheet's slope): the flat 1.5 × 6; the arc up to the sheet's plane,
/// 5 ∫ (asin(z/5) + 2π − 4π/3) dy with z = −1 − (y − 2)/3, so 20π + 15 (asin(1/5) + √24 −
/// 3 asin(3/5) − 4); the sheet, from x = −4 to its edge from √24 − 0.6 to 3.4, L (√24 + 10.8)/2;
/// the wall below the seam, 6 (2.5√3 − 1 + 2.5√3 − 3)/2 = 15√3 − 12.
fn trough_faces() -> [f64; 4] {
    let l = 40.0_f64.sqrt();
    let arc = 20.0 * PI + 15.0 * (0.2_f64.det_asin() + 24.0_f64.sqrt() - 3.0 * 0.6_f64.det_asin() - 4.0);
    [9.0, arc, l * (24.0_f64.sqrt() + 10.8) / 2.0, 15.0 * 3.0_f64.sqrt() - 12.0]
}

/// The areas of `body`'s faces, smallest first.
fn face_areas(s: &mut Session, body: &str) -> Vec<f64> {
    let found = run(s, "model.select", json!({"kind": "face"}));
    let mut areas: Vec<f64> =
        found["matches"].as_array().unwrap().iter().filter(|f| f["body"] == body).map(|f| f["area"].as_f64().unwrap()).collect();
    areas.sort_by(f64::total_cmp);
    areas
}

/// #41078: the trough's sheet chamfered to the wall with `extend`, by 1.29, 1.32 and 1.4. The wall
/// leans back 1 in 3 along the seam, so the open end the kernel builds runs the wall's contact line
/// d√10/3 under the seam on to the wall's far edge, and past 1.262 it reaches the flat first: the
/// kernel refuses the chamfer as larger than its faces, and Surface Chamfer builds it with the
/// seam's ends set apart. Since #38021 the kernel built it instead without the wall, the flat and
/// the arc, and the chamfer was refused for a face whose origin the history did not say. Built,
/// the far end is the section square to the seam through its end, and the near end the kernel's
/// open end: a parabola from the sheet's contact line at y = 2, square to the seam there, to the
/// wall's, d/3 on along the seam, s = (d/3)(w/(d√2))² with s along the seam and w across the
/// chamfer. With L = √40: the sheet loses L d; the wall loses the strip between the seam and its
/// contact line, from its near edge (d/3 along the seam per d down) to the far section, L d − d²/6;
/// the chamfer, d√2 wide and L long, loses the part before the parabola, a third of d√2 by d/3:
/// d√2 (L − d/9). Past 1.402 the section at the far end leaves the wall too, and 1.42 is refused
/// naming the largest distance that fits.
#[test]
fn a_surface_chamfer_whose_open_end_runs_onto_the_floor_builds_with_the_seam_s_ends_apart() {
    let l = 40.0_f64.sqrt();
    let chamfer = |s: &mut Session, d: f64| {
        let a = json!({"body": "Sheet", "point": [-1.5, 5.0, -2.0]});
        let b = json!({"body": "Floor", "point": [-2.2, 5.0, -4.489988864]});
        s.execute("surface.chamfer", &json!({"a": a, "b": b, "extend": true, "distance": d}))
    };
    for d in [1.29, 1.32, 1.4] {
        let mut s = Session::default();
        sheet_across_a_trough(&mut s);
        chamfer(&mut s, d).unwrap_or_else(|e| panic!("{d}: {e}"));
        let [flat, arc, sheet, wall] = trough_faces();
        let mut want = [flat, arc, sheet - l * d, wall - l * d + d * d / 6.0, 2.0_f64.sqrt() * d * (l - d / 9.0)];
        want.sort_by(f64::total_cmp);
        let got = face_areas(&mut s, "Sheet");
        assert_eq!(got.len(), 5, "{d}: {got:?}");
        assert!(got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-6), "{d}: {got:?}, want {want:?}");
    }
    let mut s = Session::default();
    sheet_across_a_trough(&mut s);
    let refused = chamfer(&mut s, 1.42).unwrap_err().to_string();
    assert!(refused.contains("the largest distance that fits is"), "{refused}");
}

/// Beside #41078: the kernel's chamfer of that seam on the sheet sewn to the trough (Surface Trim
/// with `stitch` and `extend`), by 1.4. Since #38021 its open end, whose contact line on the wall
/// runs onto the flat, read as crashing into the flat, nothing trimmed the flat there, and the
/// trim took the wall, the flat and the arc: two faces were left. It is refused as larger than its
/// faces, as before, and the sheet keeps its four faces ([`trough_faces`]).
#[test]
fn a_chamfer_on_a_sewn_sheet_whose_open_end_runs_onto_the_floor_keeps_the_faces() {
    let mut s = Session::default();
    sheet_across_a_trough(&mut s);
    let sewn =
        json!({"body": "Sheet", "keep": [-1.5, 5.0, -2.0], "with": "Floor", "keep_with": [-2.2, 5.0, -4.489988864], "stitch": true, "extend": true});
    run(&mut s, "surface.trim", sewn);
    let refused = s.execute("solid.chamfer", &json!({"edges": [[-4, 5, -2]], "distance": 1.4, "body": "Sheet"})).unwrap_err().to_string();
    assert!(refused.contains("the largest distance that fits is"), "{refused}");
    let got = face_areas(&mut s, "Sheet");
    let mut want = trough_faces();
    want.sort_by(f64::total_cmp);
    assert_eq!(got.len(), 4, "{got:?}");
    assert!(got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-6), "{got:?}, want {want:?}");
}

/// `trough-sheet-chamfer-past-its-open-end-0.73.0.sc` was saved by SolidCraft 0.73.0
/// (`solidcraft-cli run --save`) from the sewn sheet and the chamfer of 1.4 above: the release
/// built the chamfer and kept two faces, the sheet less the chamfer's strip, L (√24 + 10.8)/2 −
/// 1.4 L, and the chamfer, 1.4√2 wide along the seam's length L = √40. Opened now, it is shown as
/// saved, the rebuild says the sheet came out differently and keeps it, and Undo shows the chamfer
/// refused and the sheet's four faces.
#[test]
fn a_sheet_chamfer_past_its_open_end_saved_by_0_73_0_is_said_and_refused_when_rebuilt() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/trough-sheet-chamfer-past-its-open-end-0.73.0.sc");
    let l = 40.0_f64.sqrt();
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = face_areas(&mut opened, "Sheet");
    let [_, _, sheet, _] = trough_faces();
    let mut want = [sheet - 1.4 * l, 1.4 * 2.0_f64.sqrt() * l];
    want.sort_by(f64::total_cmp);
    assert_eq!(saved.len(), 2, "shown as 0.73.0 saved it: {saved:?}");
    assert!(saved.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-6), "{saved:?}, want {want:?}");
    assert!(opened.rechecking(), "the saved chamfer must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Sheet came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert_eq!(face_areas(&mut opened, "Sheet"), saved, "kept as 0.73.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    assert!(feature_error(&opened, "Chamfer1").is_some(), "{:?}", opened.model.results);
    let rebuilt = face_areas(&mut opened, "Sheet");
    let mut want = trough_faces();
    want.sort_by(f64::total_cmp);
    assert_eq!(rebuilt.len(), 4, "{rebuilt:?}");
    assert!(rebuilt.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-6), "{rebuilt:?}, want {want:?}");
}

/// A rod revolved about `axis` (in the XZ plane), `size[0]` wide at its foot and `size[1]` high, its
/// wall widening by `wall` per mm and its sketch plane turned by `tilt` off square to the axis, the
/// rim at its top blended by 1 mm with `command`: its volume, or the refusal.
fn blended_rod(size: [f64; 2], wall: f64, axis: [f64; 2], tilt: f64, command: &str) -> Result<f64, String> {
    let ([foot, height], [a, c]) = (size, axis);
    let top = foot + height * wall;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 0], "x_dir": [a * tilt, -1, c * tilt], "y_dir": [a, 0, c]}}));
    run(&mut s, "sketch.line", json!({"points": [[foot, 0], [top, height], [0, height], [0, 0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": {"origin": [0, 0, 0], "dir": [a, 0, c]}, "name": "Rod"}));
    let mut params = json!({"edges": [[a * height, top, c * height]]});
    params[if command == "solid.fillet" { "radius" } else { "distance" }] = json!(1);
    s.execute(command, &params).map_err(|e| e.to_string())?;
    Ok(volume(&mut s))
}

/// The volume of that rod, square to its axis, in closed form: the cone's frustum less the rim's
/// section turned round the axis (2 pi times its first moment). With the wall leaning out by `lean`,
/// a chamfer takes the triangle of the rim and the two points 1 mm from it; a round the figure of the
/// rim, its two feet and its centre, less the ball's sector between the feet.
fn blended_rod_volume(size: [f64; 2], wall: f64, command: &str) -> f64 {
    let [foot, height] = size;
    let top = foot + height * wall;
    let lean = wall.det_atan();
    let (sin, cos) = (lean.det_sin(), lean.det_cos());
    let (section, sector) = if command == "solid.fillet" {
        let centre = [top - (1.0 + sin) / cos, -1.0];
        let turn = PI / 2.0 + lean;
        let half = turn / 2.0;
        // the sector's area, and how far out from the axis its centroid lies
        let out = centre[0] + (PI / 2.0 - half).det_cos() * 4.0 * half.det_sin() / (3.0 * turn);
        (vec![[top, 0.0], [centre[0], 0.0], centre, [centre[0] + cos, centre[1] - sin]], turn / 2.0 * out)
    } else {
        (vec![[top, 0.0], [top - 1.0, 0.0], [top - sin, -cos]], 0.0)
    };
    let moment: f64 = (0..section.len())
        .map(|i| (section[i], section[(i + 1) % section.len()]))
        .map(|([x0, y0], [x1, y1])| (x0 + x1) * (x0 * y1 - x1 * y0) / 6.0)
        .sum();
    PI * height / 3.0 * (foot * foot + foot * top + top * top) - 2.0 * PI * (moment.abs() - sector)
}

/// #39425: a revolved rod whose wall leans by about 1e-9, a sketch's rounding, is a cone with its
/// apex 2.5e10 mm away. The blend of its rim judged from there whether the end is square to the
/// wall, and rounding decided it: of nine such rods five were built. All are, upright, slanted and
/// 2 m long, to the closed form's volume; and so are real cones, of 1e-6 to 20 degrees.
#[test]
fn a_revolved_rods_rim_is_blended_whatever_its_wall_leans_by() {
    const UP: [f64; 2] = [0.0, 1.0];
    const SLANTED: [f64; 2] = [0.6, 0.8];
    let rod = [25.0, 90.0];
    let mut cases: Vec<([f64; 2], f64, [f64; 2], f64)> = Vec::new();
    for wall in [1.1e-9, 1.2e-9, 1.3e-9, 1.4e-9, 1.5e-9, 1.6e-9, -1.2e-9, -1.4e-9, 5e-9] {
        cases.push((rod, wall, UP, 0.0));
    }
    // the report's: the sketch plane off square to the slanted axis, so that wall and end lean
    for tilt in [0.0, -1e-9, -3e-9, 3e-9, -4e-9, -1e-8, 3e-8] {
        cases.push((rod, 0.0, SLANTED, tilt));
    }
    for wall in [1e-6, 1e-4, 1.0_f64.to_radians().det_tan(), -5.0_f64.to_radians().det_tan(), 20.0_f64.to_radians().det_tan()] {
        cases.push((rod, wall, UP, 0.0));
    }
    for wall in [1e-10, 2e-9, 1e-5] {
        for axis in [UP, SLANTED] {
            cases.push(([5.0, 2000.0], wall, axis, 0.0));
        }
    }
    let mut wrong = Vec::new();
    for (size, wall, axis, tilt) in cases {
        for command in ["solid.fillet", "solid.chamfer"] {
            let want = blended_rod_volume(size, wall, command);
            // the wall's part of the volume at a tilt, and the revolve's own reading of a cylinder
            // where the wall moves by less than 1e-9 of the rod's size
            let [foot, height] = size;
            let within = PI * foot * height * (1.1 * height * tilt.abs() + 2e-9 * (1.0 + height)) + 1e-6;
            match blended_rod(size, wall, axis, tilt, command) {
                Ok(v) if (v - want).abs() <= within => {}
                got => wrong.push(format!("{command}, {size:?}, wall {wall:e}, axis {axis:?}, tilt {tilt:e}: {got:?} for {want}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// #39425: `rod-hair-lean-conic-round-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI with
/// "Certify geometry" on: a rod 25 in radius and 90 high whose wall leans by 4.2e-9 and whose end lies
/// 3e-9 off square, its rim rounded 1. 0.72.0 built and saved the round as the conic of a slanted end;
/// this build makes the circle's. The saved conic is still one of its faces: the design opens, its
/// round is proved again, and the rebuild has the same volume.
#[test]
fn a_rods_round_saved_by_0_72_0_as_a_conic_opens_the_same() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rod-hair-lean-conic-round-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(s.doc.certify_geometry);
    let body = |s: &Session| s.model.state().bodies[0].body.clone();
    // the kernel's own form of the body: every face's definition read and proved
    assert!(body(&s).is_manifold_solid().unwrap());
    let want = blended_rod_volume([25.0, 90.0], 4.2e-9, "solid.fillet");
    // (the end off square takes less than 2e-4 mm³)
    let saved = volume(&mut s);
    assert!((saved - want).abs() < 1e-3, "{saved} for {want}");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("failed") && !said.contains("refused"), "{said}");
    // where the rebuild came out differently, Undo shows it
    if said.contains("came out differently") {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(feature_error(&s, "Fillet1"), None);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - want).abs() < 1e-3, "{rebuilt} for {want}");
    assert!(body(&s).is_manifold_solid().unwrap());
}

/// #41804: a chamfer on the edge between a cylinder and a leaning flat, the cylinder's seam on the edge.
/// 0.73.0 built each at its size; in 0.74.0 those with the seam near the foot were refused as made at every
/// point and came out by one offset for the whole edge, 2.5 mm about 400 mm³ too much off, with no
/// message. The first is the report's part, at its five sizes; the others have the seam 2, 7, 15, 50
/// and 90 mm up (`turn` moves it); 3 mm with it 50 up came out by one offset in 0.73.0 too.
/// The volumes are integrated apart from the kernel: at each height the
/// ball that touches the wall and the flat from inside, of radius `d tan(a / 2)`, `a` the angle between
/// them there, and the straight line between the two contacts. The turn changes none of them.
#[test]
fn a_chamfer_across_a_cylinders_seam_has_its_size_wherever_the_seam_is() {
    let left = |base: [f64; 3], axis: [f64; 3], pick: [f64; 3], size: f64| {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "radius": 10, "height": 100, "axis": [0, 0, 1], "operation": "new", "body_name": "P"}),
        );
        run(&mut s, "solid.cylinder", json!({"base": base, "radius": 480, "height": 480, "axis": axis, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.chamfer", json!({"body": "P", "edges": [pick], "distance": size}));
        volume(&mut s)
    };
    let base = [5.393567464126528, -2.2651861937818207, 0.0];
    let axis = [0.9219889494457842, -0.3872161890983629, 0.07915986744794444];
    let pick = [6.3964271026652675, 7.686723640166154, 37.0];
    for (size, want) in [(2.48, 19_091.119_146), (2.482, 19_090.698_153), (2.483, 19_090.487_553), (2.5, 19_086.896_773), (3.0, 18_972.706_951)] {
        let got = left(base, axis, pick, size);
        assert!((got - want).abs() < 0.01, "the report's part, chamfer {size}: {got} against {want}");
    }
    // the flat's edge at a height of 37, where y = 0.08 z - 6 on the wall
    let y: f64 = 0.08 * 37.0 - 6.0;
    let x = (100.0 - y * y).sqrt();
    for turn in [70.9, 68.1, 63.8, 46.7, 28.2] {
        let (sin, cos) = f64::to_radians(turn).det_sin_cos();
        let turned = |[x, y, z]: [f64; 3]| [x * cos - y * sin, x * sin + y * cos, z];
        for (size, want) in [(2.482, 19_294.210_490), (2.5, 19_290.404_982), (3.0, 19_176.043_287)] {
            let got = left(turned([0.0, -6.0, 0.0]), turned([0.0, -1.0, 0.08]), turned([x, y, 37.0]), size);
            assert!((got - want).abs() < 0.01, "turned {turn}, chamfer {size}: {got} against {want}");
        }
    }
    // two whose trace ran on past the edge's end onto the cylinder's axis and stopped there without
    // failing: the first came out by one offset, 3000 mm³ too much off, the second was refused
    for (radius, height, cutter, base, axis, pick, size, want) in [
        (
            20.0,
            33.183,
            565.915,
            [11.598763997, 7.108729446, 0.0],
            [0.852607489, 0.522551883, -0.139737],
            [19.780188132, -2.957052155, 12.27771],
            5.2337,
            39_059.602_482,
        ),
        (10.0, 32.724, 363.62, [0.0, -9.745637, 0.0], [0.0, -1.0, 0.044776], [3.910970185, -9.203494565, 12.10788], 2.9932, 9_992.785_474),
    ] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "radius": radius, "height": height, "axis": [0, 0, 1], "operation": "new", "body_name": "P"}),
        );
        run(&mut s, "solid.cylinder", json!({"base": base, "radius": cutter, "height": cutter, "axis": axis, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.chamfer", json!({"body": "P", "edges": [pick], "distance": size}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-7 * want, "radius {radius}, chamfer {size}: {got} against {want}");
    }
}

/// #41804: `chamfer-across-a-seam-0.74.0.sc` was saved by the 0.74.0 release CLI from the report's
/// part above with a chamfer of 2.5 mm, made far too wide there: 18691.876 mm³ left instead of
/// 19086.897. Opened, it is shown and kept as saved, the rebuild says it came out differently, and Undo
/// shows the chamfer at its size.
#[test]
fn a_chamfer_0_74_0_made_too_wide_across_a_seam_gets_its_size() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-across-a-seam-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 18_691.876_262;
    let shown = volume(&mut s);
    assert!((shown - saved).abs() < 1e-3, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!((kept - saved).abs() < 1e-3, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 19_086.896_773).abs() < 0.01, "rebuilt: {rebuilt}");
}

/// #41907: a chamfer between a cylinder and a flat that leans slightly. 0.73.0 left only the cut-off chip
/// at the first four sizes and 0.74.0 took far too much off, neither with a message; 3.513 mm was right in 0.73.0 and
/// refused in 0.74.0. Then the same turned, and 3.513 mm on the flat's other edge, where 0.73.0 left only the
/// chip (1.9 mm there still leaves it: #41907 stays open); three parts from which both took too much; and three with the cylinder's seam on
/// the edge, the first right in 0.74.0, the others wrong in both.
/// The volumes are integrated apart from the kernel, as for #41804's part above.
#[test]
fn chamfers_beside_a_leaning_flat_that_ran_past_its_end_have_their_size() {
    // the shaft |xy| <= radius, cut by the flat y = lean z - off, turned about its axis
    let left = |[radius, height, off, lean]: [f64; 4], turn: f64, side: f64, size: f64| {
        let (sin, cos) = turn.to_radians().det_sin_cos();
        let turned = |[x, y, z]: [f64; 3]| [x * cos - y * sin, x * sin + y * cos, z];
        let mut s = Session::default();
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "radius": radius, "height": height, "axis": [0, 0, 1], "operation": "new", "body_name": "P"}),
        );
        let (base, axis) = (turned([0.0, -off, 0.0]), turned([0.0, -1.0, lean]));
        run(&mut s, "solid.cylinder", json!({"base": base, "radius": 700, "height": 700, "axis": axis, "operation": "cut", "targets": ["P"]}));
        let z = 0.37 * height;
        let y = lean * z - off;
        let pick = turned([side * (radius * radius - y * y).sqrt(), y, z]);
        run(&mut s, "solid.chamfer", json!({"body": "P", "edges": [pick], "distance": size}));
        volume(&mut s)
    };
    let report = [18.49, 19.62, 18.212_898_334_414_33, 0.020_000_002_782];
    for (part, turn, side, size, want) in [
        (report, 0.0, 1.0, 1.0, 21_017.552_910),
        (report, 0.0, 1.0, 1.5, 21_013.894_309),
        (report, 0.0, 1.0, 1.8, 21_010.755_229),
        (report, 0.0, 1.0, 1.9, 21_009.535_470),
        (report, 0.0, 1.0, 3.513, 20_975.426_463),
        (report, 90.0, 1.0, 1.9, 21_009.535_470),
        ([5.0, 4.41, 4.5725, 0.02], 0.0, 1.0, 0.524, 340.124_169),
        (report, 0.0, -1.0, 3.513, 20_975.426_463),
        (report, 100.175_9, 1.0, 3.513, 20_975.426_463),
        ([45.0, 66.65, 28.9235, 0.003_04], 0.0, 1.0, 16.891, 364_420.221_765),
        ([20.0, 65.48, 15.3682, 0.315_58], 0.0, 1.0, 4.164, 53_020.369_977),
        ([10.0, 50.0, 6.710_631, 0.152_017], 75.187_2, 1.0, 0.808, 10_632.034_783),
        ([20.0, 100.0, 13.587_598, 0.213_886], 26.004_5, 1.0, 5.787, 72_312.015_304),
        ([10.0, 50.0, 6.401_634, 0.149_882], 30.023_5, 1.0, 3.291, 10_173.271_687),
    ] {
        let got = left(part, turn, side, size);
        assert!((got - want).abs() < 1e-7 * want, "{part:?} turned {turn}, side {side}, chamfer {size}: {got} against {want}");
    }
}

/// #41907: with a plane on both sides of the edge, one leaning, the chamfer takes off a prism between
/// the block's two ends: `d² sin(a) / 2` square to the edge, times the edge's length.
#[test]
fn a_chamfer_between_a_side_and_a_leaning_plane_takes_off_its_prism() {
    for (lean, size) in [(0.02_f64, 1.9_f64), (0.1, 3.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "P"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [20, 5, 10], "radius": 400, "height": 400, "axis": [0.0, -1.0, lean], "operation": "cut", "targets": ["P"]}),
        );
        let before = volume(&mut s);
        run(&mut s, "solid.chamfer", json!({"body": "P", "edges": [[40.0, 5.0 - 6.0 * lean, 4.0]], "distance": size}));
        let want = 0.5 * size * size * 20.0 * (1.0 + lean * lean).sqrt();
        let got = before - volume(&mut s);
        assert!((got - want).abs() < 1e-6, "lean {lean}, chamfer {size}: {got} against {want}");
    }
}

/// #41907: `chamfer-kept-only-its-chip-0.73.0.sc` was saved by the 0.73.0 release CLI from the report's part
/// with a chamfer of 1.9 mm: only the chip is in it. Opened, it is shown and kept as saved, the
/// rebuild says it came out differently, and Undo shows the chamfered body.
#[test]
fn a_chamfer_of_which_0_73_0_saved_only_the_chip_gets_its_body_back() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-kept-only-its-chip-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 10.587_357;
    let shown = volume(&mut s);
    assert!((shown - saved).abs() < 1e-4, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!((kept - saved).abs() < 1e-4, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 21_009.535_470).abs() < 1e-3, "rebuilt: {rebuilt}");
}
