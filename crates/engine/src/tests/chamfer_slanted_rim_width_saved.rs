use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-7));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #36151: `chamfer-slanted-rim-width-0.69.0.sc`, saved by SolidCraft 0.69.0, is a round bar of radius 8
/// leaning 25 degrees, cut level at z = 20, with a chamfer of 1 around the slanted rim. The angle
/// between the side and the top changes along the rim, but 0.69.0 used one offset for all of it, so
/// the chamfer was narrower than 1 on most of the rim.
///
/// Rebuilt, it is 1 wide on both faces everywhere. The volume is integrated from that alone, not read
/// from a build. Along the bar `z = L + x tan(25)` is the top, with `L = 20 / cos(25)`. At the angle `f`
/// around it the faces meet at `w`, where `cos(pi - w) = -sin(25) cos(f)`, so a chamfer of 1 touches
/// both at the feet of the point `r = tan(w / 2)` inside each. The straight lines between the feet
/// make the chamfer's face; the volume under it and under the rest of the top is 4412.79341.
///
/// The design opens as saved, the note says Bar came out differently, and Undo shows the new chamfer.
#[test]
fn a_chamfer_0_69_0_made_too_narrow_on_a_slanted_rim_gets_its_width() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-slanted-rim-width-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Bar", 4425.011391302964, 5)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Bar came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Bar", 4412.79341025, 5)]);
}

/// #37481: `chamfer-two-pin-rims-0.70.0.sc`, saved by SolidCraft 0.70.0, is a bar of radius
/// R = 12.224774050643182 and length 90 along X, two pins of radius r = 4.972966415941464
/// through its top (from the bar's axis to h = R + 12 above it, 40 apart), and both rims chamfered
/// 0.827 in one step. 0.70.0 used one offset for each whole rim, so both came out too small.
///
/// Before the chamfers the part is the bar and the pins outside it, pi R^2 90 + 2 (pi r^2 h - I),
/// where I, the part of a pin inside the bar, is the integral of sqrt(R^2 - y^2) over the pin's
/// disk, 929.70187: 44159.38534.
///
/// The chamfer's size held all round a rim: at the angle `t` about the pin, its section is the chord
/// between the feet, on the bar and on the pin, of the point `rho` outside both, where
/// `rho = 0.827 sqrt((1 + q) / (1 - q))` and `q` is the dot of the two walls' normals at the feet.
/// From the pin's axis that point is `((r + rho) cos t, (r + rho) sin t,
/// sqrt((R + rho)^2 - (r + rho)^2 sin^2 t))`, and its feet are straight towards each axis. The
/// volume between those chords, the bar and the pin, integrated round the rim, is 11.03872, so the
/// rebuilt part is 44159.38534 + 2 x 11.03872 = 44181.46278. As saved, the two rims add 14.5929
/// instead of 22.0774.
///
/// The design opens as saved, the note says P came out differently, and Undo shows the new chamfers.
#[test]
fn chamfers_0_70_0_made_too_small_on_two_pin_rims_get_their_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-two-pin-rims-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("P", 44173.97819792422, 9)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", 44181.46278, 9)]);
}
