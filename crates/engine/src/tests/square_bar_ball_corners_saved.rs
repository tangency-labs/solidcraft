use super::*;

/// #40411: `square-bar-ball-past-corners-0.72.1.sc`, saved by the 0.72.1 release CLI: a square bar,
/// its corners (±a, ±a) with a = 5.656854249 drawn on XY and extruded 5 up, intersected with a
/// ball of radius 8.000001 about the origin, which reaches a hair past the bar's bottom corners
/// (8 from the axis less 7e-10). 0.72.1 kept the whole bar, 4a² · 5 = 639.99999989 mm³. Opened,
/// the design is shown as saved, the rebuild says it came out differently, and Undo shows the
/// bar with its four top corners rounded off by the ball.
///
/// That body is the ball's slab 0 ≤ z ≤ 5, π (r² · 5 − 5³ / 3), less the disc's segment beyond
/// each of the four sides, seg(ρ) = ρ² acos(a / ρ) − a √(ρ² − a²) with ρ = √(r² − z²), integrated
/// over the slab (ρ stays above a there). What lies beyond two sides at once, beyond a corner
/// below z = 0.004, is under 1e-13 mm³ and left out. The integral is Simpson's rule on 2000
/// panels of a smooth integrand, as `a_ball_a_hair_past_a_square_bars_corners_rounds_them_off`
/// (solidcore-ops) takes it: 627.665106 mm³.
#[test]
fn a_square_bar_kept_whole_by_0_72_1_beside_a_ball_past_its_corners_has_them_rounded_off() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/square-bar-ball-past-corners-0.72.1.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (a, r, h): (f64, f64, f64) = (5.656_854_249, 8.000_001, 5.0);
    let whole = 4.0 * a * a * h;
    let seg = |z: f64| {
        let rho = (r * r - z * z).sqrt();
        rho * rho * solidcraft_math::det::acos(a / rho) - a * (rho * rho - a * a).sqrt()
    };
    let step = h / 2000.0;
    let mut sum = seg(0.0) + seg(h);
    for i in 1..2000_u32 {
        let weight = if i & 1 == 1 { 4.0 } else { 2.0 };
        sum += weight * seg(f64::from(i) * step);
    }
    let rounded = PI * (r * r * h - h * h * h / 3.0) - 4.0 * sum * step / 3.0;
    let near = |s: &mut Session, want: f64| {
        let got = volume(s);
        assert!(rel(got, want) < 1e-7, "{got} against {want}");
    };
    near(&mut s, whole);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    near(&mut s, whole);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    near(&mut s, rounded);
}
