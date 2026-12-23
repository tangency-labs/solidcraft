//! Two rods whose axes cross, a hair into each other, joined at 20 degrees and cut at 0.7.
//!
//! One rod has radius `R` = 5 and length 200, the other radius `r` = 2 and length 300, together
//! `pi 25 200 + pi 4 300`, 19477.874, less what the two share. Take `x` along the axes' common
//! perpendicular, where the walls run `δ` into each other, so the shared part is `δ` thick. A cut
//! across it at `x` meets each rod in a strip, of half widths `a` and `b` with `a^2 <= 2 R t` and
//! `b^2 <= 2 r (δ - t)`, `t` the depth inside the first wall. The strips cross at the axes' angle
//! `φ` in a parallelogram of area `4 a b / sin φ`, at most `4 δ sqrt(R r) / sin φ`, so the shared
//! volume is at most `4 δ^2 sqrt(R r) / sin φ`. That is under 2e-8 mm^3 for both `δ` here, far
//! below the volumes' tolerance.

use super::*;

/// The rod of radius 5 and length 200, up the z axis.
fn long_rod() -> Value {
    json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 5, "height": 200})
}

/// The rod of radius 2 and length 300, its axis 20 degrees from z, its middle `apart` along x from
/// the other rod's middle.
fn crossing_rod(apart: Value) -> Value {
    json!({"base": [apart, "-150 mm * sin(20 deg)", "100 mm - 150 mm * cos(20 deg)"], "axis": [0, "sin(20 deg)", "cos(20 deg)"], "radius": 2, "height": 300})
}

/// One closed solid of 6 faces (each rod's wall and two ends), of the two rods' volumes.
#[track_caller]
fn joined(s: &mut Session, when: &str) {
    let want = PI * (25.0 * 200.0 + 4.0 * 300.0);
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let body = &m["bodies"][0];
    assert!(body["closed"] == true && body["faces"] == 6 && body["kernel"]["shells"] == 1, "{when}: {body}");
    let got = body["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, want) < 1e-9, "{when}: {got} against {want}");
}

/// Joins that SolidCraft 0.70.0 refused, in both orders, by how far the walls run into each
/// other.
#[test]
fn two_rods_crossing_a_hair_into_each_other_join() {
    for gap in [1.5e-5, 2e-5] {
        let other = crossing_rod(json!(format!("{:.6} mm", 7.0 - gap)));
        for (order, first, mut second) in [("long rod first", long_rod(), other.clone()), ("long rod second", other.clone(), long_rod())] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", first);
            second["operation"] = json!("join");
            run(&mut s, "solid.cylinder", second);
            joined(&mut s, &format!("{order}, gap {gap}"));
        }
    }
}

/// A cut 0.70.0 builds: a rod of radius 1 and length `h` less one of radius 1 that crosses it at 0.7
/// degrees, 0.00002 mm into it. By the bound above they share at most `4 (2e-5)^2 / sin 0.7`,
/// 1.4e-7 mm^3, so the volume stays `pi h`, 78.26925.
#[test]
fn a_rod_cut_by_one_crossing_it_at_under_a_degree_still_builds() {
    let h = 24.913876293997404;
    let mut s = Session::default();
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, -8.636651663135511], "axis": [0, 0, 1], "radius": 1, "height": 13.565482527018299, "body_name": "A"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [1.99998, -0.14190459564563196, -11.614471274168883], "axis": [0, 0.012217000835247169, 0.999925369660452],
            "radius": 1, "height": h, "operation": "new_body", "body_name": "B"}),
    );
    run(&mut s, "solid.combine", json!({"target": "B", "tools": ["A"], "operation": "cut"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(m["bodies"][0]["closed"] == true && (got - PI * h).abs() < 1e-6, "{got} against {}: {m}", PI * h);
}

/// A cut 0.70.0 builds: two rods of radius 1 crossing at 70 degrees, 0.00001 mm into each other,
/// which is the contact tolerance itself, where the walls only touch. They share less than
/// 1e-9 mm^3, so the volume stays
/// `pi h`, 53.405412.
#[test]
fn a_rod_cut_by_one_that_overlaps_it_by_the_tolerance_itself_still_builds() {
    let h = 16.999470564006145;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -6.996434201057986], "axis": [0, 0, 1], "radius": 1, "height": h, "body_name": "A"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [1.99999, -19.094467191738712, -6.872504295810891], "axis": [0, 0.9409110271852569, 0.33865386299462874],
            "radius": 1, "height": 33.530344106161685, "operation": "new_body", "body_name": "B"}),
    );
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(m["bodies"][0]["closed"] == true && (got - PI * h).abs() < 1e-6, "{got} against {}: {m}", PI * h);
}

/// A cut 0.70.0 builds, which reading the crossing walls by a point inside refuses: rods of radius 2 and 5
/// crossing at 8 degrees, 0.0000105 mm into each other. With `R` = 5, `r` = 2, that depth `δ` and
/// `sin φ` 0.139, the bound above gives a shared part of about 1e-8 mm^3, so the cut leaves the
/// whole of rod B, `pi 25 h`, 4135.9685, one solid of 3 faces.
#[test]
fn a_rod_cut_by_one_crossing_it_at_8_degrees_still_leaves_all_of_it() {
    let h = 52.66078684890266;
    let mut s = Session::default();
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [63.89431519379662, 185.15219847411151, 236.39177460572745],
            "axis": [0.0843763714291013, -0.9945320471083959, -0.061535641857720695], "radius": 2, "height": 91.40734300546141,
            "operation": "new_body", "body_name": "A"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [70.9539838679288, 189.22506242341407, 241.38800153300636],
            "axis": [-0.04659519313021501, -0.9988204283079601, -0.013661624056501745], "radius": 5, "height": h,
            "operation": "new_body", "body_name": "B"}),
    );
    run(&mut s, "solid.combine", json!({"target": "B", "tools": ["A"], "operation": "cut"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let want = PI * 25.0 * h;
    assert!(m["bodies"][0]["closed"] == true && m["bodies"][0]["faces"] == 3 && rel(got, want) < 1e-8, "{got} against {want}: {m}");
}

/// SolidCraft 0.69.0 saved `crossed-rods-join-refused-0.69.0.sc`: the rods of radius 5 and 2
/// crossing at 20 degrees, their distance apart the parameter `d`, joined at 30 mm and then changed
/// to 6.99998 mm. 0.69.0 refused the join and saved the first rod alone, `pi 25 200`. Opened, the
/// design is shown as saved, the rebuild says the body came out differently, and Undo shows the
/// two joined.
#[test]
fn a_join_of_crossed_rods_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/crossed-rods-join-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = PI * 25.0 * 200.0;
    let shown = volume(&mut s);
    assert!(rel(shown, saved) < 1e-9, "shown as saved: {shown}");
    assert!(s.model.results.iter().any(|r| r.name == "Cylinder2" && r.error.is_some()), "0.69.0 refused it: {:?}", s.model.results);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!(rel(kept, saved) < 1e-9, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    joined(&mut s, "rebuilt");
}
