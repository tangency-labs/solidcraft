use super::*;

/// #38669: `ring-lost-0.70.0.sc`, saved by the 0.70.0 release CLI: the top half of a ring of radii
/// 500 and 0.5, cut to half a turn, and a post of radius 0.1454 joined to it 1e-7 off its flat end.
/// 0.70.0 lost the ring in the join and saved the post alone, `pi p^2 h`. Opened here, the saved post is
/// shown, the rebuild says it came out differently and keeps it, and Undo shows the ring with its
/// post: `pi m^2 / 2 * pi M`, and up to the post's volume more.
#[test]
fn a_ring_0_70_0_lost_in_a_join_is_back_after_undo() {
    let (major, minor, p, high) = (500.0_f64, 0.5_f64, 0.1454329878432545_f64, 0.6593079823090595_f64);
    let post = PI * p * p * high;
    let ring = PI * minor * minor / 2.0 * PI * major;
    let volumes = |s: &mut Session| -> Vec<f64> {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ring-lost-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let shown = volumes(&mut opened);
    assert!(shown.len() == 1 && (shown[0] - post).abs() < 1e-3 * post, "shown as 0.70.0 saved it: {shown:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert_eq!(volumes(&mut opened), shown, "kept as saved: {said}");
    run(&mut opened, "edit.undo", json!({}));
    let now = volumes(&mut opened);
    assert!(now.len() == 1 && now[0] > ring && now[0] < ring + post, "{now:?}, not {ring} and part of {post}");
}

/// #38669: posts through the top half of a ring, on or a hair off the plane of its flat end, their
/// axis just inside its outer radius. Joined in one order the ring loses a piece at its end (0.70.0
/// gave the post alone for one of them), and the other order keeps it: the join is to try both,
/// also where the kernel itself finds the piece on the wrong side (#39477).
///
/// The ring is half a tube swept half a turn, `pi m^2 / 2 * pi M`. The post adds `pi p^2 h` less
/// what lies in the ring: over each point of its disc with `y >= 0`, the height
/// `sqrt(m^2 - (|(x, y)| - M)^2)`, less than the post's top. That is summed over the disc in polar
/// midpoints, with `r = p sin t` to take the root out of the rim.
#[test]
fn a_post_a_hair_off_the_flat_end_of_a_ring_joins_it() {
    let (hair, thin) = (2.112965325e-5, (0.3, 0.6593079823090595));
    for (major, minor, p, gap, inside, (below, high)) in [
        (500.0, 0.5, 0.166, 1e-7, hair, thin),
        (500.0, 0.5, 0.1454329878432545, 9.79534e-8, hair, thin),
        (500.0, 0.5, 0.1732, 1e-6, hair, thin),
        (300.0, 1.0, 0.1593, 1e-6, hair, thin),
        (50.0, 5.0, 3.5, 0.0, 0.01, (5.0, 9.5)),
    ] {
        let (x, y, far): (f64, f64, f64) = (major + minor - inside, p + gap, 2.0 * (major + minor));
        let mut s = Session::default();
        run(&mut s, "solid.torus", json!({"center": [0, 0, 0], "major": major, "minor": minor, "operation": "new", "body_name": "P"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-far, -far, -far], "length": 2.0 * far, "width": 2.0 * far, "height": far, "operation": "cut", "targets": ["P"]}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-far, -far, -2.0 * minor], "length": 2.0 * far, "width": far, "height": far, "operation": "cut", "targets": ["P"]}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [x, y, -below], "radius": p, "height": high, "axis": [0, 0, 1], "operation": "join", "targets": ["P"]}),
        );
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "post {p}: {m}");

        let (radial, round) = (400, 240);
        let mut shared = 0.0;
        for i in 0..radial {
            let (sin, cos) = (PI / 2.0 * (f64::from(i) + 0.5) / f64::from(radial)).det_sin_cos();
            let (r, step) = (p * sin, p * cos * PI / (2.0 * f64::from(radial)));
            for j in 0..round {
                let (s, c) = (2.0 * PI * (f64::from(j) + 0.5) / f64::from(round)).det_sin_cos();
                let (px, py) = (x + r * c, y + r * s);
                let off = (px * px + py * py).sqrt() - major;
                let square = minor * minor - off * off;
                if square > 0.0 && py >= 0.0 {
                    shared += square.sqrt().min(high - below) * r * step * 2.0 * PI / f64::from(round);
                }
            }
        }
        let added = PI * p * p * high - shared;
        let got = volume(&mut s) - PI * minor * minor / 2.0 * PI * major;
        assert!((got - added).abs() < 1e-3 * added, "post {p}: {got} added, not {added}");
    }
}
