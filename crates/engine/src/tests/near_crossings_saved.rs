//! Designs saved by 0.70.0, 0.71.0 and 0.73.0 in which an edge crosses a face twice a few thousandths of a
//! millimetre apart: a box side in a chamfered bore, a ball's trim, a bar past a grooved block.

use super::*;

/// The area under a circle of radius `r` about the origin from its height at 0 to `y`, on one side.
fn half_disc(y: f64, r: f64) -> f64 {
    let u = (y / r).clamp(-1.0, 1.0);
    0.5 * (y * (r * r - y * y).max(0.0).sqrt() + r * r * u.det_asin())
}

/// The material of a tube (bore `bore`, height `height` down from z = 0, both rims chamfered by
/// `chamfer`) in a box `width` wide, across the bore's axis, that reaches from `near` to `far` off
/// it and from `z[0]` to `z[1]`, inside the tube's outside: the box's section less the bore's,
/// summed over the height by Gauss-Legendre's three points on 4000 slices of each span.
fn material([bore, height, chamfer]: [f64; 3], width: f64, [near, far]: [f64; 2], z: [f64; 2]) -> f64 {
    let section = |z: f64| {
        let depth = (-z).min(z + height);
        let r = bore + (chamfer - depth).max(0.0);
        width * (far - near) - 2.0 * (half_disc(far.min(r), r) - half_disc(near, r))
    };
    let (lo, hi) = (z[0].max(-height), z[1].min(0.0));
    let mut stops = vec![lo];
    stops.extend([-height + chamfer, -chamfer].into_iter().filter(|s| *s > lo && *s < hi));
    stops.push(hi);
    let mut sum = 0.0;
    for span in stops.windows(2) {
        let h = (span[1] - span[0]) / 4000.0;
        for k in 0..4000 {
            let mid = span[0] + (f64::from(k) + 0.5) * h;
            let off = h / 2.0 * 0.6_f64.sqrt();
            sum += h / 18.0 * (5.0 * section(mid - off) + 8.0 * section(mid) + 5.0 * section(mid + off));
        }
    }
    sum
}

fn open(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// Opens `file`, which must hold what `right` asks for as saved and once computed again, with nothing said.
#[track_caller]
fn opens_quietly(file: &str, right: impl Fn(&serde_json::Value)) {
    let mut s = open(file);
    right(&run(&mut s, "inspect.measure", json!({})));
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{file}: {said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
    right(&run(&mut s, "inspect.measure", json!({})));
}

/// #37299. A box of 12.6 x 2.7 x 37.5 mm whose side stops 0.0000012 mm inside a bore of 5.003 mm, in
/// a design saved by 0.70.0, which kept the two pieces beside the bore joined by the 0.007 mm wide
/// strip between the crossings.
#[test]
fn a_box_side_a_hair_inside_a_bore_saved_by_0_70_0_opens_quietly() {
    let corner = [2.3238208790412536, 2.3238208790412536 + 2.678968536391457];
    let bottom = -37.99944188526888;
    let expected = material([5.002790573655601, 40.0, 1.0005581147311202], 12.590971867271687, corner, [bottom, bottom + 37.49916282790332]);
    opens_quietly("bore-rim-box-side-0.70.0.sc", |m| {
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(m["body_count"] == 1 && rel(volume, expected) < 1e-7, "{volume}, expected {expected}: {m}");
    });
}

/// #39190. A flat sheet trimmed to a ball centred on it, whose edges lie 0.0000024 mm outside the
/// ball on one side and as much inside on the other: the ball's circle is left. The strip the edge
/// cuts off the circle is under 1e-7 mm² (`4/3 * d * sqrt(2 r d)` for a depth `d`).
#[test]
fn a_sheet_trimmed_by_a_ball_as_wide_as_it_opens_quietly() {
    let expected = PI * (1.0396051478331407_f64.det_powi(2) + 1.8006489358571534_f64.det_powi(2));
    for file in ["ball-trim-0.70.0.sc", "ball-trim-0.71.0.sc"] {
        opens_quietly(file, |m| {
            let sheet = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Sheet").unwrap();
            let area = sheet["area_mm2"].as_f64().unwrap();
            assert!(rel(area, expected) < 1e-7, "{file}: {area}, expected {expected}");
        });
    }
}

/// #39225. A 40 x 12 x 10 block with a round groove across its top, joined with an elliptic bar
/// that runs along it, 0.000005 mm past the top. The block less the groove, and of the bar what
/// lies in the groove and above the top, summed over the bar's height.
#[test]
fn a_bar_a_hair_past_a_grooved_block_opens_quietly() {
    let (up, across, groove, middle, length) = (0.6371_f64, 1.1648_f64, 1.3827_f64, 9.362905_f64, 33.5811_f64);
    let steps = 200_000;
    let bar: f64 = (0..steps)
        .map(|i| {
            let turn = PI * (f64::from(i) + 0.5) / f64::from(steps);
            let depth = 10.0 - (middle - up * turn.det_cos());
            let slice = 2.0 * across * up * turn.det_sin().det_powi(2) * PI / f64::from(steps);
            slice * if depth > 0.0 { 2.0 * (groove * groove - depth * depth).sqrt() } else { length }
        })
        .sum();
    let expected = 40.0 * 12.0 * 10.0 - PI * groove * groove / 2.0 * 12.0 + bar;
    for file in ["bar-past-a-grooved-block-0.70.0.sc", "bar-past-a-grooved-block-0.71.0.sc"] {
        opens_quietly(file, |m| {
            let volume = m["total"]["volume_mm3"].as_f64().unwrap();
            assert!(m["body_count"] == 1 && rel(volume, expected) < 1e-7, "{file}: {volume}, expected {expected}: {m}");
        });
    }
}

/// `box-side-at-a-chamfered-bore-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`),
/// is part 6404 of #38419: a tube, its bore chamfered at one rim, intersected with a box whose side lies
/// 0.0000014 mm inside the bore's wall. 0.73.0 gave back the whole tube, 4590.721 mm³. Opened, it is
/// shown as saved, said to come out differently and kept; Undo shows the part in the box, 857.302 mm³
/// as worked out in the issue from the sizes.
#[test]
fn a_box_side_at_a_chamfered_bore_that_0_73_0_missed_is_said_and_right_when_rebuilt() {
    let mut s = open("box-side-at-a-chamfered-bore-0.73.0.sc");
    let total = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let got = total(&mut s);
    assert!((got - 4590.7208).abs() < 1e-3, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("T came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    let got = total(&mut s);
    assert!((got - 4590.7208).abs() < 1e-3, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = total(&mut s);
    assert!((got - 857.3017).abs() < 1e-3, "rebuilt: {got}");
}
