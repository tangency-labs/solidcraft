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
/// 42 mm apart. The wall's volume is the one 0.69.0 and 0.70.0 build. The other two rims are two
/// edges each, and their radii run evenly along both (#44624): their volumes are worked out without
/// the kernel, the part less the wedge, 3291.5098788 and 23179.0478707, less the rim's corner outside
/// the balls that touch the top and the side, 19.751311 and 0.6611363. Each lies between the constant
/// rounds of the least and the greatest radius.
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
        ("cone", cone, json!({"edges": [on_cone], "type": "variable", "radius": 2, "radius2": 3, "start": on_cone}), 3271.758568, 3e-7, [2.0, 3.0]),
        (
            "cylinder",
            cylinder,
            json!({"edges": [on_cylinder], "type": "spline", "radius": 0.1, "radii": [0.18, 0.12, 0.1], "knots": [0, 0, 0, 0.5, 1, 1, 1], "start": on_cylinder}),
            23178.38673442,
            1e-9,
            [0.1, 0.18],
        ),
        (
            "wall",
            wall,
            json!({"edges": [on_wall], "type": "variable", "radius": 0.5, "radius2": 1, "start": on_wall, "smooth": true}),
            8270.583097120234,
            1e-9,
            [0.5, 1.0],
        ),
    ];
    for (name, part, fillet, want, within, [least, greatest]) in cases {
        let edges = fillet["edges"].clone();
        let with = |params: serde_json::Value| {
            let mut commands = part.clone();
            commands.push(("solid.fillet", params));
            built(&commands).unwrap_or_else(|e| panic!("{name}: {e}"))
        };
        let v = with(fillet);
        assert!(rel(v, want) < within, "{name}: {v} against {want}");
        let (most, less) = (with(json!({"edges": edges, "radius": least})), with(json!({"edges": edges, "radius": greatest})));
        assert!(less < v && v < most, "{name}: {v} not between {less} and {most}");
    }
}

/// A variable round of a pocket's rim that a hole cuts open, picked on both arcs, which meet at
/// two corners. Before #29650 it was refused: its round ran on over the hole. It builds, 0.5 mm
/// growing to 0.75 mm, and takes off more than the constant round of 0.5 and less than that of
/// 0.75. The hole's arc is two edges, split at its seam 0.17 mm from the corner, and the round runs
/// along both, so nothing stays sharp and the feature has no warning.
///
/// The volume is worked out without the kernel: the block less both holes, 5679.2906151, less what
/// the balls that touch the top and a hole's side leave of the rim's corners, 2.8495090. Each arc's
/// radius runs evenly along it from the same corner (#44624), held past its ends, and what both
/// rounds take at a corner counts once.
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
    assert!(rel(v, 5676.441106129) < 1e-8, "{v}");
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
///
/// The volume is worked out without the kernel: the cylinder less the wedge, 5747.0814370, less the
/// rim's corner outside the balls that touch the top and the side, 128.8935850, the radius running
/// evenly along the rim (#44624) and held past its ends.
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
            assert!((v - 5618.187852).abs() < 1e-3, "certified {certified}: {v}");
            assert!(s.model.results.iter().all(|r| r.warning.is_none()), "certified {certified}: {:?}", s.model.results);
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
