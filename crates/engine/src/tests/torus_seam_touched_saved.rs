use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// The integral of `f` over `[a, b]` (Simpson).
fn integral(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let n = 2000;
    let step = (b - a) / f64::from(n);
    let weight = |i: i32| if i == 0 || i == n { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
    (0..=n).map(|i| weight(i) * f(a + step * f64::from(i))).sum::<f64>() * step / 3.0
}

/// The faces, edges and vertices of the design's one body, which passes the full check and has
/// the volume `want`.
fn sound_body(s: &Session, want: f64, when: &str) -> (usize, usize, usize) {
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1, "{when}: one body");
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty(), "{when}: {:?}", body.validity());
    let volume = solidcraft_kernel::measure(body).unwrap().volume;
    assert!((volume - want).abs() < 1e-7 * want, "{when}: {volume} vs {want}");
    (body.face_count(), body.edge_count(), body.vertex_count())
}

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name)
}

/// `torus-equators-touched-by-cylinder-refused-0.69.0.sc`, saved by a CLI built from the v0.69.0 tag
/// (`--allow-errors`): #30928's torus (major 7.5, minor 2.5) joined with its cylinder (radius 7.5,
/// height 25), first with the axes 4 apart and then, by the parameter `off`, 2.5 apart, where the
/// cylinder's wall touches the torus's outer and inner equators at one point each. 0.69.0 refused the
/// join there and saved the two apart, with that error. This build makes it (the boolean family's
/// pending result version, `boolean-torus-seam-equator-touched-by-cylinder.txt`). The design opens as
/// saved, then shows them joined, the note naming the step that builds now, and Undo shows them as
/// saved.
#[test]
fn a_cylinder_touching_both_equators_of_a_torus_refused_by_0_69_0_joins_on_open() {
    let (major, minor, apart) = (7.5_f64, 2.5_f64, 2.5_f64);
    // At the distance r = 7.5 + 2.5 sin t from its axis the torus is 5 cos t high, and the
    // cylinder holds the part of that circle where sin φ >= (r² - 50) / 5r.
    let shared = integral(-FRAC_PI_2, FRAC_PI_2, |t| {
        let (r, half) = (major + minor * t.det_sin(), minor * t.det_cos());
        let past = (r * r + apart * apart - major * major) / (2.0 * apart * r);
        2.0 * past.clamp(-1.0, 1.0).det_acos() * r * 2.0 * half * half
    });
    let (torus, cylinder) = (TAU * PI * major * minor * minor, PI * major * major * 25.0);

    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": fixture("torus-equators-touched-by-cylinder-refused-0.69.0.sc") }));
    let apart_as_saved = |s: &Session, when: &str| {
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 2, "{when}: two bodies");
        for (name, want) in [("A", torus), ("B", cylinder)] {
            let volume = solidcraft_kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
            assert!((volume - want).abs() < 1e-7 * want, "{when}: {name} {volume} vs {want}");
        }
    };
    let join = |s: &Session| {
        let join = s.model.results.iter().find(|r| r.name == "Combine1").expect("the join");
        (join.error.clone(), join.warning.clone())
    };
    apart_as_saved(&opened, "shown as saved");
    assert!(join(&opened).0.is_some_and(|e| e.contains("left open across the cut")), "0.69.0 refused it");
    let said = opened.settle_recheck(true).join(" ");
    assert_eq!(join(&opened), (None, None), "it builds now, said {said}");
    assert!(said.contains("B is no longer a body of its own"), "{said}");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "A");
    apart_as_saved(&opened, "kept as saved");
    run(&mut opened, "edit.redo", json!({}));
    assert_eq!(join(&opened), (None, None), "after Undo");
    sound_body(&opened, torus + cylinder - shared, "rebuilt");
}

/// `tube-round-tangent-box-join-0.69.0.sc`, saved by a CLI built from the v0.69.0 tag: #33591's
/// tube (bore 7.5, outside 15, z from -27.5 to 0, a round of 1 on the bore's bottom edge) joined
/// with a 10 x 2.5 x 10 box whose corner is at (-7.5, 5, -27), so that its side y = 7.5 touches
/// the bore along a line down to where the round starts. It could only be saved with `--validation
/// off`: with its check on, 0.69.0 refused the join for a cusp in one of its edges. Opened under
/// that same mode the body is shown as saved, and the rebuild is the same shape with one more
/// vertex splitting an edge, so nothing is said and there is nothing to undo.
#[test]
fn a_box_tangent_to_a_bore_where_its_round_starts_saved_by_0_69_0_rebuilds_as_the_same_shape() {
    // The area of the disc of radius `rho` over 0..x and y in 5..7.5, odd in x.
    let disc = |rho: f64, x: f64| {
        let under = |x: f64| 0.5 * (x * (rho * rho - x * x).sqrt() + rho * rho * (x / rho).det_asin());
        let flat = (rho * rho - 7.5 * 7.5).max(0.0).sqrt().min(x.abs());
        let far = (rho * rho - 25.0).sqrt().min(x.abs());
        (2.5 * flat + under(far) - under(flat) - 5.0 * (far - flat)).copysign(x)
    };
    // The box's section (x from -7.5 to 2.5) outside the bore, of radius 8.5 - cos t at
    // z = -26.5 - sin t on the round; the box ends half way down it, at t = 30°.
    let section = |rho: f64| 25.0 - disc(rho, 2.5) + disc(rho, -7.5);
    let shared = section(7.5) * 9.5 + integral(0.0, PI / 6.0, |t| section(8.5 - t.det_cos()) * t.det_cos());
    // The round takes a corner of 1 - π/4 off the tube, its centroid this far outside the bore.
    let corner = 1.0 - PI / 4.0;
    let out = (0.5 - PI / 4.0 + 1.0 / 3.0) / corner;
    let tube = PI * (15.0 * 15.0 - 7.5 * 7.5) * 27.5 - TAU * (7.5 + out) * corner;
    let want = tube + 250.0 - shared;

    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    opened.set_validation(solidcraft_kernel::Validation::Off);
    run(&mut opened, "doc.open", json!({ "path": fixture("tube-round-tangent-box-join-0.69.0.sc") }));
    assert_eq!(sound_body(&opened, want, "as saved"), (10, 23, 15));
    let said = opened.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(sound_body(&opened, want, "rebuilt"), (10, 24, 16));
    assert!(opened.execute("edit.undo", &json!({})).is_err(), "nothing was kept as saved");
}

/// Rings and upright cylinders whose walls touch the ring's outermost circle from inside to within
/// 2e-6, combined. #40512: 0.72.0 built the cut and the intersection, and they were refused while a
/// trace of the curves they meet in was kept off the point where they all but touch. #39228: the
/// join was refused as one that lost the middle of the ring's seam. Each cylinder is turned about
/// its own axis and then about the ring's, which moves the two seams.
///
/// The volumes are integrated without the kernel: at the distance `r` from the ring's axis the
/// cylinder holds the arc `2 r acos((r² + c² - R²) / 2 r c)`, and both hold it from `z0` or the ring's
/// lower side to `z1` or its upper side, whichever is nearer.
#[test]
fn cylinders_that_touch_an_edge_of_a_ring_from_inside_combine_with_it() {
    #[rustfmt::skip]
    let cases = [
        ("cut", [11.124, 4.29], [12.1399981188905, 3.274, -3.901, 8.395], [74.16, 0.0], 3794.656563),
        ("intersect", [11.124, 4.29], [12.1399981188905, 3.274, -3.901, 8.395], [74.16, 0.0], 246.496551),
        ("join", [9.076, 2.371], [3.7299990263736835, 10.435, -1.381, 2.996], [215.11, 180.0], 1612.236062),
    ];
    for (op, [major, minor], [off, radius, low, height], [own, round], want) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.torus", json!({"center": [0, 0, 0], "major": major, "minor": minor, "operation": "new", "body_name": "A"}));
        let base = [off, 0.0, low];
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": base, "axis": [0, 0, 1], "radius": radius, "height": height, "operation": "new", "body_name": "B"}),
        );
        run(&mut s, "solid.move", json!({"bodies": ["B"], "axis": [0, 0, 1], "angle": own, "origin": base}));
        run(&mut s, "solid.move", json!({"bodies": ["B"], "axis": [0, 0, 1], "angle": round, "origin": [0, 0, 0]}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": op}));
        sound_body(&s, want, &format!("{op} of a ring {major} / {minor}"));
    }
}
