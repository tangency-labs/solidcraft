use std::f64::consts::PI;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// The changes of format 55 main's builds had while they were pending, as main lists them in a
/// design's `format_pending`.
const MAINS_PENDING: [&str; 7] = [
    "blend-definition-faces",
    "construct-snap-points",
    "plugin-data-namespace",
    "sketch-vertex-link-names",
    "solid-move-origin",
    "spline-tangent-handles",
    "split-face-loops",
];

/// A design as main saves it (format 55, with main's pending changes; #6748's flat sheet model): a
/// rule R1, 1 mm thick with 1 mm bends; a 100 x 60 rectangle on XY from the origin, its line `l1`
/// along the front (y = 0); a base flange of it; an edge flange 20 high on the front edge, picked
/// on the base's top and saved by the sheet's own name for that edge, `base:l1:top`; a hem 8 long
/// with a 1 mm gap (main's: the hem's inner radius) on that flange's far edge, picked on the
/// flange's top, `F3.0:far:top`; and, suppressed, a hem on the flange's two ends, `side0` on its
/// top and `side1` on its bottom. Each saved field is one main writes, as it writes it.
fn saved_by_main() -> Value {
    let points = json!([
        {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
        {"id": "l1.start", "pos": [0.0, 0.0], "fixed": false},
        {"id": "l1.end", "pos": [100.0, 0.0], "fixed": false},
        {"id": "l2.end", "pos": [100.0, 60.0], "fixed": false},
        {"id": "l3.end", "pos": [0.0, 60.0], "fixed": false},
    ]);
    let curves = json!([
        {"id": "l1", "type": "line", "a": 1, "b": 2, "construction": false},
        {"id": "l2", "type": "line", "a": 2, "b": 3, "construction": false},
        {"id": "l3", "type": "line", "a": 3, "b": 4, "construction": false},
        {"id": "l4", "type": "line", "a": 4, "b": 1, "construction": false},
    ]);
    let sketch = json!({"points": points, "curves": curves, "constraints": [], "counters": {"l": 4}});
    let features = json!([
        {"id": 1, "name": "Base", "suppressed": false, "type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": sketch},
        {"id": 2, "name": "BaseFlange1", "suppressed": false, "type": "sheet_base", "sketch": 1, "profiles": {"type": "all"}, "rule": "R1"},
        {"id": 3, "name": "EdgeFlange1", "suppressed": false, "param_names": ["d1", "d2"], "edge_names": ["base:l1:top"],
         "type": "sheet_flange", "edges": [[50.0, 0.0, 1.0]], "height": "20", "angle": "90 deg", "position": "inside"},
        {"id": 4, "name": "Hem1", "suppressed": false, "param_names": ["d3", "d4"], "edge_names": ["F3.0:far:top"],
         "type": "sheet_hem", "edges": [[50.0, 1.0, 20.0]], "length": "8", "gap": "1 mm"},
        {"id": 5, "name": "Hem2", "suppressed": true, "param_names": ["d5"], "edge_names": ["F3.0:side0:top", "F3.0:side1:bottom"],
         "type": "sheet_hem", "edges": [[0.0, 1.0, 10.0], [100.0, 0.0, 10.0]], "length": "8"},
    ]);
    let rule = json!({
        "name": "R1", "thickness": "1 mm", "k_factor": "0.44", "bend_radius": "1 mm", "relief_width": "Thickness", "relief_depth": "Thickness * 0.5",
        "corner_relief": "Thickness * 4.0", "corner_relief_shape": "notch", "hem_gap": "0.01 mm", "gap": "Thickness",
    });
    json!({
        "format": "solidcraft/55", "format_pending": MAINS_PENDING, "name": "Bracket", "units": "mm", "params": [], "features": features, "next_id": 6,
        "sheet": {"rules": [rule], "active": "R1"},
    })
}

/// A flange and a hem main saved by the sheet's own names for their edges open with each pick by
/// the model's name for that edge (format pending sheet-edge-names): the flange's
/// `F2:side:l1|F2:top`, where the base flange's top meets its rim on `l1`, and the hem's
/// `F3:far:F2:side:l1|F3:top:F2:side:l1`, where the flange's far rim meets its top. The part
/// rebuilds with no errors, as main built it.
#[test]
fn a_flange_and_a_hem_main_saved_rebuild_on_their_edges() {
    let doc = solidcraft_doc::Document::from_json(&saved_by_main().to_string()).unwrap();
    let names = |id: u64| doc.feature(id).map(|f| f.edge_names.clone()).unwrap_or_default();
    assert_eq!(names(3), ["F2:side:l1|F2:top"]);
    assert_eq!(names(4), ["F3:far:F2:side:l1|F3:top:F2:side:l1"]);
    // `side0` was at the start of the edge as the sheet ran it, with the base's material on its
    // left seen from the top (counterclockwise: the front edge from x = 0 to 100); the model's end
    // rims are named from the bend's anchor, which runs it the other way, `end0` at its start (x =
    // 100). So `side0` is `end1` and `side1` is `end0`.
    assert_eq!(names(5), ["F3:end1:F2:side:l1|F3:top:F2:side:l1", "F3:bottom:F2:side:l1|F3:end0:F2:side:l1"]);
    let mut s = crate::session_new(doc);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().map(|r| (&r.name, &r.error)).collect::<Vec<_>>());
    // The flange's bend has its inside, radius R = 1, on the base's top, and its outer face lies on
    // the front edge (inside: 20 high from the outer virtual sharp, at y = z = 0): the base is cut
    // back by R + T = 2 to y = 2…60, 58 x 100 x 1 = 5800; the bend is a quarter ring, π/4 · (2² −
    // 1²) · 100 = 75π; the leg runs from z = R + T = 2 to 20 at y = 0…1, 18 x 100 x 1 = 1800. The
    // hem's gap opens as twice main's (format pending sheet-hem-gap), so its bend's inner radius is
    // 1, as main had it: half a ring over the flange's outer face from its top at z = 20, π/2 · (2²
    // − 1²) · 100 = 150π, and its leg the length less that radius and the thickness, 8 − 2 = 6,
    // 6 x 100 x 1 = 600. In all 8200 + 225π = 8906.858.
    let want = 5800.0 + 1800.0 + 600.0 + 225.0 * PI;
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    // The flange as the hem found it: its end rim at x = 0, mid-leg, is `end1`, the one at x = 100
    // `end0`, and the edges the suppressed hem's names name lie where main's `side0` on the top
    // (y = 1) and `side1` on the bottom (y = 0) did.
    let before = s.model.state_before(4);
    let body = before.bodies.first().unwrap();
    for (x, end) in [(0.0, "end1"), (100.0, "end0")] {
        assert_eq!(solidcraft_doc::naming::face_name_at_body(body, Vec3::new(x, 0.5, 12.0)), Some(format!("F3:{end}:F2:side:l1")), "x = {x}");
    }
    let edges = solidcraft_doc::naming::edge_names(body);
    for (name, near) in [
        ("F3:far:F2:side:l1|F3:top:F2:side:l1", Vec3::new(50.0, 1.0, 20.0)),
        ("F3:end1:F2:side:l1|F3:top:F2:side:l1", Vec3::new(0.0, 1.0, 10.0)),
        ("F3:bottom:F2:side:l1|F3:end0:F2:side:l1", Vec3::new(100.0, 0.0, 10.0)),
    ] {
        assert!(edges.iter().any(|n| n == name), "{name} is no edge's name: {edges:?}");
        let hit = solidcraft_doc::naming::locate_edge(body, name, near).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(hit.on_point, "{name} is not at {near:?}: {hit:?}");
    }
}

/// The volume of `saved_by_main`'s part as it rebuilds (see
/// `a_flange_and_a_hem_main_saved_rebuild_on_their_edges`): 8200 + 225π.
fn mains_part() -> f64 {
    5800.0 + 1800.0 + 600.0 + 225.0 * PI
}

/// Holes main saved on the faces of a sheet by their numbers among the faces the sheet's feature
/// made (`F2:face:1`, as `kc/560-hole-through-a-sheet-metal-base`, `kc/955-…-rim` and
/// `kc/1280-…-flange` were saved) open on the faces their saved points lie on: a sheet feature
/// names its faces after what made each now, and numbers none. Through the base's bottom (z = 0)
/// at (30, 30), 5 across: π · 2.5² · 1; 10 deep into the back rim (y = 60) mid-thickness, 0.6
/// across: π · 0.3² · 10; through the flange's leg from its outside (y = 0) at x = 30, z = 8,
/// clear of its bend (z < 2) and the hem (z > 14), 4 across: π · 2² · 1. A name of the base's
/// whose point lies on the flange is no face of the base's there, and asks for it again.
#[test]
fn holes_main_saved_on_a_sheets_numbered_faces_open_on_those_faces() {
    let mut design = saved_by_main();
    let hole = |id: u64, name: &str, face: &str, position: [f64; 3], direction: [f64; 3], diameter: &str, depth: Option<&str>| {
        let mut f = json!({
            "id": id, "name": name, "suppressed": false, "type": "hole", "param_names": [format!("d{id}")], "hole": {"type": "simple"},
            "diameter": diameter, "direction": direction, "position": position, "face_names": [face],
        });
        if let Some(depth) = depth {
            f["depth"] = json!(depth);
            f["param_names"] = json!([format!("d{id}"), format!("d{}", id + 10)]);
        }
        f
    };
    if let Some(features) = design["features"].as_array_mut() {
        features.extend([
            hole(6, "Hole1", "F2:face:1", [30.0, 30.0, 0.0], [0.0, 0.0, 1.0], "5", None),
            hole(7, "Hole2", "F2:face:4", [50.0, 60.0, 0.5], [0.0, -1.0, 0.0], "0.6", Some("10")),
            hole(8, "Hole3", "F3:face:6", [30.0, 0.0, 8.0], [0.0, 1.0, 0.0], "4", None),
            hole(9, "Hole4", "F2:face:0", [70.0, 0.0, 8.0], [0.0, 1.0, 0.0], "4", None),
        ]);
    }
    design["next_id"] = json!(10);
    let doc = solidcraft_doc::Document::from_json(&design.to_string()).unwrap();
    let mut s = crate::session_new(doc);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (&r.name, e))).collect();
    assert!(errors.len() == 1 && errors[0].1.contains("`F2:face:0`"), "{errors:?}");
    let want = mains_part() - PI * (2.5 * 2.5 + 0.3 * 0.3 * 10.0 + 2.0 * 2.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
}

/// Holes main saved on a face of a sheet by its number among the faces the sheet's feature made,
/// with the faces around it (`F2:face:1#[F6:face:4,F6:face:5]`, as 0.42.0 to 0.44.1 saved a hole
/// on a face that earlier holes had cut, #18807), open on the face their saved points lie on: the
/// neighbours are named by numbers no face has now, so the point decides. Through the base's
/// bottom (z = 0), 1 thick: two holes 5 across at (30, 30) and (60, 30), and one 3 across at
/// (20, 45), left of both, as the issue's failing hole was: π · (2.5² + 2.5² + 1.5²) · 1. A name of
/// the base's whose point lies on the flange is no face of the base's there, and asks for it again.
#[test]
fn holes_saved_on_a_sheets_numbered_face_with_its_neighbours_open_on_that_face() {
    let mut design = saved_by_main();
    let hole = |id: u64, name: &str, face: &str, position: [f64; 3], direction: [f64; 3], diameter: &str| {
        json!({
            "id": id, "name": name, "suppressed": false, "type": "hole", "param_names": [format!("d{id}")], "hole": {"type": "simple"},
            "diameter": diameter, "direction": direction, "position": position, "face_names": [face],
        })
    };
    if let Some(features) = design["features"].as_array_mut() {
        features.extend([
            hole(6, "Hole1", "F2:face:1", [30.0, 30.0, 0.0], [0.0, 0.0, 1.0], "5"),
            hole(7, "Hole2", "F2:face:1#[F6:face:4,F6:face:5]", [60.0, 30.0, 0.0], [0.0, 0.0, 1.0], "5"),
            hole(8, "Hole3", "F2:face:1#[F6:face:4,F6:face:5,F7:face:6,F7:face:7]", [20.0, 45.0, 0.0], [0.0, 0.0, 1.0], "3"),
            hole(9, "Hole4", "F2:face:0#[F2:face:2,F2:face:3]", [70.0, 0.0, 8.0], [0.0, 1.0, 0.0], "4"),
        ]);
    }
    design["next_id"] = json!(10);
    let doc = solidcraft_doc::Document::from_json(&design.to_string()).unwrap();
    let mut s = crate::session_new(doc);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (&r.name, e))).collect();
    assert!(errors.len() == 1 && errors[0].0 == "Hole4" && errors[0].1.contains("no longer exists as it was picked"), "{errors:?}");
    let want = mains_part() - PI * (2.5 * 2.5 + 2.5 * 2.5 + 1.5 * 1.5);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
}

/// A fillet main saved on edges between faces of a sheet feature, each by its number among the
/// faces the feature made (#6974's `F3:face:7|F3:face:8`), rounds the edges its saved points lie
/// on: a sheet feature names its faces after what made each now, and numbers none. `saved_by_main`
/// without its hems: the edge flange's two top corners, through its thickness at x = 0 and 100, z
/// = 20, rounded 8: the base 5800, the bend 75π and the leg 1800, less 2 · 8² · (1 − π/4) · 1. A
/// name whose point lies on no edge between the flange's faces (the base's back corner) asks for
/// it again.
#[test]
fn a_fillet_main_saved_on_a_flanges_numbered_faces_rounds_those_edges() {
    let mut design = saved_by_main();
    let fillet = |id: u64, name: &str, edges: &[(&str, [f64; 3])]| {
        json!({
            "id": id, "name": name, "suppressed": false, "type": "fillet", "param_names": [format!("d{id}")], "radius": "8 mm",
            "edge_names": edges.iter().map(|(n, _)| *n).collect::<Vec<_>>(), "edges": edges.iter().map(|(_, p)| *p).collect::<Vec<_>>(),
        })
    };
    if let Some(features) = design["features"].as_array_mut() {
        features.retain(|f| f["type"] != "sheet_hem");
        features.extend([
            fillet(6, "Fillet1", &[("F3:face:7|F3:face:8", [0.0, 0.5, 20.0]), ("F3:face:8|F3:face:9", [100.0, 0.5, 20.0])]),
            fillet(7, "Fillet2", &[("F3:face:1|F3:face:2", [100.0, 60.0, 0.5])]),
        ]);
    }
    design["next_id"] = json!(8);
    let doc = solidcraft_doc::Document::from_json(&design.to_string()).unwrap();
    let mut s = crate::session_new(doc);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (&r.name, e))).collect();
    assert!(errors.len() == 1 && errors[0].0 == "Fillet2" && errors[0].1.contains("`F3:face:1|F3:face:2`"), "{errors:?}");
    let want = 5800.0 + 1800.0 + 75.0 * PI - 2.0 * 64.0 * (1.0 - PI / 4.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
}

/// A part main mirrored once its flange and hem were on (`kc/3353-mirrored-sheet-body-keeps-its-
/// flat-pattern`) rebuilds both copies whole: the flange's and the hem's edges were picked on the
/// one sheet there was before the mirror (format pending sheet-edge-names). Mirrored in YZ, the
/// copy lies at x = −100…0: twice the part's metal.
#[test]
fn a_part_main_mirrored_after_its_flanges_rebuilds_both_copies() {
    let mut design = saved_by_main();
    design["features"][1]["body_names"] = json!(["Body1"]);
    if let Some(features) = design["features"].as_array_mut() {
        features.push(json!({
            "id": 6, "name": "Mirror1", "suppressed": false, "type": "mirror", "plane": {"type": "origin", "name": "YZ"},
            "bodies": ["Body1"], "body_names": ["Body1 (2)"], "features": [],
        }));
    }
    design["next_id"] = json!(7);
    let doc = solidcraft_doc::Document::from_json(&design.to_string()).unwrap();
    assert_eq!(doc.feature(3).map(|f| f.edge_names.clone()).unwrap_or_default(), ["F2:side:l1|F2:top"]);
    let mut s = crate::session_new(doc);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().map(|r| (&r.name, &r.error)).collect::<Vec<_>>());
    assert_eq!(s.model.state().bodies.len(), 2);
    let want = 2.0 * mains_part();
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
}

/// Without the upgrade (the design says it has it already), the flange's saved name is no edge's
/// and it asks for its edge to be picked again: the names are what the upgrade changes.
#[test]
fn a_flange_main_saved_without_the_upgrade_asks_for_its_edge() {
    let mut design = saved_by_main();
    if let Some(pending) = design["format_pending"].as_array_mut() {
        pending.push(json!("sheet-edge-names"));
    }
    let doc = solidcraft_doc::Document::from_json(&design.to_string()).unwrap();
    assert_eq!(doc.feature(3).map(|f| f.edge_names.clone()).unwrap_or_default(), ["base:l1:top"]);
    let s = crate::session_new(doc);
    let error = s.model.result(3).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("`base:l1:top`"), "{error}");
}

/// #25583: a v57 design with sheet-metal parts in multiple components migrates legacy `base:lN:top`
/// edge-flange names for every component's sheet (and any later hem on an earlier component), so
/// both components rebuild without errors regardless of component order.
#[test]
fn multi_component_sheet_flanges_rebuild_for_every_component() {
    let rect_sketch = |id: u64, name: &str, comp: u64, x0: f64| {
        let points = json!([
            {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
            {"id": "p1", "pos": [x0, 0.0], "fixed": false},
            {"id": "p2", "pos": [x0 + 100.0, 0.0], "fixed": false},
            {"id": "p3", "pos": [x0 + 100.0, 60.0], "fixed": false},
            {"id": "p4", "pos": [x0, 60.0], "fixed": false},
        ]);
        let curves = json!([
            {"id": "l1", "type": "line", "a": 1, "b": 2, "construction": false},
            {"id": "l2", "type": "line", "a": 2, "b": 3, "construction": false},
            {"id": "l3", "type": "line", "a": 3, "b": 4, "construction": false},
            {"id": "l4", "type": "line", "a": 4, "b": 1, "construction": false},
        ]);
        json!({
            "id": id, "name": name, "suppressed": false, "type": "sketch", "component": comp,
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": points, "curves": curves, "constraints": [], "counters": {"l": 4, "p": 4}}
        })
    };
    let part = |comp: u64, x0: f64, ids: [u64; 4], body: &str| {
        [
            rect_sketch(ids[0], &format!("Sketch{comp}"), comp, x0),
            json!({
                "id": ids[1], "name": format!("BaseFlange{comp}"), "suppressed": false, "type": "sheet_base",
                "component": comp, "sketch": ids[0], "profiles": {"type": "all"}, "rule": "R1", "body_names": [body]
            }),
            json!({
                "id": ids[2], "name": format!("EdgeFlange{}_1", comp), "suppressed": false, "type": "sheet_flange",
                "component": comp, "edges": [[x0 + 50.0, 0.0, 1.0]], "edge_names": ["base:l1:top"],
                "height": "20", "angle": "90 deg", "position": "inside"
            }),
            json!({
                "id": ids[3], "name": format!("EdgeFlange{}_2", comp), "suppressed": false, "type": "sheet_flange",
                "component": comp, "edges": [[x0 + 50.0, 60.0, 1.0]], "edge_names": ["base:l3:top"],
                "height": "20", "angle": "90 deg", "position": "inside"
            }),
        ]
    };
    let rule = json!({
        "name": "R1", "thickness": "1 mm", "k_factor": "0.44", "bend_radius": "1 mm", "relief_width": "Thickness", "relief_depth": "Thickness * 0.5",
        "corner_relief": "Thickness * 4.0", "corner_relief_shape": "notch", "hem_gap": "0.01 mm", "gap": "Thickness",
    });

    // Both A-then-B and B-then-A orders rebuild all flanges cleanly.
    for reversed in [false, true] {
        let mut features: Vec<Value> = Vec::new();
        let a = part(1, 0.0, [3, 4, 5, 6], "Body1");
        let b = part(7, 200.0, [9, 10, 11, 12], "Body2");
        if reversed {
            features.extend(b);
            features.extend(a);
        } else {
            features.extend(a);
            features.extend(b);
        }
        // A hem on Component A's first flange added after both base flanges exist.
        features.push(json!({
            "id": 13, "name": "HemA", "suppressed": false, "type": "sheet_hem", "component": 1,
            "edges": [[50.0, 1.0, 20.0]], "edge_names": ["F5.0:far:top"], "length": "8", "gap": "1 mm"
        }));
        let design = json!({
            "format": "solidcraft/57",
            "name": "TwoParts",
            "units": "mm",
            "params": [],
            "components": [
                {"id": 1, "name": "A", "parent": 0},
                {"id": 7, "name": "B", "parent": 0}
            ],
            "features": features,
            "next_id": 14,
            "sheet": {"rules": [rule], "active": "R1"},
        });
        let doc = solidcraft_doc::Document::from_json(&design.to_string()).unwrap();
        let names = |id: u64| doc.feature(id).map(|f| f.edge_names.clone()).unwrap_or_default();
        assert_eq!(names(5), ["F4:side:l1|F4:top"], "reversed={reversed}");
        assert_eq!(names(6), ["F4:side:l3|F4:top"], "reversed={reversed}");
        assert_eq!(names(11), ["F10:side:l1|F10:top"], "reversed={reversed}");
        assert_eq!(names(12), ["F10:side:l3|F10:top"], "reversed={reversed}");
        assert_eq!(names(13), ["F5:far:F4:side:l1|F5:top:F4:side:l1"], "reversed={reversed}");
        let mut s = crate::session_new(doc);
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (&r.name, e))).collect();
        assert!(errors.is_empty(), "reversed={reversed}: {errors:?}");
        assert_eq!(s.model.state().bodies.len(), 2);
        // Each 100 x 60 base with two 20 mm flanges (R = 1, T = 1): flat base 56x100 = 5600,
        // two legs 2x18x100 = 3600, two quarter bends 2x75π = 150π; plus HemA on part A (600 + 150π).
        let want = 2.0 * (5600.0 + 3600.0 + 150.0 * PI) + 600.0 + 150.0 * PI;
        assert!(rel(volume(&mut s), want) < 1e-6, "reversed={reversed}: {} vs {want}", volume(&mut s));
    }
}
