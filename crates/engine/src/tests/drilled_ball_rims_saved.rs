use super::*;

/// #38773: `drilled-ball-rims-0.71.0.sc`, saved by SolidCraft 0.71.0, is an imported STEP file: a
/// ball of radius R = 10.5 with a hole of radius r = 3 right through it along y and a blind one of
/// radius 3 along x to a flat floor 6 from the centre. Its sphere is one face, bounded by the
/// holes' three rims alone. The two rims of the hole right through lie straight across the ball
/// from each other, and 0.71.0 took the face for what the rims enclose: the design holds a closed
/// solid of 460.38 mm³, the cores of the two holes.
///
/// The design is first shown as saved. Rebuilt, it's the drilled ball. With h = √(R² − r²), the hole
/// right through leaves the napkin ring 4πh³/3, and the blind hole takes its cap π(R − h)²(2R + h)/3
/// and the cylinder πr²(h − 6) from it: 4146.484 mm³.
#[test]
fn a_drilled_ball_0_71_0_read_as_its_holes_cores_is_rebuilt_as_the_ball() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/drilled-ball-rims-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let part = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "part" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let saved = part(&mut s);
    assert!(rel(saved, 460.3826591481513) < 1e-6, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("part came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = part(&mut s);
    let (big, r) = (10.5_f64, 3.0_f64);
    let (h, floor) = ((big * big - r * r).sqrt(), 6.0);
    let cap = big - h;
    let ball = 4.0 * PI * h * h * h / 3.0 - PI * cap * cap * (2.0 * big + h) / 3.0 - PI * r * r * (h - floor);
    assert!(rel(rebuilt, ball) < 1e-6, "{rebuilt} against {ball}");
}
