//! Edges picked for a surface feature, found again after a change before it: silent when they are
//! certainly the edges picked, said in the feature's result when they may not be (#37158). The
//! edge used is the one the name gives either way, as before.
//!
//! The free edges of a sheet with one face share a name and are numbered along the axis their
//! middles spread widest on, so each case works out which edge has the picked one's number. A sheet
//! built from a sketch names them by their place around its rim (#40131), which finds the edge
//! picked where a number doesn't: `numbered` gives a design the names it had before. A patch of a
//! sketch names its edges by the sketch curves they run along (#37049), and so are named the walls
//! Thicken makes on them.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::Document;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn set(s: &mut Session, name: &str, value: &str) {
    let r = run(s, "parameters.change", json!({"name": name, "expression": value}));
    assert_eq!(r["errors"], json!([]), "{name} = {value}: {r}");
}

/// What feature `name` warns of now, empty for nothing.
fn said(s: &mut Session, name: &str) -> String {
    let r = run(s, "timeline.inspect", json!({"feature": name}));
    assert!(r["error"].is_null(), "{r}");
    r["warning"].as_str().unwrap_or_default().to_string()
}

/// The box of body `name`: its low corner, then its high one.
fn bounds(s: &mut Session, name: &str) -> [f64; 6] {
    let m = run(s, "inspect.measure", json!({}));
    let b = m["bodies"].as_array().and_then(|all| all.iter().find(|b| b["name"] == name)).cloned().unwrap_or_default();
    std::array::from_fn(|i| b["bbox"][if i < 3 { "min" } else { "max" }][i % 3].as_f64().unwrap_or(f64::NAN))
}

fn assert_bounds(s: &mut Session, name: &str, want: [f64; 6]) {
    let got = bounds(s, name);
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{name}: {got:?}, not {want:?}");
}

fn saved_and_opened(s: &Session, change: impl FnOnce(&mut Value)) -> Session {
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    change(&mut saved);
    Session::new(Document::from_json(&saved.to_string()).unwrap())
}

/// An upright sheet W wide (100) and H high (60) standing at height z0 (0), from (0, 0, z0).
fn upright(s: &mut Session) {
    for (name, value) in [("W", "100 mm"), ("H", "60 mm"), ("z0", "0 mm")] {
        run(s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(s, "sketch.create", json!({"plane": "XY", "offset": "z0", "name": "Foot"}));
    let made = run(s, "sketch.line", json!({"points": [[0, 0], ["W", 0]]}));
    run(s, "sketch.finish", json!({}));
    let curves = made["created"]["curves"].clone();
    run(s, "surface.extrude", json!({"sketch": "Foot", "curves": curves, "distance": "H", "body_name": "Sheet"}));
}

/// The upright sheet, 10 mm added past its top edge.
fn extended() -> Session {
    let mut s = Session::default();
    upright(&mut s);
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[50, 0, 60]], "distance": "10 mm"}));
    assert_eq!(said(&mut s, "Extend1"), "");
    s
}

/// `s` saved with its last feature's one pick named by its number `k`, as releases before rims had
/// names (0.77.0) save it, and opened.
fn numbered(s: &Session, k: usize) -> Session {
    saved_and_opened(s, |doc| {
        without_the_mark(doc);
        let f = doc["features"].as_array_mut().unwrap().last_mut().unwrap();
        let name = f["edge_names"][0].as_str().unwrap();
        let name =
            name.split_once("#[rim:").map_or_else(|| name.split('|').find(|part| !part.contains(":along:")).unwrap(), |(face, _)| face).to_string();
        f["edge_names"] = json!([format!("{name}~{k}")]);
        f.as_object_mut().unwrap().remove("numbered_edges");
    })
}

/// `doc` with its patches numbering their edges by where they lie, as releases up to 0.78.0 saved them.
fn without_the_mark(doc: &mut Value) {
    for feature in doc["features"].as_array_mut().unwrap() {
        feature.as_object_mut().unwrap().remove("edges_along");
    }
}

const FLIPPED: &str = "may be on a different edge than was picked: [50, 0, 60] (now the edge through [100, 0, 70]); check it, or pick it again";

/// Moved or stretched, the sheet carries the pick with it onto the top edge: nothing is said, and
/// the 10 mm are at the top.
#[test]
fn a_sheet_moved_or_stretched_says_nothing() {
    let mut s = extended();
    for (w, h, z0) in [(100.0, 60.0, 20.0), (100.0, 60.0, 60.0), (200.0, 60.0, 0.0), (70.0, 60.0, 5.0), (100.0, 99.0, 0.0), (100.0, 30.0, -40.0)] {
        // Wide, high, placed: the sheet stays wider than high at every step.
        set(&mut s, "H", "20 mm");
        set(&mut s, "W", &format!("{w} mm"));
        set(&mut s, "H", &format!("{h} mm"));
        set(&mut s, "z0", &format!("{z0} mm"));
        assert_eq!(said(&mut s, "Extend1"), "", "{w} by {h} at {z0}");
        assert_bounds(&mut s, "Sheet", [0.0, 0.0, z0, w, 0.0, z0 + h + 10.0]);
    }
}

/// The area of body `name`.
fn area_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let b = m["bodies"].as_array().and_then(|all| all.iter().find(|b| b["name"] == name)).cloned().unwrap_or_default();
    b["area_mm2"].as_f64().unwrap_or(f64::NAN)
}

/// A block B, W wide (40), 30 deep and `high` high, from the origin.
fn block(high: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 30, "height": high, "corner": [0, 0, 0], "body_name": "B"}));
    s
}

/// #45351: a boundary surface between a front and a back edge of a block 10 high goes on between them when
/// the block is narrower. Picked at the middle, the edges have their old picks on the block's corners at
/// 20 mm, and picked at a quarter at 10 mm: there it went to an edge beside the back one, in silence.
#[test]
fn a_boundary_surface_on_a_block_keeps_its_edges_where_their_picks_land_on_corners() {
    for x in [20.0, 10.0] {
        for (front, back) in [(0.0, 0.0), (0.0, 10.0), (10.0, 0.0), (10.0, 10.0)] {
            let mut s = block(10.0);
            let u = json!([{"edges": [[x, 0, front]], "body": "B"}, {"edges": [[x, 30, back]], "body": "B"}]);
            run(&mut s, "surface.boundary", json!({"u": u, "body_name": "S", "name": "Across"}));
            let rise: f64 = back - front;
            for w in [40.0, 30.0, 20.0, 19.95, 15.0, 10.0, 40.0] {
                set(&mut s, "W", &format!("{w} mm"));
                let (got, want) = (area_of(&mut s, "S"), w * (900.0 + rise * rise).sqrt());
                assert!((got - want).abs() < 1e-6, "picked at {x}, from {front} to {back}, {w} wide: {got}, not {want}");
                assert_eq!(said(&mut s, "Across"), "", "picked at {x}, {w} wide");
            }
        }
    }
}

/// #45351: a patch on a block's four top edges, which failed at 20 mm ("the edges do not form a closed
/// loop"), also with one edge that has a continuity of its own.
#[test]
fn a_patch_on_a_blocks_edges_keeps_them_where_their_picks_land_on_corners() {
    let edges = json!([[20, 0, 10], [40, 15, 10], [20, 30, 10], [0, 15, 10]]);
    for continuity in [json!({}), json!({"edges": [{"edge": [20, 30, 10], "g": "g0"}]})] {
        let mut s = block(10.0);
        run(&mut s, "surface.patch", json!({"body": "B", "body_name": "S", "edges": edges, "continuity": continuity}));
        for w in [40.0, 30.0, 20.0, 15.0, 10.0, 40.0] {
            set(&mut s, "W", &format!("{w} mm"));
            let got = area_of(&mut s, "S");
            assert!((got - 30.0 * w).abs() < 1e-6, "{continuity}, {w} wide: {got}");
        }
    }
}

/// On a plate 0.02 thin, thinner than a pick is exact, the middle of an edge is still that edge's: from
/// the front bottom edge to the back top one.
#[test]
fn the_middle_of_a_thin_plates_edge_is_not_the_edge_beside_it() {
    let mut s = block(0.02);
    let u = json!([{"edges": [[20, 0, 0]], "body": "B"}, {"edges": [[20, 30, 0.02]], "body": "B"}]);
    run(&mut s, "surface.boundary", json!({"u": u, "body_name": "S"}));
    for w in [40.0, 20.0, 10.0] {
        set(&mut s, "W", &format!("{w} mm"));
        assert_bounds(&mut s, "S", [0.0, 0.0, 0.0, w, 30.0, 0.02]);
        assert!((area_of(&mut s, "S") - w * (900.0_f64 + 0.0004).sqrt()).abs() < 1e-6, "{w}");
    }
}

/// A pick made on a corner stays on the edge the surface was built on, whichever the name is of. At the
/// foot of a half round the name is the upright edge's and the surface is built on the half circle,
/// 1480.080 mm2; on the upright edge it is 915.492.
#[test]
fn a_boundary_surface_picked_on_a_corner_is_built_as_before() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [-10, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 15, "body_name": "B"}));
    for (z, want) in [(0.0, 1480.080), (7.5, 915.492)] {
        let u = json!([{"point": [90, 70, -60]}, {"edges": [[-10, 0, z]], "body": "B"}]);
        run(&mut s, "surface.boundary", json!({"u": u, "body_name": format!("S{z}")}));
        let got = area_of(&mut s, &format!("S{z}"));
        assert!((got - want).abs() < 1e-2, "at {z}: {got}");
    }
}

/// An extension picked where the seam between two faces of a sheet meets its rim is of the rim, also when
/// the sheet changes: only a free edge can be extended. The name of this pick is the seam's. A straight
/// side L long (20) and a quarter round of radius 10, 12 high, each 5 higher.
#[test]
fn an_extension_picked_where_two_faces_meet_the_rim_stays_on_the_rim() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "K"}));
    let line = run(&mut s, "sketch.line", json!({"points": [["-L", 0], [0, 0]]}))["created"]["curves"][0].clone();
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 10], "start": [0, 0], "end": [10, 10]}))["created"]["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "K", "curves": [line, arc], "distance": 12, "body_name": "S"}));
    run(&mut s, "surface.extend", json!({"body": "S", "edges": [[0, 0, 12]], "distance": 5, "name": "Up"}));
    for l in [20.0, 30.0] {
        set(&mut s, "L", &format!("{l} mm"));
        let (got, want) = (area_of(&mut s, "S"), 17.0 * (l + 5.0 * std::f64::consts::PI));
        assert!((got - want).abs() < 1e-6, "{l} long: {got}, not {want}");
        assert_eq!(said(&mut s, "Up"), "", "{l} long");
    }
}

/// Wider than high, the edges are numbered left, bottom, top, right; higher than wide, bottom,
/// left, right, top. So past 100 mm the top edge's number is the right-hand edge's. By its place
/// around the rim the top edge is found, 100 by 140 and 10 mm above. A design saved that high with the
/// number extends the right-hand edge as before (to x = 110), and the extension says so, also when
/// the design is saved and opened again. Back below, it says nothing.
#[test]
fn an_extension_whose_edge_number_went_to_another_edge_says_so() {
    let mut s = extended();
    set(&mut s, "H", "140 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 150.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    let mut s = numbered(&s, 3);
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 110.0, 0.0, 140.0]);
    assert_eq!(said(&mut s, "Extend1"), FLIPPED);
    let mut again = saved_and_opened(&s, |_| {});
    set(&mut again, "H", "141 mm");
    assert_eq!(said(&mut again, "Extend1"), FLIPPED.replace("70]", "70.5]"));
    set(&mut s, "H", "60 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 70.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
}

/// Narrowed to 50 mm the sheet is higher than wide, so the number is the right-hand edge's, and
/// the pick lies on that edge's very end. Lying on it there is no proof: the corner is on the top
/// edge as well, which its place around the rim finds.
#[test]
fn a_pick_left_at_a_corner_is_not_taken_for_its_edge() {
    let mut s = extended();
    set(&mut s, "W", "50 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 50.0, 0.0, 70.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    let mut s = numbered(&s, 3);
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 60.0, 0.0, 60.0]);
    assert_eq!(said(&mut s, "Extend1"), "may be on a different edge than was picked: [50, 0, 60]; check it, or pick it again");
}

/// A design saved before places were kept has only the names. On opening, the edge its number gives
/// is named by its place around the rim, so it stays the top edge past 100 mm, with nothing said.
#[test]
fn a_design_saved_without_places_builds_as_it_did() {
    let s = extended();
    let mut old = saved_and_opened(&s, |doc| {
        for feature in doc["features"].as_array_mut().unwrap() {
            let feature = feature.as_object_mut().unwrap();
            if feature.remove("edge_refs").is_some() {
                feature.insert("edge_names".into(), json!(["F2:side:l1~3"]));
            }
        }
    });
    assert!(kept(&old, "Extend1").1[0].contains("#[rim:4:base]"));
    set(&mut old, "H", "140 mm");
    assert_bounds(&mut old, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 150.0]);
    assert_eq!(said(&mut old, "Extend1"), "");
    // An edit of something else has no place to keep, and keeps none.
    run(&mut old, "timeline.edit", json!({"feature": "Extend1", "set": {"distance": "5 mm"}}));
    let refs = |s: &Session| s.doc.features.iter().find(|f| f.name == "Extend1").unwrap().edge_refs.clone();
    assert!(refs(&old).is_empty());
    run(&mut old, "timeline.edit", json!({"feature": "Extend1", "set": {"edges": [[50, 0, 140]]}}));
    assert_eq!(refs(&old).len(), 1);
    set(&mut old, "H", "60 mm");
    // Numbered fourth when picked, which is the right-hand edge again: the rim gives the top.
    assert_bounds(&mut old, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 65.0]);
    assert_eq!(said(&mut old, "Extend1"), "");
}

/// An edit that leaves the pick alone keeps the place with the name, so the warning of a pick held by
/// its number stays; the edge picked again is kept where it is now, and the warning goes.
#[test]
fn an_edit_keeps_the_place_until_the_edge_is_picked_again() {
    let mut s = extended();
    let refs = |s: &Session| s.doc.features.iter().find(|f| f.name == "Extend1").unwrap().edge_refs.clone();
    // The heights of the sheet's box and how far along x the edge runs, to 1e-6.
    let place = |s: &Session| refs(s).iter().map(|r| [r.min.z, r.max.z, r.dir.x.abs()].map(|v| (v * 1e6).round() / 1e6)).collect::<Vec<_>>();
    let picked = refs(&s);
    assert_eq!(place(&s), [[0.0, 60.0, 1.0]]);
    set(&mut s, "H", "140 mm");
    let old = numbered(&s, 3);
    for (mut s, warned) in [(s, ""), (old, FLIPPED)] {
        run(&mut s, "timeline.edit", json!({"feature": "Extend1", "set": {"distance": "5 mm"}}));
        assert_eq!(refs(&s), picked);
        assert_eq!(said(&mut s, "Extend1"), warned);
        // The saved point sent again means the pick's own edge: its name, its place and the warning stay.
        run(&mut s, "timeline.edit", json!({"feature": "Extend1", "set": {"edges": [[50, 0, 60]]}}));
        assert_eq!(refs(&s), picked);
        assert_eq!(said(&mut s, "Extend1"), warned);
        run(&mut s, "timeline.edit", json!({"feature": "Extend1", "set": {"edges": [[50, 0, 140]]}}));
        assert_eq!(place(&s), [[0.0, 140.0, 1.0]]);
        assert_eq!(said(&mut s, "Extend1"), "");
        assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 145.0]);
    }
}

/// A flat sheet 60 deep and `W` wide (100) with a step at `N` (40): the riser, x = N from y = 30
/// to 60, extended by 5 mm. Its outline changes and the riser's place in the sheet's box with it,
/// so the riser is told from the other edges that run as it does. The edges by the x of their
/// middles: left (0), top (N/2), riser (N), bottom (W/2), tread ((N + W)/2), right (W).
#[test]
fn a_step_is_followed_while_it_is_the_nearest_edge_of_its_direction() {
    let build = || {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "100 mm"}));
        run(&mut s, "parameters.add", json!({"name": "N", "expression": "40 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], ["W", 0], ["W", 30], ["N", 30], ["N", 60], [0, 60]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "Outline", "body_name": "Sheet"}));
        run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[40, 45, 0]], "distance": "5 mm"}));
        s
    };
    let area = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["area_mm2"].as_f64().unwrap_or(f64::NAN);
    let mut s = build();
    // The riser moved to 44: third still. 100 * 30 + 44 * 30, and 5 * 30 past the riser.
    set(&mut s, "N", "44 mm");
    assert!((area(&mut s) - 4470.0).abs() < 1e-6);
    assert_eq!(said(&mut s, "Extend1"), "");
    // At 55 the riser is found by its place around the rim: 100 * 30 + 55 * 30 + 5 * 30.
    set(&mut s, "N", "55 mm");
    assert!((area(&mut s) - 4800.0).abs() < 1e-6);
    assert_eq!(said(&mut s, "Extend1"), "");
    // The bottom edge (50) is third and is extended by the number: 100 * 30 + 55 * 30 + 5 * 100. The
    // riser runs as the picked edge did and is nearer, so this is not it.
    let mut s = numbered(&s, 3);
    assert!((area(&mut s) - 5150.0).abs() < 1e-6);
    assert!(said(&mut s, "Extend1").contains("[40, 45, 0] (now the edge through [50, 0, 0])"));
    // The sheet widened: the pick is still on the riser.
    let mut s = build();
    set(&mut s, "W", "200 mm");
    assert_eq!(said(&mut s, "Extend1"), "");
    // Narrowed to 46 the riser is 6 from the right-hand side: 46 * 30 + 40 * 30 + 5 * 30.
    let mut s = build();
    set(&mut s, "W", "46 mm");
    assert!((area(&mut s) - 2730.0).abs() < 1e-6);
    assert_eq!(said(&mut s, "Extend1"), "");
    // At 45 its 5 mm end on that side, which leaves the tread no length: refused, as a new extension
    // there is. The sheet is deeper than wide, and the third edge by y is the left one, which
    // runs as the riser does: the pick is still on the riser, so this is not it.
    let narrowed = run(&mut s, "parameters.change", json!({"name": "W", "expression": "45 mm"}));
    assert!(narrowed["errors"].to_string().contains("collapsed line"), "{narrowed}");
    let mut s = numbered(&s, 3);
    assert_bounds(&mut s, "Sheet", [-5.0, 0.0, 0.0, 45.0, 60.0, 0.0]);
    assert!(said(&mut s, "Extend1").contains("[40, 45, 0] (now the edge through [0, 30, 0])"));
}

/// A boundary surface keeps its picks the same way: a strip from a sketched line at z = 200 to the
/// sheet's top edge.
#[test]
fn a_boundary_surface_through_another_edge_says_so() {
    let mut s = Session::default();
    upright(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "200 mm", "name": "Over"}));
    let made = run(&mut s, "sketch.line", json!({"points": [[0, 30], [100, 30]]}));
    run(&mut s, "sketch.finish", json!({}));
    let over = made["created"]["curves"].clone();
    let u = json!([{"sketch": "Over", "curves": over}, {"body": "Sheet", "edges": [[50, 0, 60]]}]);
    let made = run(&mut s, "surface.boundary", json!({"u": u, "body_name": "Strip"}));
    assert!(made["warning"].is_null(), "{made}");
    let feature = s.doc.features.last().unwrap().name.clone();
    set(&mut s, "H", "90 mm");
    assert_eq!(said(&mut s, &feature), "");
    assert_bounds(&mut s, "Strip", [0.0, 0.0, 90.0, 100.0, 30.0, 200.0]);
    set(&mut s, "H", "140 mm");
    assert_bounds(&mut s, "Strip", [0.0, 0.0, 140.0, 100.0, 30.0, 200.0]);
    assert_eq!(said(&mut s, &feature), "");
    // By its number, through the right-hand edge, which starts at z = 0.
    let mut s = numbered(&s, 3);
    assert_bounds(&mut s, "Strip", [0.0, 0.0, 0.0, 100.0, 30.0, 200.0]);
    assert_eq!(said(&mut s, &feature), FLIPPED);
}

/// A patch over the open top of a tube of four walls, L long (10), 6 wide and C high (3). Each wall
/// numbers its own two rims, so the patch follows the top at any height. With a name that finds no
/// edge the pick's point is used, as before: said once the tube is another size, silent while it is
/// as it was when picked.
#[test]
fn a_patch_says_when_a_name_finds_no_edge() {
    let mut s = Session::default();
    for (name, value) in [("L", "10 mm"), ("C", "3 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], ["L", 0], ["L", 6], [0, 6]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "R", "distance": "C", "body_name": "Walls"}));
    let edges = json!([[5, 0, 3], [10, 3, 3], [5, 6, 3], [0, 3, 3]]);
    run(&mut s, "surface.patch", json!({"edges": edges, "body": "Walls", "body_name": "Top"}));
    let kept = s.doc.features.iter().find(|f| f.name == "Patch1").unwrap();
    assert_eq!((kept.edge_names.len(), kept.edge_refs.iter().filter(|r| r.is_kept()).count()), (4, 4));
    let mut lost = saved_and_opened(&s, |doc| {
        let patch = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Patch1").unwrap();
        patch["edge_names"][0] = json!("F99:side:gone");
    });
    for c in ["20 mm", "5 mm", "3 mm"] {
        set(&mut s, "C", c);
        assert_eq!(said(&mut s, "Patch1"), "", "C = {c}");
    }
    run(&mut lost, "timeline.edit", json!({"feature": "Patch1", "set": {"continuity": {}}}));
    assert_eq!(said(&mut lost, "Patch1"), "");
    set(&mut lost, "L", "12 mm");
    assert_bounds(&mut lost, "Top", [0.0, 0.0, 3.0, 12.0, 6.0, 3.0]);
    assert_eq!(
        said(&mut lost, "Patch1"),
        "the edge picked is no longer found by its name, so the edge at the point is used: [5, 0, 3]; check it, or pick it again"
    );
}

/// A flat sheet inside `outline`, 100 by 60, with 10 mm added past its top edge at `pick`, whose sketch
/// then loses the sides `gone` and gets lines through `points`, their ids from m1 on.
fn redrawn(outline: &Value, pick: Value, gone: Value, points: &Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Outline", "body_name": "Sheet"}));
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [pick], "distance": "10 mm"}));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 70.0, 0.0]);
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    run(&mut s, "sketch.delete", json!({"entities": gone}));
    let ids: Vec<String> = (1..points.as_array().unwrap().len()).map(|k| format!("m{k}")).collect();
    run(&mut s, "sketch.line", json!({"points": points, "closed": false, "ids": ids}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// A corner added in the right-hand side leaves the top edge the line it was made from, and that edge is
/// extended, silently. With the corner in the top edge itself, that line is gone and the pick is on
/// no edge: refused, saying so, where its number would take the bottom edge.
#[test]
fn a_corner_added_to_the_rim_is_never_silent_on_another_side() {
    let outline = json!([[0, 0], [100, 0], [100, 60], [0, 60]]);
    let mut s = redrawn(&outline, json!([50, 60, 0]), json!(["l2"]), &json!([[100, 0], [110, 30], [100, 60]]));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 110.0, 70.0, 0.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    let mut s = redrawn(&outline, json!([50, 60, 0]), json!(["l3"]), &json!([[100, 60], [60, 90], [0, 60]]));
    let r = run(&mut s, "timeline.inspect", json!({"feature": "Extend1"}));
    let gone = "the edge picked at [50, 60, 0] no longer exists, because the sheet's outline changed; pick the edge again in Surface Extend";
    assert!(r["error"].as_str().is_some_and(|e| e.contains(gone)), "{r}");
}

/// All sides but the bottom drawn again, with one corner cut off less and another more: as many sides as
/// before, and the fourth from the bottom edge, the top edge before, is now the cut beside it. The line
/// of the top edge is gone, so no other edge has its name. A new top edge at the same place is
/// extended, as the pick lies on it and the sheet's box is the same. With the top 20 higher the pick is
/// on no edge: refused, saying so.
#[test]
fn a_side_drawn_again_is_not_taken_for_another() {
    let outline = json!([[0, 0], [100, 0], [100, 50], [70, 60], [0, 60]]);
    let sides = |top: i32| json!([[100, 0], [100, top], [30, top], [0, top - 10], [0, 0]]);
    let gone = || json!(["l2", "l3", "l4", "l5"]);
    let mut s = redrawn(&outline, json!([40, 60, 0]), gone(), &sides(60));
    assert_eq!(said(&mut s, "Extend1"), "");
    assert_eq!(bounds(&mut s, "Sheet")[4].round(), 70.0);
    let mut s = redrawn(&outline, json!([40, 60, 0]), gone(), &sides(80));
    let r = run(&mut s, "timeline.inspect", json!({"feature": "Extend1"}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("the edge picked at [40, 60, 0] no longer exists")), "{r}");
}

/// A sheet moved keeps its edges' places around the rim. A pipe of radius 1 along the top edge stays on
/// it when the sheet's body gets an offset and then becomes higher than wide, and so does an
/// extension made after a Move.
#[test]
fn a_moved_sheet_keeps_its_edges() {
    let mut s = Session::default();
    upright(&mut s);
    run(&mut s, "solid.pipe", json!({"path_body": "Sheet", "path_edges": [[50, 0, 60]], "diameter": 2, "operation": "new", "body_name": "Pipe"}));
    let offset = solidcraft_doc::rigid(cad_values::Vec3::new(7.0, -3.0, 11.0), cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0);
    s.doc_mut().body_offsets.insert("Sheet".into(), offset);
    s.refresh();
    for (h, z) in [(60, 71.0), (140, 151.0)] {
        set(&mut s, "H", &format!("{h} mm"));
        let (got, want) = (bounds(&mut s, "Pipe"), [7.0, -4.0, z - 1.0, 107.0, -2.0, z + 1.0]);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3), "{h}: {got:?}, not {want:?}");
        assert_eq!(said_last(&mut s), "");
    }
    let mut s = Session::default();
    upright(&mut s);
    run(&mut s, "solid.move", json!({"bodies": ["Sheet"], "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[0, 50, 60]], "distance": "10 mm"}));
    set(&mut s, "H", "140 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 0.0, 100.0, 150.0]);
    assert_eq!(said_last(&mut s), "");
}

/// The top edge of a box's side drawn as two lines is kept by the line under the pick, as it has no rim.
#[test]
fn a_pick_on_a_side_of_two_lines_keeps_its_line() {
    for (x, line) in [(5.0, "l1"), (15.0, "l2")] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [20, 0], [20, 10], [0, 10]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "body_name": "Box"}));
        strip(&mut s, "Box", [x, 0.0, 5.0], "40 mm", |s| run(s, "sketch.line", json!({"points": [[0, 0], [20, 0]]})));
        let name = s.doc.features.last().unwrap().edge_names[0].clone();
        assert!(name.contains(&format!(":side:{line}|")), "{name}");
    }
}

/// An edge that took the number but runs across the picked one is not it, however near the pick:
/// the pick in the middle of the top edge ends up on the right-hand edge itself once the sheet is
/// half as wide and then higher; a pick 0.1 from the corner stays within a pick's reach of it.
#[test]
fn an_edge_that_runs_across_the_picked_one_is_not_it() {
    let mut s = extended();
    set(&mut s, "W", "50 mm");
    set(&mut s, "H", "70 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 50.0, 0.0, 80.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    let mut s = numbered(&s, 3);
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 60.0, 0.0, 70.0]);
    assert_eq!(said(&mut s, "Extend1"), "may be on a different edge than was picked: [50, 0, 60]; check it, or pick it again");
    let mut s = Session::default();
    upright(&mut s);
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[99.9, 0, 60]], "distance": "10 mm"}));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 70.0]);
    set(&mut s, "H", "140 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 150.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    let mut s = numbered(&s, 3);
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 110.0, 0.0, 140.0]);
    assert!(said(&mut s, "Extend1").contains("[99.9, 0, 60]"));
}

/// A pick on the corner takes the right-hand edge and its name, so it is judged as any other: it stays
/// that edge by its place around the rim, while its number, the fourth, is the top edge's past 100 mm high.
#[test]
fn a_pick_on_a_corner_is_judged_by_the_edge_it_took() {
    let mut s = Session::default();
    upright(&mut s);
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[100, 0, 60]], "distance": "10 mm"}));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 110.0, 0.0, 60.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    set(&mut s, "H", "140 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 110.0, 0.0, 140.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    let mut s = numbered(&s, 4);
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 150.0]);
    assert!(said(&mut s, "Extend1").contains("[100, 0, 60] (now the edge through [50, 0, 140])"));
}

/// Upright walls H high (60) over a line through `points`, and a strip from the top of the wall at
/// x = 40, y from 0 to 30, to a line at x = -50, z = 300.
fn strip_from_walls(name: &str, value: &str, points: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "60 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
    let made = run(&mut s, "sketch.line", json!({"points": points}));
    run(&mut s, "sketch.finish", json!({}));
    let curves = made["created"]["curves"].clone();
    run(&mut s, "surface.extrude", json!({"sketch": "Foot", "curves": curves, "distance": "H", "body_name": "Walls"}));
    strip(&mut s, "Walls", [40.0, 15.0, 60.0], "300 mm", |s| run(s, "sketch.line", json!({"points": [[-50, 0], [-50, 30]]})));
    assert_bounds(&mut s, "Strip", [-50.0, 0.0, 60.0, 40.0, 30.0, 300.0]);
    s
}

/// A boundary surface `Strip`, the last feature, from the edge of `body` at `pick` to the curve
/// `draw` makes in a sketch at `height`.
fn strip(s: &mut Session, body: &str, pick: [f64; 3], height: &str, draw: impl FnOnce(&mut Session) -> Value) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": height, "name": "Over"}));
    let made = draw(s);
    run(s, "sketch.finish", json!({}));
    let over = made["created"]["curves"].clone();
    let u = json!([{"body": body, "edges": [pick]}, {"sketch": "Over", "curves": over}]);
    run(s, "surface.boundary", json!({"u": u, "body_name": "Strip"}));
    assert_eq!(said_last(s), "");
}

fn said_last(s: &mut Session) -> String {
    let name = s.doc.features.last().unwrap().name.clone();
    said(s, &name)
}

/// The free edges of a wall between two others are its top and its foot, which no change of the
/// other walls makes trade numbers: the strip stays on the wall it was made from, silently. In the
/// channel the first wall's top comes to lie where the picked one, the third wall's, was.
#[test]
fn a_wall_between_others_keeps_its_own_edges() {
    let mut s = strip_from_walls("P", "20 mm", json!([[0, 0], ["P", 0], ["P", 30], ["2*P", 30], ["2*P", 0], [100, 0]]));
    set(&mut s, "P", "40 mm");
    assert_bounds(&mut s, "Strip", [-50.0, 0.0, 60.0, 80.0, 30.0, 300.0]);
    assert_eq!(said_last(&mut s), "");
    // Longer, then higher than long: the body's box is widest another way.
    let mut s = strip_from_walls("W", "100 mm", json!([[0, 0], [40, 0], [40, 30], ["W", 30]]));
    set(&mut s, "W", "200 mm");
    set(&mut s, "H", "210 mm");
    assert_bounds(&mut s, "Strip", [-50.0, 0.0, 210.0, 40.0, 30.0, 300.0]);
    assert_eq!(said_last(&mut s), "");
    let mut s = strip_from_walls("N", "40 mm", json!([[0, 0], ["N", 0], ["N", 30], [100, 30]]));
    set(&mut s, "N", "60 mm");
    set(&mut s, "H", "110 mm");
    assert_bounds(&mut s, "Strip", [-50.0, 0.0, 110.0, 60.0, 30.0, 300.0]);
    assert_eq!(said_last(&mut s), "");
}

/// The edge of a hole of radius 5 in a 100 by 60 plate, its middle at (30, Y). At Y = 45 the plate's
/// straight foot is nearer the old pick (12 mm) than the hole is, but no hole.
#[test]
fn a_round_edge_is_not_taken_for_a_straight_one() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Y", "expression": "12 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100, 60], [0, 60]], "closed": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, "Y"], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Outline", "profiles": [0], "body_name": "Plate"}));
    strip(&mut s, "Plate", [35.0, 12.0, 0.0], "40 mm", |s| run(s, "sketch.circle.center", json!({"center": [30, 12], "radius": 5})));
    set(&mut s, "Y", "45 mm");
    let [_, _, low, _, far, high] = bounds(&mut s, "Strip");
    assert!(low.abs() < 1e-6 && (far - 50.0).abs() < 1e-6 && (high - 40.0).abs() < 1e-6, "from the hole at y = 45: {low} {far} {high}");
    assert_eq!(said_last(&mut s), "");
}

/// The upright sheet drawn at angle A keeps its edges' numbers, whichever way its box is widest.
/// Turned and then made higher than wide, the top edge is still found by its place around the rim, but
/// the right-hand edge has its number: 10 mm past (50, 86.60) along the foot, at (55, 95.26).
#[test]
fn a_turned_sheet_says_nothing_until_the_number_moves() {
    let mut s = Session::default();
    for (name, value) in [("A", "0 deg"), ("H", "60 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
    let made = run(&mut s, "sketch.line", json!({"points": [[0, 0], ["100 mm*cos(A)", "100 mm*sin(A)"]]}));
    run(&mut s, "sketch.finish", json!({}));
    let curves = made["created"]["curves"].clone();
    run(&mut s, "surface.extrude", json!({"sketch": "Foot", "curves": curves, "distance": "H", "body_name": "Sheet"}));
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[50, 0, 60]], "distance": "10 mm"}));
    let (half, rise) = (0.5, 0.75_f64.sqrt());
    for (angle, along, across) in [("30 deg", rise, half), ("90 deg", 0.0, 1.0), ("60 deg", half, rise)] {
        set(&mut s, "A", angle);
        assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0 * along, 100.0 * across, 70.0]);
        assert_eq!(said(&mut s, "Extend1"), "", "{angle}");
    }
    set(&mut s, "H", "140 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0 * half, 100.0 * rise, 150.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    let mut s = numbered(&s, 3);
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 110.0 * half, 110.0 * rise, 140.0]);
    assert!(said(&mut s, "Extend1").contains("[50, 0, 60] (now the edge through"));
}

/// The top edge of a flat 100 by 60 sheet, one end lowered by 10: it no longer runs quite as it did
/// and the pick is off it, while the foot still runs so. It is the edge picked all the same.
/// 100 (60 + 50) / 2 and 10 mm past an edge of sqrt(100² + 10²).
#[test]
fn an_edge_with_one_end_lowered_is_still_the_picked_one() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "K", "expression": "60 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100, "K"], [0, 60]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Outline", "body_name": "Sheet"}));
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[50, 60, 0]], "distance": "10 mm"}));
    set(&mut s, "K", "50 mm");
    let area = run(&mut s, "inspect.measure", json!({}))["total"]["area_mm2"].as_f64().unwrap_or(f64::NAN);
    assert!((area - 5500.0 - 10.0 * 10100.0_f64.sqrt()).abs() < 1e-6, "{area}");
    assert_eq!(said(&mut s, "Extend1"), "");
}

/// 0.75.0 names an edge picked again and leaves the place of the one before. A pick outside its
/// place's box, or places that aren't one a name, are not judged by.
#[test]
fn a_place_left_from_an_earlier_pick_is_not_used() {
    let mut s = extended();
    let old = s.doc.features.iter().find(|f| f.name == "Extend1").unwrap().edge_refs.clone();
    set(&mut s, "H", "140 mm");
    run(&mut s, "timeline.edit", json!({"feature": "Extend1", "set": {"edges": [[50, 0, 140]]}}));
    let place = serde_json::to_value(&old[0]).unwrap();
    for places in [vec![place.clone()], vec![place.clone(), place]] {
        let mut left = saved_and_opened(&s, |doc| {
            let extend = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Extend1").unwrap();
            extend["edge_refs"] = Value::Array(places.clone());
        });
        set(&mut left, "H", "150 mm");
        assert_bounds(&mut left, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 160.0]);
        assert_eq!(said(&mut left, "Extend1"), "");
    }
}

/// A plate W long and 60 deep with holes of radius 5 at y = 30 and these x, and a strip from the hole
/// at `at`, picked at `pick`, to a circle at z = 40.
fn strip_from_hole(long: &str, holes: &[f64], at: f64, pick: [f64; 3]) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": long}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], ["W", 0], ["W", 60], [0, 60]], "closed": true}));
    for x in holes {
        run(&mut s, "sketch.circle.center", json!({"center": [x, 30], "radius": 5}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Outline", "profiles": [0], "body_name": "Plate"}));
    strip(&mut s, "Plate", pick, "40 mm", |s| run(s, "sketch.circle.center", json!({"center": [at, 30], "radius": 5})));
    s
}

/// A hole is often picked just where its edge starts and ends, which is no corner: the pick is on that
/// hole. Holes at 30 and 70: made longer, the plate would carry the pick to the second, but the
/// strip is still on the first, and says nothing. Holes at 120 to 180: the strip stays on the one at
/// 140 in a plate 400 long too, found by its circle (#37049). A design that holds that hole by its
/// number, the fifth edge by x, has the one at 180 there, which is used, as before, and said.
#[test]
fn a_pick_where_a_hole_starts_is_on_that_hole() {
    for pick in [[35.0, 30.0, 0.0], [30.0, 35.0, 0.0]] {
        let mut s = strip_from_hole("100 mm", &[30.0, 70.0], 30.0, pick);
        set(&mut s, "W", "200 mm");
        let [near, _, _, far, _, _] = bounds(&mut s, "Strip");
        assert!((near - 25.0).abs() < 1e-3 && (far - 35.0).abs() < 1e-3, "{near} to {far}");
        assert_eq!(said_last(&mut s), "", "{pick:?}");
    }
    for (pick, text) in [([145.0, 30.0, 0.0], "[145, 30, 0]"), ([140.0, 35.0, 0.0], "[140, 35, 0]")] {
        let mut s = strip_from_hole("200 mm", &[120.0, 140.0, 160.0, 180.0], 140.0, pick);
        let mut by_number = numbered(&s, 5);
        set(&mut s, "W", "400 mm");
        let [near, _, _, far, _, _] = bounds(&mut s, "Strip");
        assert!((near - 135.0).abs() < 1e-3 && (far - 145.0).abs() < 1e-3, "{pick:?}: {near} to {far}");
        assert_eq!(said_last(&mut s), "", "{pick:?}");
        let far = bounds(&mut by_number, "Strip")[3];
        assert!((far - 145.0).abs() < 1e-3, "{pick:?}, by its number, as saved: to {far}");
        assert_eq!(said_last(&mut by_number), "", "{pick:?}");
        set(&mut by_number, "W", "400 mm");
        let far = bounds(&mut by_number, "Strip")[3];
        assert!((far - 185.0).abs() < 1e-3, "{pick:?}, by its number: to {far}");
        let said = said_last(&mut by_number);
        assert!(said.starts_with(&format!("may be on a different edge than was picked: {text} (now the edge through [")), "{said}");
    }
}

/// A box `L` long (100), 30 deep and 40 high, with a slot 10 wide in its top at x = 70, from y = `Y`
/// (10) back. At Y = -5 it cuts the box's front top edge in two.
fn slotted_box() -> Session {
    let mut s = Session::default();
    for (name, value) in [("L", "100 mm"), ("Y", "10 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": "L", "width": 30, "height": 40, "body_name": "Box"}));
    run(&mut s, "solid.box", json!({"corner": [70, "Y", 35], "length": 10, "width": 15, "height": 10, "operation": "cut"}));
    s
}

/// The name of an edge cut in two finds neither piece, and the edge at the pick is used. That is a piece
/// of the edge picked, whatever became of the box: nothing to say.
#[test]
fn a_piece_of_the_picked_edge_is_not_another_edge() {
    let mut s = slotted_box();
    strip(&mut s, "Box", [20.0, 0.0, 40.0], "200 mm", |s| run(s, "sketch.line", json!({"points": [[0, 0], [60, 0]]})));
    assert_bounds(&mut s, "Strip", [0.0, 0.0, 40.0, 100.0, 0.0, 200.0]);
    set(&mut s, "Y", "-5 mm");
    set(&mut s, "L", "120 mm");
    assert_bounds(&mut s, "Strip", [0.0, 0.0, 40.0, 70.0, 0.0, 200.0]);
    assert_eq!(said_last(&mut s), "");
}

/// The loop of a patch sent again as it was saved, after the tube under it became higher, keeps each edge's
/// place with its name (#41739), and an edge given a continuity of its own has those of the loop's
/// pick. Another loop has its own: the foot, in the box of a tube 20 high.
#[test]
fn a_patch_redefined_with_its_saved_loop_keeps_the_places() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "C", "expression": "3 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 6], [0, 6]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "R", "distance": "C", "body_name": "Walls"}));
    let rim = |z: f64| json!([[5, 0, z], [10, 3, z], [5, 6, z], [0, 3, z]]);
    run(&mut s, "surface.patch", json!({"edges": rim(3.0), "body": "Walls", "body_name": "Top", "name": "Top"}));
    let kept = |s: &Session| {
        let f = s.doc.features.iter().find(|f| f.name == "Top").unwrap();
        (f.edge_refs.clone(), f.edge_names.clone())
    };
    let redefine = |s: &mut Session, edges: Value, continuity: Value| {
        let params = json!({"edges": edges, "body": "Walls", "body_name": "Top", "continuity": continuity});
        run(s, "timeline.redefine", json!({"feature": "Top", "command": "surface.patch", "params": params}));
    };
    let made = kept(&s);
    assert_eq!((made.0.len(), made.1.len()), (4, 4));
    set(&mut s, "C", "20 mm");
    redefine(&mut s, rim(3.0), json!({"all": "g0", "edges": [{"edge": [10, 3, 3], "g": "g0"}]}));
    let (refs, names) = kept(&s);
    assert_eq!((&refs[..4], &refs[4..]), (&made.0[..], &made.0[1..2]));
    assert_eq!((&names[..4], &names[4..]), (&made.1[..], &made.1[1..2]));
    assert_bounds(&mut s, "Top", [0.0, 0.0, 20.0, 10.0, 6.0, 20.0]);
    assert_eq!(said(&mut s, "Top"), "");
    redefine(&mut s, rim(0.0), json!("g0"));
    let (refs, names) = kept(&s);
    assert_eq!((refs.len(), names.len()), (4, 4));
    assert!(refs.iter().all(|r| (r.max.z - 20.0).abs() < 1e-6), "{refs:?}");
    assert_bounds(&mut s, "Top", [0.0, 0.0, 0.0, 10.0, 6.0, 0.0]);
}

/// A design saved by SolidCraft 0.75.0, whose picks have names and no places: the upright sheet, 100 by
/// 60, with a strip from its top edge to a line at z = 200 and then 10 mm added past that edge, and a
/// tube 3 high with a patch over it. It opens, builds again, and comes back from Undo as it was
/// saved, with nothing said. At 140 high and the tube 20, 0.75.0 gives the strip checked here, on the
/// right-hand edge. The 10 mm stay on the top edge, named by its place around the rim on opening.
/// An edit of a length names no edge anew.
#[test]
fn a_design_saved_by_0_75_0_builds_as_it_did() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/picked-edges-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let recheck = s.settle_recheck(true).join(" ");
    assert!(!recheck.contains("differently"), "{recheck}");
    let holds = |s: &mut Session, sheet: [f64; 2], strip: f64, top: f64| {
        assert_bounds(s, "Sheet", [0.0, 0.0, 0.0, sheet[0], 0.0, sheet[1]]);
        assert_bounds(s, "Strip", [0.0, 0.0, strip, 100.0, 30.0, 200.0]);
        assert_bounds(s, "Top", [300.0, 0.0, top, 310.0, 6.0, top]);
        for name in ["Strip", "Extend", "Top"] {
            assert_eq!(said(s, name), "", "{name}");
        }
    };
    let saved = |s: &mut Session| holds(s, [100.0, 70.0], 60.0, 3.0);
    let picks = |s: &Session| s.doc.features.iter().map(|f| (f.edge_refs.clone(), f.edge_names.clone())).collect::<Vec<_>>();
    let was = picks(&s);
    assert!(was.iter().all(|(refs, _)| refs.is_empty()) && was.iter().filter(|(_, names)| !names.is_empty()).count() == 3);
    saved(&mut s);
    for name in ["Strip", "Extend", "Top"] {
        for suppressed in [true, false] {
            run(&mut s, "timeline.suppress", json!({"feature": name, "suppressed": suppressed}));
        }
    }
    saved(&mut s);
    run(&mut s, "timeline.edit", json!({"feature": "Extend", "set": {"distance": "5 mm"}}));
    holds(&mut s, [100.0, 65.0], 60.0, 3.0);
    assert_eq!(picks(&s), was);
    run(&mut s, "edit.undo", json!({}));
    saved(&mut s);
    set(&mut s, "C", "20 mm");
    set(&mut s, "H", "140 mm");
    holds(&mut s, [100.0, 150.0], 0.0, 20.0);
    for _ in 0..2 {
        run(&mut s, "edit.undo", json!({}));
    }
    saved(&mut s);
}

/// What feature `name` keeps of its picks: their places and their names.
fn kept(s: &Session, name: &str) -> (Vec<solidcraft_doc::EdgeRef>, Vec<String>) {
    let f = s.doc.features.iter().find(|f| f.name == name).unwrap();
    (f.edge_refs.clone(), f.edge_names.clone())
}

/// Feature `name` made again by `command` with `params`, as OK in its window does.
fn redefine(s: &mut Session, name: &str, command: &str, params: &Value) {
    run(s, "timeline.redefine", json!({"feature": name, "command": command, "params": params}));
}

/// An extension redefined with another distance and its saved point is no new pick, held by its number. At 50 by 70 the top edge's
/// number is the right-hand edge's, on which the point (50, 0, 60) lies: that edge is extended as
/// before, by 5 mm to x = 55, and the warning, the name and the place stay. Another point of the edge
/// is a pick of it, with a place in the box of 70 mm, and the warning goes.
#[test]
fn an_extension_redefined_with_its_saved_point_still_says_so() {
    let mut s = extended();
    set(&mut s, "W", "50 mm");
    set(&mut s, "H", "70 mm");
    let mut s = numbered(&s, 3);
    let picked = kept(&s, "Extend1");
    let warned = "may be on a different edge than was picked: [50, 0, 60]; check it, or pick it again";
    assert_eq!(said(&mut s, "Extend1"), warned);
    let params = |z: f64| json!({"body": "Sheet", "edges": [[50, 0, z]], "distance": "5 mm"});
    let mut old = saved_and_opened(&s, |doc| {
        for feature in doc["features"].as_array_mut().unwrap() {
            feature.as_object_mut().unwrap().remove("edge_refs");
            feature.as_object_mut().unwrap().remove("numbered_edges");
        }
    });
    redefine(&mut s, "Extend1", "surface.extend", &params(60.0));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 55.0, 0.0, 70.0]);
    assert_eq!(kept(&s, "Extend1"), picked);
    assert_eq!(said(&mut s, "Extend1"), warned);
    redefine(&mut s, "Extend1", "surface.extend", &params(30.0));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 55.0, 0.0, 70.0]);
    let (places, _) = kept(&s, "Extend1");
    assert!(places.len() == 1 && (places[0].max.z - 70.0).abs() < 1e-6 && places[0].dir.x.abs() < 1e-6, "{places:?}");
    assert_eq!(said(&mut s, "Extend1"), "");
    // Saved without places, it gets none for a point that is no new pick.
    redefine(&mut old, "Extend1", "surface.extend", &params(60.0));
    assert_bounds(&mut old, "Sheet", [0.0, 0.0, 0.0, 55.0, 0.0, 70.0]);
    // Its number was the right-hand edge's on opening, which has its place around the rim since.
    let (places, names) = kept(&old, "Extend1");
    assert!(places.is_empty() && names[0].contains("#[rim:4:base]"), "{places:?} {names:?}");
}

/// The upright sheet, a line at z = 200 and a boundary surface `Span` from it to the sheet's top edge,
/// with the parameters that make it.
fn spanned() -> (Session, Value) {
    let mut s = Session::default();
    upright(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "200 mm", "name": "Over"}));
    let made = run(&mut s, "sketch.line", json!({"points": [[0, 30], [100, 30]]}));
    run(&mut s, "sketch.finish", json!({}));
    let over = made["created"]["curves"].clone();
    let mut params = json!({"u": [{"sketch": "Over", "curves": over}, {"body": "Sheet", "edges": [[50, 0, 60]]}], "body_name": "Strip"});
    params["name"] = json!("Span");
    run(&mut s, "surface.boundary", params.clone());
    assert_eq!(said(&mut s, "Span"), "");
    (s, params)
}

/// The same for a boundary surface held by its number, whose strip starts at the right-hand edge, from z = 0, in a sheet 50 by 70.
#[test]
fn a_boundary_surface_redefined_with_its_saved_point_still_says_so() {
    let (s, mut params) = spanned();
    let mut s = numbered(&s, 3);
    let picked = kept(&s, "Span");
    assert_eq!((picked.0.len(), picked.1.len()), (1, 1));
    set(&mut s, "W", "50 mm");
    set(&mut s, "H", "70 mm");
    let warned = "may be on a different edge than was picked: [50, 0, 60]; check it, or pick it again";
    assert_eq!(said(&mut s, "Span"), warned);
    redefine(&mut s, "Span", "surface.boundary", &params);
    assert_bounds(&mut s, "Strip", [0.0, 0.0, 0.0, 100.0, 30.0, 200.0]);
    assert_eq!(kept(&s, "Span"), picked);
    assert_eq!(said(&mut s, "Span"), warned);
    params["u"][1]["edges"] = json!([[50, 0, 30]]);
    redefine(&mut s, "Span", "surface.boundary", &params);
    assert_bounds(&mut s, "Strip", [0.0, 0.0, 0.0, 100.0, 30.0, 200.0]);
    assert_ne!(kept(&s, "Span"), picked);
    assert_eq!(said(&mut s, "Span"), "");
}

/// A tube 10 by 6 from z = `z0 - D` (0) to z = `z0 + 3`, and a patch over its top.
fn capped_tube(edges: &Value, body: Option<&str>) -> Session {
    let mut s = Session::default();
    for name in ["D", "z0"] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": "0 mm"}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "z0 - D", "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 6], [0, 6]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "R", "distance": "3 mm + D", "body_name": "Walls"}));
    let mut patch = json!({"edges": edges, "body_name": "Top", "name": "Top"});
    if let Some(body) = body {
        patch["body"] = json!(body);
    }
    run(&mut s, "surface.patch", patch);
    s
}

/// The foot of each pick's box.
fn feet(s: &Session) -> Vec<f64> {
    kept(s, "Top").0.iter().map(|r| (r.min.z * 1e6).round() / 1e6).collect()
}

/// The tube made 17 mm longer downwards leaves its top where it was. A loop with one point moved along its edge
/// has a new place for that pick, in the box from z = -17, and the saved ones for the other three.
#[test]
fn a_patch_with_one_edge_picked_again_keeps_the_other_places() {
    let rim = |last: f64| json!([[5, 0, 3], [10, 3, 3], [5, 6, 3], [0, last, 3]]);
    let mut s = capped_tube(&rim(3.0), Some("Walls"));
    assert_eq!(feet(&s), [0.0; 4]);
    set(&mut s, "D", "17 mm");
    redefine(&mut s, "Top", "surface.patch", &json!({"edges": rim(4.0), "body": "Walls", "body_name": "Top"}));
    assert_eq!(feet(&s), [0.0, 0.0, 0.0, -17.0]);
    assert_bounds(&mut s, "Top", [0.0, 0.0, 3.0, 10.0, 6.0, 3.0]);
}

/// A patch that names no body, saved before such a pick could miss its body's box (#37323), sent again with its
/// saved loop: its body is found as it was, and its edges, still where they were, keep their places.
#[test]
fn a_saved_patch_on_no_named_body_keeps_its_places_when_redefined() {
    let rim = json!([[5, 0, 3], [10, 3, 3], [5, 6, 3], [0, 3, 3]]);
    let mut s = saved_patch_on_no_named_body(&rim);
    let made = kept(&s, "Top");
    assert_eq!((feet(&s), made.1.len()), (vec![0.0; 4], 4));
    set(&mut s, "D", "17 mm");
    redefine(&mut s, "Top", "surface.patch", &json!({"edges": rim, "body_name": "Top"}));
    assert!(s.doc.features.iter().any(|f| f.name == "Top" && f.exact_box_pick));
    assert_eq!(kept(&s, "Top"), made);
    assert_bounds(&mut s, "Top", [0.0, 0.0, 3.0, 10.0, 6.0, 3.0]);
}

fn saved_patch_on_no_named_body(rim: &Value) -> Session {
    saved_and_opened(&capped_tube(rim, None), |doc| {
        let patch = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Top").unwrap();
        patch["exact_box_pick"] = json!(true);
    })
}

/// A saved point that lies on another edge by now takes that edge in a redefine, as it did before places were
/// kept, and the place is that edge's: the sheet moved up by its height has its foot where its top was
/// picked. The areas past it and the strips are 0.75.0's. The same goes for the saved patch that names
/// no body, on a tube moved up by its height.
#[test]
fn a_saved_point_on_another_edge_takes_that_edge_in_a_redefine() {
    let mut s = extended();
    set(&mut s, "z0", "60 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 60.0, 100.0, 0.0, 130.0]);
    redefine(&mut s, "Extend1", "surface.extend", &json!({"body": "Sheet", "edges": [[50, 0, 60]], "distance": "5 mm"}));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 55.0, 100.0, 0.0, 120.0]);
    assert!((kept(&s, "Extend1").0[0].min.z - 60.0).abs() < 1e-6);
    assert_eq!(said(&mut s, "Extend1"), "");
    let (mut s, params) = spanned();
    set(&mut s, "z0", "60 mm");
    assert_bounds(&mut s, "Strip", [0.0, 0.0, 120.0, 100.0, 30.0, 200.0]);
    redefine(&mut s, "Span", "surface.boundary", &params);
    assert_bounds(&mut s, "Strip", [0.0, 0.0, 60.0, 100.0, 30.0, 200.0]);
    let rim = json!([[5, 0, 3], [10, 3, 3], [5, 6, 3], [0, 3, 3]]);
    let mut s = saved_patch_on_no_named_body(&rim);
    set(&mut s, "z0", "3 mm");
    assert_bounds(&mut s, "Top", [0.0, 0.0, 6.0, 10.0, 6.0, 6.0]);
    redefine(&mut s, "Top", "surface.patch", &json!({"edges": rim, "body_name": "Top"}));
    assert_bounds(&mut s, "Top", [0.0, 0.0, 3.0, 10.0, 6.0, 3.0]);
    assert_eq!(feet(&s), [3.0; 4]);
}

/// The sheet's right-hand edge is extended by 10 mm, picked at its middle (100, 0, 30). The sheet moved up by
/// half its height has its lower right corner there, which the foot shares (#38231). The right-hand edge goes on
/// being extended, to x = 110, and nothing is said: the box carries the pick to (100, 0, 60), on that edge.
/// Redefined with the saved point, it stays that edge with its name and place. Redefined with the edge's
/// middle, which its window shows, it is the same edge with a place in the sheet from z = 30.
#[test]
fn a_pick_whose_edge_has_its_corner_there_now_keeps_the_edge_and_its_place() {
    let mut s = Session::default();
    upright(&mut s);
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[100, 0, 30]], "distance": "10 mm"}));
    let picked = kept(&s, "Extend1");
    assert_eq!((picked.0.len(), picked.1.len()), (1, 1));
    set(&mut s, "z0", "30 mm");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 30.0, 110.0, 0.0, 90.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    let params = |z: f64| json!({"body": "Sheet", "edges": [[100, 0, z]], "distance": "5 mm"});
    redefine(&mut s, "Extend1", "surface.extend", &params(30.0));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 30.0, 105.0, 0.0, 90.0]);
    assert_eq!(kept(&s, "Extend1"), picked);
    redefine(&mut s, "Extend1", "surface.extend", &params(60.0));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 30.0, 105.0, 0.0, 90.0]);
    assert_eq!(kept(&s, "Extend1").1, picked.1);
    assert!((kept(&s, "Extend1").0[0].min.z - 30.0).abs() < 1e-6);
    assert_eq!(said(&mut s, "Extend1"), "");
}

/// Narrowed to 50 mm, the top edge's number is the right-hand edge's, and the pick lies on the corner of both.
/// Redefined with the saved point, an extension (5 mm, to x = 55) and a boundary surface (from z = 0) held by the
/// number keep to the edge they use, and still say that it may be another. Held by its place around the rim it
/// is the top edge (to z = 65, and from z = 60), before and after, with nothing said.
#[test]
fn a_saved_point_at_a_corner_of_the_edge_used_keeps_the_warning_in_a_redefine() {
    let warned = "may be on a different edge than was picked: [50, 0, 60]; check it, or pick it again";
    let mut s = extended();
    set(&mut s, "W", "50 mm");
    let old = numbered(&s, 3);
    for (mut s, warned, [x, z]) in [(s, "", [50.0, 65.0]), (old, warned, [55.0, 60.0])] {
        let picked = kept(&s, "Extend1");
        assert_eq!(said(&mut s, "Extend1"), warned);
        redefine(&mut s, "Extend1", "surface.extend", &json!({"body": "Sheet", "edges": [[50, 0, 60]], "distance": "5 mm"}));
        assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, x, 0.0, z]);
        assert_eq!(kept(&s, "Extend1"), picked);
        assert_eq!(said(&mut s, "Extend1"), warned);
    }
    let (mut s, params) = spanned();
    set(&mut s, "W", "50 mm");
    let old = numbered(&s, 3);
    for (mut s, warned, low) in [(s, "", 60.0), (old, warned, 0.0)] {
        let picked = kept(&s, "Span");
        assert_bounds(&mut s, "Strip", [0.0, 0.0, low, 100.0, 30.0, 200.0]);
        assert_eq!(said(&mut s, "Span"), warned);
        redefine(&mut s, "Span", "surface.boundary", &params);
        assert_bounds(&mut s, "Strip", [0.0, 0.0, low, 100.0, 30.0, 200.0]);
        assert_eq!(kept(&s, "Span"), picked);
        assert_eq!(said(&mut s, "Span"), warned);
    }
}

/// A window, which shows a design another build saved as it was saved and rebuilds it beside.
fn window(path: &std::path::Path) -> Session {
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// SolidCraft 0.75.0 cut 75 mm² off the right leg of the sheet U with its extension, which it held by
/// an edge's number (#42540): 1375 for 1450. The window shows and keeps the 1375. Saved and opened
/// again, the sheet is as it was kept and nothing is said a second time.
#[test]
fn an_extension_kept_as_saved_stays_so_when_saved_and_opened_again() {
    let area = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "U").unwrap()["area_mm2"].as_f64().unwrap()
    };
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extend-up-to-spline-wall-on-rim-0.75.0.sc");
    let mut s = window(&fixture);
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("U came out differently"), "{said}");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kept.sc");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut again = window(&path);
    assert!((area(&mut again) - 1375.0).abs() < 1e-6, "{}", area(&mut again));
    let said = again.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!((area(&mut again) - 1375.0).abs() < 1e-6, "{}", area(&mut again));
}

/// `doc` in a file whose saved model another build made, which kept no place around the rim for its
/// sheets.
fn saved_without_anchors(dir: &std::path::Path, doc: &Document) -> std::path::PathBuf {
    fn without_anchors(v: &mut Value) {
        match v {
            Value::Object(map) => {
                map.remove("rim_anchor");
                map.remove("rim_anchor_records");
                map.values_mut().for_each(without_anchors);
            }
            Value::Array(all) => all.iter_mut().for_each(without_anchors),
            _ => {}
        }
    }
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(doc);
    let mut saved = model.saved(doc).unwrap();
    without_anchors(&mut saved.records);
    crate::cmd::open_kept_tests::with_stale_model(dir, "old.sc", doc, &saved)
}

/// The upright sheet with its top edge extended by 10 mm, the edge held by its number, third along x,
/// as releases before rims had names saved it, and the name without its number.
fn extended_by_number() -> (Document, String) {
    let mut old: Value = serde_json::from_str(&extended().doc.to_json()).unwrap();
    let f = old["features"].as_array_mut().unwrap().last_mut().unwrap();
    let name = f["edge_names"][0].as_str().and_then(|n| n.split_once("#[rim:4:")).unwrap().0.to_string();
    f["edge_names"] = json!([format!("{name}~3")]);
    f.as_object_mut().unwrap().remove("numbered_edges");
    (Document::from_json(&old.to_string()).unwrap(), name)
}

/// The upright sheet with its top edge extended by 10 mm, saved by a build that kept no place around
/// the rim for the sheet and held the edge by its number, third along x. The window shows it as saved
/// and the rebuild finds nothing different. Saved and opened again, the extension has the edge's name
/// around the rim, so 140 high, where the third edge is the right-hand one, it is still the top edge
/// that is extended: 150 high.
#[test]
fn an_extension_held_by_its_number_gets_its_name_after_a_save_and_open() {
    let (old, name) = extended_by_number();
    let dir = tempfile::tempdir().unwrap();
    let mut s = window(&saved_without_anchors(dir.path(), &old));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert_eq!(kept(&s, "Extend1").1, [format!("{name}~3")]);
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 70.0]);
    let path = dir.path().join("again.sc");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut again = window(&path);
    again.settle_recheck(true);
    assert!(kept(&again, "Extend1").1[0].contains("#[rim:4:"), "{:?}", kept(&again, "Extend1"));
    set(&mut again, "H", "140 mm");
    assert_bounds(&mut again, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 150.0]);
}

/// The upright sheet alone, saved by such a build, and its top edge extended in the window while
/// the rebuild still runs: the sheet has no rim to name the edge by, so the pick has its number. Saved
/// and opened again it has the name, on the same edge: 140 high, it is the top that gets the 10 mm.
#[test]
fn an_edge_picked_before_the_rebuild_ends_gets_its_name_after_a_save_and_open() {
    let mut old = Session::default();
    upright(&mut old);
    let dir = tempfile::tempdir().unwrap();
    let mut s = window(&saved_without_anchors(dir.path(), &old.doc));
    assert!(s.rechecking());
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[50, 0, 60]], "distance": "10 mm"}));
    assert!(kept(&s, "Extend1").1[0].ends_with("~3"), "{:?}", kept(&s, "Extend1"));
    let path = dir.path().join("again.sc");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut again = window(&path);
    again.settle_recheck(true);
    assert!(kept(&again, "Extend1").1[0].contains("#[rim:4:"), "{:?}", kept(&again, "Extend1"));
    assert_bounds(&mut again, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 70.0]);
    set(&mut again, "H", "140 mm");
    assert_bounds(&mut again, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 150.0]);
}

/// The same design with the rebuild taken: the sheet has its anchor now and the extension the edge's name,
/// and nothing is unsaved. An edit of the distance that leaves the pick alone, by its field or by OK in the
/// window with the saved point, keeps the name, and so does a save and an open.
#[test]
fn the_rebuild_gives_the_edge_its_name_and_a_changed_distance_keeps_it() {
    let (old, name) = extended_by_number();
    for by_window in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = window(&saved_without_anchors(dir.path(), &old));
        s.settle_recheck(true);
        assert!(!s.rechecking());
        let named = [format!("{name}#[rim:4:base]~3")];
        assert_eq!(kept(&s, "Extend1").1, named);
        assert!(!s.is_dirty());
        if by_window {
            redefine(&mut s, "Extend1", "surface.extend", &json!({"body": "Sheet", "edges": [[50, 0, 60]], "distance": "5 mm"}));
        } else {
            run(&mut s, "timeline.edit", json!({"feature": "Extend1", "set": {"distance": "5 mm"}}));
        }
        assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 65.0]);
        assert_eq!(kept(&s, "Extend1").1, named, "window {by_window}");
        let path = dir.path().join("again.sc");
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut again = window(&path);
        again.settle_recheck(true);
        assert_eq!(kept(&again, "Extend1").1, named, "window {by_window}, opened again");
        set(&mut again, "H", "140 mm");
        assert_bounds(&mut again, "Sheet", [0.0, 0.0, 0.0, 100.0, 0.0, 145.0]);
    }
}

/// `extend-side-gone-0.77.0.sc`, saved by the 0.77.0 release CLI (`solidcraft-cli run --save`): a sheet
/// of 100 x 60 with 10 mm added past its top edge, picked at (50, 60, 0), whose sketch then got a corner
/// at (60, 90) in place of that edge. The edge's number was the bottom edge's from then on, so
/// 0.77.0 extended that, and said nothing: 6000 + 1500 + 1000 = 8500. The design is shown so and stays so
/// after the rebuild beside the window, and when saved and opened again. 0.77.0 kept no place for the
/// pick (`edge_refs`), so nothing tells that it is another edge, and there is no warning.
///
/// The rebuild gives the bottom edge its name, the first of five sides from l1. With the outline drawn
/// back to four sides that name finds nothing, and the pick's point takes the top edge again:
/// 6000 + 1000 = 7000.
#[test]
fn a_design_saved_with_the_picked_side_gone_stays_as_it_was_saved() {
    let area = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["area_mm2"].as_f64().unwrap();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extend-side-gone-0.77.0.sc");
    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("again.sc");
    for path in [&fixture, &again] {
        let mut s = window(path);
        for rebuilt in [false, true] {
            if rebuilt {
                let told = s.settle_recheck(true).join(" ");
                assert!(!told.contains("came out differently"), "{path:?}: {told}");
            }
            assert!((area(&mut s) - 8500.0).abs() < 1e-6, "{path:?}, rebuilt {rebuilt}: {}", area(&mut s));
            assert_eq!(said(&mut s, "Extend1"), "", "{path:?}, rebuilt {rebuilt}");
        }
        assert_eq!(kept(&s, "Extend1").1, ["F2:face:0#[rim:5:l1]~1"], "{path:?}");
        run(&mut s, "file.save_as", json!({"path": again}));
    }
    let mut s = window(&again);
    s.settle_recheck(true);
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    run(&mut s, "sketch.delete", json!({"entities": ["m1", "m2"]}));
    run(&mut s, "sketch.line", json!({"points": [[100, 60], [0, 60]], "closed": false, "ids": ["m3"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(said(&mut s, "Extend1"), "");
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 100.0, 70.0, 0.0]);
    assert!((area(&mut s) - 7000.0).abs() < 1e-6, "{}", area(&mut s));
}

/// The sheet of #40636 (`two-extensions-<release>.sc`, `solidcraft-cli run --save`): 52.37 by 75.23,
/// 3.31 added at the right and then 4.53 at the bottom, whose edge both releases held by its number.
/// It opens as it was saved. The rebuild gives the second extension the edge's lasting name, a save
/// keeps it, and 84.76 wide the 4.53 are still at the bottom.
#[test]
fn two_extensions_saved_by_older_releases_open_as_saved_and_then_keep_their_sides() {
    for release in ["0.77.0", "0.78.0"] {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/two-extensions-{release}.sc"));
        let dir = tempfile::tempdir().unwrap();
        let again = dir.path().join("again.sc");
        for path in [&fixture, &again] {
            let mut s = window(path);
            assert_bounds(&mut s, "S", [0.0, 0.0, -4.53, 55.68, 0.0, 75.23]);
            let told = s.settle_recheck(true).join(" ");
            assert!(!told.contains("came out differently"), "{release}: {told}");
            assert_bounds(&mut s, "S", [0.0, 0.0, -4.53, 55.68, 0.0, 75.23]);
            assert_eq!(kept(&s, "Extend2").1, ["F2:side:l1#[rim:4:base]~1"], "{release}, {path:?}");
            run(&mut s, "file.save_as", json!({"path": again}));
        }
        let mut s = window(&again);
        s.settle_recheck(true);
        set(&mut s, "W", "84.76 mm");
        assert_bounds(&mut s, "S", [0.0, 0.0, -4.53, 88.07, 0.0, 75.23]);
        assert_eq!(said(&mut s, "Extend2"), "");
    }
}

/// The same sheet saved by 0.78.0 after it was made 84.76 wide, with the second extension on the left
/// side already: 92.6 by 75.23. It opens and rebuilds so, with its warning, and keeps the number:
/// which edge was meant is for the user to say. Picked again at the bottom it stays there.
#[test]
fn a_second_extension_saved_on_another_side_stays_there_with_its_warning() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/two-extensions-other-side-0.78.0.sc");
    let mut s = window(&fixture);
    for rebuilt in [false, true] {
        if rebuilt {
            let told = s.settle_recheck(true).join(" ");
            assert!(!told.contains("came out differently"), "{told}");
        }
        assert_bounds(&mut s, "S", [-4.53, 0.0, 0.0, 88.07, 0.0, 75.23]);
        assert!(said(&mut s, "Extend2").starts_with("may be on a different edge than was picked: [27, 0, 0]"), "rebuilt {rebuilt}");
    }
    assert_eq!(kept(&s, "Extend2").1, ["F2:side:l1~1"]);
    redefine(&mut s, "Extend2", "surface.extend", &json!({"body": "S", "edges": [[44, 0, 0]], "distance": 4.53}));
    for (w, right) in [("84.76 mm", 88.07), ("52.37 mm", 55.68), ("120 mm", 123.31)] {
        set(&mut s, "W", w);
        assert_bounds(&mut s, "S", [0.0, 0.0, -4.53, right, 0.0, 75.23]);
        assert_eq!(said(&mut s, "Extend2"), "", "{w}");
    }
}

/// The faces of body `T` that `Fillet1` made: their names and centroids.
fn rounds(s: &mut Session) -> Vec<(String, [f64; 3])> {
    let r = run(s, "model.faces", json!({"body": "T"}));
    let own = format!("F{}:blend(", s.doc.features.iter().find(|f| f.name == "Fillet1").unwrap().id);
    let faces = r["faces"].as_array().unwrap().iter();
    let made = faces.filter(|f| f["name"].as_str().is_some_and(|n| n.starts_with(&own)));
    made.map(|f| (f["name"].as_str().unwrap().to_string(), std::array::from_fn(|i| f["centroid"][i].as_f64().unwrap()))).collect()
}

/// A flat plate 40 by 40 about the origin with a hole of radius 5 made of two arcs, one flat loop of a 3D
/// sketch, thickened by 2, and the top edge of side `w<side>` (from the bottom one, counter-clockwise)
/// rounded by 0.5.
fn plate_with_a_round(side: usize) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create3d", json!({"name": "S"}));
    for points in [[[-20, -20, 0], [20, -20, 0]], [[20, -20, 0], [20, 20, 0]], [[20, 20, 0], [-20, 20, 0]], [[-20, 20, 0], [-20, -20, 0]]] {
        run(&mut s, "sketch.line3d", json!({"points": points}));
    }
    run(&mut s, "sketch.arc3d", json!({"start": [5, 0, 0], "through": [0, 5, 0], "end": [-5, 0, 0]}));
    run(&mut s, "sketch.arc3d", json!({"start": [-5, 0, 0], "through": [0, -5, 0], "end": [5, 0, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "profiles_3d": [0], "body_name": "P"}));
    run(&mut s, "surface.thicken", json!({"bodies": ["P"], "thickness": 2, "body_name": "T"}));
    let [x, y] = OUT[side - 1];
    run(&mut s, "solid.fillet", json!({"body": "T", "edges": [[x * 20, y * 20, 2]], "radius": 0.5}));
    s
}

/// The way out of the plate at each of its sides.
const OUT: [[i32; 2]; 4] = [[0, -1], [1, 0], [0, 1], [-1, 0]];

/// Side `w<side>` of the plate moved 3 mm outward.
fn side_moved_out(s: &mut Session, side: usize) {
    let [x, y] = OUT[side - 1];
    run(s, "sketch.edit", json!({"sketch": "S"}));
    run(s, "sketch.move3d", json!({"wire": format!("w{side}"), "by": [x * 3, y * 3, 0]}));
    run(s, "sketch.finish", json!({}));
}

/// Whether the plate has one round, along side `side`: 19.8 mm or more out from the middle, where the
/// other sides' and the hole's are not. It takes about 40 times 0.5²(1 - π/4) = 2.146 mm³, the
/// hole's rim would give 1.723.
fn round_is_on(s: &mut Session, side: usize) -> Result<(), String> {
    let made = rounds(s);
    let m = run(s, "inspect.measure", json!({}));
    let of = |name: &str, what: &str| m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap()[what].as_f64().unwrap();
    let taken = 2.0 * of("P", "area_mm2") - of("T", "volume_mm3");
    let [(_, at)] = made.as_slice() else { return Err(format!("{made:?}")) };
    let [x, y] = OUT[side - 1].map(f64::from);
    if at[0] * x + at[1] * y > 19.7 && (2.1..2.4).contains(&taken) { Ok(()) } else { Err(format!("{made:?}, {taken} mm³")) }
}

/// #37049: with any side of the plate rounded, and any side moved outward afterwards, the round stays on
/// its side. By the edges' numbers 12 of the 16 went to the hole's rim or to another side, with nothing said.
/// So too in a design saved and opened before the edit, with its saved model and without.
#[test]
fn a_round_on_a_side_of_a_thickened_patch_stays_there_whichever_side_moves() {
    let dir = tempfile::tempdir().unwrap();
    let mut wrong = Vec::new();
    for side in 1..=4 {
        let made = plate_with_a_round(side);
        let path = dir.path().join(format!("plate{side}.sc"));
        let mut s = saved_and_opened(&made, |_| {});
        run(&mut s, "file.save_as", json!({"path": path}));
        for moved in 1..=4 {
            let mut opened = window(&path);
            opened.settle_recheck(true);
            for (how, mut s) in
                [("as made", plate_with_a_round(side)), ("opened", saved_and_opened(&made, |_| {})), ("opened with its model", opened)]
            {
                side_moved_out(&mut s, moved);
                if let Err(why) = round_is_on(&mut s, side) {
                    wrong.push(format!("w{side} rounded, w{moved} moved, {how}: {why}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A design without the mark, as releases up to 0.78.0 made it, keeps its names and what they find, also when
/// its patch is edited: the round of `w1` goes to the opposite side when `w4` moves.
#[test]
fn a_patch_saved_by_0_78_0_keeps_its_numbers() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-round-0.78.0.sc");
    let mut s = window(&fixture);
    let told = s.settle_recheck(true).join(" ");
    assert!(!told.contains("came out differently"), "{told}");
    round_is_on(&mut s, 1).unwrap();
    let held = ["F3:blend(F2:face:0~2)|F3:inner(F2:face:0)"];
    assert_eq!(kept(&s, "Fillet1").1, held);
    run(&mut s, "timeline.edit", json!({"feature": "Patch1", "set": {"crown": 0.1}}));
    assert_eq!(marked(&s), 0);
    round_is_on(&mut s, 1).unwrap();
    side_moved_out(&mut s, 4);
    let made = rounds(&mut s);
    assert!(made.len() == 1 && made[0].1[1] > 19.7, "{made:?}");
    assert_eq!(kept(&s, "Fillet1").1, held);
}

/// A flat plate `W` (40) by 30 with a round hole, from a sketch on the plane.
fn plate_on_the_plane(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(s, "sketch.line", json!({"points": [[0, 0], ["W", 0], ["W", 30], [0, 30]], "closed": true}));
    run(s, "sketch.circle.center", json!({"center": [8, 15], "radius": 3}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.patch", json!({"sketch": "S", "profiles": [0], "body_name": "P"}));
}

/// The patch thickened by 2 into body `T`.
fn thickened(s: &mut Session) {
    run(s, "surface.thicken", json!({"bodies": ["P"], "thickness": 2, "body_name": "T"}));
}

/// The top edge of the thickened plate's near side, at y = 0, rounded by 0.5.
fn near_side_rounded(s: &mut Session) {
    run(s, "solid.fillet", json!({"body": "T", "edges": [[20, 0, 2]], "radius": 0.5}));
}

/// The one round `T` has is on its near side, along the whole of its width `w`.
fn assert_round_is_near(s: &mut Session, w: f64, what: &str) {
    let made = rounds(s);
    assert!(made.len() == 1 && (made[0].1[0] - w / 2.0).abs() < 1e-3 && made[0].1[1] < 0.5, "{what}: {made:?}");
}

/// How many features name their edges by what they run along.
fn marked(s: &Session) -> usize {
    s.doc.features.iter().filter(|f| f.edges_along).count()
}

/// The names of the faces of body `T`, sorted.
fn walls(s: &mut Session) -> Vec<String> {
    let r = run(s, "model.faces", json!({"body": "T"}));
    let mut names: Vec<String> = r["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    names
}

/// Each wall of a thickened patch is named by the curve its edge runs along, the hole's too: of a sketch on
/// the plane, of a loop of a 3D sketch that lies in no plane, and of a sheet moved before it is
/// thickened. So is the edge an extension holds.
#[test]
fn the_walls_of_a_thickened_patch_are_named_by_its_curves() {
    let named = |maker: u64, face: &str, curves: &[&str]| {
        let mut want: Vec<String> = curves.iter().map(|c| format!("F{maker}:blend(F2:along:{c}|{face})")).collect();
        want.extend([face.to_string(), format!("F{maker}:inner({face})")]);
        want.sort();
        want
    };
    let mut s = Session::default();
    plate_on_the_plane(&mut s);
    thickened(&mut s);
    assert_eq!(walls(&mut s), named(3, "F2:face:0", &["l1", "l2", "l3", "l4", "c1"]));
    let mut s = Session::default();
    plate_on_the_plane(&mut s);
    run(&mut s, "solid.move", json!({"bodies": ["P"], "axis": [0, 0, 1], "angle": "90 deg", "translate": [5, 0, 0]}));
    thickened(&mut s);
    assert_eq!(walls(&mut s), named(4, "F2:face:0", &["l1", "l2", "l3", "l4", "c1"]));
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [0, 30]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "P"}));
    run(&mut s, "surface.extend", json!({"body": "P", "edges": [[40, 15, 0]], "distance": 5}));
    assert_eq!(kept(&s, "Extend1").1, ["F2:along:l2|F2:face:0"]);
    let mut s = Session::default();
    run(&mut s, "sketch.create3d", json!({"name": "S"}));
    run(&mut s, "sketch.line3d", json!({"points": [[-20, -20, 0], [20, -20, 6], [20, 20, 0], [-20, 20, 6], [-20, -20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "profiles_3d": [0], "body_name": "P"}));
    thickened(&mut s);
    // The face of a patch on a 3D loop has the name of the loop's curves (#45098).
    assert_eq!(walls(&mut s), named(3, "F2:loop:w1+w2+w3+w4", &["w1", "w2", "w3", "w4"]));
}

/// The plate narrowed from 40 to 20, less than it is deep, with the bottom side rounded: the round stays at y = 0.
/// By its number it went to the left side. At 40 again, with the bottom line deleted and drawn anew, the round
/// asks for its edge, as one on an extrusion does, and takes no other.
#[test]
fn a_round_on_a_thickened_patch_of_a_plane_sketch_follows_its_line() {
    let mut s = Session::default();
    plate_on_the_plane(&mut s);
    thickened(&mut s);
    near_side_rounded(&mut s);
    set(&mut s, "W", "20 mm");
    assert_round_is_near(&mut s, 20.0, "narrowed");
    set(&mut s, "W", "40 mm");
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.delete", json!({"entities": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "closed": false, "ids": ["m1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "timeline.inspect", json!({"feature": "Fillet1"}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("no longer exists as it was picked")), "{r}");
}

/// A patch saved before keeps its numbers when it is edited, by a field or by OK in its window, also where
/// nothing in the design holds one of them: an assembly or a drawing file may. So does a copy of it pasted
/// in the design, as a copy of one made now names its edges by their curves.
#[test]
fn an_older_patch_keeps_its_numbers_when_edited_and_when_copied() {
    let mut new = Session::default();
    plate_on_the_plane(&mut new);
    let copied = |s: &mut Session| {
        run(s, "timeline.copy", json!({"features": ["S", "Patch1"]}));
        run(s, "timeline.paste", json!({"translate": [100, 0, 0]}));
    };
    for by_window in [false, true] {
        let mut s = saved_and_opened(&new, without_the_mark);
        thickened(&mut s);
        let numbered = walls(&mut s);
        assert!(numbered.contains(&"F3:blend(F2:face:0~3)".to_string()), "{numbered:?}");
        if by_window {
            redefine(&mut s, "Patch1", "surface.patch", &json!({"sketch": "S", "profiles": [0], "body_name": "P"}));
        } else {
            run(&mut s, "timeline.edit", json!({"feature": "Patch1", "set": {"crown": 0.1}}));
        }
        assert_eq!(walls(&mut s), numbered, "window {by_window}");
        copied(&mut s);
        assert_eq!(marked(&s), 0, "window {by_window}");
    }
    copied(&mut new);
    assert_eq!(marked(&new), 2);
}

/// A patch of a sketch given the rim of a tube instead, by its fields or by OK in its window, numbers its edges
/// from then on. A round picked before asks for its edge and takes no other, until the change is undone. Picked
/// again it holds a number, which it still has when the patch is of its sketch once more.
#[test]
fn a_patch_given_body_edges_numbers_its_edges_from_then_on() {
    let rectangle = |s: &mut Session, name: &str| {
        run(s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [0, 30]], "closed": true}));
        run(s, "sketch.finish", json!({}));
    };
    let rim = json!([[20, 0, 10], [40, 15, 10], [20, 30, 10], [0, 15, 10]]);
    let error = |s: &mut Session| run(s, "timeline.inspect", json!({"feature": "Fillet1"}))["error"].as_str().unwrap_or_default().to_string();
    for by_window in [false, true] {
        let mut s = Session::default();
        rectangle(&mut s, "R");
        run(&mut s, "surface.extrude", json!({"sketch": "R", "distance": 10, "body_name": "Tube"}));
        rectangle(&mut s, "S");
        run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "P"}));
        thickened(&mut s);
        near_side_rounded(&mut s);
        assert_eq!(kept(&s, "Fillet1").1, ["F5:blend(F4:along:l1|F4:face:0)|F5:inner(F4:face:0)"]);
        let given = |s: &mut Session, fields: Value, params: Value| {
            if by_window {
                redefine(s, "Patch1", "surface.patch", &params);
            } else {
                run(s, "timeline.edit", json!({"feature": "Patch1", "set": fields}));
            }
        };
        let on_the_rim = |s: &mut Session| {
            given(s, json!({"sketch": null, "body": "Tube", "edges": rim}), json!({"body": "Tube", "edges": rim, "body_name": "P"}));
        };
        on_the_rim(&mut s);
        assert_eq!(marked(&s), 0, "window {by_window}");
        assert!(error(&mut s).contains("no longer exists as it was picked"), "window {by_window}: {}", error(&mut s));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((marked(&s), error(&mut s)), (1, String::new()), "window {by_window}");
        assert_round_is_near(&mut s, 40.0, "undone");
        on_the_rim(&mut s);
        redefine(&mut s, "Fillet1", "solid.fillet", &json!({"body": "T", "edges": [[20, 0, 12]], "radius": 0.5}));
        assert_eq!(kept(&s, "Fillet1").1, ["F5:blend(F4:face:0~2)|F5:inner(F4:face:0)"]);
        assert_round_is_near(&mut s, 40.0, "picked again");
        given(&mut s, json!({"sketch": 3, "body": null, "edges": []}), json!({"sketch": "S", "body_name": "P"}));
        assert_eq!((marked(&s), error(&mut s)), (0, String::new()), "window {by_window}");
        assert_round_is_near(&mut s, 40.0, "of its sketch again");
    }
}

/// The plate in a component placed twice, first where it was made. What the model shows there are copies of its
/// bodies, and the first are the bodies themselves, not moved. The sheet's edges have the names of their
/// curves in both, so a saved selection of the near edge still selects it when the plate is narrowed from 40 to 20 (by
/// its number it selected the hole's rim), and the round on the thickened plate stays on that side.
#[test]
fn a_component_of_a_thickened_patch_keeps_its_edges_names() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    plate_on_the_plane(&mut s);
    thickened(&mut s);
    near_side_rounded(&mut s);
    run(&mut s, "occurrence.copy", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    let patch = s.doc.features.iter().find(|f| f.name == "Patch1").unwrap().id;
    let names = |s: &mut Session, body: &str| {
        let r = run(s, "model.edges", json!({"body": body}));
        let mut names: Vec<String> = r["edges"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect();
        names.sort();
        names
    };
    let want = ["c1", "l1", "l2", "l3", "l4"].map(|curve| format!("F{patch}:along:{curve}|F{patch}:face:0"));
    assert_eq!(names(&mut s, "P"), want);
    assert_eq!(names(&mut s, "P (Part:2)"), want);
    run(&mut s, "named_selection.save", json!({"name": "Near", "items": [{"type": "edge", "body": "P", "point": [20, 0, 0]}]}));
    set(&mut s, "W", "20 mm");
    assert_round_is_near(&mut s, 20.0, "in the component");
    run(&mut s, "named_selection.apply", json!({"selection": "Near"}));
    let selected = run(&mut s, "selection.get", json!({}))["items"][0].clone();
    assert!((selected["length_mm"].as_f64().unwrap() - 20.0).abs() < 1e-6, "{selected}");
    assert_eq!((&selected["name"], &selected["start"][1], &selected["end"][1]), (&json!(want[1]), &json!(0.0), &json!(0.0)), "{selected}");
}

/// A drawing of the open design with a top view, and a note on the top edge of the thickened plate's right-hand side.
fn right_side_noted(s: &mut Session) -> Value {
    run(s, "drawing.create", json!({"name": "D1"}));
    run(s, "drawing.view.base", json!({"view": "top", "sheet": "Sheet 1"}));
    let edge = json!({"edge": {"view": "Top", "edge": [40, 15, 2]}});
    run(s, "drawing.note.add", json!({"anchor": edge, "at": [20, 10], "content": "Side"}))["note"].clone()
}

/// Other files hold the walls of a part's thickened patch by name, where the part can't see it: an assembly links the
/// part and has a round on the near wall and a drawing with a note on the right-hand one, and the part has a drawing
/// file of its own with such a note. The part, opened alone, is narrowed from 40 to 20, and the round and the notes
/// stay on their walls. (By the edges' numbers the round went to the hole's rim and both notes to the back wall, with
/// nothing said.)
///
/// A patch saved before it could name its edges is edited first. A flat one shows no crown, so the update finds nothing
/// changed, no wall's name either. Narrowed then to 36, where each number is still on its side, the walls are found.
#[test]
fn an_assembly_and_a_drawing_file_keep_their_walls_of_a_thickened_patch() {
    let dir = tempfile::tempdir().unwrap();
    for older in [false, true] {
        let (path, drawing) = (dir.path().join(format!("part-{older}.sc")), dir.path().join(format!("part-{older}.scdwg")));
        let mut part = Session::default();
        plate_on_the_plane(&mut part);
        if older {
            part = saved_and_opened(&part, without_the_mark);
        }
        thickened(&mut part);
        run(&mut part, "file.save_as", json!({"path": path}));
        let on_the_part = right_side_noted(&mut part);
        run(&mut part, "drawing.save_file", json!({"drawing": "D1", "path": drawing}));

        let mut assembly = Session::default();
        run(&mut assembly, "component.insert_design", json!({"path": path, "name": "Part"}));
        near_side_rounded(&mut assembly);
        assert_round_is_near(&mut assembly, 40.0, "linked");
        let on_the_link = right_side_noted(&mut assembly);

        let mut part = window(&path);
        part.settle_recheck(true);
        let saved_and_updated = |part: &mut Session, assembly: &mut Session| {
            run(part, "file.save", json!({}));
            let r = run(assembly, "component.update_links", json!({}));
            assert_eq!(r["warnings"], json!([]), "older {older}: {r}");
            r["updated"].clone()
        };
        if older {
            run(&mut part, "timeline.edit", json!({"feature": "Patch1", "set": {"crown": 0.1}}));
            assert_eq!(saved_and_updated(&mut part, &mut assembly), json!([]));
        }
        let w = if older { 36.0 } else { 20.0 };
        set(&mut part, "W", &format!("{w} mm"));
        assert_eq!(saved_and_updated(&mut part, &mut assembly), json!(["Part"]), "older {older}");
        assert_round_is_near(&mut assembly, w, &format!("updated, older {older}"));
        assert_eq!(said(&mut assembly, "Fillet1"), "", "older {older}");
        run(&mut part, "drawing.open_file", json!({"path": drawing}));
        for (s, note) in [(&mut assembly, on_the_link), (&mut part, on_the_part)] {
            let r = run(s, "drawing.note.inspect", json!({"note": note}));
            let at: [f64; 2] = std::array::from_fn(|i| r["point"][i].as_f64().unwrap_or(f64::NAN));
            assert!((at[0] - w).abs() < 1e-6 && (at[1] - 15.0).abs() < 1.0, "older {older}: {r}");
        }
    }
}

/// A rectangle `w` by `h` with its far side extended by `more`, the corner of the lines `corner` then rounded in the
/// sketch by 3 mm, and `name` changed to `value`.
fn corner_rounded_then_resized([w, h]: [f64; 2], more: f64, corner: [&str; 2], (name, value): (&str, &str)) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": format!("{w} mm")}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": format!("{h} mm")}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], ["W", 0], ["W", "H"], [0, "H"]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Outline", "body_name": "Sheet"}));
    run(&mut s, "surface.extend", json!({"body": "Sheet", "edges": [[w / 2.0, h, 0]], "distance": more}));
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    run(&mut s, "sketch.fillet", json!({"a": corner[0], "b": corner[1], "radius": "3 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    set(&mut s, name, value);
    s
}

/// The two examples of a corner added in #40636, on a patch. 46.4 by 22.47 with the far side extended by 5, a near corner
/// rounded and the depth changed to 25.24: the far side is still extended, to 30.24, where 0.78.0 says
/// that the edge is gone. And 40.52 by 27.14 extended by 6.89, narrowed to 20.04, where the pick is 0.22 from the
/// right-hand side: to 34.03, where 0.78.0 extends that side.
#[test]
fn a_corner_rounded_and_a_resize_leave_the_extended_side_of_a_patch() {
    let mut s = corner_rounded_then_resized([46.4, 22.47], 5.0, ["l1", "l2"], ("H", "25.24 mm"));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 46.4, 30.24, 0.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
    let mut s = corner_rounded_then_resized([40.52, 27.14], 6.89, ["l4", "l1"], ("W", "20.04 mm"));
    assert_bounds(&mut s, "Sheet", [0.0, 0.0, 0.0, 20.04, 34.03, 0.0]);
    assert_eq!(said(&mut s, "Extend1"), "");
}
