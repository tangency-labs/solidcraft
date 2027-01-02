use super::*;

/// The volume of the design's one body after `commands`, or the last command's error.
fn built(commands: &[(&str, serde_json::Value)]) -> std::result::Result<f64, String> {
    let mut s = Session::default();
    let (last, before) = commands.split_last().expect("a command");
    for (name, params) in before {
        run(&mut s, name, params.clone());
    }
    let out = s.execute(last.0, &last.1);
    out.map(|_| volume(&mut s)).map_err(|e| e.to_string())
}

/// A sketched outline on XY extruded.
fn extruded(lines: serde_json::Value, extrude: serde_json::Value) -> [(&'static str, serde_json::Value); 4] {
    [("sketch.create", json!({"plane": "XY"})), ("sketch.line", json!({ "points": lines })), ("sketch.finish", json!({})), ("solid.extrude", extrude)]
}

/// Three variable rounds that built before a rim's stations could be taken past its nearer end
/// (#29650), and were refused where every station was: a cone's and a cylinder's rim, each cut open
/// by a slanted wedge, whose rounds run on into the gap, and a wavy spline wall, whose ends are
/// 42 mm apart. Each volume is the one 0.69.0 and 0.70.0 build, between the constant rounds of the
/// least and the greatest radius.
#[test]
fn a_variable_round_that_runs_on_past_its_edges_end_still_builds() {
    let cone = [("solid.cone", json!({"radius": 12.8, "top_radius": 8, "height": 10, "base": [0, 0, 0], "operation": "new", "body_name": "P"}))]
        .into_iter()
        .chain(extruded(
            json!([[4, 0], [20.874062470993614, -19.172147261841022], [29.24990049974427, -3.8402785911607205], [4, 0]]),
            json!({"distance": 11, "operation": "cut", "targets": ["P"]}),
        ))
        .collect::<Vec<_>>();
    let on_cone = [-7.106107393843643, 3.674675183898668, 10.0];
    let cylinder = [("solid.cylinder", json!({"radius": 27.272, "height": 10, "base": [0, 0, 0], "operation": "new", "body_name": "P"}))]
        .into_iter()
        .chain(extruded(
            json!([[-5.4544, 0], [76.36160000000001, -1.42810359216705], [76.36160000000001, 1.42810359216705], [-5.4544, 0]]),
            json!({"distance": 11, "operation": "cut", "targets": ["P"]}),
        ))
        .collect::<Vec<_>>();
    let on_cylinder = [-23.144909639928002, -14.42480993842095, 10.0];
    let wave = json!([
        [1000, -699.3614460794344],
        [1006, -701.9253411785072],
        [1012, -698.8490232060994],
        [1018, -702.9976847153182],
        [1024, -698.1475960120608],
        [1030, -701.3996514393183],
        [1036, -698.3787602157201],
        [1042, -701.5239151500274]
    ]);
    let wall = vec![
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.spline.fit_point", json!({ "points": wave })),
        ("sketch.line", json!({"points": [[1000, -699.3614460794344], [1000, -720], [1042, -720], [1042, -701.5239151500274]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 10, "operation": "new", "body_name": "P"})),
    ];
    let on_wall = [1018.0, -702.9976847153182, 10.0];
    let cases = [
        ("cone", cone, json!({"edges": [on_cone], "type": "variable", "radius": 2, "radius2": 3, "start": on_cone}), 3271.749368274912, [2.0, 3.0]),
        (
            "cylinder",
            cylinder,
            json!({"edges": [on_cylinder], "type": "spline", "radius": 0.1, "radii": [0.18, 0.12, 0.1], "knots": [0, 0, 0, 0.5, 1, 1, 1], "start": on_cylinder}),
            23178.386290137092,
            [0.1, 0.18],
        ),
        (
            "wall",
            wall,
            json!({"edges": [on_wall], "type": "variable", "radius": 0.5, "radius2": 1, "start": on_wall, "smooth": true}),
            8270.583097120234,
            [0.5, 1.0],
        ),
    ];
    for (name, part, fillet, want, [least, greatest]) in cases {
        let edges = fillet["edges"].clone();
        let with = |params: serde_json::Value| {
            let mut commands = part.clone();
            commands.push(("solid.fillet", params));
            built(&commands).unwrap_or_else(|e| panic!("{name}: {e}"))
        };
        let v = with(fillet);
        assert!(rel(v, want) < 1e-9, "{name}: {v} against {want}");
        let (most, less) = (with(json!({"edges": edges, "radius": least})), with(json!({"edges": edges, "radius": greatest})));
        assert!(less < v && v < most, "{name}: {v} not between {less} and {most}");
    }
}

/// A variable round of a pocket's rim that a hole cuts open, picked on both arcs, which meet at
/// two corners. Before #29650 it was refused: its round ran on over the hole. It builds, 0.5 mm
/// growing to 0.75 mm, and takes off more than the constant round of 0.5 and less than that of
/// 0.75. The hole's arc is two edges, split at its seam 0.17 mm from the corner, and the round runs
/// along both, so nothing stays sharp and the feature has no warning.
#[test]
fn a_variable_round_of_a_pocket_s_rim_cut_open_by_a_hole_builds() {
    let edges = json!([[10, 10, 10], [21, 10, 10]]);
    let rounded = |fillet: serde_json::Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "operation": "new", "body_name": "Part"}));
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 6, "base": [15, 10, 6], "operation": "cut"}));
        run(&mut s, "solid.cylinder", json!({"radius": 1, "height": 6, "base": [20, 10, 6], "operation": "cut"}));
        run(&mut s, "solid.fillet", fillet);
        let said = s.model.results.iter().filter_map(|r| r.warning.clone()).collect::<Vec<_>>().join("; ");
        (volume(&mut s), said)
    };
    let (v, said) =
        rounded(json!({"edges": edges, "radius": 0.5, "radius2": 0.75, "type": "variable", "start": [10, 10, 10], "tangent_chain": true}));
    assert!(rel(v, 5676.443294413748) < 1e-8, "{v}");
    assert!(said.is_empty(), "{said:?}");
    let (most, less) = (rounded(json!({"edges": edges, "radius": 0.5})).0, rounded(json!({"edges": edges, "radius": 0.75})).0);
    assert!(less < v && v < most, "{v} not between {less} and {most}");
    // with one radius all along, the constant round: the piece left sharp would be 0.17 mm3 more
    let (even, said) =
        rounded(json!({"edges": edges, "radius": 0.5, "radius2": 0.5, "type": "variable", "start": [10, 10, 10], "tangent_chain": true}));
    assert!(rel(even, most) < 1e-8, "{even} against {most}");
    assert!(said.is_empty(), "{said:?}");
}

/// A cylinder's rim cut open by a slanted wedge, its round growing from 2.112 mm to 3.943 mm along
/// the two edges left, with "Certify geometry" off and on. The run without proofs refuses the two
/// edges together. The picked one alone builds there only in a way that is new with #29650, so it
/// isn't taken (5638.0158 mm3, half the rim, with a warning): the feature runs again certified and
/// rounds the whole rim, as before #29650.
#[test]
fn a_variable_round_of_a_cut_rim_is_whole_without_proofs_too() {
    let at = [-11.163354548476606, -0.19167739826762134, 15.176];
    solidcraft_kernel::rigor::following_designs(|| {
        for certified in [false, true] {
            let mut s = Session::default();
            run(&mut s, "document.certify_geometry", json!({ "on": certified }));
            let params = json!({"radius": 11.165, "height": 15.176, "base": [0, 0, 0], "operation": "new", "body_name": "P"});
            run(&mut s, "solid.cylinder", params);
            let wedge = json!([[-0.652, 0], [28.954, -15.666], [31.348, -9.894], [-0.652, 0]]);
            for (name, params) in extruded(wedge, json!({"distance": 16, "operation": "cut", "targets": ["P"]})) {
                run(&mut s, name, params);
            }
            run(&mut s, "solid.fillet", json!({"edges": [at], "type": "variable", "radius": 2.112, "radius2": 3.943, "start": at}));
            let v = volume(&mut s);
            assert!((v - 5618.0804).abs() < 1e-3, "certified {certified}: {v}");
            assert!(s.model.results.iter().all(|r| r.warning.is_none()), "certified {certified}: {:?}", s.model.results);
        }
    });
}

/// Variable rounds of a rim with a wedge-shaped notch cut out of it, along the whole rim. The rim
/// is most of a circle, so where its round runs on past one end of the edge it comes round to the
/// other: its places there are read on the whole edge, not on from the last one, which left a
/// piece sharp or refused the round. Each volume is the one built before a round's step onto a
/// border solved for its own place along the edge.
#[test]
fn a_variable_round_of_a_notched_rim_comes_round_to_its_other_end() {
    // the disc's bottom and top radius, the notch's tip, half angle and turn, the radii, the volume
    for (bottom, top, tip, half, turn, [first, last], want) in [
        (12.4, 12.4, 4.3, 0.2, 0.0, [3.1, 0.7], 4166.196742553245),
        (19.7, 19.7, 4.3, 0.2, 0.5, [1.7, 0.0], 10497.32096646034),
        (12.4, 8.6, 4.3, 0.2, 0.0, [3.6, 3.3], 3032.8195593025634),
        (20.98, 20.98, -0.06, 0.593, 0.0, [1.75, 4.6], 9846.11053575089),
    ] {
        let far = |angle: f64| [tip + 3.0 * bottom * cad_geom::det::cos(angle), 3.0 * bottom * cad_geom::det::sin(angle)];
        let at = json!([-top * 0.6, top * 0.8, 9]);
        let mut s = Session::default();
        let mut disc = json!({"base": [0, 0, 0], "height": 9, "radius": bottom, "operation": "new", "body_name": "P"});
        if bottom == top {
            run(&mut s, "solid.cylinder", disc);
        } else {
            disc["top_radius"] = json!(top);
            run(&mut s, "solid.cone", disc);
        }
        let notch = json!([[tip, 0], far(-half - turn), far(half - turn), [tip, 0]]);
        for (name, params) in extruded(notch, json!({"distance": 11, "operation": "cut", "targets": ["P"]})) {
            run(&mut s, name, params);
        }
        let round = json!({"edges": [at], "type": "variable", "radius": first, "radius2": last, "start": at, "tangent_chain": true});
        run(&mut s, "solid.fillet", round);
        let v = volume(&mut s);
        assert!(s.model.results.iter().all(|r| r.warning.is_none()), "{first} to {last}: {:?}", s.model.results);
        assert!(rel(v, want) < 1e-9, "{first} to {last}: {v} against {want}");
    }
}

/// The knife edge where two crossing cylinders of radius `r` meet, next to a rounded rim, rounded
/// along its tangent chain with "Certify geometry" off. The run without proofs refuses the chain, and
/// the certified one rounds it whole. OK takes what the live preview built, so the preview may not
/// settle for the picked edge alone: the preview, OK, a design made without one and the design saved
/// and opened again all have the same round.
#[test]
fn ok_after_a_preview_rounds_the_whole_chain_a_recompute_does() {
    solidcraft_kernel::rigor::following_designs(|| {
        for (r, rim, radius) in [(17.0_f64, 0.5, 0.1), (19.0, 0.45, 0.09)] {
            let y = |x: f64| (r * r - x * x).sqrt();
            let part = || {
                let mut s = Session::default();
                run(&mut s, "document.certify_geometry", json!({"on": false}));
                run(&mut s, "solid.box", json!({"length": 8, "width": 10, "height": 8, "corner": [2, r - 8.0, 2], "body_name": "P"}));
                run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": [0, 0, 0], "axis": "Z", "operation": "intersect"}));
                run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": [0, 0, 0], "axis": "X", "operation": "cut"}));
                run(&mut s, "solid.fillet", json!({"edges": [[6, y(10.0), 10]], "radius": rim}));
                s
            };
            let round = json!({"edges": [[6, y(6.0), 6]], "type": "variable", "radius": radius, "radius2": radius, "start": [10, y(10.0), 10]});
            let commands = vec![("solid.fillet".to_string(), round.clone())];
            let mut fresh = part();
            run(&mut fresh, "solid.fillet", round.clone());
            let whole = volume(&mut fresh);

            // as the window shows it: certified where the fast preview leaves the round to the proofs
            let mut s = part();
            let (preview, shown) = s
                .preview_world_evaluated(&commands)
                .or_else(|e| {
                    assert!(e.is_unretried(), "{r}: {e}");
                    let mut scratch = s.scratch();
                    scratch.model.set_preview_certified(true);
                    scratch.preview_world_evaluated(&commands)
                })
                .unwrap();
            let preview = solidcraft_kernel::measure(&preview.after.body("P").unwrap().body).unwrap().volume;
            s.prime_also(&shown);
            run(&mut s, "solid.fillet", round);
            let ok = volume(&mut s);

            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("knife.sc");
            run(&mut s, "file.save", json!({ "path": path }));
            let mut opened = Session::default();
            run(&mut opened, "doc.open", json!({ "path": path }));
            let said = opened.settle_recheck(true);
            let reopened = volume(&mut opened);
            for (made, v) in [("preview", preview), ("OK", ok), ("reopened", reopened)] {
                assert!(rel(v, whole) < 1e-9, "{r}, {made}: {v} against {whole}");
            }
            assert!(said.is_empty(), "{r}: {said:?}");
            for m in [&s.model, &fresh.model] {
                assert!(m.results.iter().all(|x| x.warning.is_none()), "{r}: {:?}", m.results);
            }
        }
    });
}

/// `fillet-variable-two-notches-0.69.0.sc`, saved by the 0.69.0 release CLI: a cylinder of radius 22,
/// 10 tall, with a round notch of radius 2 at each side, and both halves of its rim rounded by a
/// variable fillet of 0.3 all along (`Fillet1`). 0.69.0 could not run the second half's round along its
/// two edges and took the picked one alone, with a warning: 15079.78317159793. It opens as saved, the rebuild says it came
/// out differently and keeps the saved body, and Undo shows the constant fillet's volume and faces.
#[test]
fn a_twice_notched_rim_rounded_short_by_0_69_0_is_whole_after_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-variable-two-notches-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({ "path": path }));
    let saved = 15079.78317159793;
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let constant = built(&[
        ("solid.cylinder", json!({"radius": 22, "height": 10, "base": [0, 0, 0], "operation": "new", "body_name": "P"})),
        ("solid.cylinder", json!({"radius": 2, "height": 60, "base": [22, 0, -1], "operation": "cut", "targets": ["P"]})),
        ("solid.cylinder", json!({"radius": 2, "height": 60, "base": [-22, 0, -1], "operation": "cut", "targets": ["P"]})),
        ("solid.fillet", json!({"edges": [[0, -22, 10], [0, 22, 10]], "radius": 0.3})),
    ])
    .unwrap();
    assert!(rel(volume(&mut s), constant) < 1e-9, "the rebuild: {} against {constant}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// A round by a spline law on the top edge of a gently curved wall. The law's double knot at 0.298
/// falls inside one span of the wall's curve; the law was then read by the curve's parameter and
/// not by the length come along it, and the round took the wrong amount.
///
/// What it takes is worked out apart from the kernel: the envelope of the ball whose centre runs
/// at the law's radius from the wall and the top, sliced at 600 depths, each slice's area summed
/// over 80,001 places along the edge. At a quarter of the places and a third of the depths it is
/// the same to seven figures.
#[test]
fn a_spline_laws_round_on_a_curved_wall_is_read_by_the_length_along_it() {
    let wall = json!([[0.0, 1.1198], [40.0, -2.2233], [80.0, 3.1875], [120.0, 3.3651], [160.0, 4.6273], [200.0, -2.5446]]);
    let mut commands = vec![
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.spline.control_knots", json!({"points": wall, "knots": [0, 0, 0, 0, 0.3333, 0.6667, 1, 1, 1, 1], "degree": 3})),
        ("sketch.line", json!({"points": [[200.0, -2.5446], [200, 100], [0, 100], [0.0, 1.1198]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 77.348, "operation": "new", "body_name": "P"})),
    ];
    let whole = built(&commands).unwrap();
    commands.push((
        "solid.fillet",
        json!({
            "edges": [[100.0, 3.1467, 77.348]], "type": "spline", "radius": 7.7034, "radii": [7.7034, 6.5982, 7.4968, 18.0009, 18.0009],
            "knots": [0, 0, 0, 0, 0.298, 0.298, 1, 1, 1, 1], "start": [0.0, 1.1198, 77.348], "tangent_chain": false
        }),
    ));
    let taken = whole - built(&commands).unwrap();
    assert!(rel(taken, 5878.8266) < 1e-5, "{taken}");
}
