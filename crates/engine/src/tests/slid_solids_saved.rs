//! Solid Sweep's straight slides of solids with a hole, in designs saved by 0.70.0.

use super::*;
use cad_geom::det::DetMath;

fn open(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The volume of the body Swept, where the design shows one.
fn swept(s: &mut Session) -> Option<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Swept")?;
    body["volume_mm3"].as_f64()
}

/// A tube of radii R = 5.148 and 2.285 and height 6.555, slid L = 6.735 across, past the width of
/// its bore, and its top rim rounded `s` (0.4 as saved): the slab between two half discs, of area
/// πR² + 2RL, less the round. A round takes (1 − π/4) s² off along the two straight sides and, by
/// Pappus, 2π ((R − s) (1 − π/4) s² + s³/6) round the two ends. The round's edge is named by the
/// faces beside it, so it only stays where the slide's faces keep their numbers.
#[test]
fn a_round_on_a_slid_tube_saved_by_0_70_0_reopens_and_takes_another_radius() {
    let mut s = open("slid-tube-rounded-0.70.0.sc");
    let holds = |s: &mut Session, round: f64, when: &str| {
        let (r, l) = (5.148, 6.735);
        let section = (1.0 - PI / 4.0) * round * round;
        let want = 6.555 * (PI * r * r + 2.0 * r * l) - 2.0 * l * section - 2.0 * PI * ((r - round) * section + round.det_powi(3) / 6.0);
        let got = swept(s).unwrap();
        assert!(rel(got, want) < 1e-9, "{when}: {got} against {want}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    };
    holds(&mut s, 0.4, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty() && !s.is_dirty(), "{said}");
    holds(&mut s, 0.4, "rebuilt");
    run(&mut s, "parameters.change", json!({"name": "s", "expression": "0.5 mm"}));
    holds(&mut s, 0.5, "another radius");
}

/// A ring of radii 19 and 4.277 slid 0.825 in its own plane, which 0.70.0 refused ("solidcore
/// failed (status 1001)"): opened, the slide builds. A refused step is always built again, so
/// this needs no new result number.
///
/// At height z the ring is the disc of radius b = 19 + w less the one of radius a = 19 − w,
/// w = √(4.277² − z²). The slide sweeps πb² + 2bL, less what the hole at its two ends has in
/// common, 2a² acos(L/2a) − (L/2) √(4a² − L²).
#[test]
fn a_ring_slide_refused_by_0_70_0_builds_when_opened() {
    let mut s = open("slid-ring-refused-0.70.0.sc");
    let refused = s.model.results.iter().find_map(|r| r.error.clone());
    assert!(refused.as_deref().is_some_and(|e| e.contains("1001")), "0.70.0 refused it: {refused:?}");
    assert_eq!(swept(&mut s), None);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (l, steps) = (0.825, 20_000);
    let step = PI / f64::from(steps);
    // midpoints of the tube's angle, z = 4.277 sin t
    let want: f64 = (0..steps)
        .map(|i| {
            let t = (f64::from(i) + 0.5) * step - PI / 2.0;
            let w = 4.277 * t.det_cos();
            let (a, b) = (19.0 - w, 19.0 + w);
            let common = 2.0 * a * a * (l / (2.0 * a)).det_acos() - l / 2.0 * (4.0 * a * a - l * l).sqrt();
            (PI * b * b + 2.0 * b * l - common) * w * step
        })
        .sum();
    let got = swept(&mut s).unwrap();
    assert!(rel(got, want) < 1e-7, "{got} against {want}");
}
