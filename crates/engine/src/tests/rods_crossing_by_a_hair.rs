use super::*;
use solidcraft_derive::json;

/// #39510: two rods run 0.00002 and 0.000012 mm into each other, crossing at 0.7 and at 4 degrees.
/// What they share is far below a millionth of a cubic millimetre, so either one cut by the other
/// keeps its whole volume, pi r^2 h. 0.71.0 built both cuts; after #34616 the rim of the lens they
/// share bent too sharply for the body's check, and they were refused.
#[test]
fn a_rod_cut_by_one_that_crosses_it_by_a_hair_at_a_small_angle_is_built() {
    type Rod = ([f64; 3], [f64; 3], f64, f64);
    let pairs: [(Rod, Rod, &str, &str); 2] = [
        (
            ([0.0, 0.0, -8.636651663135511], [0.0, 0.0, 1.0], 1.0, 13.565482527018299),
            ([1.99998, -0.14190459564563196, -11.614471274168883], [0.0, 0.012217000835247169, 0.999925369660452], 1.0, 24.913876293997404),
            "B",
            "A",
        ),
        (
            ([206.2569720313772, -101.96810179995481, -173.38713053522122], [0.0, 0.0, 1.0], 12.0, 130.70001768706055),
            ([218.7569600313772, -103.04706058120345, -105.6722350963526], [0.0, 0.0697564737441253, 0.9975640502598242], 0.5, 67.18514865345306),
            "A",
            "B",
        ),
    ];
    for (a, b, target, tool) in pairs {
        let mut s = Session::default();
        for ((base, axis, radius, height), name) in [(a, "A"), (b, "B")] {
            let rod = json!({"base": base, "axis": axis, "radius": radius, "height": height, "operation": "new_body", "body_name": name});
            run(&mut s, "solid.cylinder", rod);
        }
        run(&mut s, "solid.combine", json!({"target": target, "tools": [tool], "operation": "cut"}));
        let measured = run(&mut s, "inspect.measure", json!({}));
        let (_, _, radius, height) = if target == "A" { a } else { b };
        let want = std::f64::consts::PI * radius * radius * height;
        let got = measured["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, want) < 1e-9, "{target}: {got} not {want}");
        assert!(measured["bodies"][0]["closed"].as_bool().unwrap(), "{measured:?}");
    }
}

/// `rod-cut-by-a-hair-0.71.0.sc`, saved by the 0.71.0 release CLI: the two rods at 0.7 degrees, `B`
/// cut by `A`, then a 0.1 chamfer round one end of `B`. It takes pi (0.1^2 r - 0.1^3 / 3) off the
/// whole rod. The design opens and rebuilds as it was saved.
#[test]
fn a_rod_cut_by_a_hair_in_0_71_0_rebuilds_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rod-cut-by-a-hair-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let want = std::f64::consts::PI * (24.913876293997404 - 0.01 + 0.001 / 3.0);
    let holds = |s: &mut Session, when: &str| {
        let got = run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, want) < 1e-9, "{when}: {got} not {want}");
    };
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    holds(&mut s, "after the recheck");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #39679: a cylinder of radius 2 that just touches two sides of a block 3 thick and tilted by
/// about 0.005 degrees. All of its section lies in the block, so what they share is 2^2 pi 3, but
/// for the tilt. 0.71.0 built it; after #34616 it was refused like the rods above.
#[test]
fn a_cylinder_that_just_touches_two_sides_of_a_tilted_block_is_intersected() {
    let mut s = Session::default();
    let plane = json!({"origin": [0, 0, 0], "x_dir": [0.9999999963020001, 0.0, 8.599999968197201e-05], "y_dir": [6.363999935507225e-09, 0.9999999972620001, -7.399999925008401e-05]});
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-9, -9], [3, -9], [3, 3], [-9, 3], [-9, -9]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 3, "operation": "new", "body_name": "BL"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0.999826, 1.000174, -1], "radius": 2, "height": 5, "axis": [0, 0, 1], "operation": "new", "body_name": "CY"}),
    );
    run(&mut s, "solid.combine", json!({"target": "CY", "tools": ["BL"], "operation": "intersect"}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let (got, want) = (measured["total"]["volume_mm3"].as_f64().unwrap(), 12.0 * std::f64::consts::PI);
    assert!(rel(got, want) < 1e-6, "{got} not {want}");
    assert!(measured["bodies"][0]["closed"].as_bool().unwrap(), "{measured:?}");
}
