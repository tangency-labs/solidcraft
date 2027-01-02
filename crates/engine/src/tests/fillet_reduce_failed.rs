//! Fillet fitting around a boss in the requested radius's band.

use super::*;
use solidcraft_derive::json;

/// A 40 x 30 x 20 block with a 40 x 10 x 10 step on it and a boss of radius 0.5 and height 2 beside
/// the step's foot, its far side 2.5 from the foot; 28000 plus the boss's `pi / 2`.
fn step_and_boss() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 20], "length": 40, "width": 10, "height": 10, "operation": "join", "targets": ["A"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [20, 12, 20], "axis": [0, 0, 1], "radius": 0.5, "height": 2, "operation": "join", "targets": ["A"]}),
    );
    s
}

/// A round of 3 along the step's foot keeps the boss. With either fit choice the requested
/// radius builds: `40 (1 - pi/4) 3^2` added, less its overlap with the pin. At distance
/// `d = 2 - 0.5 cos(a)` the round is `3 - sqrt(9 - (3-d)^2)` high; the disc's chord times
/// dd is `0.5 sin(a)^2 da`. The pin is 2 high, above the round over its entire footprint.
#[test]
fn a_round_keeps_a_boss_at_the_requested_radius_with_either_fit() {
    let steps = 20_000;
    let step = PI / f64::from(steps);
    let overlap: f64 = (0..steps)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let u = 1.0 + 0.5 * a.det_cos();
            0.5 * a.det_sin() * a.det_sin() * (3.0 - (9.0 - u * u).sqrt()) * step
        })
        .sum();
    let want = 28_000.0 + PI / 2.0 + 40.0 * (1.0 - PI / 4.0) * 9.0 - overlap;
    for fit in ["exact", "reduce"] {
        let mut s = step_and_boss();
        let plain = volume(&mut s);
        assert!((plain - 28_000.0 - PI / 2.0).abs() < 1e-6, "{plain}");
        run(&mut s, "solid.fillet", json!({"edges": [[5, 10, 20]], "radius": 3, "fit": fit}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-5, "{fit}: {got} against {want}");
    }
}

/// #43145, the part of #40184: an oval 12 high, a loft from it down to a circle of radius 10,
/// shelled 3 thick with the loft's sides and bottom open, and a stem of radius 11 from below up to
/// the inside of the top, which meets the inner walls in four upright edges.
fn stem_in_a_shell_over_a_loft() -> Session {
    let mut s = Session::default();
    build_stem_in_a_shell(&mut s);
    s
}

/// The part of [`stem_in_a_shell_over_a_loft`] in the empty design `s`, on the kernel it runs on.
pub(crate) fn build_stem_in_a_shell(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "C", "offset": "-12.0"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10.0}));
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "O", "offset": "0"}));
    run(
        s,
        "sketch.arc.center_point",
        json!({"center": [20.0, 0], "start": [22.857142857142858, -7.472398188926869], "end": [22.857142857142858, 7.472398188926869], "id": "r"}),
    );
    run(
        s,
        "sketch.arc.center_point",
        json!({"center": [0, -52.306787322488084], "start": [22.857142857142858, 7.472398188926869], "end": [-22.857142857142858, 7.472398188926869], "id": "t"}),
    );
    run(
        s,
        "sketch.arc.center_point",
        json!({"center": [-20.0, 0], "start": [-22.857142857142858, 7.472398188926869], "end": [-22.857142857142858, -7.472398188926869], "id": "l"}),
    );
    run(
        s,
        "sketch.arc.center_point",
        json!({"center": [0, 52.306787322488084], "start": [-22.857142857142858, -7.472398188926869], "end": [22.857142857142858, -7.472398188926869], "id": "b"}),
    );
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "O", "distance": 12.0, "operation": "new", "name": "E"}));
    run(s, "solid.loft", json!({"sections": [{"sketch": "C"}, {"sketch": "O"}], "operation": "join", "name": "L"}));
    run(
        s,
        "solid.shell",
        json!({"body": "Body1", "faces": [[1.0, 1.0, -12.0], [0, 10.846606338755958, -6.0], [0, -10.846606338755958, -6.0], [19.0, 0, -6.0], [-19.0, 0, -6.0]], "tangent_chain": true, "thickness": "3.0"}),
    );
    run(s, "sketch.create", json!({"plane": "XY", "name": "S", "offset": "-16.0"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 11.0}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "S", "distance": 26.5, "operation": "join", "name": "Stem"}));
}

/// One of those edges.
pub(crate) const STEM_EDGE: [f64; 3] = [7.2656364954634585, -8.258966419340224, 1.0];
/// The part's volume, and what a round of 0.502 on that edge adds: the region between the stem, the
/// wall and the ball filled from the loft's side face up to the inside of the top. Integrated apart
/// from the kernel for a radius of 0.505 it is 7.725164 (#40184), and so near it goes with the
/// radius squared, to within 0.01.
const STEM_PLAIN: f64 = 16435.385057;
const STEM_FILL: f64 = 7.6416;

/// The most this edge takes is 0.502 (until #40184 is repaired). A larger radius fails without being
/// refused as too large, and with the stem's seam turned out of the way it made a body that only the
/// check at the end of the feature refused, after "reduce" had taken it. With "reduce" each of them
/// is 0.502 again, as in 0.75.0, and without it the refusal is the one of 0.75.0.
#[test]
fn a_round_whose_second_try_fails_the_check_is_reduced() {
    assert!((STEM_FILL - 7.725164 * (0.502 * 0.502) / (0.505 * 0.505)).abs() < 0.01);
    let mut s = stem_in_a_shell_over_a_loft();
    let plain = volume(&mut s);
    assert!((plain - STEM_PLAIN).abs() < 1e-4, "{plain}");
    for radius in [0.505, 0.6, 1.0, 2.0] {
        run(&mut s, "solid.fillet", json!({"edges": [STEM_EDGE], "radius": radius, "fit": "reduce", "name": "Round"}));
        let added = volume(&mut s) - plain;
        // (the search from 0.505 and 0.6 goes in finer steps, and ends on 0.5022)
        assert!((added - STEM_FILL).abs() < 0.007, "radius {radius}: added {added}");
        let warning = s.model.results.iter().find(|r| r.name == "Round").and_then(|r| r.warning.clone()).unwrap_or_default();
        assert!(warning.contains("the radius is reduced to 0.502"), "radius {radius}: {warning}");
        run(&mut s, "edit.undo", json!({}));
    }
    run(&mut s, "solid.fillet", json!({"edges": [STEM_EDGE], "radius": 0.502}));
    let added = volume(&mut s) - plain;
    assert!((added - STEM_FILL).abs() < 1e-3, "0.502 as asked: added {added}");
    run(&mut s, "edit.undo", json!({}));
    let exact = s.execute("solid.fillet", &json!({"edges": [STEM_EDGE], "radius": 1})).unwrap_err().to_string();
    // (closed, so called faulty and not open: #40400)
    assert!(exact.contains("the result has a faulty face or edge"), "refused as in 0.75.0: {exact}");
}

/// `stem-round-reduced-0.75.0.sc`, saved by the 0.75.0 release: the part above with one edge rounded
/// 1 and "reduce", which gave 0.502. It opens as saved, and with 0.9 asked for instead it is reduced
/// again, where 0.76.0 refused it.
#[test]
fn a_reduced_round_saved_by_0_75_0_takes_another_radius() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stem-round-reduced-0.75.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let saved = volume(&mut s);
    assert!((saved - STEM_PLAIN - STEM_FILL).abs() < 1e-3, "as saved: {saved}");
    run(&mut s, "timeline.edit", json!({"feature": "Fillet1", "set": {"radius": "0.9"}}));
    let now = volume(&mut s);
    assert!((now - STEM_PLAIN - STEM_FILL).abs() < 0.007, "0.9 asked for: {now}");
}
