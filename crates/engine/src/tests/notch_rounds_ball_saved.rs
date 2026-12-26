use super::*;

/// The volume of A, the only body, and its number of faces in the kernel.
#[track_caller]
fn part(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["body_count"] == 1 && b["name"] == "A" && b["closed"] == true, "{m}");
    (b["volume_mm3"].as_f64().unwrap(), b["kernel"]["faces"].as_u64().unwrap())
}

/// #28112: `notch-rounds-ball-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 30 x 16 x 10 block with a notch 5 wide
/// and 8 deep in its y = 16 side, both walls arcs that bulge 0.1 into the notch, the mirror of each other. The
/// walls' top edges are rounded 1 mm, then the top edge at x = 30 is chamfered 1 mm. 0.69.0 closed the two rounds
/// at the notch's apex with a small ball face and left 0.2543 mm3 too much. Now they meet in one crease.
///
/// The design opens as saved and the note says A came out differently. After Undo the ball face is gone, the
/// volume is the exact one and the later chamfer still has its edge.
///
/// By hand: from the notch's middle plane, a wall is a circle of radius `r0` about `(cx, cy)`, the material inside
/// it. Where the round is `d` in from the wall, it is the circle of radius `r0 - d`, from the middle plane to
/// y = 16; `area(d)` is what lies between the two. `d = 1 - sin(p)` at the depth `1 - cos(p)` below the top.
#[test]
fn rounds_0_69_0_closed_with_a_ball_in_a_curved_notch_meet_in_a_crease_with_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/notch-rounds-ball-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));

    let (half, deep, bulge) = (2.5_f64, 8.0_f64, 0.1_f64);
    let chord = solidcraft_math::det::hypot(half, deep);
    let r0 = (chord * chord / 4.0 + bulge * bulge) / (2.0 * bulge);
    let (cx, cy) = (half / 2.0 + deep / chord * (r0 - bulge), 12.0 - half / chord * (r0 - bulge));
    let area = |d: f64| {
        let r = r0 - d;
        // the integral of sqrt(r^2 - u^2)
        let under = |u: f64| (u * (r * r - u * u).sqrt() + r * r * solidcraft_math::det::asin(u / r)) / 2.0;
        let (from, to) = ((r * r - cx * cx).sqrt(), 16.0 - cy);
        cx * (to - from) - (under(to) - under(from))
    };
    // Simpson's rule over the quarter turn
    let steps = 200;
    let step = PI / 2.0 / f64::from(steps);
    let rounded: f64 = (0..=steps)
        .map(|i| {
            let weight = if i == 0 || i == steps {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            let sin = solidcraft_math::det::sin(f64::from(i) * step);
            weight * step / 3.0 * (area(1.0 - sin) - area(0.0)) * sin
        })
        .sum();
    let want = 30.0 * 16.0 * 10.0 - 2.0 * area(0.0) * 10.0 - 2.0 * rounded - 16.0 / 2.0;

    let saved = part(&mut s);
    assert!((saved.0 - want - 0.2543).abs() < 1e-4 && saved.1 == 13, "shown as saved: {saved:?} against {want}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let kept = part(&mut s);
    assert!(rel(kept.0, saved.0) < 1e-12 && kept.1 == saved.1, "kept as saved: {kept:?} against {saved:?}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = part(&mut s);
    assert!(rel(rebuilt.0, want) < 1e-9 && rebuilt.1 == 12, "rebuilt: {rebuilt:?} against {want}");
}
