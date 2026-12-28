use solidcraft_doc::FeatureKind;

use super::*;

/// Three walls from the line at (0, 0), 40 long each: where each starts and ends.
const STAR: [[(f64, f64); 2]; 3] = [[(0.0, 0.0), (40.0, 0.0)], [(0.0, 0.0), (0.0, 40.0)], [(0.0, 0.0), (-24.0, -32.0)]];

/// The three walls of [`STAR`] and a fourth, 30 long, from the first one's far end.
const STAR_AND_ONE: [[(f64, f64); 2]; 4] = [STAR[0], STAR[1], STAR[2], [(40.0, 0.0), (40.0, 30.0)]];

/// Walls 20 high on the lines `on`, each moved by `x`, stitched into the body `name`.
fn walls(s: &mut Session, name: &str, x: f64, on: &[[(f64, f64); 2]]) {
    let sketch = format!("Arms{name}");
    run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
    for [a, b] in on {
        run(s, "sketch.line", json!({"points": [[x + a.0, a.1], [x + b.0, b.1]]}));
    }
    run(s, "sketch.finish", json!({}));
    let names: Vec<String> = (1..=on.len()).map(|k| if k == 1 { name.to_owned() } else { format!("{name}{k}") }).collect();
    for (wall, k) in names.iter().zip(1..) {
        let curve = format!("l{k}");
        run(s, "surface.extrude", json!({"sketch": sketch, "curves": [curve], "distance": 20, "body_name": wall}));
    }
    run(s, "surface.stitch", json!({"bodies": names}));
}

/// The walls of [`STAR`] at `x` as the body `name`, the first one made 5 longer: 2500 mm².
fn longer(s: &mut Session, name: &str, x: f64) {
    walls(s, name, x, &STAR);
    run(s, "surface.extend", json!({"body": name, "edges": [[x + 40.0, 0, 10]], "distance": 5}));
}

/// The body `name` in shells, faces and vertices, and its area.
fn holds(s: &mut Session, name: &str, (shells, faces, vertices): (u64, u64, u64), area: f64, what: &str) {
    let m = run(s, "inspect.measure", json!({"bodies": [name]}));
    let b = &m["bodies"][0];
    let kernel = &b["kernel"];
    assert_eq!(
        (kernel["shells"].as_u64(), kernel["faces"].as_u64(), kernel["vertices"].as_u64()),
        (Some(shells), Some(faces), Some(vertices)),
        "{what}, {name}: {b}"
    );
    assert!(rel(b["area_mm2"].as_f64().unwrap(), area) < 1e-9, "{what}, {name}: {b}");
}

/// What a Fillet of 2 adds to the area of [`longer`]'s walls on their line. The two walls that share
/// the edge there run to (0, 40) and (-24, -32), at an angle whose cosine is -4/5, so half of it has
/// the tangent 3: each loses 2/3 of its length, and the round is an arc of 2 (pi - angle), the angle
/// between -(0, 1) and (-3/5, -4/5) having the tangent 3/4. All 20 high.
fn round_adds() -> f64 {
    20.0 * (2.0 * cad_geom::det::atan(0.75) - 4.0 / 3.0)
}

/// What a Chamfer of 2 adds there: each wall loses 2, and the chamfer is 4 times the sine of half
/// the angle wide, 3 / √10.
fn chamfer_adds() -> f64 {
    20.0 * (12.0 / 10f64.sqrt() - 4.0)
}

/// Three walls stitched on a line stay one body when one of them is made longer, and the line is
/// then rounded or chamfered as it was when Surface Extend let the third wall go: two walls and the
/// round between them, and the third wall on the line's own ends, 12 vertices. The features after it
/// take the body: turned over, and a wall made 5 longer again (100 mm²).
#[test]
fn a_line_three_sheets_meet_at_is_rounded_after_surface_extend() {
    let sizes = [
        ("solid.fillet", json!({"radius": 2}), Some(round_adds())),
        ("solid.fillet", json!({"radius": 2, "type": "curvature"}), None),
        ("solid.fillet", json!({"radius": 2, "type": "chord"}), None),
        ("solid.chamfer", json!({"distance": 2}), Some(chamfer_adds())),
    ];
    for (id, size, adds) in sizes {
        let mut s = Session::default();
        longer(&mut s, "Star", 0.0);
        holds(&mut s, "Star", (1, 3, 8), 2500.0, "made longer");
        let mut params = json!({"body": "Star", "edges": [[0, 0, 10]]});
        params.as_object_mut().unwrap().extend(size.as_object().unwrap().clone());
        run(&mut s, id, params);
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Star"]}));
        let area = adds.map_or_else(|| m["bodies"][0]["area_mm2"].as_f64().unwrap(), |adds| 2500.0 + adds);
        let what = format!("{id} {size}");
        holds(&mut s, "Star", (2, 4, 12), area, &what);
        run(&mut s, "surface.reverse_normal", json!({"body": "Star"}));
        holds(&mut s, "Star", (2, 4, 12), area, &format!("{what}, turned over"));
        run(&mut s, "surface.extend", json!({"body": "Star", "edges": [[45, 0, 10]], "distance": 5}));
        holds(&mut s, "Star", (2, 4, 12), area + 100.0, &format!("{what}, made longer again"));
    }
}

/// The walls of [`STAR_AND_ONE`], as stitched and turned over: a Fillet of 2 where the fourth one
/// starts, at a right angle (a quarter round of 2 pi 2 · 20, less 2 · 20 on each wall), and then one
/// on the line, whichever of the edges there comes first after it, with and without the tangent
/// chain. In two shells: the walls on the line's round, and the other two on the line's ends.
#[test]
fn a_line_is_rounded_after_the_corner_beside_it() {
    for turned in [false, true] {
        for chain in [false, true] {
            let mut s = Session::default();
            walls(&mut s, "Beside", 0.0, &STAR_AND_ONE);
            if turned {
                run(&mut s, "surface.reverse_normal", json!({"body": "Beside"}));
            }
            for at in [[40, 0, 12], [0, 0, 12]] {
                run(&mut s, "solid.fillet", json!({"body": "Beside", "edges": [at], "radius": 2, "tangent_chain": chain}));
            }
            let area = 2920.0 + 20.0 * std::f64::consts::PI + round_adds();
            holds(&mut s, "Beside", (2, 6, 16), area, &format!("turned over: {turned}, tangent chain: {chain}"));
        }
    }
}

/// Surface Fillet and Chamfer of 2 between such a body and a wall 10 long that stands across its
/// longer wall at x = 25, both trimmed: 23 · 20 of the longer wall and 3 · 20 of the other are left
/// beside the other two walls (1600), with a quarter round of 2 pi 2 · 20 or a chamfer 2 √2 · 20
/// between them. One shell: 8 vertices, two at the round and two at the other wall's far end.
#[test]
fn a_body_of_three_sheets_on_a_line_is_rounded_with_another_sheet() {
    let between = [
        ("surface.fillet", json!({"radius": 2}), 20.0 * std::f64::consts::PI),
        ("surface.chamfer", json!({"distance": 2}), 40.0 * std::f64::consts::SQRT_2),
    ];
    for (id, size, area) in between {
        let mut s = Session::default();
        longer(&mut s, "Star", 0.0);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Across"}));
        run(&mut s, "sketch.line", json!({"points": [[25, -5], [25, 5]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Across", "curves": ["l1"], "distance": 20, "body_name": "Wall"}));
        let mut params = json!({"a": {"body": "Star", "point": [20, 0, 10]}, "b": {"body": "Wall", "point": [25, 4, 10]}, "trim": "both"});
        params.as_object_mut().unwrap().extend(size.as_object().unwrap().clone());
        run(&mut s, id, params);
        holds(&mut s, "Star", (1, 5, 12), 2120.0 + area, id);
    }
}

/// A tube of radius 10 with a wall 30 long that starts on its seam, stitched and cut to 15 high, and
/// a plate that stands across the wall 25 from the axis. A Surface Fillet or Chamfer of 2 between wall
/// and plate, the wall or the plate given first, keeps the wall to the plate (15 long) and 5 of the
/// plate, less 2 of each at the blend, and the tube beside it as it is: 2 pi 10 · 15 of the tube,
/// (15 + 5 - 4) · 15 and a quarter round of 2 pi 2 · 15 or a chamfer 2 √2 · 15. The wall still starts
/// on the tube's two vertices, with four at the blend and two at the plate's end: one shell, 8.
#[test]
fn a_blend_beside_a_tube_builds_whichever_sheet_is_given_first() {
    let pi = std::f64::consts::PI;
    for (id, size, wide) in
        [("surface.fillet", json!({"radius": 2}), pi), ("surface.chamfer", json!({"distance": 2}), 2.0 * std::f64::consts::SQRT_2)]
    {
        for plate_first in [false, true] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.extrude", json!({"sketch": "Ring", "distance": 20, "body_name": "Tube"}));
            for (name, origin, x_dir, corners) in [
                ("Wall", [10, 0, 0], [1, 0, 0], [[0, 0], [30, 0], [30, 20], [0, 20]]),
                ("Plate", [25, -5, 0], [0, 1, 0], [[0, 5], [10, 5], [10, 20], [0, 20]]),
            ] {
                let sketch = format!("Of{name}");
                let y_dir = [0, 0, 1];
                run(&mut s, "sketch.create", json!({"name": sketch, "plane": {"origin": origin, "x_dir": x_dir, "y_dir": y_dir}}));
                run(&mut s, "sketch.line", json!({"points": corners, "closed": true}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "surface.patch", json!({"sketch": sketch, "body_name": name}));
            }
            run(&mut s, "surface.stitch", json!({"bodies": ["Tube", "Wall"]}));
            let at_5 = json!({"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
            run(&mut s, "surface.trim", json!({"body": "Tube", "plane": at_5, "keep": [-10, 0, 12]}));
            let (wall, plate) = (json!({"body": "Tube", "point": [20, 0, 12]}), json!({"body": "Plate", "point": [25, 4, 12]}));
            let (first, a, b) = if plate_first { ("Plate", plate, wall) } else { ("Tube", wall, plate) };
            let mut params = json!({"a": a, "b": b, "trim": "both"});
            params.as_object_mut().unwrap().extend(size.as_object().unwrap().clone());
            run(&mut s, id, params);
            holds(&mut s, first, (1, 4, 8), 15.0 * (20.0 * pi + 16.0 + wide), &format!("{id}, the plate first: {plate_first}"));
        }
    }
}

/// The design of `rounds-where-sheets-meet-0.73.0.sc`: [`longer`]'s walls rounded by 2 on their
/// line, the same chamfered by 2, and [`STAR_AND_ONE`]'s walls turned over and rounded by 2 where the
/// fourth one starts.
fn design(s: &mut Session) {
    longer(s, "Round", 0.0);
    run(s, "solid.fillet", json!({"body": "Round", "edges": [[0, 0, 10]], "radius": 2}));
    longer(s, "Cut", 200.0);
    run(s, "solid.chamfer", json!({"body": "Cut", "edges": [[200, 0, 10]], "distance": 2}));
    walls(s, "Beside", 400.0, &STAR_AND_ONE);
    run(s, "surface.reverse_normal", json!({"body": "Beside"}));
    run(s, "solid.fillet", json!({"body": "Beside", "edges": [[440, 0, 10]], "radius": 2}));
}

/// Every Fillet and Chamfer still names its edge as it was saved: the name of the edge its pick
/// takes on the body before it is the one it keeps, and that edge joins two faces.
fn named(s: &Session, what: &str) {
    let mut blends = 0;
    for f in &s.doc.features {
        let (FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. }) = &f.kind else { continue };
        let names = solidcraft_doc::edge_names_for(&s.model.state_before(f.id), body, &solidcraft_doc::plain(edges));
        assert_eq!(names, f.edge_names, "{what}, {}", f.name);
        assert!(names.len() == 1 && names[0].contains('|'), "{what}, {}: {names:?}", f.name);
        blends += 1;
    }
    assert_eq!(blends, 3, "{what}");
}

/// SolidCraft 0.73.0 saved `rounds-where-sheets-meet-0.73.0.sc` from [`design`]. Its Surface Extend
/// and Reverse Normal let the third wall go, so it rounded all three. Every one still builds: the
/// two rounded on the line are as they were (the round takes its two walls off the line's ends all
/// the same), and the third wall of the one rounded beside the line keeps its line: one shell, and
/// the line's two ends not doubled (12 vertices, not 14). Areas: 2500 and the round or the chamfer;
/// 3000 less 2 · 20 on each of two walls and a quarter round of 2 pi 2 · 20. That body says it came
/// out differently and is kept as saved until Undo.
#[test]
fn rounds_where_sheets_meet_saved_by_0_73_0_still_build() {
    let check = |s: &mut Session, beside: (u64, u64, u64), what: &str| {
        holds(s, "Round", (2, 4, 12), 2500.0 + round_adds(), what);
        holds(s, "Cut", (2, 4, 12), 2500.0 + chamfer_adds(), what);
        holds(s, "Beside", beside, 2920.0 + 20.0 * std::f64::consts::PI, what);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", s.model.results);
        named(s, what);
    };
    let (saved, now) = ((2, 5, 14), (1, 5, 12));
    let mut fresh = Session::default();
    design(&mut fresh);
    check(&mut fresh, now, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rounds-where-sheets-meet-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    check(&mut s, saved, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Beside") && said.contains("came out differently") && said.contains("Undo"), "{said}");
    check(&mut s, saved, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, now, "rebuilt");
}
