use super::*;
use solidcraft_derive::json;

/// A barrel joined under a plate's back edge, its ends flush with the sides of the leaf it hangs
/// from (#827 without its fillets): the join is exact, so the command's reply carries no warning,
/// and the barrel's ends stay in the leaf's sides.
#[test]
fn a_barrel_joined_between_the_sides_of_a_leaf_is_exact() {
    let mut session = Session::default();
    run(&mut session, "solid.box", json!({"length": 40, "width": 20, "height": 6, "corner": [0, 0, 5], "body_name": "Plate"}));
    run(&mut session, "solid.box", json!({"length": 14, "width": 10, "height": 6, "corner": [10, 10, 0], "operation": "join", "targets": ["Plate"]}));
    let reply = run(
        &mut session,
        "solid.cylinder",
        json!({"radius": 5, "height": 14, "axis": "X", "base": [10, 20, 0], "operation": "join", "targets": ["Plate"]}),
    );
    assert!(reply["warning"].is_null(), "{reply}");
    let state = session.model.state();
    let plate = &state.body("Plate").unwrap().body;
    assert_eq!(plate.shell_count(), 1);
    assert!(plate.validity().is_empty(), "{:?}", plate.validity());
    // Every edge ends on a level along x of the plate, the leaf or the barrel.
    for edge in plate.edges(1e-3).unwrap() {
        for p in [edge.points.first(), edge.points.last()].into_iter().flatten() {
            assert!([0., 10., 24., 40.].iter().any(|x| (p.x - x).abs() < 1e-9), "an edge ends at {p:?}");
        }
    }
    // A quarter of the barrel lies in the leaf.
    let expected = 5500. + 0.75 * PI * 25. * 14.;
    let actual = plate.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
    assert!(rel(actual, expected) < 1e-5, "{actual} vs {expected}");
}

/// The corners, radius, barrel height and barrel base x of two joins of a barrel along x onto a
/// triangular prism, 60 high, whose face along the barrel slopes by a few millionths of a
/// millimetre around the barrel's lowest line: at the second corner the barrel passes the face by
/// less than the tolerance, so its two crossings there are under 0.01 apart (#37536).
type Grazing = ([[f64; 2]; 3], f64, f64, f64);
const GRAZING: [Grazing; 2] = [
    ([[-1.7013989, -11.0962461], [5.4349401, -11.0962619], [13.0311431, 4.6911518]], 11.096263, 21.732542, -5.701399),
    ([[-1.6083227, -5.6508139], [1.6559398, -5.6508803], [6.2721431, 3.962115]], 5.650882, 14.880466, -5.608323),
];

/// The joined volume by hand: the prism and the barrel, less their overlap. The overlap is the
/// part of the barrel's disc inside the triangle, times the triangle's length along x at each y.
/// That length is `k (y2 - y)`, where `k` is the difference of the two sides' x per y towards the
/// third corner (x2, y2), and the barrel reaches past the triangle on both ends. The integral of
/// `2 sqrt(r^2 - y^2) k (y2 - y)` from -r to y2, with `s = sqrt(r^2 - y2^2)`, is
/// `k (y2 (y2 s + r^2 asin(y2 / r) + r^2 pi / 2) + 2 s^3 / 3)`. The sliver of the disc past the
/// sloping face is under 1e-4 mm3.
fn grazing_volume((p, r, height, _): Grazing) -> f64 {
    let [[x0, y0], [x1, y1], [x2, y2]] = p;
    let triangle = ((x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0)).abs() / 2.0;
    let k = (x2 - x0) / (y2 - y0) - (x2 - x1) / (y2 - y1);
    let s = (r * r - y2 * y2).sqrt();
    let overlap = k * (y2 * (y2 * s + r * r * cad_geom::det::asin(y2 / r) + r * r * PI / 2.0) + 2.0 * s * s * s / 3.0);
    triangle * 60.0 + PI * r * r * height - overlap
}

fn grazing_barrel(session: &mut Session, (p, r, height, x): Grazing) {
    run(session, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(session, "sketch.line", json!({"points": p, "closed": true}));
    run(session, "sketch.finish", json!({}));
    run(session, "solid.extrude", json!({"sketch": "S", "distance": 60, "operation": "new", "body_name": "B"}));
    run(session, "solid.cylinder", json!({"radius": r, "height": height, "base": [x, 0, 25], "axis": [1, 0, 0], "operation": "join"}));
}

/// The body's volume, checked valid and meshed closed.
fn meshed_volume(session: &Session, want: f64) {
    let state = session.model.state();
    let body = &state.body("B").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(4e-3)).unwrap().measure().volume;
    assert!(rel(mesh, want) < 1e-2, "meshed {mesh} against {want}");
}

/// #37536: both joins build and mesh. The neighbour, the first with its second corner raised to
/// pass 2e-6 inside the barrel (crossings 0.013 apart, two vertices), builds as before.
#[test]
fn a_barrel_grazing_a_sloping_face_joins_and_meshes() {
    let mut neighbour = GRAZING[0];
    neighbour.0[1][1] = -11.096261;
    for case in [GRAZING[0], GRAZING[1], neighbour] {
        let mut session = Session::default();
        grazing_barrel(&mut session, case);
        let want = grazing_volume(case);
        let measured = run(&mut session, "inspect.measure", json!({}));
        let volume = measured["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < 1e-3, "{volume} against {want}");
        meshed_volume(&session, want);
    }
}

/// SolidCraft 0.69.0 saved `graze-cylinder-slope-join-0.69.0.sc` from the first of these joins.
/// It opens as saved, the rebuild finds the same body, and it meshes.
#[test]
fn a_grazing_barrel_join_saved_by_0_69_0_reopens_as_saved_and_meshes() {
    let want = grazing_volume(GRAZING[0]);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/graze-cylinder-slope-join-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    meshed_volume(&opened, want);
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same body: {said:?}");
    meshed_volume(&opened, want);
}

/// Temporary, for CI runs of #37808 and never to be merged: the application's own steps by `rule`,
/// printed in lines starting with `PROBE37808`: the barrel joins above, the tilted pin of #33617,
/// the pocket of #19255 (its design is on main) and the shell of #36252. For each, the crossings
/// near the places the rule decides about, what the steps answered, and whether the body meshes.
#[cfg(feature = "solidcore")]
fn probe_37808_app(said: &str, rule: solidcraft_kernel::probe37808::Rule) {
    use solidcraft_kernel::probe37808 as probe;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    type Place = [[f64; 3]; 2];
    fn opened(session: &mut Session, file: &str) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        if !path.exists() {
            eprintln!("PROBE37808 {file} is not here");
            return;
        }
        run(session, "doc.open", json!({"path": path}));
        let note = session.settle_recheck(true);
        eprintln!("PROBE37808 {file} said {note:?}");
        if !note.is_empty() {
            run(session, "edit.undo", json!({}));
        }
    }
    fn report(name: &str, places: &[Place], session: &Session) {
        for r in &session.model.results {
            eprintln!("PROBE37808 {name} | STEP {}: {:?}", r.name, r.error);
        }
        for b in &session.model.state().bodies {
            let body = &b.body;
            eprintln!("PROBE37808 {name} | BODY {} validity {:?}", b.name, body.validity());
            for chord in [4e-3, 1e-4] {
                let volume = body.mesh(&solidcraft_kernel::MeshTolerance::chord(chord)).map(|m| m.measure().volume);
                eprintln!("PROBE37808 {name} | BODY {} mesh at {chord}: {volume:?}", b.name);
            }
            let record = body.record();
            eprintln!(
                "PROBE37808 {name} | BODY {} counts [faces, edges, vertices] {:?}",
                b.name,
                [record.faces.len(), record.edges.len(), record.vertices.len()]
            );
            for (i, v) in record.vertices.iter().enumerate() {
                if places.iter().any(|[lo, hi]| (0..3).all(|k| lo[k] <= v.point[k] && v.point[k] <= hi[k])) {
                    eprintln!("PROBE37808 {name} | FINAL v{i} at {:.10?} tolerance {:.9e}", v.point, v.tolerance);
                }
            }
        }
    }

    let mut neighbour = GRAZING[0];
    neighbour.0[1][1] = -11.096261;
    let corners = |(p, ..): Grazing| -> Vec<Place> { p.iter().take(2).map(|&[x, y]| [[x - 0.1, y - 0.1, 24.9], [x + 0.1, y + 0.1, 25.1]]).collect() };
    type Steps = Box<dyn Fn(&mut Session)>;
    let barrel = |case: Grazing| -> Steps { Box::new(move |s| grazing_barrel(s, case)) };
    let design = |file: &'static str| -> Steps { Box::new(move |s| opened(s, file)) };
    let cases: [(&str, Vec<Place>, Steps); 6] = [
        ("app barrel 0", corners(GRAZING[0]), barrel(GRAZING[0])),
        ("app barrel 1", corners(GRAZING[1]), barrel(GRAZING[1])),
        ("app barrel neighbour", corners(neighbour), barrel(neighbour)),
        // the pin's line nearest the side at y = 29, on the block's bottom and top edges
        (
            "app pin",
            vec![[[17.05, 28.9, -0.1], [17.27, 29.1, 0.1]], [[17.05, 28.9, 9.9], [17.27, 29.1, 10.1]]],
            design("pin-tilted-past-side-join-refused-0.69.0.sc"),
        ),
        // the outline's corner at (2, 0), on the bottom face and on the pocket's floor
        ("app pocket", vec![[[1.95, -0.05, -0.05], [2.05, 0.05, 2.05]]], design("pocket-near-spline-corner-refused-0.69.0.sc")),
        ("app shell", vec![], design("shell-spline-joint-0.69.0.sc")),
    ];
    for (case, places, steps) in &cases {
        let name = format!("{case}, {said}");
        let ran = catch_unwind(AssertUnwindSafe(|| {
            let mut session = Session::default();
            probe::start(&name, rule, places);
            steps(&mut session);
            probe::stop();
            report(&name, places, &session);
        }));
        if ran.is_err() {
            probe::stop();
            eprintln!("PROBE37808 {name} | panicked");
        }
    }
    panic!("PROBE37808 done: this test fails on purpose, to show its output");
}

/// One test a rule, each its own process: a body kept from one rule must not answer for another.
#[cfg(feature = "solidcore")]
#[test]
fn probe_37808_app_new_rule() {
    probe_37808_app("new rule", solidcraft_kernel::probe37808::Rule::New);
}

#[cfg(feature = "solidcore")]
#[test]
fn probe_37808_app_old_rule() {
    probe_37808_app("old rule", solidcraft_kernel::probe37808::Rule::Old);
}

#[cfg(feature = "solidcore")]
#[test]
fn probe_37808_app_spread_rule() {
    probe_37808_app("spread rule", solidcraft_kernel::probe37808::Rule::Spread);
}
