use super::*;

/// The three edges at the corner (60, 40, 20) of a 60 x 40 x 20 box.
const CORNER_EDGES: [[f64; 3]; 3] = [[60.0, 20.0, 20.0], [30.0, 40.0, 20.0], [60.0, 40.0, 10.0]];

/// The box with its corner's three edges rounded by `fillet` (the `solid.fillet` parameters
/// beside the edges); the box's volume less the body's (what the rounds and the corner took off),
/// once it is checked to be one valid closed solid of the box's six faces, the three rounds and
/// the corner's patch (10 faces), within the box but for the patch rising past the planes it is
/// G2 to by at most `rise` (where it passes from a round's curvature to the plane's).
fn corner_rounded(fillet: Value, rise: f64) -> f64 {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "Part"}));
    let mut p = fillet;
    p["edges"] = json!(CORNER_EDGES);
    run(&mut s, "solid.fillet", p);
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    let body = &st.bodies[0].body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let m = solidcraft_kernel::measure(body).unwrap();
    assert_eq!(m.faces, 10);
    let (lo, hi) = (m.bbox.min, m.bbox.max);
    assert!(lo.x.abs().max(lo.y.abs()).max(lo.z.abs()) < 1e-6, "within the box: {lo:?}");
    let past = (hi.x - 60.0).max(hi.y - 40.0).max(hi.z - 20.0);
    eprintln!("past the box's corner planes by {past:.3e} (at most {rise:.1e})");
    assert!(past > -1e-6 && past <= rise, "within the box: {hi:?}");
    48000.0 - volume(&mut s)
}

/// The owner's report (2026-12-18): a box's three edges at one corner filleted with Continuity
/// Curvature was refused at every radius, the corner's G2 patch missing the rounds' curvature by
/// 1.6 times its tolerance (0.5% of 1/r). Each radius builds now. The corner is the same shape at
/// every radius, scaled (the rounds' sections, the setback 1.5 r and the patch's tolerances on
/// curvature scale with r; the box's other edges are farther than the setback, 12 at r8), so what is taken off is
/// the rounds' sections, area `a r²`, along the three edges' 120 mm, less what the corner leaves
/// within its setback cube, `c r³`: `taken / r² = 120 a − c r`, a line in r. Fitted through
/// r = 1 and 2 it gives r = 3, 5 and 8 within 1e-3 mm³/mm²: what does not scale with r is the
/// faces' tolerance (1e-6 of the box), which the patch keeps to its loop, and the grid its fit
/// stops at; the patch moved by that tolerance (7.4e-5) over its area (under 7 r²) moves what is
/// taken off by under 5.2e-4 r². The patch rises past the planes by about 2e-6 r where it passes
/// from a round's curvature to the plane's (`fill_matched`'s fairness); it is held to 1e-5 r.
#[test]
fn a_box_corner_of_three_curvature_fillets_builds_at_every_radius() {
    let taken: Vec<(f64, f64)> = [1.0, 2.0, 3.0, 5.0, 8.0]
        .into_iter()
        .map(|r| (r, corner_rounded(json!({"radius": r, "type": "curvature", "tangent_chain": true}), 1e-5 * r) / (r * r)))
        .collect();
    eprintln!("curvature corner: taken / r^2 {taken:?}");
    let [(r1, t1), (r2, t2)] = [taken[0], taken[1]];
    let slope = (t2 - t1) / (r2 - r1);
    for &(r, t) in &taken[2..] {
        let line = t1 + slope * (r - r1);
        assert!((t - line).abs() < 1e-3, "r {r}: {t} off the line's {line}");
    }
}

/// The G2 corner of three r2 rounds set back 6 (3 r): the patch's sides on the faces are twice
/// as long as the rounds' sections, so a side sampled as finely as the others, or by its
/// parameter, spent the stations where the grid did not need them. It builds within the box,
/// and takes off at least the rounds' prisms run whole to the corner (each round's (1 − π/4) r²
/// along its edge, 120 mm in all, less the three pairs' overlaps, each within a cube of side r),
/// which the setback corner lies within, and at most those prisms and the setback's cube of side
/// 6 whole. The patch rises past the planes by under 2e-4 r (1e-4 r measured; `fill_matched`'s
/// own bound).
#[test]
fn a_long_setback_g2_corner_builds() {
    let (r, back): (f64, f64) = (2.0, 6.0);
    let taken = corner_rounded(
        json!({"radius": r, "corner": "g2", "tangent_chain": true, "setbacks": [{"vertex": [60, 40, 20], "distance": back}]}),
        2e-4 * r,
    );
    let prisms = (1.0 - std::f64::consts::PI / 4.0) * r * r * 120.0;
    eprintln!("g2 corner r2 set back 6: taken {taken}, in [{}, {}]", prisms - 3.0 * r * r * r, prisms + back * back * back);
    assert!(taken > prisms - 3.0 * r * r * r && taken < prisms + back * back * back, "{taken}");
}

/// The design of `g2-corner-box-r5-0.67.1.sc`: a 60 x 40 x 20 box, the three edges at its corner
/// (60, 40, 20) rounded r5 with the curvature (G2) corner, set back 7.5 (the default 1.5 r).
fn box_corner_g2(s: &mut Session) {
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "Part"}));
    run(s, "solid.fillet", json!({"edges": [[60, 20, 20], [30, 40, 20], [60, 40, 10]], "radius": 5, "corner": "g2", "tangent_chain": true}));
}

/// SolidCraft 0.67.1 saved `g2-corner-box-r5-0.67.1.sc` from the design above, when the G2 corner
/// patch sampled each side of its hole at even parameters (the box's volume then was
/// 47371.45494769178 mm3). This build spaces the stations along each side's length (the blend
/// family's pending result version, `blend-g2-corner-patch-by-length.txt`), so the patch is
/// fitted to other stations and the saved corner is not this build's result: opened, it is shown
/// as saved, the rebuild says the box came out differently and keeps it, and Undo shows it
/// rebuilt, as the design built fresh here.
#[test]
fn a_g2_box_corner_saved_by_0_67_1_says_it_came_out_differently() {
    let saved_volume = 47371.45494769178;
    let mut fresh = Session::default();
    box_corner_g2(&mut fresh);
    let now = volume(&mut fresh);
    eprintln!("g2 corner: saved {saved_volume}, now {now}");
    assert!((now - saved_volume).abs() > 1e-4, "fitted to other stations, the patch differs: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/g2-corner-box-r5-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.1 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}
