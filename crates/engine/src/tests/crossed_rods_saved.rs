//! Two rods whose axes cross at an angle, a hair into each other, joined.
//!
//! One rod has radius 5 and length 200, the other radius `r` and length 300: `pi 25 200 +
//! pi r^2 300`, 39269.908 for `r` = 5 and 19477.874 for `r` = 2, less what the two share. Take
//! `x` along the axes' common perpendicular, where the walls run `δ` into each other, so the
//! shared part is `δ` thick. A cut across it at `x` meets each rod in a strip, of half widths
//! `a` and `b` with `a^2 <= 2 * 5 * t` and `b^2 <= 2 r (δ - t)`, `t` the depth inside the first
//! wall. The strips cross at the axes' angle `φ` in a parallelogram of area `4 a b / sin φ`, at
//! most `4 δ sqrt(5 r) / sin φ`, so the shared volume is at most `4 δ^2 sqrt(5 r) / sin φ`. That
//! is under 2e-7 mm^3 for every `δ` and `φ` here, far below the volumes' tolerance.

use super::*;

/// The rod of radius 5 and length 200, up the z axis.
fn long_rod() -> Value {
    json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 5, "height": 200})
}

/// The rod of length 300, its axis `angle` degrees from z, its middle `apart` along x from the
/// other rod's middle.
fn crossing_rod(radius: f64, angle: f64, apart: Value) -> Value {
    let (sn, cs) = (format!("sin({angle} deg)"), format!("cos({angle} deg)"));
    json!({"base": [apart, format!("-150 mm * {sn}"), format!("100 mm - 150 mm * {cs}")], "axis": [0, sn, cs], "radius": radius, "height": 300})
}

/// One closed solid of 6 faces (each rod's wall and two ends), of the two rods' volumes.
#[track_caller]
fn joined(s: &mut Session, radius: f64, when: &str) {
    let want = PI * (25.0 * 200.0 + radius * radius * 300.0);
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let body = &m["bodies"][0];
    assert!(body["closed"] == true && body["faces"] == 6 && body["kernel"]["shells"] == 1, "{when}: {body}");
    let got = body["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, want) < 1e-9, "{when}: {got} against {want}");
}

/// Joins that SolidCraft 0.70.0 refused, in both orders: the other rod's radius, the angle of the
/// axes in degrees, and how far the walls run into each other.
#[test]
fn two_rods_crossing_a_hair_into_each_other_join() {
    let cases =
        [(5.0, 3.0, 1.1e-5), (5.0, 3.0, 2e-5), (2.0, 3.0, 1.1e-5), (2.0, 3.0, 1.5e-5), (2.0, 3.0, 2e-5), (2.0, 20.0, 1.5e-5), (2.0, 20.0, 2e-5)];
    for (radius, angle, gap) in cases {
        let apart = 5.0 + radius - gap;
        let other = crossing_rod(radius, angle, json!(format!("{apart:.6} mm")));
        for (order, first, mut second) in [("long rod first", long_rod(), other.clone()), ("long rod second", other.clone(), long_rod())] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", first);
            second["operation"] = json!("join");
            run(&mut s, "solid.cylinder", second);
            joined(&mut s, radius, &format!("{order}, radius {radius}, {angle} deg, gap {gap}"));
        }
    }
}

/// SolidCraft 0.69.0 saved `crossed-rods-join-refused-0.69.0.sc`: two rods of radius 5 crossing
/// at 3 degrees, their distance apart the parameter `d`, joined at 30 mm and then changed to
/// 9.99998 mm. 0.69.0 refused the join and saved the first rod alone, `pi 25 200`. Opened, the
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
    joined(&mut s, 5.0, "rebuilt");
}
