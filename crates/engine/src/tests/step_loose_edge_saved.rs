use super::*;

/// The faces, edges and vertices of the body named `name`, its area and volume (0 for a sheet),
/// and its edges' tolerances.
fn body_of(s: &mut Session, name: &str) -> ([usize; 3], [f64; 2], Vec<f64>) {
    let m = run(s, "inspect.measure", json!({}));
    let one = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no body {name}: {m}"));
    let size = [one["area_mm2"].as_f64().unwrap(), one["volume_mm3"].as_f64().unwrap_or(0.0)];
    let state = s.model.state();
    let body = &state.body(name).unwrap().body;
    let tolerances = (0..body.edge_count()).map(|e| body.edge_tolerance(e).unwrap()).collect();
    ([body.face_count(), body.edge_count(), body.vertex_count()], size, tolerances)
}

/// #36256: `step-loose-edge-patch-0.69.0.sc`, saved by the SolidCraft 0.69.0 release CLI, holds
/// an imported sheet (patch) and a plate 0.2 thick made of it (Thick). The STEP file is one small
/// spline face of NIST's public test part FTC 7 (`nist_ftc_07_asme1_rd.stp`). One of its arcs lies
/// further from its trim than half of the 1e-3 mm the reader allows a trim, so the reader gives
/// that edge twice the gap the kernel proves. 0.69.0 proved it by bisection, and this build proves
/// it on the control points (the exchange family's pending result version,
/// `exchange-edge-gap-composed-past-cutoff.txt`). Both stop within a hundredth of that allowance,
/// 1e-5 mm over the gap, so the two tolerances are at most 2e-5 mm apart.
///
/// Opened, the design is shown as saved and then rebuilt from its STEP file. A tolerance is no
/// difference in shape, so nothing is said. Recomputed with Certify geometry as the design has it
/// (off; the rebuild on open runs on a thread of its own, which certifies in tests), the bodies
/// have the saved ones' faces, edges, vertices, area and volume. The loose arc's tolerance moves
/// in both bodies, and with it that of the plate's edge 11, whose tolerance holds the arc's.
///
/// Test change (round 49): main has nothing said and the same area. The file's arc runs outside the
/// surface's own edge, by up to 0.0059 mm. solidcore's face stops at the surface; scx's goes on to
/// the edge the file gives, so the patch is larger by the strip between the two ([`strip`]), 0.0101
/// mm², and the plate by that strip times its thickness. That is a difference in shape: the open says
/// so and keeps the saved bodies, and Undo shows the rebuilt ones. Everything else stays as strict.
#[test]
fn an_import_with_a_loose_edge_saved_by_0_69_0_reopens_the_same() {
    solidcraft_kernel::rigor::following_designs(reopens_the_same);
}

/// The area between the edge of the file's surface and the arc the file bounds the face with there, and
/// the length of that edge. Both lie in one plane through the arc's centre. The edge is the first row of
/// the file's cubic surface, five points with one knot inside; the arc is of an ellipse with its axes
/// along `ALONG` and z. The gap at a point of the edge is how far short of the ellipse it falls.
fn strip() -> (f64, f64) {
    const EDGE: [[f64; 3]; 5] = [
        [141.08964221609227, -102.6425974674104, -71.34763062898834],
        [141.08964221609227, -102.6425974674104, -70.6712606906355],
        [141.08013142336495, -103.1874704178381, -69.09094317530923],
        [141.05310674332034, -104.73571330067597, -68.31583389823979],
        [141.03736769923222, -105.63740253258956, -68.30009485415167],
    ];
    const KNOTS: [f64; 9] = [0.0, 0.0, 0.0, 0.0, 0.665718443260792, 1.553343034275051, 1.553343034275051, 1.553343034275051, 1.553343034275051];
    const CENTRE: [f64; 3] = [141.03643917819107, -105.6905974674104, -71.34763062898834];
    const ALONG: [f64; 2] = [0.017452406437284004, 0.9998476951563913];
    const AXES: [f64; 2] = [3.0484642958778325, 3.048];
    // de Boor
    let at = |t: f64| {
        let span = if t < KNOTS[4] { 3 } else { 4 };
        let mut d: Vec<[f64; 3]> = EDGE[span - 3..=span].to_vec();
        for r in 1..=3 {
            for j in (r..=3).rev() {
                let i = j + span - 3;
                let a = (t - KNOTS[i]) / (KNOTS[i + 4 - r] - KNOTS[i]);
                d[j] = std::array::from_fn(|k| (1.0 - a) * d[j - 1][k] + a * d[j][k]);
            }
        }
        let [x, y, z]: [f64; 3] = std::array::from_fn(|k| d[3][k] - CENTRE[k]);
        let along = x * ALONG[0] + y * ALONG[1];
        (along, z, (1.0 - (along / AXES[0]).det_hypot(z / AXES[1])) * AXES[1])
    };
    let steps = 400;
    let points: Vec<_> = (0..=steps).map(|i| at(KNOTS[8] * f64::from(i) / f64::from(steps))).collect();
    points.windows(2).fold((0.0, 0.0), |(area, length), w| {
        let (a, b) = (w[0], w[1]);
        let step = (b.0 - a.0).det_hypot(b.1 - a.1);
        (area + step * (a.2 + b.2) / 2.0, length + step)
    })
}

fn reopens_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-loose-edge-patch-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = ["patch", "Plate"].map(|name| body_of(&mut opened, name));
    assert_eq!((saved[0].0, saved[1].0), ([1, 4, 4], [6, 12, 8]));
    let said = opened.settle_recheck(true);
    let larger = |line: &String| ["patch", "Plate"].iter().any(|name| line.starts_with(&format!("{name} came out differently")));
    assert!(said.len() <= 2 && said.iter().all(larger), "the two bodies are larger by the strip, nothing else is said: {said:?}");
    run(&mut opened, "edit.undo", json!({}));
    // (else the recompute takes the read the rebuild made)
    solidcraft_kernel::forget_recent_step_imports();
    run(&mut opened, "timeline.compute_all", json!({}));
    let rebuilt = ["patch", "Plate"].map(|name| body_of(&mut opened, name));
    let (strip, arc) = strip();
    // (a proof of the edge may stop 1e-5 mm off, along the arc)
    let slack = 1e-5 * arc;
    let moving: [&[usize]; 2] = [&[2], &[1, 11]];
    for (((counts, size, tolerances), (counts_now, size_now, tolerances_now)), moving) in saved.iter().zip(&rebuilt).zip(moving) {
        assert_eq!(counts, counts_now);
        let grown = [size_now[0] - size[0], size_now[1] - size[1]];
        if counts[0] == 1 {
            assert!((grown[0] - strip).abs() <= slack && grown[1] == 0.0, "{size:?} rebuilt {size_now:?}, strip {strip}");
        } else {
            // 0.2 thick on a surface that bends on no less than the arc's 3.048 mm: the strip offset by the
            // thickness is larger or smaller by no more than their ratio. Both faces have it, and the two
            // sides beside the arc are longer by its 0.0059 mm.
            let bent = 0.2 / 3.048;
            assert!((grown[1] - 0.2 * strip).abs() <= 0.2 * (strip * bent + slack), "{size:?} rebuilt {size_now:?}, strip {strip}");
            assert!((grown[0] - 2.0 * strip).abs() <= strip * bent + 2.0 * (0.0059 * 0.2 + slack), "{size:?} rebuilt {size_now:?}, strip {strip}");
        }
        let moves: Vec<f64> = tolerances.iter().zip(tolerances_now).map(|(a, b)| (a - b).abs()).collect();
        assert!(moves.iter().all(|m| *m <= 2e-5), "{tolerances:?} rebuilt {tolerances_now:?}");
        // (the thickened edges' tolerances come out a rounding apart, 3e-10 mm)
        let moved: Vec<usize> = (0..moves.len()).filter(|e| moves[*e] > 1e-8).collect();
        assert_eq!(moved, moving, "{tolerances:?} rebuilt {tolerances_now:?}");
    }
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
