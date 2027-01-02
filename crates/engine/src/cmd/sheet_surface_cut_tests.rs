//! Cuts on a sheet made from surfaces (#6748): what a feature that is not sheet metal cuts from
//! the sheet's body is read back onto its flat panels. A cut through the sheet is a cut-out of
//! its flat; a cut that stops on a floor inside the thickness is a pocket, measured from the
//! face on the sheet's surface; a cut through a pocket takes it with the material; what the
//! sheet can't keep is refused, and the sheet stays as it was.

use cad_geom::det::DetMath;
use solidcraft_derive::json;
use std::f64::consts::{FRAC_1_SQRT_2, PI, SQRT_2};

use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};

use super::*;

const T: f64 = 2.0;

/// A session checking each step: each cut is also weighed against what the sheet reads of it.
fn session() -> Session {
    let mut s = Session::default();
    s.set_validation(solidcraft_kernel::Validation::EachStep);
    s
}

/// A plate 100 x 60 x 2 thickened from its top (the sheet's surface, z = 2; the material below).
fn plate() -> Session {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": T, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, T]}));
    s
}

/// A rectangle from `p0` to `p1` sketched `at` mm up the z axis, cut `depth` from there into
/// the plate, down when `down`, else up.
fn engrave(s: &mut Session, name: &str, at: f64, p0: [f64; 2], p1: [f64; 2], depth: f64, down: bool) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": at, "name": name}));
    run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    run(s, "sketch.finish", json!({}));
    let direction = if down { "negative" } else { "positive" };
    run(s, "solid.extrude", json!({"sketch": name, "distance": depth, "operation": "cut", "direction": direction}));
}

fn pockets(s: &mut Session) -> Vec<Value> {
    flat(s)["pockets"].as_array().cloned().unwrap_or_default()
}

fn exact_volume(s: &Session) -> f64 {
    s.model
        .state()
        .bodies
        .iter()
        .find(|b| b.name == "Plate")
        .map_or(f64::NAN, |b| solidcraft_kernel::measure_mass(&b.body).map_or(f64::NAN, |m| m.volume))
}

/// A hole drilled through a folded sheet, in its base or in a flange, is a cut-out of the flat
/// where the panel puts it; the folded part keeps it.
#[test]
fn a_hole_drilled_through_a_folded_sheet_is_a_cut_out_of_its_flat() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v0 = exact_volume(&s);
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "diameter": 10}));
    run(&mut s, "solid.hole", json!({"position": [50, 0, 12], "diameter": 6}));
    let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 2 && (radii[0] - 3.0).abs() < 1e-9 && (radii[1] - 5.0).abs() < 1e-9, "{radii:?}");
    let want = v0 - PI * (25.0 + 9.0) * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    // Unfolded and folded again, the holes stay.
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// Sketches a wavy outline 80 mm long, 20 mm deep below its waves, starting at (`x`, `y`): eight
/// curves that all but line up where they meet, each turning 4e-5 rad from the one before it, as
/// an imported outline's curves do. Returns its area.
fn wave(s: &mut Session, name: &str, x: f64, y: f64) -> f64 {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    let mut segs = Vec::new();
    for k in 0..8 {
        let (x0, up) = (x + 10.0 * f64::from(k), if k % 2 == 0 { 3.0 } else { -3.0 });
        // The way in is a hair off the way out of the curve before.
        let (dx, dy) = if k == 0 { (10.0 / 3.0, up) } else { (10.0 / 3.0 + 1.2e-4, up * (1.0 - 4.444e-5)) };
        let p = [[x0, y], [x0 + dx, y + dy], [x0 + 20.0 / 3.0, y + up], [x0 + 10.0, y]];
        run(s, "sketch.spline.control_point", json!({"points": p}));
        let [p0, p1, p2, p3] = p.map(|[x, y]| Vec2::new(x, y));
        segs.push(Seg2::Cubic { p0, p1, p2, p3 });
    }
    let corners = [[x + 80.0, y], [x + 80.0, y - 20.0], [x, y - 20.0], [x, y]];
    run(s, "sketch.line", json!({"points": corners}));
    run(s, "sketch.finish", json!({}));
    segs.extend(corners.windows(2).map(|w| Seg2::Line { a: Vec2::new(w[0][0], w[0][1]), b: Vec2::new(w[1][0], w[1][1]) }));
    Region2 { outer: Loop2 { segs }, holes: Vec::new() }.area()
}

/// #35933: an outline whose curves all but line up where they meet, such as an imported one, was
/// refused both as a sheet and as a cut in a flat one ("an edge of the folded sheet bends too much
/// to follow"): its curves were walled as one, which turns no corner however small.
#[test]
fn an_outline_whose_curves_all_but_line_up_makes_a_sheet_and_cuts_one() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    let area = wave(&mut s, "Wave", 0.0, 0.0);
    run(&mut s, "sheet.flange", json!({"sketch": "Wave", "body_name": "Plate"}));
    assert!((exact_volume(&s) - area * T).abs() < 1e-6 * area * T, "{} vs {}", exact_volume(&s), area * T);

    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v0 = exact_volume(&s);
    let want = v0 - wave(&mut s, "Wave", 10.0, 35.0) * T;
    run(&mut s, "solid.extrude", json!({"sketch": "Wave", "operation": "cut", "extent": "through_all", "direction": "symmetric"}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// #41841: on a long sheet the hem gap is smaller than the tolerance for matching faces.
/// The other layer across the gap must not become the floor of a pocket.
#[test]
fn drilling_through_a_narrow_hem_removes_only_two_discs() {
    for flip in [false, true] {
        let mut s = Session::default();
        rule(&mut s, "Test", 2.5, 0.44, 2.5, 0.5);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1800, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
        run(&mut s, "sheet.hem", json!({"edges": [[900, 0, 2.5]], "length": 10, "gap": "0.0001 mm", "flip": flip}));
        let before = volume(&mut s);
        run(&mut s, "solid.cylinder", json!({"base": [900, 5, -20], "axis": [0, 0, 1], "height": 40, "radius": 2, "operation": "cut"}));
        let want = before - 2.0 * PI * 2.0 * 2.0 * 2.5;
        let after = volume(&mut s);
        assert!((after - want).abs() < 1e-6, "flip {flip}: {after} vs {want}");
        assert!(pockets(&mut s).is_empty(), "flip {flip}");
        let circles = flat_circles(&mut s);
        assert!(circles.len() == 2 && circles.iter().all(|(r, _)| (r - 2.0).abs() < 1e-9), "flip {flip}: {circles:?}");
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
        let refolded = volume(&mut s);
        assert!((refolded - want).abs() < 1e-6, "flip {flip}, refolded: {refolded} vs {want}");
    }
}

/// #45236: three flanges in a row, a window cut out of the last one (the lip) down to its bend, and a
/// tab in the window that ends at x = 86, on the plane of the lip's far face. A round on the lip's
/// corner 80 mm away was refused at about half of the K-factors: with a rounding in where the fold puts
/// the lip, the tab's end was read as the floor of a pocket in it. The round takes 4 - pi mm3 off, 1 mm
/// thick. The same with the tab's end a hair inside the lip.
#[test]
fn a_tab_that_ends_level_with_a_lip_leaves_its_far_corner_free_to_round() {
    for (end, k_factors) in [(86.0, &[0.2, 0.25, 0.3, 0.31, 0.38, 0.4, 0.44, 0.45, 0.5][..]), (85.99999, &[0.3, 0.4][..])] {
        for &k in k_factors {
            let mut s = Session::default();
            run(&mut s, "sheet.manage_rules", json!({"name": "Rule", "active": true, "thickness": "1 mm", "bend_radius": "1 mm", "k_factor": k}));
            let outline = |s: &mut Session, name: &str, z: f64, p0: [f64; 2], p1: [f64; 2]| {
                run(s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
                run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
                run(s, "sketch.finish", json!({}));
            };
            outline(&mut s, "Blank", 0.0, [0.0, 0.0], [100.0, 200.0]);
            run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
            for (edge, height) in [([100, 80, 1], 22), ([99, 80, 22], 15), ([85, 80, 22], 11)] {
                run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [edge], "height": height, "angle": "90 deg", "position": "inside"}));
            }
            outline(&mut s, "Window", 32.0, [85.0, 80.0], [87.0, 140.0]);
            run(&mut s, "solid.extrude", json!({"sketch": "Window", "operation": "cut", "direction": "negative", "distance": 11}));
            outline(&mut s, "Strip", 22.0, [end, 82.0], [87.0, 138.0]);
            run(&mut s, "sheet.tab", json!({"sketch": "Strip"}));
            let before = volume(&mut s);
            run(&mut s, "solid.fillet", json!({"edges": [[85.5, 0, 32]], "radius": 2}));
            let (after, want) = (volume(&mut s), before - (4.0 - PI));
            assert!((after - want).abs() < 1e-5, "tab from {end}, K {k}: {after} vs {want}");
        }
    }
}

/// #32780: a base, a leg bent up from it, and on the leg an end flange folded back over the base
/// and a side flange whose top end stands 1 mm into the end flange's thickness. The end flange's
/// faces show that end unevenly, before any cut. A hole 2 mm deep in the base under the end
/// flange, 78 mm below it, was refused as reaching a bend or a seam: read with the cut, the end
/// flange was held to faces that agree, though the hole left it as it was. The hole is cut,
/// π · 2.5² · 2 mm³, where the same hole clear of the end flange always was, and stays through an
/// unfold and a refold.
#[test]
fn a_hole_in_the_base_under_a_flange_whose_faces_differ_is_cut() {
    // The sheet's body, whatever it is called.
    let exact_volume =
        |s: &Session| s.model.state().bodies.first().map_or(f64::NAN, |b| solidcraft_kernel::measure_mass(&b.body).map_or(f64::NAN, |m| m.volume));
    // Under the end flange in the middle, clear of it, and under it near the side flange.
    for (x, y) in [(12.0, 30.0), (60.0, 30.0), (12.0, 5.0)] {
        let mut s = session();
        run(&mut s, "sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.44, "bend_radius": "2 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "name": "Web"}));
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [[0, 30, 2]], "height": "80", "angle": "90 deg", "position": "inside", "name": "Leg"}),
        );
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [[2, 30, 80]], "height": "25", "angle": "90 deg", "position": "inside", "name": "End"}),
        );
        let side = json!({"type": "edge", "edges": [[2, 0, 40]], "height": "25", "angle": "90 deg", "position": "inside", "start_setback": "1",
            "end_setback": "1", "name": "Side"});
        run(&mut s, "sheet.flange", side);
        let v0 = exact_volume(&s);
        run(&mut s, "solid.hole", json!({"position": [x, y, 0], "direction": [0, 0, 1], "diameter": "5", "depth": "2", "name": "H"}));
        let want = v0 - PI * 2.5 * 2.5 * 2.0;
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "at {x}, {y}: {} vs {want}", exact_volume(&s));
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "at {x}, {y}, refolded: {} vs {want}", exact_volume(&s));
    }
}

/// A 200 x 100 base with a 30 high wall inside along its edge at y = 100, unfolded, a cut in the
/// flat from (150, 80) across the wall's bend and on past the base's end at x = 200, and folded
/// again: the cut leaves new free edges on the base, the one along it from (150, 80) to (200, 80).
fn cut_across_the_wall() -> Session {
    let mut s = session();
    rule(&mut s, "AL2", T, 0.44, 2.0, T);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "name": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[100, 100, T]], "height": 30, "position": "inside"}));
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "solid.box", json!({"corner": [150, 80, -1], "length": 51, "width": 80, "height": 4, "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    s
}

/// Checks that a 15 high edge flange inside on the edge from (150, 80) to (200, 80) of
/// [`cut_across_the_wall`], whose volume was `v0` and its round faces `c0`, stands there.
fn flanged_on_the_cut_edge(s: &mut Session, v0: f64, c0: Option<u64>) {
    let bends = flat(s)["bends"].as_array().cloned().unwrap_or_default();
    // The wall's bend, which the cut left 150 long, and the new flange's bend along the 50 long edge.
    let mut lengths: Vec<f64> = bends.iter().filter_map(|b| b["length"].as_f64()).collect();
    lengths.sort_by(f64::total_cmp);
    assert!(lengths.len() == 2 && (lengths[0] - 50.0).abs() < 1e-9 && (lengths[1] - 150.0).abs() < 1e-9, "{bends:?}");
    // The new bend adds its two round faces, inside and outside.
    assert!(c0.is_some(), "the body's faces are classified");
    assert_eq!(cylinders(s), c0.map(|c| c + 2));
    // Inside, the flange's outer face stays on the edge's line, so along its 50 the base gives
    // up the bend's outside setback, (R + T) tan 45° = 4, and the flange adds its leg,
    // 15 - (R + T) = 11, T thick, and its bend, a quarter of the ring between R and R + T. The
    // base runs on past the bend's end at (150, 80), so the rule's bend relief (a slot T wide,
    // T / 2 deep) cuts from it, T thick, a slot from T / 2 inside the bend's start out past the
    // bend's allowance π/2 (R + K T) and the leg to the slot's width beyond the flange's far edge.
    let (r, leg, ba) = (2.0, 15.0 - 4.0, PI / 2.0 * (2.0 + 0.44 * T));
    let slot = T * (T / 2.0 + ba + leg + T);
    let want = v0 + T * 50.0 * (leg - 4.0) + 50.0 * PI / 4.0 * ((r + T) * (r + T) - r * r) - T * slot;
    assert!((exact_volume(s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(s));
}

/// The round faces of the body.
fn cylinders(s: &mut Session) -> Option<u64> {
    run(s, "inspect.measure", json!({}))["bodies"][0]["face_types"]["cylinder"].as_u64()
}

/// A cut in the flat that runs from the base across the wall's bend and takes that end of the
/// bend away leaves new free edges on the base. Folded again, an edge flange takes the one along
/// the base, as it takes an edge of a cut that stops short of the bend (#25042).
#[test]
fn an_edge_flange_takes_an_edge_that_a_flat_cut_across_a_bend_leaves() {
    let mut s = cut_across_the_wall();
    let (v0, c0) = (exact_volume(&s), cylinders(&mut s));
    // The edge from (150, 80) to (200, 80), on the base's top face, kept by its name.
    run(&mut s, "sheet.flange", json!({"edges": [[175, 80, T]], "height": 15, "position": "inside", "name": "Lip"}));
    let named = s.doc.find_feature("Lip").map(|f| f.edge_names.clone()).unwrap_or_default();
    assert!(named.first().is_some_and(|n| !n.is_empty()), "{named:?}");
    flanged_on_the_cut_edge(&mut s, v0, c0);
}

/// A pick on that edge 1 from its end at (200, 80) lies within reach (twice the thickness) of
/// the base's end at x = 200 as well, whose edge in the base's outline still runs on where the
/// cut took the material. The edge the cut left is the nearer, and the flange stands on it.
#[test]
fn an_edge_flange_picked_near_the_end_of_an_edge_a_flat_cut_across_a_bend_leaves_takes_it() {
    let mut s = cut_across_the_wall();
    let (v0, c0) = (exact_volume(&s), cylinders(&mut s));
    run(&mut s, "sheet.flange", json!({"edges": [[199, 80, T]], "height": 15, "position": "inside"}));
    flanged_on_the_cut_edge(&mut s, v0, c0);
}

/// An 80 x 50 base with a flange along y = 0, its end past x = 70 cut off through the base, the
/// bend and the flange at once, or both ends (x 10 ... 70). A flange added then on the far edge is as
/// long as what is left of that edge, wherever along it the pick lies. It ran on to x = 80.
#[test]
fn an_edge_flange_is_as_long_as_the_edge_a_cut_across_a_bend_beside_it_left() {
    for (from, pick) in [(0.0, 35.0), (0.0, 69.0), (10.0, 35.0), (10.0, 11.0)] {
        let what = format!("cut to x {from} ... 70, picked at {pick}");
        let mut s = session();
        rule(&mut s, "AL2", T, 0.44, 2.0, T);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "name": "Base", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"edges": [[40, 0, T]], "height": 15, "position": "inside"}));
        let whole = exact_volume(&s);
        let long = 70.0 - from;
        run(&mut s, "solid.box", json!({"corner": [70, -10, -10], "length": 20, "width": 80, "height": 40, "operation": "cut"}));
        if from > 0.0 {
            run(&mut s, "solid.box", json!({"corner": [-10, -10, -10], "length": 10.0 + from, "width": 80, "height": 40, "operation": "cut"}));
        }
        let v0 = exact_volume(&s);
        assert!((v0 - whole * long / 80.0).abs() < 1e-6 * v0, "{what}: cut to {v0}");
        run(&mut s, "sheet.flange", json!({"edges": [[pick, 50, T]], "height": 15, "position": "inside"}));
        let bends = flat(&mut s)["bends"].as_array().cloned().unwrap_or_default();
        let lengths: Vec<f64> = bends.iter().filter_map(|b| b["length"].as_f64()).collect();
        assert!(lengths.len() == 2 && lengths.iter().all(|l| (l - long).abs() < 1e-9), "{what}: {bends:?}");
        // Inside, the base gives up the bend's outside setback (R + T) = 4 along the edge, and the
        // flange adds its leg, 15 - 4, and its bend, a quarter of the ring between R and R + T.
        let want = v0 + long * (T * (11.0 - 4.0) + PI / 4.0 * ((2.0 + T) * (2.0 + T) - 4.0));
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{what}: {} vs {want}", exact_volume(&s));
        for command in ["sheet.unfold", "sheet.refold"] {
            run(&mut s, command, json!({}));
        }
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{what}, refolded: {} vs {want}", exact_volume(&s));
    }
}

/// `sheet-flange-edge-shortened-by-cut-0.70.0.sc` was saved by the released SolidCraft 0.70.0
/// (`solidcraft-cli run --save`): an 80 x 50 base with a flange along y = 0, everything past x = 60
/// cut off with a box, and a flange on the edge at y = 50, which that release built 80 long on the
/// 60 that are left. It opens as saved, the rebuild says the plate came out differently, and Undo
/// shows the flange as long as its edge.
#[test]
fn an_edge_flange_past_a_cut_saved_by_0_70_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-flange-edge-shortened-by-cut-0.70.0.sc");
    let far = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"]["max"][0].as_f64().unwrap_or(f64::NAN);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = exact_volume(&opened);
    assert!((far(&mut opened) - 80.0).abs() < 1e-6, "shown as 0.70.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((exact_volume(&opened) - saved).abs() < 1e-6, "kept as saved: {}", exact_volume(&opened));
    run(&mut opened, "edit.undo", json!({}));
    assert!((far(&mut opened) - 60.0).abs() < 1e-6, "rebuilt: {}", far(&mut opened));
    let bends = flat(&mut opened)["bends"].as_array().cloned().unwrap_or_default();
    assert!(bends.len() == 2 && bends.iter().all(|b| b["length"].as_f64().is_some_and(|l| (l - 60.0).abs() < 1e-9)), "{bends:?}");
}

/// 30 high, the flange lies flat from its bend's start at y = 80 - 4 out past its allowance
/// π/2 (R + K T) and its leg, 30 - 4, to y = 106.5, across the wall's bend, which starts at
/// y = 100 - 4 = 96: where the cut took the wall's material, which would come back. It is refused.
#[test]
fn an_edge_flange_on_an_edge_a_flat_cut_across_a_bend_leaves_is_refused_where_it_lies_on_the_bend() {
    let mut s = cut_across_the_wall();
    let v0 = exact_volume(&s);
    let e = s.execute("sheet.flange", &json!({"edges": [[175, 80, T]], "height": 30, "position": "inside"})).unwrap_err().to_string();
    assert!(e.contains("make the flange lower"), "{e}");
    assert!((exact_volume(&s) - v0).abs() < 1e-9 * v0, "{} vs {v0}", exact_volume(&s));
}

/// `sheet-flange-cut-across-bend-near-end-0.67.1.sc` was saved by the released SolidCraft 0.67.1
/// (`solidcraft-cli run`, headless) from [`cut_across_the_wall`] with a 15 high edge flange
/// inside, `Lip`, picked at (199, 80): that release built it on the base's end at x = 200, 80
/// long. Opened now, the design is shown as saved at first, the rebuild beside the window says the
/// plate came out differently and keeps it as saved, and Undo shows the flange on the cut's edge
/// (#25042). A file another release saved is evaluated again whatever its fingerprints
/// (`native_cache.rs` `standing`); the edge flange's own salt, for a model kept by fingerprint, is
/// checked in `crates/doc` (`eval_cost_tests.rs`).
#[test]
fn an_edge_flange_picked_near_the_end_of_a_cut_edge_saved_by_0_67_1_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-flange-cut-across-bend-near-end-0.67.1.sc");
    let mut fresh = cut_across_the_wall();
    let (v0, c0) = (exact_volume(&fresh), cylinders(&mut fresh));
    run(&mut fresh, "sheet.flange", json!({"edges": [[199, 80, T]], "height": 15, "position": "inside", "name": "Lip"}));
    let rebuilt = exact_volume(&fresh);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = exact_volume(&opened);
    assert!((saved - rebuilt).abs() > 1.0, "shown as 0.67.1 saved it at first: {saved} mm³, rebuilt {rebuilt} mm³");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((exact_volume(&opened) - saved).abs() < 1e-6, "kept as saved: {}", exact_volume(&opened));
    run(&mut opened, "edit.undo", json!({}));
    flanged_on_the_cut_edge(&mut opened, v0, c0);
}

/// A vertical base carries a web with two parallel flanges bent down from it. A triangle below
/// the bends clips the free corner of each flange in one Through All cut.
#[test]
fn a_through_all_notch_cuts_both_parallel_flanges() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[2, 30, 12]], "height": 80, "position": "inside"}));
    run(&mut s, "sheet.flange", json!({"edges": [[40, 0, 10], [40, 60, 10]], "height": 20, "position": "inside"}));

    let before_volume = exact_volume(&s);
    let (before_area, before_cutouts) = flat_outline(&mut s);
    let bends = flat(&mut s)["bends"].clone();
    assert_eq!(bends.as_array().unwrap().len(), 3);
    let probes = json!({"body": "Plate", "points": [[70, 1, -5], [70, 59, -5]]});
    let classes = |s: &mut Session| run(s, "inspect.classify_points", probes.clone());
    let before = classes(&mut s);
    assert_eq!(before["results"][0]["class"], "inside");
    assert_eq!(before["results"][1]["class"], "inside");

    run(&mut s, "sketch.create", json!({"name": "Cut", "plane": {"x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[14, -8], [80, -8], [80, 4]], "closed": true, "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "direction": "negative", "operation": "cut"}));

    let removed_area = 2.0 * (80.0 - 14.0) * (4.0 - (-8.0)) / 2.0;
    let expected_volume = before_volume - T * removed_area;
    let (after_area, after_cutouts) = flat_outline(&mut s);
    assert!((before_area - after_area - removed_area).abs() < 1e-7, "flat area lost {}", before_area - after_area);
    assert_eq!(after_cutouts, before_cutouts);
    assert_eq!(flat(&mut s)["bends"], bends);

    let check_folded = |s: &mut Session| {
        let volume = exact_volume(s);
        assert!((volume - expected_volume).abs() < 1e-7, "{volume} vs {expected_volume}");
        let after = classes(s);
        assert_eq!(after["results"][0]["class"], "outside");
        assert_eq!(after["results"][1]["class"], "outside");
        let measure = run(s, "inspect.measure", json!({"bodies": ["Plate"]}));
        let body = &measure["bodies"][0];
        // Both inside-position corners now close (30 faces, 68 edges, 40 vertices before the cut),
        // and each clipped corner adds one face, three edges and two net vertices (V - E + F = 2).
        assert_eq!(body["faces"], 32);
        assert_eq!(body["edges"], 74);
        assert_eq!(body["vertices"], 44);
        assert_eq!(body["kernel"]["shells"], 1);
    };
    check_folded(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    check_folded(&mut s);
}

/// An engraving cut 0.5 into the sheet's surface is a pocket down from the flat's face on the
/// surface, its top (z 1.5…2), on its DXF layer; a hole drilled through it is a cut-out of the
/// flat and a hole in the pocket. Cut into the other face, an engraving is a pocket from z 0 to 0.5.
#[test]
fn an_engraving_is_a_pocket_and_a_hole_through_it_takes_it_with_the_material() {
    let mut s = plate();
    engrave(&mut s, "Label", T, [10.0, 10.0], [30.0, 20.0], 0.5, true);
    let v1 = 100.0 * 60.0 * T - 200.0 * 0.5;
    assert!((exact_volume(&s) - v1).abs() < 1e-6 * v1, "{}", exact_volume(&s));
    let p = pockets(&mut s);
    assert!(p.len() == 1 && (p[0]["depth_mm"].as_f64().unwrap_or(0.0) - 0.5).abs() < 1e-9 && p[0]["z1_mm"].as_f64() == Some(T), "{p:?}");
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or("").to_string();
    assert_eq!((lines_on(&dxf, "OUTLINE"), lines_on(&dxf, "POCKET_TOP_Z1.500000_TO_2.000000_MM")), (4, 4), "{dxf}");
    // Through the middle of it.
    run(&mut s, "solid.hole", json!({"position": [20, 15, T - 0.5], "diameter": 4}));
    let v2 = v1 - PI * 4.0 * (T - 0.5);
    assert!((exact_volume(&s) - v2).abs() < 1e-6 * v2, "{} vs {v2}", exact_volume(&s));
    assert_eq!(flat_circles(&mut s).len(), 1);
    let p = pockets(&mut s);
    assert!(p.len() == 1 && p[0]["cutouts"].as_array().map(Vec::len) == Some(1), "{p:?}");
    // The other face.
    engrave(&mut s, "Under", 0.0, [60.0, 10.0], [80.0, 20.0], 0.5, false);
    let p = pockets(&mut s);
    assert!(p.iter().any(|x| x["z0_mm"].as_f64() == Some(0.0) && x["side"] == "bottom"), "{p:?}");
}

/// Engravings from both faces that meet in the thickness cut through where they overlap: the
/// overlap is a cut-out of the flat, the rest of each a pocket from its own face.
#[test]
fn engravings_from_both_faces_that_meet_cut_through_where_they_overlap() {
    let mut s = plate();
    engrave(&mut s, "Top", T, [10.0, 10.0], [30.0, 30.0], 1.2, true);
    engrave(&mut s, "Bottom", 0.0, [20.0, 20.0], [40.0, 40.0], 1.0, false);
    let f = flat(&mut s);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(1), "{f}");
    let p = pockets(&mut s);
    assert_eq!(p.len(), 2, "{p:?}");
    let want = 100.0 * 60.0 * T - 300.0 * 1.2 - 300.0 * 1.0 - 100.0 * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A counterbored hole is a cut-out of the flat and a ring-shaped pocket round it.
#[test]
fn a_counterbore_is_a_cut_out_and_a_ring_pocket() {
    let mut s = plate();
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "type": "counterbore", "diameter": 6, "cb_diameter": 10, "cb_depth": 1}));
    assert_eq!(flat_circles(&mut s).len(), 1);
    let p = pockets(&mut s);
    assert!(
        p.len() == 1 && p[0]["cutouts"].as_array().map(Vec::len) == Some(1) && (p[0]["depth_mm"].as_f64().unwrap_or(0.0) - 1.0).abs() < 1e-9,
        "{p:?}"
    );
    let want = 100.0 * 60.0 * T - PI * 9.0 * T - PI * (25.0 - 9.0) * 1.0;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A corner rounded through the thickness is an arc of the flat's outline.
#[test]
fn a_corner_rounded_through_the_sheet_is_an_arc_of_its_outline() {
    let mut s = plate();
    run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 1]], "radius": 5}));
    assert_eq!(dxf_entities(&mut s), (4, 1, 0));
    let want = 100.0 * 60.0 * T - (25.0 - PI * 25.0 / 4.0) * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

#[test]
fn a_large_base_flange_keeps_a_small_corner_round_in_the_body_and_flat() {
    let mut s = Session::default();
    let (t, r) = (0.7, 3.0);
    rule(&mut s, "Test", t, 0.44, t, t);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [860, 2160]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    let before = exact_volume(&s);
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, t / 2.0]], "radius": r, "tangent_chain": false}));

    // The corner loses the part of an r × r square outside the quarter circle, through the sheet.
    let removed = before - exact_volume(&s);
    let want = t * r * r * (1.0 - PI / 4.0);
    assert!((removed - want).abs() < 1e-6, "removed {removed} mm³, expected {want}");
    assert_eq!(dxf_entities(&mut s), (4, 1, 0));
}

/// #42313: a round on a corner far from any bend takes only the corner, also where an edge flange
/// along the sheet stops a few thousandths of a millimetre short of its edge's ends, a tear relief
/// beside each end. No wall of the round reaches or ends the flange's bend, and the bend stays. It
/// was taken out whole and the round refused: at 0.01 mm the sheet's panels showed the bend's
/// 2π mm² × 166.98 mm less than the body (at 0.02 mm the round built). The parts are the issue's
/// (an L of legs 65 and 100 long, 1000 deep, 2 thick, a 70 × 90 tab on the end of its bottom leg,
/// a 60 mm flange along that end, a 20 mm round on the tab's far corner) and one with no tab,
/// rounded at the bottom leg's other end. Each corner loses the part of an r × r square outside
/// the quarter circle, through the sheet: t r² (1 - π/4).
#[test]
fn a_round_far_from_a_bend_that_stops_a_hair_short_of_its_ends_keeps_the_bend() {
    // (thickness, bend radius, bottom leg, tab, flange position, setbacks, corner picked, round)
    let parts = [
        (2.0, 1.0, 100.0, true, "inside", 0.005, [170.0, 1.0, 410.0], 20.0),
        (2.0, 1.0, 100.0, true, "inside", 0.01, [170.0, 1.0, 410.0], 20.0),
        (2.0, 1.0, 100.0, true, "inside", 0.02, [170.0, 1.0, 410.0], 20.0),
        (1.0, 0.5, 150.0, false, "middle", 0.002, [150.0, 0.5, -500.0], 5.0),
    ];
    for (t, radius, leg, tab, position, setback, corner, r) in parts {
        let mut s = session();
        let mm = |v: f64| format!("{v} mm");
        run(&mut s, "sheet.manage_rules", json!({"name": "R1", "thickness": mm(t), "k_factor": 0.3, "bend_radius": mm(radius), "active": true}));
        run(&mut s, "sketch.create", json!({"name": "S1", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[0, 65], [0, 0], [leg, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        let base = json!({"type": "contour", "sketch": "S1", "curves": ["l1", "l2"], "distance": 500, "symmetric": true, "orientation": "side2", "body_name": "Plate"});
        run(&mut s, "sheet.flange", base);
        let mut end = leg;
        if tab {
            run(&mut s, "sketch.create", json!({"name": "T1", "plane": {"origin": [leg, t, 500], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [70, 0], [70, 90], [0, 90]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.tab", json!({"sketch": "T1"}));
            end += 70.0;
        }
        let flange = json!({
            "type": "edge", "edges": [[end / 2.0, t, 500]], "height": 60, "height_from": "inner", "position": position,
            "bend_relief_shape": "tear", "start_setback": mm(setback), "end_setback": mm(setback)
        });
        run(&mut s, "sheet.flange", flange);
        let before = exact_volume(&s);
        run(&mut s, "solid.fillet", json!({"edges": [corner], "radius": r}));

        let removed = before - exact_volume(&s);
        let want = t * r * r * (1.0 - PI / 4.0);
        assert!((removed - want).abs() < 1e-6, "setback {setback}, tab {tab}: removed {removed} mm³, expected {want}");
    }
}

/// A round in an inside corner of a cut-out through the sheet (#20612) gives the corner some of
/// its material back: it is an arc of the cut-out in the flat, as a round on a corner of the
/// sheet's outline is, and the sheet unfolds and folds again with it.
#[test]
fn a_round_in_an_inside_corner_of_a_cut_out_is_an_arc_of_the_cut_out() {
    let want = (100.0 * 60.0 - 30.0 * 20.0 + (1.0 - PI / 4.0) * 9.0) * T;
    // Folded, and with the sheet shown flat.
    for flat in [false, true] {
        let mut s = plate();
        if flat {
            run(&mut s, "sheet.unfold", json!({}));
        }
        engrave(&mut s, "Pocket", T, [30.0, 20.0], [60.0, 40.0], T, true);
        run(&mut s, "solid.fillet", json!({"edges": [[30, 20, 1]], "radius": 3, "tangent_chain": false}));
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "flat {flat}: {} vs {want}", exact_volume(&s));
        assert_eq!(dxf_entities(&mut s), (8, 1, 0), "flat {flat}");
        if !flat {
            run(&mut s, "sheet.unfold", json!({}));
        }
        run(&mut s, "sheet.refold", json!({}));
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "flat {flat}: {} vs {want}", exact_volume(&s));
        assert_eq!(dxf_entities(&mut s), (8, 1, 0), "flat {flat}");
    }
}

/// A chamfer or a round in an inside corner of a notch open to the sheet's edge, or of a cut-out,
/// gives the panel material back (#37307). A 5 mm chamfer adds the corner's triangle, 5 · 5 / 2 · T,
/// and a 5 mm round the part of a 5 mm square outside its quarter circle, (1 − π/4) · 25 · T. The
/// chamfer was reported done and dropped, and the round refused as reaching a bend, though the bend
/// is 40 mm away. Read whether each step is checked or not, folded and with the sheet shown flat.
#[test]
fn a_chamfer_or_round_in_an_inside_corner_of_a_notch_adds_its_material() {
    let (chamfer, round) = (12.5 * T, (1.0 - PI / 4.0) * 25.0 * T);
    // The cut, its inside corner, and whether it is a notch across the bend, cut in the flat.
    let notch = ([40.0, -10.0], [60.0, 20.0], [60, 20, 1], false);
    let cut_out = ([40.0, 10.0], [60.0, 30.0], [60, 30, 1], false);
    let across = ([40.0, 40.0], [60.0, 100.0], [60, 40, 1], true);
    for (p0, p1, corner, crosses) in [notch, cut_out, across] {
        for (command, size, more) in [("solid.chamfer", "distance", chamfer), ("solid.fillet", "radius", round)] {
            for (flat, checked) in [(false, true), (false, false), (true, true)] {
                let case = format!("{command} at {corner:?}, flat {flat}, checked {checked}");
                let mut s = plate();
                if !checked {
                    s.set_validation(solidcraft_kernel::Validation::default());
                }
                run(&mut s, "sheet.flange", json!({"edges": [[50, 60, T]], "height": 20}));
                if flat || crosses {
                    run(&mut s, "sheet.unfold", json!({}));
                }
                engrave(&mut s, "Notch", T, p0, p1, T, true);
                if crosses && !flat {
                    run(&mut s, "sheet.refold", json!({}));
                }
                let before = exact_volume(&s);
                run(&mut s, command, json!({"edges": [corner], size: 5, "tangent_chain": false}));
                let want = before + more;
                assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{case}: {} vs {want}", exact_volume(&s));
                // The sheet folds and unfolds with it.
                let turns = if flat { ["sheet.refold", "sheet.unfold"] } else { ["sheet.unfold", "sheet.refold"] };
                let mut volumes = Vec::new();
                for turn in turns {
                    run(&mut s, turn, json!({}));
                    volumes.push(exact_volume(&s));
                }
                assert!((volumes[1] - want).abs() < 1e-6 * want, "{case}, turned: {} vs {want}", volumes[1]);
            }
        }
    }
}

/// However small the chamfer or round, an inside corner far from any bend takes it (#37307).
#[test]
fn a_tiny_chamfer_or_round_in_an_inside_corner_is_kept() {
    for size in [0.05, 0.01, 0.005] {
        for (command, key, share) in [("solid.chamfer", "distance", 0.5), ("solid.fillet", "radius", 1.0 - PI / 4.0)] {
            let mut s = plate();
            engrave(&mut s, "Notch", T, [40.0, -10.0], [60.0, 20.0], T, true);
            let before = exact_volume(&s);
            run(&mut s, command, json!({"edges": [[60, 20, 1]], key: size, "tangent_chain": false}));
            let (more, want) = (exact_volume(&s) - before, share * size * size * T);
            assert!((more - want).abs() < 0.02 * want, "{command} by {size}: {more} vs {want}");
        }
    }
}

/// A flat that runs over itself doesn't stop an edit of the folded part: a corner filled where a
/// flange lies once it is laid flat builds, with a note that says where (#37307).
#[test]
fn a_corner_filled_where_a_flange_lies_flat_builds_with_a_note() {
    for (height, overlaps) in [(40.0, false), (45.0, true)] {
        for (command, key, more) in [("solid.chamfer", "distance", 12.5 * T), ("solid.fillet", "radius", (1.0 - PI / 4.0) * 25.0 * T)] {
            let case = format!("{command} beside a flange {height} high");
            let mut s = plate();
            engrave(&mut s, "Notch", T, [30.0, -10.0], [70.0, 40.0], T, true);
            // From the notch's side, over the corner across from it once laid flat; torn at its ends,
            // so that no bend relief takes the corner.
            let flange = json!({"edges": [[30, 20, T]], "height": height, "start_setback": 3, "end_setback": 3, "bend_relief_shape": "tear"});
            run(&mut s, "sheet.flange", flange);
            let want = exact_volume(&s) + more;
            let out = run(&mut s, command, json!({"edges": [[70, 40, 1]], key: 5, "tangent_chain": false}));
            assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{case}: {} vs {want}", exact_volume(&s));
            let warning = out["feature"].as_u64().and_then(|id| s.model.result(id)).and_then(|r| r.warning.clone()).unwrap_or_default();
            assert_eq!(warning.contains("the flat pattern overlaps itself"), overlaps, "{case}: {warning}");
        }
    }
}

/// Beside the end of a bend, in a corner a cut of the flat left right on the bend's tangent line, a
/// chamfer would fill in metal that neither the panel nor the bend can fold: refused with the
/// reason, and the sheet stays as it was (#37307).
#[test]
fn a_chamfer_beside_the_end_of_a_bend_is_refused_not_dropped() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 60, T]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    // The bend's tangent line lies its radius and the thickness in from the flange's outer face.
    engrave(&mut s, "Corner", T, [60.0, 56.0], [120.0, 120.0], T, true);
    let v = exact_volume(&s);
    let e = s.execute("solid.chamfer", &json!({"edges": [[60, 56, 1]], "distance": 3})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("can't be kept in the sheet yet: it reaches a bend or a seam"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// Through-thickness rounds in a cutout ending on the bend's tangent line stay in the flat
/// panel. Each round puts back the part of a square outside a quarter circle (#27298).
#[test]
fn rounds_in_a_cutout_ending_at_a_bend_line_stay_in_the_panel() {
    let mut s = session();
    rule(&mut s, "R2", T, 0.44, 2.0, T);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [{"point": [0, 30, T]}], "height": 20, "angle": 90}));
    let before_cut = exact_volume(&s);
    engrave(&mut s, "Cutout", T, [-10.0, 16.0], [10.0, 26.0], T, true);
    let radius = 3.0;
    run(&mut s, "solid.fillet", json!({"edges": [[10, 16, 1], [-10, 16, 1]], "radius": radius, "name": "RoundsAway"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 26, 1], [-10, 26, 1]], "radius": radius, "name": "RoundsAtBend"}));

    let want = before_cut - 20.0 * 10.0 * T + 4.0 * radius * radius * (1.0 - PI / 4.0) * T;
    let check = |s: &mut Session| {
        let got = exact_volume(s);
        assert!((got - want).abs() < 1e-5, "volume {got}, expected {want}");
        let pattern = flat(s);
        let cutouts = pattern["cutout_shapes"].as_array().unwrap();
        assert_eq!(cutouts.len(), 1);
        let arcs: Vec<_> = cutouts[0]["segments"].as_array().unwrap().iter().filter_map(|segment| segment.get("arc")).collect();
        assert_eq!(arcs.len(), 4, "{arcs:?}");
        let zone = pattern["bend_zones"].as_array().unwrap();
        assert_eq!(zone.len(), 1);
        let at = |i: usize| zone[0][i].as_f64().unwrap();
        // The narrow axis of the rectangular bend zone is perpendicular to its tangent lines.
        let axis = usize::from(at(1) - at(0) > at(3) - at(2));
        let mut distances = Vec::new();
        for arc in arcs {
            assert!((arc["sweep_deg"].as_f64().unwrap().abs() - 90.0).abs() < 1e-6, "{arc}");
            assert!((arc["radius"].as_f64().unwrap() - radius).abs() < 1e-6, "{arc}");
            let center = arc["center"][axis].as_f64().unwrap();
            distances.push((center - at(2 * axis)).abs().min((center - at(2 * axis + 1)).abs()));
        }
        distances.sort_by(f64::total_cmp);
        // At the tangent line the centers are R away. At the opposite end of the cutout the
        // centers are its 10 mm depth less R away.
        for (got, want) in distances.into_iter().zip([radius, radius, 10.0 - radius, 10.0 - radius]) {
            assert!((got - want).abs() < 1e-6, "arc center is {got} mm from the bend, expected {want}");
        }
    };
    check(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    check(&mut s);
}

/// A round in an inside corner of a cut-out that widens through the sheet (a variable radius)
/// gives material back with walls not square to the sheet: refused, and the sheet stays as it was.
#[test]
fn a_round_widening_through_the_sheet_in_an_inside_corner_of_a_cut_out_is_refused() {
    let mut s = plate();
    engrave(&mut s, "Pocket", T, [30.0, 20.0], [60.0, 40.0], T, true);
    let v = exact_volume(&s);
    let p = json!({"edges": [[30, 20, 1]], "type": "variable", "radius": 1, "radius2": 3, "start": [30, 20, 0], "tangent_chain": false});
    let e = s.execute("solid.fillet", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.ends_with("can't be kept in the sheet yet: it reaches a bend or a seam"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// What a sheet can't keep is refused, and the sheet stays as it was: a blind drill point and a
/// chamfered face edge (walls not square to the sheet), and a slanted cut through a bend from the
/// edge.
#[test]
fn cuts_a_sheet_cannot_keep_are_refused_with_the_reason() {
    let refused = |cmd: &str, p: Value| {
        let mut s = plate();
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
        let v = exact_volume(&s);
        let e = s.execute(cmd, &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "{cmd}: the sheet changed");
        e
    };
    let e = refused("solid.hole", json!({"position": [50, 30, T], "type": "drilled", "diameter": 4, "depth": 1, "tip_angle": "118 deg"}));
    assert!(e.contains("not square to the sheet"), "{e}");
    let e = refused("solid.chamfer", json!({"edges": [[50, 60, T]], "distance": 0.5}));
    assert!(e.contains("chamfers an edge of the sheet's outline across the thickness"), "{e}");
    let e = refused("solid.cylinder", json!({"base": [-2, -2, -2], "axis": [1, 1, 1], "radius": 5, "height": 30, "operation": "cut"}));
    assert!(e.contains("reaches the edge of") && e.contains("across a bend"), "{e}");
}

/// A round on an edge of the sheet's outline across the thickness (#19688), on a flat sheet,
/// folded or unfolded, is refused with what to do instead, and the sheet stays as it was. The
/// corner rounded through the thickness instead folds: away from the flange, it takes the part of
/// an r × r square outside the quarter circle through the sheet, as on the sheet folded without it.
#[test]
fn a_round_on_an_outline_edge_across_the_thickness_says_to_round_the_corner_instead() {
    for (folded, unfolded) in [(false, false), (true, false), (true, true)] {
        let mut s = plate();
        if folded {
            run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
        }
        if unfolded {
            run(&mut s, "sheet.unfold", json!({}));
        }
        let v = exact_volume(&s);
        let e = s.execute("solid.fillet", &json!({"edges": [[50, 60, T]], "radius": 0.3})).err().map(|e| e.to_string()).unwrap_or_default();
        let case = format!("folded {folded}, unfolded {unfolded}");
        assert!(e.contains("`Plate`: Fillet1 rounds an edge of the sheet's outline across the thickness"), "{case}: {e}");
        assert!(e.ends_with("can't be kept in sheet metal yet, so round the corner through the thickness instead"), "{case}: {e}");
        assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "{case}: the sheet changed");
    }
    let r = 3.0;
    let mut s = plate();
    run(&mut s, "solid.fillet", json!({"edges": [[100, 60, 1]], "radius": r}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let mut square = plate();
    run(&mut square, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let want = exact_volume(&square) - (1.0 - PI / 4.0) * r * r * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// How far the metal a cut takes may be from its closed form where its outline, `length` mm long,
/// is a curve fitted through exact points: 1e-4 mm all along it, through the sheet's thickness.
/// No constant in the code promises this. The points are so close that the chords between them lie
/// within `sag` of the edge (doc's `sheet_surface_shadow.rs`), a ten-thousandth of the part's size:
/// about 0.01 mm here. The curve through them is held to a hundredth of that.
fn outline_slack(length: f64) -> f64 {
    1e-4 * length * T
}

/// A hole drilled through a plate at a slant is cut from the flat as its shadow, as a shop cuts
/// it: everything whose fiber through the thickness meets the drill, the hull of the drill's
/// ellipses on the plate's two faces. The folded part has the hole as made, square through.
#[test]
fn a_hole_at_a_slant_is_cut_from_the_flat_as_its_shadow() {
    let mut s = plate();
    let (r, tilt) = (4.0, 30f64.to_radians());
    let axis = [tilt.det_sin(), 0.0, tilt.det_cos()];
    let base = [50.0 - 10.0 * axis[0], 30.0, 1.0 - 10.0 * axis[2]];
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": base, "axis": axis, "operation": "cut"}));
    let hole = PI * r * r / tilt.det_cos() + 2.0 * r * T * tilt.det_tan();
    let want = (100.0 * 60.0 - hole) * T;
    // The outline runs once round the ellipse, `long` by `r` (Ramanujan), and twice along what the
    // two ellipses stand apart. Their hull is 18 mm³ more than one ellipse, 3,000 times the slack.
    let long = r / tilt.det_cos();
    let round = PI * (3.0 * (long + r) - ((3.0 * long + r) * (long + 3.0 * r)).sqrt()) + 2.0 * T * tilt.det_tan();
    assert!((exact_volume(&s) - want).abs() < outline_slack(round), "{} vs {want}", exact_volume(&s));
    // A drill of radius 2 at the same slant, by the same two terms.
    let mut s = plate();
    let r = 2.0;
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": base, "axis": axis, "operation": "cut"}));
    let hole = PI * r * r / tilt.det_cos() + 2.0 * r * T * tilt.det_tan();
    let want = (100.0 * 60.0 - hole) * T;
    assert!((exact_volume(&s) - want).abs() < 1e-4 * hole * T, "{} vs {want}", exact_volume(&s));
}

/// What a hole of radius `r` along `axis` takes from a panel square to `normal`, in the sheet's
/// thickness: the hull of its two ellipses, `r / cos` by `r`, `T tan` apart.
fn slanted_hole(r: f64, axis: [f64; 3], normal: [f64; 3]) -> f64 {
    let [a, n] = [axis, normal].map(|v| Vec3::new(v[0], v[1], v[2]));
    let cos = (a.dot(n) / a.length()).abs();
    (PI * r * r / cos + 2.0 * r * T * (1.0f64 - cos * cos).sqrt() / cos) * T
}

/// Holes of 1 to 1.5 mm at a slant through a flanged sheet (#39198). A wall's fold is followed
/// from its corner on one face to its corner on the other; the hole's other fold starts as near
/// as a step, square across the hole, and rounding decided whether it was taken for the end.
#[test]
fn small_holes_at_a_slant_through_a_flanged_sheet_are_cut_as_their_shadows() {
    let (up, out) = ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    let slant = 0.75f64.sqrt();
    for (width, height, base, r, axis, normal) in [
        (100, 20, [60.0, 47.0, 8.0], 0.5, [0.874042, 0.360509, -0.3257051], out),
        (100, 40, [60.0, 44.0, 4.0], 0.5, [-1.0, 0.0, -1.0], up),
        (100, 40, [60.0, 39.4, 4.0], 0.5, [0.0, 0.4833378, -0.8754339], up),
        (100, 20, [60.0, 46.0, 4.0], 0.5, [0.1637376, -0.4710216, -0.8667921], up),
        (100, 20, [60.0, 43.81, 8.0], 0.5, [-0.7919089, -0.5213341, -0.3179482], up),
        (100, 40, [60.0, 43.62, 3.49], 0.5, [0.0744783, 0.2015395, -0.9766447], up),
        (120, 40, [60.0, 44.78, 10.0], 0.75, [slant, 0.0, -0.5], up),
        (120, 40, [60.0, 44.21, 10.0], 0.64, [slant, 0.0, -0.5], up),
    ] {
        let mut s = session();
        rule(&mut s, "Test", T, 0.5, 2.0, 2.0);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [width, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 50, T]], "angle": "90 deg", "height": height}));
        let before = exact_volume(&s);
        run(&mut s, "solid.cylinder", json!({"radius": r, "height": 60, "base": base, "axis": axis, "operation": "cut"}));
        let (took, want) = (before - exact_volume(&s), slanted_hole(r, axis, normal));
        assert!((took - want).abs() < 1e-3 * want, "r={r} {base:?} {axis:?}: {took} vs {want}");
    }
}

/// #40692: two boxes along a bend, one over the end of the other, whose walls lie in one plane: the
/// second took its strip of the flat panel and left the bend standing, without a message, or was
/// refused the other way round. Together they take their whole width of the bend, a quarter ring
/// 1.5 mm thick at an inside radius of 5, and of the 1 mm of the panel beside it.
/// `sheet-cut-beside-a-cut-0.72.0.sc` is the part saved by the 0.72.0 release with that bend still
/// standing: it opens as saved, says that it came out differently, and Undo shows it cut.
#[test]
fn a_box_beside_another_along_a_bend_takes_its_share_of_the_bend() {
    let (left, right) = ([70.297, 77.366], [75.811, 93.291]);
    let whole = exact_volume(&bend_of(1.5, 0.44, 5.0));
    let each_mm = PI / 4.0 * (6.5_f64.det_powi(2) - 5.0_f64.det_powi(2)) + 1.5;
    for order in [[left, right], [right, left]] {
        let mut s = bend_of(1.5, 0.44, 5.0);
        for [from, to] in order {
            run(&mut s, "solid.box", json!({"corner": [from, -5, -10], "length": to - from, "width": 12.5, "height": 16.5, "operation": "cut"}));
        }
        let want = whole - (right[1] - left[0]) * each_mm;
        assert!((exact_volume(&s) - want).abs() < 1e-3, "{order:?}: {} vs {want}", exact_volume(&s));
        assert!(s.model.state().bodies[0].body.validity().is_empty(), "{order:?}");
    }

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-beside-a-cut-0.72.0.sc");
    let mut old = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut old, "doc.open", json!({"path": path}));
    let saved = 12774.5492;
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "opened as saved: {}", exact_volume(&old));
    let said = old.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "kept as saved: {}", exact_volume(&old));
    run(&mut old, "edit.undo", json!({}));
    assert!((exact_volume(&old) - 12558.7954).abs() < 1e-3, "rebuilt: {}", exact_volume(&old));
}

/// The second of two boxes along a bend can leave a strip of the flange beside the first, loose at
/// the sheet's side. It stays, also where it is narrower than the sheet is thick, as a bore's band
/// past a panel's face is. 2 mm sheet, inside radius 3, the flange's flat from z 5 to 30.
#[test]
fn a_narrow_strip_of_the_flange_beside_two_cuts_stays() {
    let each_mm = PI / 4.0 * (5.0_f64.det_powi(2) - 3.0_f64.det_powi(2));
    for (strip, low) in [(0.3, 5.0), (0.3, 10.0), (2.0, 5.0), (2.0, 10.0), (5.0, 5.0)] {
        let mut s = bend_of(2.0, 0.44, 3.0);
        let whole = exact_volume(&s);
        for [from, to, top] in [[0.0, strip + 18.0, low], [strip, strip + 30.0, 30.0]] {
            run(&mut s, "solid.box", json!({"corner": [from, -5, -10], "length": to - from, "width": 10, "height": top + 10.0, "operation": "cut"}));
        }
        let want = whole - (strip + 30.0) * each_mm - 30.0 * 25.0 * 2.0 - strip * (low - 5.0) * 2.0;
        assert!((exact_volume(&s) - want).abs() < 1e-3, "{strip} wide from {low}: {} vs {want}", exact_volume(&s));
    }
    // A round hole first, down through the bend and the flange, and then the box: the strip 1 mm
    // wide between the hole and the sheet's side stays. The volume is worked out apart from the
    // kernel; 0.73.0 left the strip's 42 mm³ less.
    let mut s = bend_of(2.0, 0.44, 3.0);
    run(&mut s, "solid.cylinder", json!({"radius": 2.586, "height": 70, "base": [3.586, 1.321, -10], "axis": "Z", "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [0, -5, -10], "length": 5, "width": 10, "height": 19, "operation": "cut"}));
    assert!((exact_volume(&s) - 16916.6848).abs() < 1e-3, "beside a hole: {}", exact_volume(&s));
}

/// Two box cuts side by side along a bend and then a hole through it that ends at their edge,
/// saved by 0.72.0 (`sheet-hole-after-two-boxes-*.sc`). They open as saved and every step builds.
/// The first is built again as it was saved; it has a wall parted from the plate by its cuts, two
/// pieces in one body. An edge of the second moves, so it says so and keeps the saved body; Undo
/// shows the rebuilt one, of the same volume. A later hole is cut in either.
#[test]
fn a_hole_after_two_boxes_saved_by_0_72_0_opens_as_saved() {
    for (part, t, saved, differs) in [(189, 0.8, 8581.99922, false), (509, 1.5, 15612.80374, true)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/sheet-hole-after-two-boxes-{part}-0.72.0.sc"));
        let mut old = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut old, "doc.open", json!({"path": path}));
        assert!((exact_volume(&old) - saved).abs() < 1e-3, "{part} opened as saved: {}", exact_volume(&old));
        // As it was saved it can be kept whole, the first too, whose two pieces are one body.
        let kept = crate::cmd::remove_history::freeze_as_saved(&old, old.model.state().body("Plate").unwrap());
        assert!(kept.is_ok_and(|k| matches!(k.payload, crate::cmd::remove_history::FrozenPayload::Records(_))), "{part} can't be kept");
        let said = old.settle_recheck(true).join(" ");
        assert!(!said.contains("can't be rebuilt"), "{part}: {said:?}");
        assert_eq!(said.contains("Plate came out differently") && said.contains("Undo shows the rebuilt one"), differs, "{part}: {said:?}");
        run(&mut old, "timeline.compute_all", json!({}));
        assert!((exact_volume(&old) - saved).abs() < 0.02, "{part} after Compute All: {}", exact_volume(&old));
        run(&mut old, "solid.cylinder", json!({"radius": 1, "height": 20, "base": [4, 45, -10], "axis": "Z", "operation": "cut"}));
        assert!((exact_volume(&old) - (saved - PI * t)).abs() < 0.02, "{part} with a later hole: {}", exact_volume(&old));
        if differs {
            run(&mut old, "edit.undo", json!({}));
            run(&mut old, "edit.undo", json!({}));
            assert!((exact_volume(&old) - saved).abs() < 0.05, "{part} rebuilt: {}", exact_volume(&old));
        }
    }
}

/// `sheet-small-slanted-hole-0.71.0.sc` was saved by the released SolidCraft 0.71.0
/// (`solidcraft-cli run --save`): a hole 0.31 mm wide, half a degree off square, in the web of a
/// flanged 1 mm sheet. That release took 3.2 % too little for it, 0.075091 mm³; its shadow is
/// 0.077631 (#39198). It opens as saved, the rebuild says that the plate came out differently,
/// and Undo shows the hole at its size.
#[test]
fn a_small_slanted_hole_saved_by_0_71_0_says_it_came_out_differently() {
    let (r, tilt, way) = (0.1546, 0.4708864573913729f64.to_radians(), 169.81465173369563f64.to_radians());
    let axis = [tilt.det_sin() * way.det_cos(), tilt.det_sin() * way.det_sin(), tilt.det_cos()];
    // Its hull through the 1 mm sheet.
    let want = PI * r * r / tilt.det_cos() + 2.0 * r * tilt.det_tan();
    let mut plain = session();
    rule(&mut plain, "S", 1.0, 0.5, 2.0, 2.0);
    run(&mut plain, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut plain, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut plain, "sketch.finish", json!({}));
    run(&mut plain, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    run(&mut plain, "sheet.flange", json!({"type": "edge", "edges": [[50, 50, 1]], "angle": "90 deg", "height": "20 mm"}));
    let whole = exact_volume(&plain);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-small-slanted-hole-0.71.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = whole - exact_volume(&opened);
    assert!((saved - 0.075091).abs() < 1e-5, "opened as saved: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((whole - exact_volume(&opened) - saved).abs() < 1e-6, "kept as saved: {}", whole - exact_volume(&opened));
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = whole - exact_volume(&opened);
    assert!((rebuilt - want).abs() < 1e-3 * want, "rebuilt: {rebuilt} vs {want}");

    let base = [57.0 - 4.0 * axis[0], 20.45 - 4.0 * axis[1], 0.5 - 4.0 * axis[2]];
    run(&mut plain, "solid.cylinder", json!({"radius": r, "height": 8, "base": base, "axis": axis, "operation": "cut"}));
    let cut = whole - exact_volume(&plain);
    assert!((cut - want).abs() < 1e-3 * want, "cut now: {cut} vs {want}");
}

/// Holes from 0.2 to 1.5 mm wide at 20 to 70 degrees, whichever way they lean.
#[test]
fn small_holes_at_any_slant_through_a_plate_are_cut_as_their_shadows() {
    for r in [0.1, 0.3, 0.75] {
        for tilt in [20f64, 45.0, 70.0].map(f64::to_radians) {
            for way in [0f64, 37.0, 90.0].map(f64::to_radians) {
                let mut s = plate();
                let axis = [tilt.det_sin() * way.det_cos(), tilt.det_sin() * way.det_sin(), tilt.det_cos()];
                let base = [50.0 - 10.0 * axis[0], 30.0 - 10.0 * axis[1], 1.0 - 10.0 * axis[2]];
                run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": base, "axis": axis, "operation": "cut"}));
                let (took, want) = (100.0 * 60.0 * T - exact_volume(&s), slanted_hole(r, axis, [0.0, 0.0, 1.0]));
                assert!((took - want).abs() < 2e-3 * want, "r={r} tilt={tilt} way={way}: {took} vs {want}");
            }
        }
    }
}

/// The same slanted hole in a plate 1500 long: the shadow reads the walls in steps of a hundredth
/// of the body's size, at most 1 mm but never under ten times the sag its edges are read within,
/// and past a metre that sag (a ten-thousandth of the size) puts the floor above the cap. The
/// step was clamped between the two and the cut panicked ("min > max"); the floor now wins.
#[test]
fn a_hole_at_a_slant_in_a_plate_over_a_metre_long_is_cut_as_its_shadow() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 1500, "width": 60, "height": T, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [750, 30, T]}));
    let (r, tilt) = (4.0, 30f64.to_radians());
    let axis = [tilt.det_sin(), 0.0, tilt.det_cos()];
    let base = [750.0 - 10.0 * axis[0], 30.0, 1.0 - 10.0 * axis[2]];
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": base, "axis": axis, "operation": "cut"}));
    let hole = PI * r * r / tilt.det_cos() + 2.0 * r * T * tilt.det_tan();
    let want = (1500.0 * 60.0 - hole) * T;
    assert!((exact_volume(&s) - want).abs() < 1e-3 * hole * T, "{} vs {want}", exact_volume(&s));
}

/// A notch 0.48 square and 0.5 deep cut into the long edge of a base flange 1000 x 200 x 1, from
/// its top face (#20769): a pocket open at the edge, 0.48 x 0.24 of it on the plate, and the
/// sheet loses 0.48 · 0.24 · 0.5 = 0.0576 mm³, as a plain plate does.
#[test]
fn a_small_notch_cut_into_a_large_base_flanges_edge_is_a_pocket() {
    let mut s = session();
    rule(&mut s, "Stock", 1.0, 0.44, 1.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-500, -100], "p1": [500, 100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    let notch = json!({"length": 0.48, "width": 0.48, "height": 0.5, "corner": [-0.24, 99.76, 0.5], "operation": "cut", "targets": ["Plate"]});
    run(&mut s, "solid.box", notch);
    let want = 1000.0 * 200.0 * 1.0 - 0.48 * 0.24 * 0.5;
    assert!((exact_volume(&s) - want).abs() < 1e-9 * want, "{} vs {want}", exact_volume(&s));
    assert_eq!(pockets(&mut s).len(), 1, "{:?}", pockets(&mut s));
}

/// #22818: a 2.9 × 2.9 × 3 mm half-depth edge notch at the flattest spot `(0, 720)` of a 6 mm
/// thick, 2400 mm periodic spline-outline sheet-metal flange must succeed as a pocket and keep
/// the body valid with the exact removed volume (previously refused with "planar regions: not
/// supported yet: a loop whose turning its area does not decide" because the trimmed spline edge
/// on the notch floor was flattened to its chord under the body-scaled reading tolerance).
#[test]
fn a_half_depth_edge_notch_on_a_large_spline_flange_is_a_pocket() {
    let mut s = session();
    rule(&mut s, "Stock", 6.0, 0.44, 6.0, 1.0);
    let outline = json!([[1200, 0], [908, 604], [0, 720], [-908, 604], [-1200, 0], [-788, -524], [0, -880], [788, -524]]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": outline, "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    let v0 = exact_volume(&s);
    let notch = json!({
        "length": 2.9,
        "width": 2.9,
        "height": 3.0,
        "corner": [-1.45, 720.0 - 1.45, 3.0],
        "operation": "cut",
        "targets": ["Plate"]
    });
    run(&mut s, "solid.box", notch);
    let st = s.model.state();
    let body = &st.bodies.iter().find(|b| b.name == "Plate").expect("Plate").body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.classify_point(Vec3::new(0.0, 719.0, 4.5)).expect("classify notch"), solidcraft_kernel::PointClass::Outside);
    assert_eq!(body.classify_point(Vec3::new(0.0, 719.0, 1.5)).expect("classify below floor"), solidcraft_kernel::PointClass::Inside);
    let removed = v0 - exact_volume(&s);
    let box_half = 2.9 * 1.45 * 3.0;
    assert!((removed - box_half).abs() < 0.05, "removed {removed} vs ~{box_half} mm³");
    let p = pockets(&mut s);
    assert!(p.len() == 1 && (p[0]["depth_mm"].as_f64().unwrap_or(0.0) - 3.0).abs() < 1e-6, "{p:?}");
}

/// A 100 x 60 base flange on XY of the default rule (T 2.5), its metal z 0 to 2.5:
/// 100 · 60 · 2.5 = 15000 mm³.
fn default_plate() -> Session {
    let mut s = session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base", "body_name": "Plate"}));
    assert!((exact_volume(&s) - 15000.0).abs() < 1e-9 * 15000.0, "{}", exact_volume(&s));
    s
}

/// The plate in #40693, with a 30 mm flange along y = 0.
fn flanged_default_plate() -> Session {
    let mut s = default_plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 30}));
    s
}

/// The default steel's 90° bend starts 2.5 + 2.5 mm into the plate and extends
/// one allowance toward the flange. A square cut across the end changes only x.
fn check_plate_zone(s: &mut Session, end: f64) {
    let f = flat(s);
    assert!((f["flat_size_mm"][0].as_f64().unwrap() - end).abs() < 1e-7, "{f}");
    assert_eq!(f["bends"].as_array().unwrap().len(), 1, "{f}");
    assert!((f["bends"][0]["length"].as_f64().unwrap() - end).abs() < 1e-7, "{f}");
    let allowance = PI / 2.0 * (2.5 + 0.44 * 2.5);
    let zones: Vec<[f64; 4]> = serde_json::from_value(f["bend_zones"].clone()).unwrap();
    assert_eq!(zones.len(), 1, "{f}");
    for (got, want) in zones[0].into_iter().zip([0.0, end, 5.0 - allowance, 5.0]) {
        assert!((got - want).abs() < 1e-7, "{got} vs {want}: {f}");
    }
    assert_eq!(run(s, "sheet.flat_pattern", json!({"summary": true}))["bend_zones"], f["bend_zones"]);
}

#[test]
fn bend_zone_spans_the_uncut_plate() {
    check_plate_zone(&mut flanged_default_plate(), 100.0);
}

#[test]
fn bend_zone_ends_at_the_offset_face() {
    let mut s = flanged_default_plate();
    run(&mut s, "solid.offset_face", json!({"faces": [[100, 30, 1]], "distance": -3}));
    check_plate_zone(&mut s, 97.0);
}

#[test]
fn bend_zone_ends_at_the_box_cut() {
    let mut s = flanged_default_plate();
    run(&mut s, "solid.box", json!({"corner": [97, -50, -50], "length": 6, "width": 160, "height": 100, "operation": "cut", "targets": ["Plate"]}));
    check_plate_zone(&mut s, 97.0);
}

/// The base still reaches x = 200 below the notch, but the wall and its bend stop at x = 150.
#[test]
fn bend_zone_stops_at_a_notch_even_where_the_base_runs_on() {
    let f = flat(&mut cut_across_the_wall());
    assert!((f["flat_size_mm"][0].as_f64().unwrap() - 200.0).abs() < 1e-7, "{f}");
    assert!((f["bends"][0]["length"].as_f64().unwrap() - 150.0).abs() < 1e-7, "{f}");
    let zone = &f["bend_zones"][0];
    assert!(zone[0].as_f64().unwrap().abs() < 1e-7 && (zone[1].as_f64().unwrap() - 150.0).abs() < 1e-7, "{f}");
}

/// A bore of radius `r`, 20 long, lying along x in the default plate from x 40 to 60 about
/// y = 30, its axis `z` up, cut from it: what the cut says.
fn bore(s: &mut Session, r: f64, z: f64) -> std::result::Result<Value, String> {
    s.execute("solid.cylinder", &json!({"radius": r, "height": 20, "base": [40, 30, z], "axis": "X", "operation": "cut"})).map_err(|e| e.to_string())
}

/// Each hole of the sheet's panels: its extent along its panel's chart's x and y, from its
/// segments' ends, and whether its segments are all lines.
fn panel_holes(s: &Session) -> Vec<(f64, f64, bool)> {
    let Some(sk) = s.model.state().surface_sheets.first().cloned() else { panic!("the plate is a sheet") };
    sk.sheet
        .panels
        .iter()
        .flat_map(|p| p.region.holes.iter())
        .map(|h| {
            let ends: Vec<Vec2> = h.segs.iter().map(|g| g.start()).collect();
            let spread =
                |k: fn(&Vec2) -> f64| ends.iter().map(k).fold(f64::NEG_INFINITY, f64::max) - ends.iter().map(k).fold(f64::INFINITY, f64::min);
            (spread(|p| p.x), spread(|p| p.y), h.segs.iter().all(|g| matches!(g, Seg2::Line { .. })))
        })
        .collect()
}

/// The default plate less a bore R 2 lying in it (see [`bore`]), its axis at `z` within the metal
/// and reaching both faces: its shadow is a slot 20 x 4 through the plate, four lines, 80 of the
/// flat's 6000 mm², and the plate loses 20 · 4 · 2.5 = 200 of its 15000 mm³, 14800 left. Checking
/// each step, the sheet built again weighs no more than the body the bore cut.
fn a_bore_cuts_its_shadow(z: f64) {
    let mut s = default_plate();
    if let Err(e) = bore(&mut s, 2.0, z) {
        panic!("axis at z {z}: {e}");
    }
    let want = 15000.0 - 20.0 * 4.0 * 2.5;
    assert!((exact_volume(&s) - want).abs() < 1e-9 * want, "axis at z {z}: {} vs {want}", exact_volume(&s));
    let (material, outlines, cutouts, cuts, _) = flat_exact(&s);
    assert!(
        (material - 5920.0).abs() < 1e-9 * 6000.0 && (outlines - 6000.0).abs() < 1e-9 * 6000.0 && (cutouts, cuts) == (1, 0),
        "axis at z {z}: the flat holds {material} mm² within {outlines}, {cutouts} cut-outs, {cuts} cuts of the sheet's"
    );
    let holes = panel_holes(&s);
    assert!(holes.len() == 1 && same_size((holes[0].0, holes[0].1), (20.0, 4.0), 1e-9) && holes[0].2, "axis at z {z}: {holes:?}");
}

/// A bore lying in a plate that runs through both its faces is cut from the flat as its shadow,
/// as a shop cuts it square through: every fiber through the thickness that meets the bore. R 2
/// along x from x 40 to 60, its axis at mid-thickness (z 1.25) in the default plate (T 2.5), it
/// reaches z −0.75 to 3.25. The plate's faces, 1.25 from its axis, show it 2 √(2² − 1.25²) =
/// 3.1225 across, but at its axis it is 2 · 2 = 4 across, and every fiber within 2 of the axis
/// meets it there: the flat loses a slot 20 x 4, and the plate 20 · 4 · 2.5 = 200 mm³, 14800
/// left. Read from what its faces show, the plate kept 15000 − 20 · 2.5 · 3.1225 = 14843.875 mm³:
/// the metal the bore took at its axis came back.
#[test]
fn a_bore_lying_in_a_plate_through_both_faces_is_cut_as_its_shadow() {
    a_bore_cuts_its_shadow(1.25);
}

/// The same bore with its axis at z 1 reaches z −1 to 3, both faces still. The faces show it
/// 2 √(2² − 1²) = 3.4641 across at z 0 and 2 √(2² − 1.5²) = 2.6458 across at z 2.5, each narrower
/// than it is at its axis, which lies within the metal (0 < 1 < 2.5): there it is 2 · 2 = 4
/// across, so its shadow is the same slot 20 x 4, 14800 mm³ left.
#[test]
fn a_bore_lying_off_the_middle_of_a_plate_is_cut_as_its_shadow() {
    a_bore_cuts_its_shadow(1.0);
}

/// A bore lying in a plate that doesn't run through it is no cut through the sheet: refused, and
/// the plate stays as it was, 15000 mm³. R 2 with its axis at z −1 reaches z −3 to 1: the face
/// z 0 only, 1.5 short of z 2.5. R 1 at mid-thickness reaches z 0.25 to 2.25: neither face, a
/// hollow inside the metal.
#[test]
fn a_bore_lying_in_a_plate_short_of_either_face_is_refused() {
    for (r, z) in [(2.0, -1.0), (1.0, 1.25)] {
        let mut s = default_plate();
        let e = bore(&mut s, r, z).err().unwrap_or_default();
        assert!(e.contains("don't run through"), "R {r} at z {z}: {e}");
        assert!((exact_volume(&s) - 15000.0).abs() < 1e-9 * 15000.0, "R {r} at z {z}: the plate changed to {}", exact_volume(&s));
    }
}

/// A half roll of radius 50, 40 long, drawn as a surface about the z axis from +x round to -x
/// and converted: its metal lies 48 to 50 from the axis.
fn half_roll() -> Session {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [50, 0], "sweep": 180}));
    let curve = arc["created"]["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Arc", "curves": [curve], "distance": "40 mm", "name": "Half", "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate"}));
    let v = PI * (50.0 * 50.0 - 48.0 * 48.0) / 2.0 * 40.0;
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "{} vs {v}", exact_volume(&s));
    s
}

/// A roll's flat has its lines, as a bend's has: along its rulings where it starts and ends, and
/// halfway between, each the roll's length; the DXF draws them on a layer of their own.
#[test]
fn a_rolls_flat_has_lines_where_it_starts_and_ends_and_halfway_between() {
    let mut s = half_roll();
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let lines: Vec<(String, [f64; 2], [f64; 2])> = flat["roll_lines"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| {
            let p = |k: &str| [l[k][0].as_f64().unwrap_or(f64::NAN), l[k][1].as_f64().unwrap_or(f64::NAN)];
            (l["line"].as_str().unwrap_or_default().to_string(), p("start"), p("end"))
        })
        .collect();
    let mut kinds: Vec<&str> = lines.iter().map(|l| l.0.as_str()).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["end", "middle", "start"], "{flat}");
    let length = |l: &(String, [f64; 2], [f64; 2])| (l.2[0] - l.1[0]).det_hypot(l.2[1] - l.1[1]);
    assert!(lines.iter().all(|l| (length(l) - 40.0).abs() < 1e-6), "{lines:?}");
    // The middle line lies halfway across the roll's flat, which is half a turn round its neutral
    // surface wide. A roll's neutral surface lies at mid-thickness (K 0.5, not the rule's 0.44):
    // 48 + 0.5 · 2 = 49 from the axis, so the flat is π · 49 = 153.938040 wide, the middle line
    // 76.969020 from either end.
    let line = |k: &str| lines.iter().find(|l| l.0 == k).map(|l| Vec2::new(0.5 * (l.1[0] + l.2[0]), 0.5 * (l.1[1] + l.2[1]))).unwrap_or_default();
    let (a, m, b) = (line("start"), line("middle"), line("end"));
    let wide = PI * (48.0 + 0.5 * T);
    assert!((a.dist(b) - wide).abs() < 1e-6 && (a.dist(m) - wide / 2.0).abs() < 1e-6, "{a:?} {m:?} {b:?}");
    // Its row in the report, as a bend has one: inside radius, turn, width and length.
    let row = &flat["roll_table"][0];
    let near = |k: &str, v: f64| row[k].as_f64().is_some_and(|x| (x - v).abs() < 1e-6);
    assert!(flat["roll_table"].as_array().map(Vec::len) == Some(1) && near("radius", 48.0) && near("angle_deg", 180.0), "{flat}");
    assert!(near("width", wide) && near("length", 40.0), "{flat}");
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert_eq!(
        dxf.matches(
            "
ROLL
"
        )
        .count()
            - 1,
        3,
        "the layer and its three lines"
    );
}

/// Simpson's rule for `f` over `a` to `b` in `n` (even) steps.
fn simpson(f: impl Fn(f64) -> f64, a: f64, b: f64, n: usize) -> f64 {
    let h = (b - a) / n as f64;
    let inner: f64 = (1..n).map(|i| f(a + h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 }).sum();
    (f(a) + f(b) + inner) * h / 3.0
}

/// The metal a prism of the roll's parameters `area` (angle x length) holds: 48 to 50 from the
/// axis.
fn roll_prism(area: f64) -> f64 {
    area * (50.0 * 50.0 - 48.0 * 48.0) / 2.0
}

/// A hole drilled square to the roll's axis goes through the metal widest on the inside, where
/// the fibers are closest: the flat loses what lies within the drill's rim on the inside face,
/// in angle and length, and the roll the metal of that, square through.
#[test]
fn a_hole_drilled_through_a_roll_is_cut_as_its_shadow() {
    let mut s = half_roll();
    let v0 = exact_volume(&s);
    let r = 5.0;
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": [0, 40, 20], "axis": "Y", "operation": "cut"}));
    // sin(angle) = (r / 48) sin(phi): the rim's length r cos(phi) either side, at each angle.
    let k = r / 48.0;
    let area =
        simpson(|phi: f64| 2.0 * r * phi.det_cos() * k * phi.det_cos() / (1.0 - (k * phi.det_sin()).det_powi(2)).sqrt(), -PI / 2.0, PI / 2.0, 2000);
    let want = v0 - roll_prism(area);
    assert!((exact_volume(&s) - want).abs() < 1e-5 * roll_prism(area), "{} vs {want}", exact_volume(&s));
}

/// A ball through a roll's metal is cut where it turns edge-on to the fibers: at each height
/// its round section seen from the axis, wholly within the metal, so the flat loses twice the
/// angle it spans there, up the ball's height, and the roll the metal of that.
#[test]
fn a_ball_through_a_roll_is_cut_where_it_turns_edge_on() {
    let mut s = half_roll();
    let v0 = exact_volume(&s);
    run(&mut s, "solid.sphere", json!({"radius": 6, "center": [0, 49, 20], "operation": "cut"}));
    // At height 6 sin(phi) from its middle, its section 6 cos(phi) across, 49 from the axis.
    let area = simpson(|phi: f64| 2.0 * (6.0 * phi.det_cos() / 49.0).det_asin() * 6.0 * phi.det_cos(), -PI / 2.0, PI / 2.0, 2000);
    let want = v0 - roll_prism(area);
    assert!((exact_volume(&s) - want).abs() < 1e-5 * roll_prism(area), "{} vs {want}", exact_volume(&s));
}

/// A ball centred on the roll's outside face turns edge-on to the fibers on a curve that touches
/// that face at the ball's top and bottom: there the outline is that curve and nothing else,
/// the angle it spans at each height seen from the axis 50 away.
#[test]
fn a_ball_centred_on_a_rolls_face_is_cut_where_it_turns_edge_on() {
    let mut s = half_roll();
    let v0 = exact_volume(&s);
    run(&mut s, "solid.sphere", json!({"radius": 6, "center": [0, 50, 20], "operation": "cut"}));
    let area = simpson(|phi: f64| 2.0 * (6.0 * phi.det_cos() / 50.0).det_asin() * 6.0 * phi.det_cos(), -PI / 2.0, PI / 2.0, 2000);
    let want = v0 - roll_prism(area);
    // Cut where the ball crosses the outside face instead (at the angle
    // `acos(1 - s²/5000)` either side), the roll would lose 0.301 mm³ less: 40 times the slack.
    assert!((exact_volume(&s) - want).abs() < outline_slack(2.0 * PI * 6.0), "{} vs {want}", exact_volume(&s));
}

/// The angle either side of its middle that a round section `s` across, its centre `d` from the
/// axis, spans within the roll's metal (48 to 50 from the axis), seen from the axis: where it
/// turns edge-on to the fibers if that lies in the metal, else where it crosses the face nearer
/// that.
fn spread(s: f64, d: f64) -> f64 {
    if d - s >= 50.0 || d + s <= 48.0 {
        return 0.0;
    }
    let edge_on = (d * d - s * s).sqrt();
    let rho = if edge_on > 50.0 {
        50.0
    } else if edge_on < 48.0 {
        48.0
    } else {
        return (s / d).det_asin();
    };
    ((d * d + rho * rho - s * s) / (2.0 * d * rho)).clamp(-1.0, 1.0).det_acos()
}

/// Across the tangency: a ball's centre stepped through the roll's outside face, where its fold
/// comes to touch that face, is cut each time as the closed form says. (A step 1e-4 past the
/// face SMLib's own boolean refuses; 2e-4 and 1e-3 past it are read within 1.5e-5 of the cut,
/// which is within [`outline_slack`]: the curve through the fold's points guesses its ends' tangents.)
#[test]
fn a_ball_stepped_through_a_rolls_face_is_cut_alike_either_side() {
    for off in [-2e-4, -1e-4, 0.0, 1e-2] {
        let d = 50.0 + off;
        let mut s = half_roll();
        let v0 = exact_volume(&s);
        run(&mut s, "solid.sphere", json!({"radius": 6, "center": [0, d, 20], "operation": "cut"}));
        let area = simpson(|phi: f64| 2.0 * spread(6.0 * phi.det_cos(), d) * 6.0 * phi.det_cos(), -PI / 2.0, PI / 2.0, 20000);
        let want = v0 - roll_prism(area);
        // As above, cut where the ball crosses the outside face: 0.279 to 0.302 mm³ less.
        assert!((exact_volume(&s) - want).abs() < outline_slack(2.0 * PI * 6.0), "{d}: {} vs {want}", exact_volume(&s));
    }
}

/// A contour flange of a 40 line and a 90 degree arc of radius 20, 60 wide, of the default rule
/// (2.5 thick): a flat panel x 0..40 and a roll rising from it about the line x = 40, z = 20,
/// its metal 17.5 to 20 from that axis, ending level with it. Its volume is the flat's
/// 40 x 60 x 2.5 and the roll's π/4 · (20² − 17.5²) · 60.
fn rolled_sheet() -> Session {
    let mut s = session();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [40, -20], "start": [40, 0], "end": [60, -20], "clockwise": true}));
    run(&mut s, "sketch.finish", json!({}));
    let flange = json!({"type": "contour", "sketch": "Sketch1", "curves": ["l1", "a1"], "distance": 60, "body_name": "Plate"});
    run(&mut s, "sheet.flange", flange);
    let v = 6000.0 + PI / 4.0 * (400.0 - 306.25) * 60.0;
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "{} vs {v}", exact_volume(&s));
    s
}

/// Through All, up from the XY plane, of what `points` draw on it.
fn cut_up(s: &mut Session, points: Value) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    run(s, "sketch.line", json!({"points": points, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Cut", "operation": "cut", "through_all": true, "flip": true}));
}

/// The roll of [`rolled_sheet`] after a cut took `angle` of its turn over 20 of its width, square
/// through: the metal gone is angle · 20 · (20² − 17.5²)/2 = angle · 937.5, and the flat, whose
/// roll is angle · 18.75 wide (at mid-thickness), loses angle · 18.75 · 20 of its outline's
/// (40 + 18.75 · π/2) · 60, with no new cut-out. An unfold and a refold keep the volume.
fn lost_from_the_roll(s: &mut Session, angle: f64) {
    let want = 6000.0 + PI / 4.0 * (400.0 - 306.25) * 60.0 - angle * 937.5;
    assert!((exact_volume(s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(s));
    let (area, cutouts) = flat_outline(s);
    let flat_want = (40.0 + 18.75 * PI / 2.0) * 60.0 - angle * 18.75 * 20.0;
    assert!((area - flat_want).abs() < 1e-3 && cutouts == 0, "{area} vs {flat_want}, {cutouts} cut-outs");
    run(s, "sheet.unfold", json!({}));
    run(s, "sheet.refold", json!({}));
    assert!((exact_volume(s) - want).abs() < 1e-6 * want, "refolded: {} vs {want}", exact_volume(s));
}

/// A square cut up through a roll, out through its end edge: its sides y = 20 and y = 40 stand
/// square to the roll's axis, and its wall x = 45, which leans, lies inside the roll. That wall is
/// first met on the face 20 from the axis, at sin θ = 5/20 round from the flat, so the sheet loses
/// the roll from there to its end at π/2.
#[test]
fn a_cut_out_through_the_end_of_a_roll_is_cut_from_it() {
    let mut s = rolled_sheet();
    cut_up(&mut s, json!([[45, 20], [65, 20], [65, 40], [45, 40]]));
    lost_from_the_roll(&mut s, PI / 2.0 - cad_geom::det::asin(0.25));
}

/// A wall through the roll's axis may run out through the roll's side: a wedge from 30 degrees
/// round to the end, from the side y = 0 to y = 20, drawn on XZ (its y is −z).
#[test]
fn a_wall_through_a_rolls_axis_runs_out_through_its_side() {
    let mut s = rolled_sheet();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Wedge"}));
    // From 15 to 25 along the ray 30 degrees round from the flat, then round outside the metal.
    let points = json!([[47.5, -7.0096189432334], [52.5, 1.650635094611], [70, 1.650635094611], [70, -30], [47.5, -30]]);
    run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "operation": "cut", "distance": 20, "direction": "positive"}));
    lost_from_the_roll(&mut s, PI / 3.0);
}

/// The square cut ending inside the roll is as it was: x = 55 is last met on the face 17.5 from the
/// axis, at sin θ = 15/17.5, so a cut-out of that turn from asin(1/4) over 20 of the width.
#[test]
fn a_cut_ending_inside_a_roll_is_a_cut_out_of_it() {
    let mut s = rolled_sheet();
    let v0 = exact_volume(&s);
    cut_up(&mut s, json!([[45, 20], [55, 20], [55, 40], [45, 40]]));
    let want = v0 - (cad_geom::det::asin(15.0 / 17.5) - cad_geom::det::asin(0.25)) * 937.5;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    assert_eq!(flat_outline(&mut s).1, 1);
}

/// A wall that leans where it runs out through a roll's outline is refused, and the roll stays as
/// it was: the wall x = 45 run on past the side y = 0, and a side slanted in plan where it
/// leaves by the end.
#[test]
fn a_leaning_wall_out_through_a_rolls_outline_is_refused() {
    for points in [json!([[45, -10], [65, -10], [65, 20], [45, 20]]), json!([[45, 20], [65, 20], [65, 48], [45, 40]])] {
        let mut s = rolled_sheet();
        let v = exact_volume(&s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let p = json!({"sketch": "Cut", "operation": "cut", "through_all": true, "flip": true});
        let e = s.execute("solid.extrude", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("reaches the edge of") && e.contains("on a roll"), "{points}: {e}");
        assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "{points}: the sheet changed");
    }
}

/// 0.69.0 saved `sheet-cut-to-roll-edge-refused-0.69.0.sc`: [`rolled_sheet`] and the square cut
/// out through the roll's end, refused. Opened, it is shown as saved, then with the cut made, the
/// note naming the step that builds now, and Undo shows it as saved.
#[test]
fn a_cut_out_through_a_roll_refused_by_0_69_0_is_made_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-to-roll-edge-refused-0.69.0.sc");
    let whole = 6000.0 + PI / 4.0 * (400.0 - 306.25) * 60.0;
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((exact_volume(&opened) - whole).abs() < 1e-6, "shown as 0.69.0 saved it: {}", exact_volume(&opened));
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Plate");
    assert!((exact_volume(&opened) - whole).abs() < 1e-6, "kept as saved: {}", exact_volume(&opened));
    run(&mut opened, "edit.redo", json!({}));
    let want = whole - (PI / 2.0 - cad_geom::det::asin(0.25)) * 937.5;
    assert!((exact_volume(&opened) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&opened));
}

/// What a roll can't keep is refused, and the roll stays as it was: a dimple that stops inside
/// the metal; and on a plate, a drill at a slant through its edge that scoops into its bend and
/// flange without going through them.
#[test]
fn shadows_a_sheet_cannot_keep_are_refused_with_the_reason() {
    let mut s = half_roll();
    let v = exact_volume(&s);
    let e = s
        .execute("solid.cylinder", &json!({"radius": 3, "height": 20, "base": [0, 49, 20], "axis": "Y", "operation": "cut"}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("don't run through"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the roll changed");
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v = exact_volume(&s);
    let tilt = 30f64.to_radians();
    let e = s
        .execute("solid.cylinder", &json!({"radius": 5, "height": 40, "base": [50.0, 20.0 * tilt.det_sin(), -20.0 * tilt.det_cos()], "axis": [0.0, -tilt.det_sin(), tilt.det_cos()], "operation": "cut"}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("leaves a recess") && e.contains("in a bend"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// A plate with a 20 high flange on its edge y = 0, as its sheet keeps it, and its bend's zone in
/// the flat (the plate's chart): where the plate's tangent line starts, the unit vectors along the
/// bend and across it toward the flange, and the zone's width and length.
struct Flanged {
    sheet: solidcraft_doc::SurfaceSheet,
    start: Vec2,
    along: Vec2,
    across: Vec2,
    width: f64,
    length: f64,
}

impl Flanged {
    fn new() -> Flanged {
        let mut s = plate();
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
        let Some(sheet) = s.model.state().surface_sheets.first().cloned() else { panic!("the plate is a sheet") };
        let Ok(dev) = sheet.develop() else { panic!("the sheet lies flat") };
        let Some(z) = dev.zones.first() else { panic!("the sheet has a bend") };
        let (start, along) = (z.near[0], (z.near[1] - z.near[0]).normalized().unwrap_or_default());
        let left = Vec2::new(-along.y, along.x);
        let across = if (z.far[0] - start).dot(left) < 0.0 { -left } else { left };
        Flanged { width: (z.far[0] - start).dot(across), length: z.near[0].dist(z.near[1]), sheet, start, along, across }
    }

    /// The point `a` along the bend from its start and `b` across it from the plate's tangent
    /// line.
    fn at(&self, a: f64, b: f64) -> Vec2 {
        self.start + self.along * a + self.across * b
    }

    fn polygon(&self, pts: &[(f64, f64)]) -> Region2 {
        let pts: Vec<Vec2> = pts.iter().map(|(a, b)| self.at(*a, *b)).collect();
        Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() }
    }

    fn rect(&self, a: [f64; 2], b: [f64; 2]) -> Region2 {
        self.polygon(&[(a[0], b[0]), (a[1], b[0]), (a[1], b[1]), (a[0], b[1])])
    }

    /// The sheet with `cuts` drawn on `panel` built: its volume, and the sheet.
    fn cut_on(&self, panel: usize, cuts: Vec<Region2>) -> solidcraft_doc::Result<(f64, solidcraft_doc::SurfaceSheet)> {
        let mut sheet = self.sheet.clone();
        sheet.sheet.cuts.extend(cuts.into_iter().map(|region| solidcraft_feature_sheet_metal::Cut { panel, region }));
        let body = sheet.build()?;
        Ok((solidcraft_kernel::measure_mass(&body).map_or(f64::NAN, |m| m.volume), sheet))
    }

    /// The sheet with `cuts` drawn on the plate, whose chart is the flat's frame.
    fn cut(&self, cuts: Vec<Region2>) -> (f64, solidcraft_doc::SurfaceSheet) {
        match self.cut_on(0, cuts) {
            Ok(out) => out,
            Err(e) => panic!("{e}"),
        }
    }
}

/// A slot across the middle splits the bend line, but the zone still spans both ends.
/// A cut across its full length leaves a null entry and no bend line.
#[test]
fn bend_zone_has_one_box_for_both_stretches_and_none_when_removed() {
    let f = Flanged::new();
    let report = |span| {
        let (_, sheet) = f.cut(vec![f.rect(span, [-1.0, f.width + 1.0])]);
        super::super::surface_flat_json(&sheet).unwrap()
    };
    let split = report([40.0, 60.0]);
    assert_eq!(split["bends"].as_array().unwrap().len(), 2, "{split}");
    let zones: Vec<[f64; 4]> = serde_json::from_value(split["bend_zones"].clone()).unwrap();
    assert_eq!(zones.len(), 1, "{split}");
    let [x0, x1, y0, y1] = zones[0];
    assert!(((x1 - x0).max(y1 - y0) - f.length).abs() < 1e-7, "{split}");

    let removed = report([-5.0, f.length + 5.0]);
    assert_eq!(removed["bends"], json!([]), "{removed}");
    assert_eq!(removed["bend_zones"], json!([null]), "{removed}");
}

/// The two 90° bends start 5 mm (R + T) in from opposite edges of the 60 mm plate.
/// The cut spans the first zone (y = 5 − 1.8π to 5), clear of the second at y = 55.
#[test]
fn bend_zone_keeps_its_index_when_the_first_bend_is_cut_away() {
    let mut s = flanged_default_plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 60, 2.5]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "solid.box", json!({"corner": [-5, -5, -1], "length": 110, "width": 15, "height": 5, "operation": "cut"}));

    let f = flat(&mut s);
    assert_eq!(f["bends"].as_array().unwrap().len(), 1, "{f}");
    assert_eq!(f["bends"][0]["bend"], 2, "{f}");
    let [first, second]: [Option<[f64; 4]>; 2] = serde_json::from_value(f["bend_zones"].clone()).unwrap();
    assert_eq!(first, None, "{f}");
    let allowance = PI / 2.0 * (2.5 + 0.44 * 2.5);
    for (got, want) in second.unwrap().into_iter().zip([0.0, 100.0, 55.0, 55.0 + allowance]) {
        assert!((got - want).abs() < 1e-7, "{got} vs {want}: {f}");
    }

    let summary = run(&mut s, "sheet.flat_pattern", json!({"summary": true}));
    assert_eq!(summary["bend_zones"], f["bend_zones"]);
    let schema = crate::schema::output_schema_for::<crate::schema::sheet::FlatPatternResult>();
    for reply in [&f, &summary] {
        assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), reply), "{reply}");
    }
    crate::drawing_view::flat_from(&f, Default::default(), 0.0, "drawing.view.flat").unwrap();
    let table = run(&mut s, "sheet.export_bend_table", json!({"format": "json"}));
    assert_eq!(table["bends"], 1);
    let exported: Value = serde_json::from_str(table["text"].as_str().unwrap()).unwrap();
    assert_eq!(exported["bend_zones"], f["bend_zones"]);
}

/// Exercise the reader directly, without building thousands of folded hole walls.
/// A cut shortens the 100 mm blank to 97. The 256 × 8 holes lie strictly inside
/// the remaining zone, clear of its center line. Their 8192 edges alone fill the
/// planar boolean budget, but cannot change any of the four extremes.
#[test]
fn bend_zone_on_a_shortened_flat_with_2048_interior_holes() {
    let f = Flanged::new();
    assert!((f.length - 100.0).abs() < 1e-7 && f.width > 0.0);
    let mut material = f.rect([0.0, 97.0], [-10.0, f.width + 10.0]);
    let pitch = f.width / 20.0;
    for row in 1..=8 {
        for col in 0..256 {
            let x = 1.0 + 0.35 * f64::from(col);
            let y = pitch * f64::from(row);
            material.holes.push(f.rect([x, x + 0.15], [y, y + 0.5 * pitch]).outer.reversed());
        }
    }
    let mut sheet = f.sheet;
    sheet.regions = vec![material];
    let flat = super::super::surface_flat_json(&sheet).unwrap();
    assert_eq!(flat["cutouts"].as_array().unwrap().len(), 2048);
    let zones: Vec<[f64; 4]> = serde_json::from_value(flat["bend_zones"].clone()).unwrap();
    assert_eq!(zones.len(), 1);
    let [x0, x1, y0, y1] = zones[0];
    assert!(((x1 - x0).max(y1 - y0) - 97.0).abs() < 1e-7);
    assert!(((x1 - x0).min(y1 - y0) - f.width).abs() < 1e-7);
}

/// The hole removes the last 30 mm exactly up to both tangent lines. Material
/// on the other side of those lines shares edges with the zone, but no area.
#[test]
fn bend_zone_excludes_contact_along_a_hole() {
    let f = Flanged::new();
    let mut material = f.rect([-5.0, 110.0], [-5.0, f.width + 5.0]);
    material.holes.push(f.rect([70.0, 105.0], [0.0, f.width]).outer.reversed());
    let mut sheet = f.sheet;
    sheet.regions = vec![material];
    let flat = super::super::surface_flat_json(&sheet).unwrap();
    let zones: Vec<[f64; 4]> = serde_json::from_value(flat["bend_zones"].clone()).unwrap();
    assert_eq!(zones.len(), 1);
    let [x0, x1, y0, y1] = zones[0];
    assert!(((x1 - x0).max(y1 - y0) - 70.0).abs() < 1e-7, "{zones:?}");
}

/// The strip 1 ≤ x+y ≤ 9 crosses the radius-5 circle at (-3,4) and (4,-3).
/// Those crossings give both minima and the circle's turns both maxima.
/// A separate patch touches the strip only at (8,-7). The reply reflects y.
#[test]
fn bend_zone_on_a_diagonal_uses_crossings_and_arc_extremes() {
    let mut sheet = Flanged::new().sheet;
    let bend = &mut sheet.bends[0];
    bend.zone.outer = Loop2::polygon(&[Vec2::new(-9.0, 10.0), Vec2::new(10.0, -9.0), Vec2::new(14.0, -5.0), Vec2::new(-5.0, 14.0)]).ccw();
    bend.start = Vec2::new(-7.0, 12.0);
    bend.end = Vec2::new(12.0, -7.0);
    let touch = Loop2::polygon(&[Vec2::new(8.0, -7.0), Vec2::new(7.0, -9.0), Vec2::new(9.0, -9.0)]).ccw();
    sheet.regions = vec![Region2 { outer: disc(Vec2::ZERO, 5.0), holes: Vec::new() }, Region2 { outer: touch, holes: Vec::new() }];
    let flat = super::super::surface_flat_json(&sheet).unwrap();
    let zones: Vec<[f64; 4]> = serde_json::from_value(flat["bend_zones"].clone()).unwrap();
    assert_eq!(zones.len(), 1);
    for (got, want) in zones[0].into_iter().zip([-3.0, 5.0, -5.0, 3.0]) {
        assert!((got - want).abs() < 1e-7, "{zones:?}");
    }
}

/// The reply mirrors y, so the shown strip ends 2e-6 mm above the x axis.
/// There the upper semicircle has run only asin(2e-9)/π of its sweep.
/// Extending that interval to the minimum split would reach π·1e-6 mm.
#[test]
fn bend_zone_stops_at_a_crossing_near_the_start_of_an_arc() {
    let mut sheet = Flanged::new().sheet;
    let bend = &mut sheet.bends[0];
    let v = Vec2::new;
    bend.zone.outer = Loop2::polygon(&[v(995.0, -2e-6), v(1001.0, -2e-6), v(1001.0, 50.0), v(995.0, 50.0)]).ccw();
    bend.start = v(998.0, -2e-6);
    bend.end = v(998.0, 50.0);
    sheet.regions = vec![Region2 { outer: disc(Vec2::ZERO, 1000.0), holes: Vec::new() }];

    let flat = super::super::surface_flat_json(&sheet).unwrap();
    let zones: Vec<[f64; 4]> = serde_json::from_value(flat["bend_zones"].clone()).unwrap();
    assert_eq!(zones.len(), 1);
    for (got, want) in zones[0].into_iter().zip([995.0, 1000.0, -50.0, 2e-6]) {
        assert!((got - want).abs() < 1e-7, "{zones:?}");
    }
}

/// A circle of radius `r` round `c`.
fn disc(c: Vec2, r: f64) -> Loop2 {
    Loop2 { segs: vec![Seg2::Arc { center: c, radius: r, start: 0.0, sweep: PI }, Seg2::Arc { center: c, radius: r, start: PI, sweep: PI }] }.ccw()
}

/// What a bend of the test rule (T 2, R 2, K 0.44) keeps per area of its zone in the flat: the
/// zone's neutral width wraps round the bend, its thickness from R to R + T.
fn bent_per_area() -> f64 {
    T * (2.0 + T / 2.0) / (2.0 + 0.44 * T)
}

/// A slot cut across a bend from the plate into the flange leaves two stretches of the bend, each
/// still joining both panels: both bend, and the bend's line stops at the slot. Drawn on the
/// flange in its own chart instead, the slot is the same cut.
#[test]
fn a_slot_across_a_bend_leaves_two_stretches_that_bend() {
    let f = Flanged::new();
    let w = f.width;
    let (v0, _) = f.cut(Vec::new());
    let slot = f.rect([40.0, 60.0], [-3.0, w + 3.0]);
    let (v, sheet) = f.cut(vec![slot.clone()]);
    let want = v0 - 2.0 * 20.0 * 3.0 * T - 20.0 * w * bent_per_area();
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    let lines: Vec<f64> = sheet.bend_infos().iter().map(|b| b.length).collect();
    assert!(lines.len() == 2 && (lines.iter().sum::<f64>() - (f.length - 20.0)).abs() < 1e-6, "{lines:?} of {}", f.length);
    assert!(sheet.bends.iter().all(|b| b.tabs.is_empty()), "no tabs");
    let Ok(dev) = f.sheet.develop() else { panic!("the sheet lies flat") };
    let Some(place) = dev.placements.get(1).copied().flatten() else { panic!("the flange has a place in the flat") };
    match f.cut_on(1, vec![place.inverse().region(&slot)]) {
        Ok((on_flange, _)) => assert!((on_flange - v).abs() < 1e-9 * v, "{on_flange} vs {v}"),
        Err(e) => panic!("{e}"),
    }
}

/// A U cut into a bend from the plate's side frees the strip of the bend inside it from the
/// flange: the strip is a tab, and stays flat with the plate, its volume its flat area through
/// the thickness, while the rest of the bend bends round it. The bend's line stops at the tab.
#[test]
fn a_strip_of_a_bend_held_by_one_panel_stays_flat_with_it_as_a_tab() {
    let f = Flanged::new();
    let (w, (v0, _)) = (f.width, f.cut(Vec::new()));
    let b = 0.6 * w;
    // Its sides 0.3 wide from 1 inside the plate, its bottom 0.3 wide across the bend at b.
    let u = f.polygon(&[(40.0, -1.0), (40.3, -1.0), (40.3, b), (60.0, b), (60.0, -1.0), (60.3, -1.0), (60.3, b + 0.3), (40.0, b + 0.3)]);
    let (v, sheet) = f.cut(vec![u]);
    let whole = 20.3 * (b + 1.3) - 19.7 * (b + 1.0);
    let in_plate = 20.3 - 19.7;
    let tab = 19.7 * b;
    let want = v0 - in_plate * T - (whole - in_plate) * bent_per_area() - tab * bent_per_area() + tab * T;
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want} (bent, it would be {})", want - tab * (T - bent_per_area()));
    assert!(sheet.bends.first().is_some_and(|l| l.tabs.len() == 1), "one tab");
    let lines: Vec<f64> = sheet.bend_infos().iter().map(|b| b.length).collect();
    assert!(lines.len() == 2 && (lines.iter().sum::<f64>() - (f.length - 20.3)).abs() < 1e-6, "{lines:?} of {}", f.length);
}

/// A hole across the plate's tangent line is cut from the plate and from the bend, each its
/// share of the circle; a hole inside the bend bends with it.
#[test]
fn a_hole_across_a_tangent_line_is_cut_from_the_plate_and_the_bend() {
    let f = Flanged::new();
    let (w, (v0, _)) = (f.width, f.cut(Vec::new()));
    // Its center 1 into the plate: the cap past the tangent line lies in the bend.
    let (r, d): (f64, f64) = (2.5, 1.0);
    let cap = r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    let across = Region2 { outer: disc(f.at(70.0, -d), r), holes: Vec::new() };
    let inside = Region2 { outer: disc(f.at(20.0, w / 2.0), 1.0), holes: Vec::new() };
    let (v, _) = f.cut(vec![across, inside]);
    let want = v0 - (PI * r * r - cap) * T - cap * bent_per_area() - PI * bent_per_area();
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
}

/// A cut that takes a whole bend, 1 mm into the plate and the flange beside it, cuts the sheet in
/// two there: the plate and the flange each lose a strip `length` × 1 and are pieces of their own,
/// each where the bend held it. A ring that leaves an island of the bend joined to neither panel
/// is refused: nothing says where it lies.
#[test]
fn a_cut_that_takes_a_whole_bend_leaves_two_pieces_and_an_island_of_a_bend_is_refused() {
    let f = Flanged::new();
    let (w, (v0, _)) = (f.width, f.cut(Vec::new()));
    let (v, sheet) = f.cut(vec![f.rect([-5.0, f.length + 5.0], [-1.0, w + 1.0])]);
    let want = v0 - 2.0 * f.length * T - f.length * w * bent_per_area();
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    assert_eq!(sheet.regions.len(), 2, "two pieces");
    let refused = |cuts: Vec<Region2>| f.cut_on(0, cuts).err().map(|e| e.to_string()).unwrap_or_default();
    let c = f.at(50.0, w / 2.0);
    let e = refused(vec![Region2 { outer: disc(c, 2.0), holes: vec![disc(c, 1.0).reversed()] }]);
    assert!(e.contains("joined to neither"), "{e}");
}

/// A 100 x 60 plate of 2 mm sheet with a 30 high flange on its edge y = 0, bent R 10 (K 0.44):
/// the bend's axis runs along x at y = z = 12, its metal 10 to 12 from it.
fn wide_bend() -> Session {
    let mut s = session();
    rule(&mut s, "Wide", T, 0.44, 10.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": T, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, T]}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 30}));
    s
}

/// A drill through the middle of a bend, square to it, is cut from the bend's flat zone as its
/// shadow: every fiber its round meets, so that each section across the drill loses the angle
/// within which the inside of the bend comes nearer its axis than its radius.
#[test]
fn a_drill_through_a_bend_is_cut_as_its_shadow() {
    let mut s = wide_bend();
    let v0 = exact_volume(&s);
    let (r, inside) = (2.0, 10.0);
    let d = std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": [50, 12, 12], "axis": [0, -d, -d], "operation": "cut"}));
    let removed = simpson(|x: f64| ((r * r - x * x).max(0.0).sqrt() / inside).det_asin(), -r, r, 20000) * T * (2.0 * inside + T);
    let want = v0 - removed;
    // The outline on the bend's outside, 12 from its axis, in place of the shadow would take 4.67 mm³
    // less (the same integral with 12 for `inside` in the arcsine): 1,800 times the slack.
    assert!((exact_volume(&s) - want).abs() < outline_slack(2.0 * PI * r), "{} vs {want}", exact_volume(&s));
}

/// A hole drilled square through the plate beside its bend runs on into the bend: one outline
/// across the tangent line, square through the plate where the drill is, and in the bend every
/// fiber the drill meets.
#[test]
fn a_hole_through_a_plate_that_runs_into_its_bend_is_cut_from_both() {
    let mut s = wide_bend();
    let v0 = exact_volume(&s);
    // Its center 1 into the plate from the tangent line y = 12.
    let (r, d, inside): (f64, f64, f64) = (3.0, 1.0, 10.0);
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 30, "base": [50, 12.0 + d, -5], "axis": "Z", "operation": "cut"}));
    let cap = r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    // In the bend, the fiber turned phi meets the drill where its inside end comes within the
    // drill's half chord s of its center: 10 sin phi <= s - 1.
    let reach = (r * r - d * d).sqrt();
    let bend =
        simpson(|x: f64| (((r * r - x * x).max(0.0).sqrt() - d) / inside).clamp(0.0, 1.0).det_asin(), -reach, reach, 20000) * T * (2.0 * inside + T)
            / 2.0;
    let removed = (PI * r * r - cap) * T + bend;
    let want = v0 - removed;
    // With the bend's outside, 12 from its axis, in place of its inside the bend would lose 3.06 mm³
    // less: 800 times the slack.
    assert!((exact_volume(&s) - want).abs() < outline_slack(2.0 * PI * r), "{} vs {want}", exact_volume(&s));
}

/// #15881: a 100 x 60 base flange sketched on XY (2.5 mm sheet up from z = 0, R 2.5, K 0.44)
/// with a 20 mm flange down from its edge y = 60, and a 12 mm circle sketched on its top at
/// (50, 56), cut 10 mm down, failed: the cut is square to the plate but runs on through the bend
/// into the flange. The bend's axis runs along x at y = 55, z = -2.5, its metal 2.5 to 5 from it;
/// the flange's metal is y 57.5 to 60. The cut takes its shadow: through the plate, the disc's
/// cap short of the tangent line y = 55; in the bend, each fibre the drill meets, which loses the
/// drill's widest chord over it; in the flange, down to z = -7.5, the drill's chord at y = 57.5
/// through its thickness.
#[test]
fn a_hole_cut_down_through_a_base_flange_into_its_bend_and_flange_is_cut_from_each() {
    let mut s = session();
    rule(&mut s, "Steel", 2.5, 0.44, 2.5, 2.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Outline", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 60, 0]], "height": 20}));
    let v0 = exact_volume(&s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2.5, "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 56], "radius": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Hole", "profiles": [0], "operation": "cut", "direction": "negative", "distance": "10 mm", "exact_regions": true}),
    );
    let (r, d, t): (f64, f64, f64) = (6.0, 1.0, 2.5);
    let cap = r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    // the fibre turned phi from the plate runs from 2.5 to 5 from the axis, y - 56 = rho cos phi - 1
    // along it; the drill meets it with its chord at the fibre's nearest point to its centre
    let chord = |phi: f64| {
        let (near, far) = (2.5 * phi.det_cos() - d, 5.0 * phi.det_cos() - d);
        let gap = if near <= 0.0 && far >= 0.0 { 0.0 } else { near.abs().min(far.abs()) };
        2.0 * (r * r - gap * gap).max(0.0).sqrt()
    };
    let bend = simpson(chord, 0.0, PI / 2.0, 200_000) * (5.0 * 5.0 - 2.5 * 2.5) / 2.0;
    let flange = 2.0 * (r * r - 1.5f64.det_powi(2)).sqrt() * 5.0 * t;
    let removed = cap * t + bend + flange;
    let v = exact_volume(&s);
    assert!(((v0 - v) - removed).abs() < 1e-5 * removed, "removed {} vs {removed}", v0 - v);
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
}

/// A drill that stops inside a bend is refused, and the sheet stays as it was.
#[test]
fn a_drill_that_stops_inside_a_bend_is_refused() {
    let mut s = wide_bend();
    let v = exact_volume(&s);
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let e = s
        .execute(
            "solid.cylinder",
            &json!({"radius": 2, "height": 9, "base": [50.0, 12.0 - 20.0 * d, 12.0 - 20.0 * d], "axis": [0, d, d], "operation": "cut"}),
        )
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("don't run through"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// A slot cut through the flat across a bend while the sheet is unfolded is a cut of the sheet's,
/// as if drawn on the flat: folded again, both stretches of the bend bend, as for the same slot
/// cut folded.
#[test]
fn a_slot_cut_across_a_bend_in_the_flat_folds_with_the_sheet() {
    let f = Flanged::new();
    let (v0, _) = f.cut(Vec::new());
    let w = f.width;
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    // The slot's corners in space: the flat lies in the plane of the plate's face.
    let Some(place) = f.sheet.places.first().copied().flatten() else { panic!("the plate has a place") };
    let corners: Vec<Vec3> = [(40.0, -3.0), (60.0, -3.0), (60.0, w + 3.0), (40.0, w + 3.0)]
        .iter()
        .map(|(a, b)| {
            let p = f.at(*a, *b);
            place.point(Vec3::new(p.x, p.y, 0.0))
        })
        .collect();
    let (lo, hi) = corners.iter().fold(
        (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY)),
        |(lo, hi), p| (lo.min(*p), hi.max(*p)),
    );
    assert!((hi.x - lo.x - 20.0).abs() < 1e-9 || (hi.y - lo.y - 20.0).abs() < 1e-9, "the flat runs along x or y: {lo:?} {hi:?}");
    run(&mut s, "solid.box", json!({"corner": [lo.x, lo.y, -10], "length": hi.x - lo.x, "width": hi.y - lo.y, "height": 20, "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    let want = v0 - 2.0 * 20.0 * 3.0 * T - 20.0 * w * bent_per_area();
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A U cut into a bend while the sheet is unfolded frees the strip inside it as a tab, as the
/// same U drawn on the flat does: folded again, the sheet weighs the same. Unfolded, the tab lay
/// flat before the cut as after it, so nothing of its weight changes there.
#[test]
fn a_tab_cut_while_unfolded_is_the_tab_the_flat_makes() {
    let f = Flanged::new();
    let b = 0.6 * f.width;
    let u = [(40.0, -1.0), (40.3, -1.0), (40.3, b), (60.0, b), (60.0, -1.0), (60.3, -1.0), (60.3, b + 0.3), (40.0, b + 0.3)];
    let (want, _) = f.cut(vec![f.polygon(&u)]);
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    // The U's corners in space: the flat lies in the plane of the plate's face.
    let Some(place) = f.sheet.places.first().copied().flatten() else { panic!("the plate has a place") };
    let mut points: Vec<[f64; 2]> = u
        .iter()
        .map(|(a, b)| {
            let p = place.point(Vec3::new(f.at(*a, *b).x, f.at(*a, *b).y, 0.0));
            [p.x, p.y]
        })
        .collect();
    points.push(points[0]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": -5, "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": points}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "U", "distance": 20, "operation": "cut", "direction": "positive"}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A notch 20 along the bend from its end: from 3 into the plate to 3 into the flange, and on
/// past the flat's edge. Its box in space, the flat lying in the plane of the plate's face.
fn edge_notch(f: &Flanged) -> (Vec3, Vec3) {
    let Some(place) = f.sheet.places.first().copied().flatten() else { panic!("the plate has a place") };
    [(-10.0, -3.0), (20.0, -3.0), (20.0, f.width + 3.0), (-10.0, f.width + 3.0)]
        .iter()
        .map(|(a, b)| place.point(Vec3::new(f.at(*a, *b).x, f.at(*a, *b).y, 0.0)))
        .fold(
            (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY)),
            |(lo, hi), p| (lo.min(p), hi.max(p)),
        )
}

/// A notch cut across a bend from the flat's edge while the sheet is unfolded is a cut of the
/// sheet's: folded again, the sheet weighs what it does with the same notch drawn on its flat,
/// less what the notch takes from the plate, the bend and the flange.
#[test]
fn a_notch_cut_across_a_bend_from_the_flats_edge_folds_with_the_sheet() {
    let f = Flanged::new();
    let w = f.width;
    let (v0, _) = f.cut(Vec::new());
    let want = v0 - 2.0 * 20.0 * 3.0 * T - 20.0 * w * bent_per_area();
    let (drawn, _) = f.cut(vec![f.rect([-10.0, 20.0], [-3.0, w + 3.0])]);
    assert!((drawn - want).abs() < 1e-6 * want, "drawn on the flat: {drawn} vs {want}");
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    let (lo, hi) = edge_notch(&f);
    run(&mut s, "solid.box", json!({"corner": [lo.x, lo.y, -10], "length": hi.x - lo.x, "width": hi.y - lo.y, "height": 20, "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A sheet doubled by a mirror combined across a plane square to its flat (two flanges, four
/// bends in the doubled sheet) takes a square notch cut across a bend of one half as the half
/// does: the flat keeps both halves and loses the notch from its outline, open at the edge.
#[test]
fn a_square_notch_across_a_bend_of_a_mirror_doubled_sheet_folds_with_the_flat() {
    let f = Flanged::new();
    let (v0, before) = f.cut(Vec::new());
    let (vcut, drawn) = f.cut(vec![f.rect([45.0, 55.0], [-1.0, 100.0])]);
    let lost_volume = v0 - vcut;
    let area = |sheet: &solidcraft_doc::SurfaceSheet| sheet.regions.iter().map(|r| r.area()).sum::<f64>();
    let lost = area(&before) - area(&drawn);
    let mut one = plate();
    run(&mut one, "sheet.flange", json!({"edges": [[50, 0, T], [50, 60, T]], "height": 20}));
    let v_half = exact_volume(&one);
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T], [50, 60, T]], "height": 20}));
    let body = s.model.state().surface_sheets[0].body.clone();
    run(&mut s, "solid.mirror", json!({"bodies": [body], "plane": "YZ", "combine": true}));
    let v_before = exact_volume(&s);
    assert!((v_before - 2.0 * v_half).abs() < 1e-6 * v_before, "{v_before} vs twice {v_half}");
    let (outline0, cutouts0) = flat_outline(&mut s);
    assert_eq!(flat(&mut s)["bends"].as_array().map(Vec::len), Some(4), "four bends");
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(1), "one closed outline");
    run(&mut s, "solid.box", json!({"corner": [45, -10, -10], "length": 10, "width": 15, "height": 50, "operation": "cut"}));
    let want = v_before - lost_volume;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    let (outline, cutouts) = flat_outline(&mut s);
    assert_eq!(cutouts, cutouts0, "no new cut-out");
    assert!((outline0 - outline - lost).abs() < 1e-6 * lost, "flat outline lost {} of {lost}", outline0 - outline);
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(1), "still one closed outline");
    assert_eq!(flat(&mut s)["bends"].as_array().map(Vec::len), Some(5), "the cut bend splits in two");
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "after refold: {} vs {want}", exact_volume(&s));
    // The first feature after the combined mirror keeps the faces of both halves named exactly,
    // so a sketch can be drawn on a face of either half (original, copy, base and flange).
    run(&mut s, "sketch.create", json!({"plane": {"face": [25, 30, T]}, "name": "OnOriginal"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [-25, 30, T]}, "name": "OnCopy"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [-25, 0, 12]}, "name": "OnFlangeCopy"}));
}

/// A fold beside a flange whose bend a notch took away, cut while the sheet was unfolded, is
/// made: its line, run on, meets the bend's line only where the notch took the bend (#17543).
/// The sheet weighs what it does with the same notch drawn on its flat.
#[test]
fn a_fold_whose_line_meets_a_bend_only_where_a_notch_took_it_is_made() {
    let base = |outline: Value| {
        let mut s = session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Flat"}));
        run(&mut s, "sheet.fold", json!({"points": [[0, 20, 2.5], [100, 20, 2.5]], "angle": "90 deg", "fixed": [40, 70, 2.5]}));
        s
    };
    // The second fold, along x = 85: its line, run on, meets the first bend at (85, 20).
    let fold = json!({"points": [[85, 40, 2.5], [85, 100, 2.5]], "angle": "90 deg", "fixed": [40, 70, 2.5]});
    let mut drawn = base(json!([[0, 0], [70, 0], [70, 30], [100, 30], [100, 100], [0, 100]]));
    run(&mut drawn, "sheet.fold", fold.clone());
    let want = volume(&mut drawn);
    let mut cut = base(json!([[0, 0], [100, 0], [100, 100], [0, 100]]));
    run(&mut cut, "sheet.unfold", json!({}));
    run(&mut cut, "solid.box", json!({"corner": [70, -1, -1], "length": 31, "width": 31, "height": 6, "operation": "cut"}));
    run(&mut cut, "sheet.refold", json!({}));
    run(&mut cut, "sheet.fold", fold);
    let v = volume(&mut cut);
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want} with the notch drawn");
}

/// What such a cut from the flat's edge can't be is refused, and the sheet stays as it was: a
/// drill at a slant through the bend's end, its walls leaning, and the notch stopping 1 inside
/// the thickness, cut by a box or by Combine.
#[test]
fn a_cut_across_a_bend_from_the_flats_edge_at_a_slant_or_short_of_through_is_refused() {
    let f = Flanged::new();
    let Some(place) = f.sheet.places.first().copied().flatten() else { panic!("the plate has a place") };
    // Ø6 across the bend's zone (about 4.5 wide), 1 in from its end, leaning 30° along the bend.
    let c = place.point(Vec3::new(f.at(1.0, f.width / 2.0).x, f.at(1.0, f.width / 2.0).y, 0.0));
    let tilt = 30f64.to_radians();
    let along = place.vector(Vec3::new(f.along.x, f.along.y, 0.0));
    let axis = Vec3::new(0.0, 0.0, tilt.det_cos()) + along * tilt.det_sin();
    let base = c - axis * 10.0;
    let drill = json!({"radius": 3, "height": 20, "base": [base.x, base.y, base.z], "axis": [axis.x, axis.y, axis.z], "operation": "cut"});
    let (lo, hi) = edge_notch(&f);
    let pocket = json!({"corner": [lo.x, lo.y, T - 1.0], "length": hi.x - lo.x, "width": hi.y - lo.y, "height": 5, "operation": "cut"});
    let cases: [(&str, &str, Value, fn(&str) -> bool); 2] = [
        ("at a slant", "solid.cylinder", drill, |e| e.contains("reaches the edge of") && e.contains("at a slant")),
        ("short of through", "solid.box", pocket, |e| e.contains("reaches a bend or a seam")),
    ];
    for (what, cmd, p, refused) in cases {
        let mut s = plate();
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
        run(&mut s, "sheet.unfold", json!({}));
        let v = exact_volume(&s);
        let e = s.execute(cmd, &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused(&e), "{what}: {e}");
        assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "{what}: the sheet changed");
    }
    // The same notch as a body of its own, cut from the sheet by Combine, takes material away as
    // the box cut does: refused alike, not kept on the body with a warning.
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    let v = exact_volume(&s);
    let (size, corner) = ([hi.x - lo.x, hi.y - lo.y, 5.0], [lo.x, lo.y, T - 1.0]);
    let notch = json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": "Notch", "operation": "new"});
    run(&mut s, "solid.box", notch);
    let combine = json!({"target": "Plate", "tools": ["Notch"], "operation": "cut"});
    let e = s.execute("solid.combine", &combine).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("reaches a bend or a seam"), "combine: {e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "combine: the sheet changed");
}

/// What a cut takes from a sheet doesn't depend on the cuts before it, their order, or whether
/// the sheet was folded or laid out flat when each was made. On the R 10 bend: two slots through
/// the bend from the plate into the flange (their ends on the same planes), a drill through the
/// bend, a hole that runs into it, one at a slant and one square through the plate. In any order,
/// and with the slots cut on the flat, the sheet loses what each cut takes from it alone.
#[test]
fn cuts_take_what_each_takes_alone_in_any_order_folded_or_flat() {
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let tilt = 30f64.to_radians();
    let axis = [tilt.det_sin(), 0.0, tilt.det_cos()];
    // Through the plate to y = 20, the bend's quarter (its axis at y = z = 12) and the flange
    // to z = 20.
    let slot = |x: f64| ("solid.box", json!({"corner": [x, -10, -10], "length": 4, "width": 30, "height": 30, "operation": "cut"}));
    let cuts: Vec<(&str, Value)> = vec![
        slot(10.0),
        slot(30.0),
        ("solid.cylinder", json!({"radius": 2, "height": 20, "base": [50, 12, 12], "axis": [0, -d, -d], "operation": "cut"})),
        ("solid.cylinder", json!({"radius": 3, "height": 30, "base": [70, 13, -5], "axis": "Z", "operation": "cut"})),
        (
            "solid.cylinder",
            json!({"radius": 4, "height": 20, "base": [60.0 - 10.0 * axis[0], 40, 1.0 - 10.0 * axis[2]], "axis": axis, "operation": "cut"}),
        ),
        ("solid.cylinder", json!({"radius": 3, "height": 10, "base": [85, 45, -5], "axis": "Z", "operation": "cut"})),
    ];
    let v0 = exact_volume(&wide_bend());
    let alone: Vec<f64> = cuts
        .iter()
        .map(|(c, p)| {
            let mut s = wide_bend();
            run(&mut s, c, p.clone());
            v0 - exact_volume(&s)
        })
        .collect();
    let want = v0 - alone.iter().sum::<f64>();
    let check = |s: &Session, what: &str| assert!((exact_volume(s) - want).abs() < 1e-6 * want, "{what}: {} vs {want}", exact_volume(s));
    for order in [[0, 1, 2, 3, 4, 5], [5, 4, 3, 2, 1, 0], [2, 0, 4, 1, 5, 3], [3, 5, 1, 4, 0, 2]] {
        let mut s = wide_bend();
        for k in order {
            run(&mut s, cuts[k].0, cuts[k].1.clone());
        }
        check(&s, &format!("folded, in the order {order:?}"));
    }
    // The slots cut on the flat: the plate's tangent line lies along y = 12 there, and the flange
    // starts the bend's allowance short of it.
    let allowance = (10.0 + 0.44 * T) * std::f64::consts::FRAC_PI_2;
    let flat_slot =
        |x: f64| json!({"corner": [x, 12.0 - allowance - 8.0, -10], "length": 4, "width": allowance + 16.0, "height": 20, "operation": "cut"});
    for slots_first in [true, false] {
        let mut s = wide_bend();
        let rest = |s: &mut Session| {
            for (c, p) in &cuts[2..] {
                run(s, c, p.clone());
            }
        };
        if !slots_first {
            rest(&mut s);
        }
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "solid.box", flat_slot(30.0));
        run(&mut s, "solid.box", flat_slot(10.0));
        run(&mut s, "sheet.refold", json!({}));
        if slots_first {
            rest(&mut s);
        }
        check(&s, &format!("slots cut on the flat {}", if slots_first { "first" } else { "last" }));
    }
}

/// On the flat, a hole across the plate's tangent line, then one inside the bend's zone. The
/// first is cut as the circle it is on both sides of the line, and the sheet built after it still
/// shows each panel both its faces, so the second is read too: refolded, the sheet loses what each
/// takes on the flat alone.
#[test]
fn a_hole_inside_a_bend_on_the_flat_after_one_across_its_tangent_line() {
    let hole = |r: f64, x: f64, y: f64| json!({"radius": r, "height": 30, "base": [x, y, -10], "axis": "Z", "operation": "cut"});
    let holes = [hole(3.042, 87.84, 10.926), hole(3.783, 69.982, 5.788)];
    let flat = |holes: &[Value]| {
        let mut s = wide_bend();
        run(&mut s, "sheet.unfold", json!({}));
        for h in holes {
            run(&mut s, "solid.cylinder", h.clone());
        }
        run(&mut s, "sheet.refold", json!({}));
        exact_volume(&s)
    };
    let v0 = exact_volume(&wide_bend());
    let want = v0 - (v0 - flat(&holes[..1])) - (v0 - flat(&holes[1..]));
    let got = flat(&holes);
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
}

/// The flat pattern's outlines' area, its cut-outs not taken off, and how many cut-outs it has.
fn flat_outline(s: &mut Session) -> (f64, usize) {
    let f = flat(s);
    let area = |l: &Value| {
        let pts: Vec<(f64, f64)> =
            l.as_array().into_iter().flatten().map(|p| (p[0].as_f64().unwrap_or(f64::NAN), p[1].as_f64().unwrap_or(f64::NAN))).collect();
        pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.0
    };
    (f["outline"].as_array().map_or(0.0, |o| o.iter().map(area).sum()), f["cutouts"].as_array().map_or(0, Vec::len))
}

/// A 120 x 80 base (T 1, R 1, K 0.44, the rule's gap `gap`) with walls 35 high on its front
/// (y = 0) and right (x = 120) edges, made by one flange feature, so that the gap closes their
/// corner.
fn corner_sheet(gap: f64) -> Session {
    let mut s = session();
    rule(&mut s, "Corner", 1.0, 0.44, 1.0, gap);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [120, 80]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[60, 0, 1], [120, 40, 1]], "height": 35}));
    s
}

/// What `corner_sheet` holds, by hand (T 1, R 1), and how far short of the base's far edge each
/// wall ends. The base lies at z 0..1; each wall's bend turns 90° round an axis R + T = 2 in from
/// the base's edge and 2 up, so the base keeps 118 x 78 (x 0..118, y 2..80) and each bend is a
/// quarter annulus of radii 1 and 2, (π/4)(2² − 1²) = 3π/4 mm² across, 118 long on the front and
/// 78 on the right. Each wall stands 33 high, z 2..35. The walls' inside faces are y = 1 and
/// x = 119; the gap g lies between their inside corners, across the corner's 45° line, each set
/// back g/√2 from the other's inside face: the front wall runs x 0..119 − g/√2 and the right wall
/// y 1 + g/√2..80, each c = T + g/√2 short of the base's far edge (as `tray_volume` has it). At
/// g 0.25, c = 1.1767767 and the sheet holds 9204 + 33 · 197.6464466 + 147π = 16188.1469 mm³.
fn corner_volume(gap: f64) -> (f64, f64) {
    let t = 1.0;
    let c = t + gap / SQRT_2;
    (t * (118.0 * 78.0 + 33.0 * ((120.0 - c) + (80.0 - c))) + 0.75 * PI * (118.0 + 78.0), c)
}

/// The area of the sheet's panels' own outlines, in their charts, and how many cuts of its own the
/// sheet keeps.
fn panel_outlines(s: &Session) -> (f64, usize) {
    let Some(sk) = s.model.state().surface_sheets.first().cloned() else { panic!("the plate is a sheet") };
    (sk.sheet.panels.iter().map(|p| p.region.area()).sum(), sk.sheet.cuts.len())
}

/// The corner sheet (see `corner_sheet`) with a rectangle on the XZ plane from (70, `z0`) to
/// (119, `z1`) cut 3 either side of it, through the front wall up to the right wall's inside
/// face: past the front wall's end. The folded sheet loses what the front wall had of the
/// rectangle, and its flat loses that from its outline, a notch open at the wall's end, with no
/// new cut-out. The front wall's own outline runs to the rip's line at x = 119, where the walls'
/// inside faces meet, past its material (the rip's lap, g/√2 wide, which the rip cuts back): it
/// loses the rectangle as drawn, x 70..119 by z z0 up to the wall's top (35) at most, and the
/// sheet keeps no cut of its own for it.
fn cut_past_a_walls_end(gap: f64, z0: f64, z1: f64) {
    let mut s = corner_sheet(gap);
    let t = 1.0;
    let (whole, c) = corner_volume(gap);
    let v0 = exact_volume(&s);
    assert!((v0 - whole).abs() < 1e-6 * whole, "gap {gap}: {v0} vs {whole}");
    let (outline0, cutouts0) = flat_outline(&mut s);
    let (panels0, cuts0) = panel_outlines(&s);
    run(&mut s, "sketch.create", json!({"name": "Cut", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [70.0, z0], "p1": [119, z1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 6, "direction": "symmetric", "operation": "cut"}));
    // The box x 70..119, y −3..3, z z0..z1 takes, of the sheet, the front wall's material (y 0..1)
    // over x 70..120 − c, to the wall's end, and z z0 up to the wall's top (35) at most: T times
    // that. Nothing else: the right wall lies at x 119..120, where the box ends, and the base and
    // the bends below z = 2.
    let notch = (120.0 - c - 70.0) * (z1.min(35.0) - z0);
    let want = whole - t * notch;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "gap {gap}, z {z0}..{z1}: {} vs {want}", exact_volume(&s));
    // The front wall's flat part lies in the flat as it is, so the flat's outline loses the notch,
    // open at the wall's end; a window below the top is no cut-out.
    let (outline, cutouts) = flat_outline(&mut s);
    assert_eq!(cutouts, cutouts0, "gap {gap}, z {z0}..{z1}: no new cut-out");
    assert!((outline0 - outline - notch).abs() < 1e-6 * outline0, "gap {gap}, z {z0}..{z1}: the outline lost {} of {notch}", outline0 - outline);
    let (panels, cuts) = panel_outlines(&s);
    let drawn = (119.0 - 70.0) * (z1.min(35.0) - z0);
    assert!((panels0 - panels - drawn).abs() < 1e-9 * panels0, "gap {gap}, z {z0}..{z1}: the panels lost {} of {drawn}", panels0 - panels);
    assert_eq!(cuts, cuts0, "gap {gap}, z {z0}..{z1}: no cut of the sheet's");
}

/// A notch down through a wall's top, from x 70 to the next wall's inside face, past the wall's
/// end where one flange feature closed their corner with the rule's gap: the wall loses it to its
/// end. At gaps 0.25 and 0.4 its reading failed in the kernel ("SMLib failed (status 1001)").
/// By hand (see `corner_volume`), z 15..35: at g 0.25, c = 1.1767767, the sheet holds
/// 9204 + 33 · 197.6464466 + 147π = 16188.1469 and the notch is 48.8232233 x 20 = 976.4645,
/// leaving 15211.6824 mm³; at g 0.4, c = 1.2828427, 16181.1465 less 48.7171573 x 20 = 974.3431,
/// 15206.8034 mm³.
#[test]
fn a_notch_past_a_walls_end_at_a_closed_corner_takes_it_to_the_end() {
    for gap in [0.25, 0.4] {
        cut_past_a_walls_end(gap, 15.0, 40.0);
    }
}

/// #41519: a channel of T 1.5, R 2, K 0.4 along the open chain (-36, -30), (-36, 0), (36, 0),
/// (36, -30) of the plane y = 0, 90 long up the y axis, its web's outer face at z = 0. Its section
/// is flat over 2 · (30 - 3.5) + (72 - 7) = 118 mm and has two quarter bends of 2 to 3.5 mm
/// ([`CHANNEL`]); flat, each bend is (π/2)(2 + 0.4 · 1.5) mm wide ([`CHANNEL_FLAT`]).
fn channel() -> Session {
    let mut s = session();
    rule(&mut s, "R", 1.5, 0.4, 2.0, 1.5);
    let section = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": section, "name": "Section"}));
    run(&mut s, "sketch.line", json!({"points": [[-36, -30], [-36, 0], [36, 0], [36, -30]], "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.finish", json!({}));
    let contour =
        json!({"type": "contour", "sketch": "Section", "curves": ["l1", "l2", "l3"], "distance": 90, "reverse": true, "body_name": "Plate"});
    run(&mut s, "sheet.flange", contour);
    s
}

/// The area of [`channel`]'s section, mm².
const CHANNEL: f64 = 118.0 * 1.5 + PI / 2.0 * (3.5 * 3.5 - 2.0 * 2.0);

/// The width of [`channel`]'s flat, mm.
const CHANNEL_FLAT: f64 = 118.0 + PI * 2.6;

/// Cuts what `draw` sketches on XY through all of [`channel`], both ways.
fn cut_through(s: &mut Session, name: &str, draw: &str, shape: &Value) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, draw, shape.clone());
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": name, "through_all": true, "direction": "symmetric", "operation": "cut", "name": name}));
}

/// A cut wider than [`channel`], through all of it, from `y0` to `y1`.
fn trim(s: &mut Session, y0: f64, y1: f64) {
    cut_through(s, "Trim", "sketch.rectangle.two_point", &json!({"p0": [-50, y0], "p1": [50, y1]}));
}

/// The area of a disc of radius `r` past a line `d` from its middle.
fn cap(r: f64, d: f64) -> f64 {
    r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt()
}

/// Checks that [`channel`] is `long` mm of itself less openings of `open` mm² in its web, folded,
/// laid flat and folded again, its flat with `cutouts` holes.
fn is_channel(s: &mut Session, long: f64, open: f64, cutouts: usize, what: &str) {
    let folded = CHANNEL * long - 1.5 * open;
    let flat = CHANNEL_FLAT * long - open;
    let near = |got: f64, want: f64, how: &str| assert!((got - want).abs() < 1e-6 * want, "{what}, {how}: {got} vs {want}");
    near(exact_volume(s), folded, "folded");
    let (material, _, holes, ..) = flat_exact(s);
    near(material, flat, "the flat pattern");
    assert_eq!(holes, cutouts, "{what}: holes of the flat pattern");
    run(s, "sheet.unfold", json!({}));
    near(exact_volume(s), 1.5 * flat, "unfolded");
    run(s, "sheet.refold", json!({}));
    near(exact_volume(s), folded, "folded again");
}

/// #41519: an opening in [`channel`]'s web, and a cut across the web, both bends and both legs that
/// takes the first 45 mm, in either order. An opening the cut's edge y = 45 crosses parts the cut's
/// walls in two, each from the sheet's outline to the opening, and the cut was refused. By hand, what
/// is left is 45 mm of the section less T times what lies past y = 45 of the opening: nothing of a
/// circle of radius 5 at y = 25, the cap 7 mm off the middle of one of radius 14 at 38, half of one
/// at 45, 24 · 5 mm² of a 24 mm square about 38, all of a circle of radius 8 at 70. The flat pattern
/// loses the same areas, and only the last is a hole of it: the others are notches of its outline.
#[test]
fn a_cut_across_a_channel_goes_through_an_opening_in_its_web() {
    let circle = |y: f64, r: f64| ("sketch.circle.center", json!({"center": [0, y], "radius": r}));
    let square = ("sketch.rectangle.two_point", json!({"p0": [-12, 26], "p1": [12, 50]}));
    let cases = [
        (circle(25.0, 5.0), 0.0, 0),
        (circle(38.0, 14.0), cap(14.0, 7.0), 0),
        (circle(45.0, 14.0), 98.0 * PI, 0),
        (square, 120.0, 0),
        (circle(70.0, 8.0), 64.0 * PI, 1),
    ];
    for ((draw, shape), open, cutouts) in &cases {
        let mut s = channel();
        cut_through(&mut s, "Opening", draw, shape);
        trim(&mut s, -5.0, 45.0);
        is_channel(&mut s, 45.0, *open, *cutouts, &format!("{shape}, then the trim"));
        // A later step: a hole of 6 mm through what is left of the web.
        run(&mut s, "solid.hole", json!({"position": [22, 80, 0], "direction": [0, 0, -1], "diameter": 6, "depth": 3}));
        is_channel(&mut s, 45.0, open + 9.0 * PI, cutouts + 1, &format!("{shape}, the trim, then a hole"));
        // The other way round, where the trim leaves the opening something to cut.
        if *open > 0.0 {
            let mut s = channel();
            trim(&mut s, -5.0, 45.0);
            cut_through(&mut s, "Opening", draw, shape);
            is_channel(&mut s, 45.0, *open, *cutouts, &format!("the trim, then {shape}"));
        }
    }
}

/// #41519: more than one stretch of a cut's walls between openings. Two circles of radius 6 on the
/// trim's edge leave a stretch between them on the web alone; a slot 10 wide over the middle of an
/// opening of radius 14 has four stretches and leaves the channel in two, each with a cap 5 mm off
/// the middle; a slot from y = 20 to 45 over the lower half of the opening has one side clear of it.
/// An opening from x = 20 across a bend and 10 mm down the leg, y 30 to 60, keeps the 15 mm past the
/// trim: 32.5 - 20 mm of the web, the bend and 10 - 3.5 mm of the leg.
#[test]
fn a_cut_across_a_channel_goes_through_several_openings_or_one_across_a_bend() {
    let mut s = channel();
    for (name, x) in [("Left", -15), ("Right", 15)] {
        cut_through(&mut s, name, "sketch.circle.center", &json!({"center": [x, 45], "radius": 6}));
    }
    trim(&mut s, -5.0, 45.0);
    is_channel(&mut s, 45.0, 36.0 * PI, 0, "two openings");

    for (y0, y1, open) in [(40.0, 50.0, 2.0 * cap(14.0, 5.0)), (20.0, 45.0, 98.0 * PI)] {
        let mut s = channel();
        cut_through(&mut s, "Opening", "sketch.circle.center", &json!({"center": [0, 45], "radius": 14}));
        trim(&mut s, y0, y1);
        is_channel(&mut s, 90.0 - (y1 - y0), open, 0, &format!("a slot from {y0} to {y1}"));
    }

    let mut s = channel();
    run(&mut s, "solid.box", json!({"corner": [20, 30, -10], "length": 20, "width": 30, "height": 12, "operation": "cut"}));
    trim(&mut s, -5.0, 45.0);
    let bend = PI / 4.0 * (3.5 * 3.5 - 2.0 * 2.0);
    let want = CHANNEL * 45.0 - 15.0 * (1.5 * (12.5 + 6.5) + bend);
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "across a bend: {} vs {want}", exact_volume(&s));
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "across a bend, folded again: {} vs {want}", exact_volume(&s));
}

/// #41519: the far half of an opening a trim runs across is a notch whose edges keep their names: a
/// later sketch dimensioned from the notch's end at y = 50 holds it as the trim moves from 45 to 40
/// and back, the notch 24 wide and 5, 10 and 5 deep.
#[test]
fn the_notch_a_trim_leaves_of_an_opening_keeps_its_edges_names() {
    let mut s = channel();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "45 mm"}));
    cut_through(&mut s, "Opening", "sketch.rectangle.two_point", &json!({"p0": [-12, 26], "p1": [12, 50]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Trim"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -5], "p1": [50, 45]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "L + 5 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "vertical", "value": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Trim", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 80, 0]}, "name": "Later"}));
    let point = run(&mut s, "sketch.point", json!({"point": [0, 20]}))["point"].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [point, {"edge": [0, 50, 0]}], "value": 20}));
    run(&mut s, "sketch.finish", json!({}));
    for (step, long) in [45.0, 40.0, 45.0].into_iter().enumerate() {
        if step > 0 {
            run(&mut s, "parameters.change", json!({"changes": {"L": format!("{long} mm")}}));
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{long}: {:?}", s.model.results);
        assert!(!format!("{:?}", s.model.results).contains("is lost"), "{long}: {:?}", s.model.results);
        let want = CHANNEL * (90.0 - long) - 1.5 * 24.0 * (50.0 - long);
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{long}: {} vs {want}", exact_volume(&s));
    }
}

/// A window through a wall below its top, from x 70 to the next wall's inside face, past the
/// wall's end where one flange feature closed their corner with the rule's gap: a notch open at
/// the wall's end, not a hole. It failed at every gap ("a cut-out of the flat lost its piece").
/// By hand (see `corner_volume`), z 12..25: at g 0.25, 16188.1469 less 48.8232233 x 13 =
/// 634.7019, 15553.4450 mm³; at g 0.8, c = 1.5656854, 9204 + 33 · 196.8686292 + 147π =
/// 16162.4789 less 48.4343146 x 13 = 629.6461, 15532.8328 mm³.
#[test]
fn a_window_past_a_walls_end_at_a_closed_corner_is_a_notch_open_at_the_end() {
    for gap in [0.25, 0.8] {
        cut_past_a_walls_end(gap, 12.0, 25.0);
    }
}

/// The sheet's flat as the sheet keeps it, exactly (its curves, not points along them): its
/// material's area, its outlines' area and how many cut-outs it has; and how many cuts of its own
/// the sheet keeps, and how many holes its panels' outlines have.
fn flat_exact(s: &Session) -> (f64, f64, usize, usize, usize) {
    let Some(sk) = s.model.state().surface_sheets.first().cloned() else { panic!("the plate is a sheet") };
    let material: f64 = sk.regions.iter().map(|r| r.area()).sum();
    let outlines: f64 = sk.regions.iter().map(|r| r.outer.signed_area().abs()).sum();
    let cutouts: usize = sk.regions.iter().map(|r| r.holes.len()).sum();
    (material, outlines, cutouts, sk.sheet.cuts.len(), sk.sheet.panels.iter().map(|p| p.region.holes.len()).sum())
}

/// The corner sheet at the rule's gap 0.25 (see `corner_sheet`) with a round hole of radius 4
/// drilled square through its front wall (y −3..3), its center 20 up and `inset` in from the
/// wall's end at x = 119 − g/√2: the sheet's volume after it, and its flat before and after it
/// (see `flat_exact`). By hand, either way: the hole lies all in the wall's flat part (x within
/// 4 + `inset` of its end, z 16..24), so the sheet loses the disc, 16π = 50.2655 mm² through T 1,
/// and holds 16188.1469 − 50.2655 = 16137.8813 mm³ (see `corner_volume`), and the flat's material
/// loses 16π.
fn round_hole_by_a_walls_end(inset: f64) -> (f64, (f64, f64, usize, usize, usize), (f64, f64, usize, usize, usize)) {
    let gap = 0.25;
    let mut s = corner_sheet(gap);
    let before = flat_exact(&s);
    let x = 119.0 - gap / SQRT_2 - inset;
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 6, "base": [x, -3, 20], "axis": "Y", "operation": "cut"}));
    let (whole, _) = corner_volume(gap);
    let (v, want) = (exact_volume(&s), whole - 16.0 * PI);
    assert!((v - want).abs() < 1e-6 * want, "inset {inset}: {v} vs {want}");
    let after = flat_exact(&s);
    let lost = before.0 - after.0;
    assert!((lost - 16.0 * PI).abs() < 1e-6 * before.0, "inset {inset}: the flat's material lost {lost} of {}", 16.0 * PI);
    (v, before, after)
}

/// A round hole of radius 4 through a wall, its center 4 in from the wall's end where one flange
/// feature closed the corner with the rule's gap 0.25: it touches the end, the edge the rip left,
/// at one point only, so nothing of it runs on across the rip's lap, and it is a hole of the
/// wall's own outline (by hand, see `round_hole_by_a_walls_end`). Once the rip cuts the wall
/// back, the flat's outline takes it in at that point, or keeps it as a cut-out touching it
/// there: either way the material loses 16π.
#[test]
fn a_round_hole_touching_a_walls_end_at_a_closed_corner_stays_a_hole_of_the_wall() {
    let (_, before, after) = round_hole_by_a_walls_end(4.0);
    assert_eq!((after.3, after.4), (before.3, before.4 + 1), "a hole of the wall, not a cut of the sheet's");
    let into_outline = (before.1 - after.1 - 16.0 * PI).abs() < 1e-6 * before.1 && after.2 == before.2;
    let cut_out = (before.1 - after.1).abs() < 1e-6 * before.1 && after.2 == before.2 + 1;
    assert!(into_outline || cut_out, "the outline lost {} of {}, with {} cut-outs from {}", before.1 - after.1, 16.0 * PI, after.2, before.2);
}

/// The same hole 0.01 farther in, its center 4.01 from the wall's end: clear of it by 0.01, real
/// metal, it is a hole of the wall's own outline, as any hole clear inside a panel (by hand, see
/// `round_hole_by_a_walls_end`). The flat keeps its outline and has one more cut-out.
#[test]
fn a_round_hole_just_short_of_a_walls_end_at_a_closed_corner_is_a_hole_of_the_wall() {
    let (_, before, after) = round_hole_by_a_walls_end(4.01);
    assert_eq!((after.3, after.4), (before.3, before.4 + 1), "a hole of the wall, not a cut of the sheet's");
    assert!((before.1 - after.1).abs() < 1e-9 * before.1, "the outline changed by {}", before.1 - after.1);
    assert_eq!(after.2, before.2 + 1, "one more cut-out");
}

/// The tray of #36786: a 100 x 80 base on XY (T 2.5) with a wall 40 high outside each edge, where
/// Corner Join runs the walls along x = 100 and x = 0 on over the ends of the other two, whole
/// (`full_overlap`). Those walls were made as long as their edges, y 0..80, and the walls they
/// cover stand one bend outside the base, so each runs on past its own outline.
fn overlapping_tray() -> Session {
    let mut s = session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 80]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Sketch1", "body_name": "Plate"}));
    let edges = json!([[50, 0, 2.5], [100, 40, 2.5], [50, 80, 2.5], [0, 40, 2.5]]);
    run(&mut s, "sheet.flange", json!({"edges": edges, "height": 40, "position": "outside"}));
    let edge = |side: &str| format!("F3:bend.inner:F2:side:{side}|F3:top:F2:side:{side}");
    for covering in ["l2", "l4"] {
        for covered in ["l1", "l3"] {
            run(&mut s, "sheet.corner_join", json!({"covering": edge(covering), "covered": edge(covered), "kind": "full_overlap"}));
        }
    }
    s
}

/// #36786: a cut in the metal an overlap runs on past a wall's own outline takes what it covers.
/// The wall along x = 100 (see `overlapping_tray`) lies at x 102.5..105 and the two it covers end
/// at its inside face, so its ends run on by the sheet's thickness, 2.5, from the outline's ends at
/// y = 82.5 and −2.5 to y = 85 and −5. Each cut goes square through the wall, so the sheet loses
/// T = 2.5 times what the cut covers of it, folded, and the flat's material loses that area. By
/// hand, z 20..30 unless given: across the whole overlap from inside the outline, y 82..85, 30 mm²;
/// in the overlap alone, up to its end (y 83..85) or drawn past it (y 83..90), 20 mm²; short of its
/// end, y 82..84 and from inside the outline to y 83, 20 and 30 mm²; up to the outline's end,
/// y 80..82.5, 25 mm²; a round hole of radius 0.8 in the overlap, 0.64π, and one of radius 1 on
/// the outline's end, π. The other end is the same turned round: y −5..−3, 20 mm².
#[test]
fn a_cut_in_the_metal_an_overlap_runs_past_a_walls_outline_takes_what_it_covers() {
    let whole = overlapping_tray();
    let (v0, flat0) = (exact_volume(&whole), flat_exact(&whole));
    let rect = |a: f64, b: f64| ("sketch.rectangle.two_point", json!({"p0": [a, 20], "p1": [b, 30]}));
    let round = |y: f64, r: f64| ("sketch.circle.center", json!({"center": [y, 25], "radius": r}));
    // Whether the wall's outline can hold the cut, so that the sheet keeps none of its own.
    let cases = [
        ("across the overlap", rect(82.0, 85.0), 30.0, true),
        ("in the overlap", rect(83.0, 85.0), 20.0, false),
        ("in the overlap and past it", rect(83.0, 90.0), 20.0, false),
        ("short of the overlap's end", rect(82.0, 84.0), 20.0, false),
        ("from inside the outline", rect(80.0, 83.0), 30.0, false),
        ("up to the outline's end", rect(80.0, 82.5), 25.0, false),
        ("clear inside the outline", rect(70.0, 80.0), 100.0, true),
        ("a hole in the overlap", round(83.7, 0.8), 0.64 * PI, false),
        ("a hole on the outline's end", round(82.5, 1.0), PI, false),
        ("in the overlap at the other end", rect(-5.0, -3.0), 20.0, false),
    ];
    for (what, (command, params), area, in_outline) in cases {
        let mut s = overlapping_tray();
        run(&mut s, "sketch.create", json!({"name": "Cut", "plane": {"origin": [105, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, command, params);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 2.5, "direction": "negative", "operation": "cut"}));
        let (lost, want) = (v0 - exact_volume(&s), 2.5 * area);
        assert!((lost - want).abs() < 1e-6 * v0, "{what}: the sheet lost {lost} of {want}");
        let flat = flat_exact(&s);
        assert!((flat0.0 - flat.0 - area).abs() < 1e-6 * flat0.0, "{what}: the flat lost {} of {area}", flat0.0 - flat.0);
        assert_eq!(flat.3 == flat0.3, in_outline, "{what}: {} cuts of the sheet's", flat.3);
    }
}

/// Two cuts in one overlap (see the test above), one after the other, each take what they cover:
/// y 83..85 by z 20..30 and by z 32..36, 20 and 8 mm². Unfolded and folded again, the sheet weighs
/// the same.
#[test]
fn two_cuts_in_one_overlap_each_take_what_they_cover() {
    let mut s = overlapping_tray();
    let v0 = exact_volume(&s);
    let mut want = v0;
    for (name, lo, hi) in [("Low", 20.0, 30.0), ("High", 32.0, 36.0)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [105, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [83, lo], "p1": [85, hi]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "distance": 2.5, "direction": "negative", "operation": "cut"}));
        want -= 2.5 * 2.0 * (hi - lo);
        assert!((exact_volume(&s) - want).abs() < 1e-6 * v0, "{name}: {} vs {want}", exact_volume(&s));
    }
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * v0, "folded again: {} vs {want}", exact_volume(&s));
}

/// Two countersinks from either side of the wall that meet in the same overlap, or across the end of
/// the wall's outline, leave metal between them that neither face shows. A cut 2 mm by 10 mm over
/// both takes it too: all it takes is the holes' and 2 · 10 · 2.5 = 50 mm³ of the sheet as it was.
#[test]
fn a_cut_over_opposing_countersinks_in_an_overlap_takes_the_metal_between_them() {
    let v0 = exact_volume(&overlapping_tray());
    for (y, cs) in [(83.9, 1.2), (82.4, 1.6)] {
        let mut s = overlapping_tray();
        for (x, way, z) in [(105.0, -1.0, 24.6), (102.5, 1.0, 25.4)] {
            let hole = json!({"position": [x, y, z], "direction": [way, 0, 0], "type": "countersink", "diameter": 0.4,
                "cs_diameter": cs, "cs_angle": "90 deg", "depth": 2.5});
            run(&mut s, "solid.hole", hole);
        }
        run(&mut s, "sketch.create", json!({"name": "Cut", "plane": {"origin": [105, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [y - 1.0, 20], "p1": [y + 1.0, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 2.5, "direction": "negative", "operation": "cut"}));
        let lost = v0 - exact_volume(&s);
        assert!((lost - 50.0).abs() < 1e-6 * v0, "countersinks at y {y}: the sheet lost {lost} of 50");
    }
}

/// A cut in the same overlap drawn on the unfolded sheet, x 120..130 by y 83..85, square through
/// T = 2.5: flat, the sheet loses 2.5 · 20 = 50 mm³, and the wall's flat part keeps its thickness,
/// so folded again it has lost the same.
#[test]
fn a_cut_in_an_overlap_drawn_on_the_flat_takes_what_it_covers() {
    let mut s = overlapping_tray();
    let folded = exact_volume(&s);
    run(&mut s, "sheet.unfold", json!({}));
    let flat = exact_volume(&s);
    run(&mut s, "sketch.create", json!({"name": "Cut", "plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [120, 83], "p1": [130, 85]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 2.5, "operation": "cut"}));
    assert!((flat - exact_volume(&s) - 50.0).abs() < 1e-6 * flat, "flat, it lost {}", flat - exact_volume(&s));
    run(&mut s, "sheet.refold", json!({}));
    assert!((folded - exact_volume(&s) - 50.0).abs() < 1e-6 * folded, "folded again, it lost {}", folded - exact_volume(&s));
}

/// #36785: a notch in the end of a wall that overlaps its neighbour (see `overlapping_tray`) is
/// mirrored to the wall's other end, and with it to the wall across the tray, where the same notch
/// drawn builds. The notch, y 82..85 by z 20..30, goes square through T = 2.5 and takes the whole
/// overlap from inside the wall's outline: 75 mm³, and as much each time it is mirrored, 300 in all.
/// The flat's material loses 30 mm² for each. Unfolded and folded again, the sheet weighs the same.
#[test]
fn a_notch_in_an_overlap_mirrors_to_the_walls_other_end() {
    let mut s = overlapping_tray();
    let (v0, flat0) = (exact_volume(&s), flat_exact(&s));
    let lost = |s: &Session, notches: f64| {
        let (got, want) = (v0 - exact_volume(s), 75.0 * notches);
        assert!((got - want).abs() < 1e-6 * v0, "{notches} notches: the sheet lost {got} of {want}");
        let (got, want) = (flat0.0 - flat_exact(s).0, 30.0 * notches);
        assert!((got - want).abs() < 1e-6 * flat0.0, "{notches} notches: the flat lost {got} of {want}");
    };
    run(&mut s, "sketch.create", json!({"name": "Notch", "plane": {"origin": [105, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [82, 20], "p1": [85, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Notch", "distance": 2.5, "direction": "negative", "operation": "cut"}));
    lost(&s, 1.0);
    run(&mut s, "solid.mirror", json!({"features": ["Extrude1"], "plane": {"origin": [0, 40, 0], "normal": [0, 1, 0]}}));
    lost(&s, 2.0);
    run(&mut s, "solid.mirror", json!({"features": ["Extrude1", "Mirror1"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}));
    lost(&s, 4.0);
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    lost(&s, 4.0);
}

/// A U channel of 3 mm steel bent R5.25 from a contour run 440 along z, with four
/// blade holes D4.5 drilled through its top web where the web runs into its bend: each hole
/// crosses the line where the flat web turns tangent into the round. The crossing points sit on
/// two faces that touch along that line, and moving them to the three faces' common point
/// slid them 3e-6 along it, so the holes' rims no longer met and the cut was refused ("a loop
/// not closed"). Through the flat web a hole takes π r² T; where it reaches over the bend its
/// path from the outer round to the inner one is longer than T, never longer than the 5 mm
/// drill: in all, more than 4 π r² · 3 and less than 4 π r² · 5.
#[test]
fn blade_holes_across_a_webs_tangent_line_into_its_bend_go_through() {
    let mut s = session();
    rule(&mut s, "SM", 3.0, 0.4, 5.25, 3.0);
    let section = json!({"origin": [0, 0, 220], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    run(&mut s, "sketch.create", json!({"plane": section, "name": "Section"}));
    let u = [[3660.0, 1180.0], [3660.0, 1230.25], [3690.0, 1230.25], [3690.0, 1200.0]];
    run(&mut s, "sketch.line", json!({"points": u, "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.finish", json!({}));
    let contour = json!({"type": "contour", "sketch": "Section", "curves": ["l1", "l2", "l3"], "distance": 440, "reverse": true, "body_name": "SM1"});
    run(&mut s, "sheet.flange", contour);
    let volume =
        |s: &Session| s.model.state().bodies.first().map_or(f64::NAN, |b| solidcraft_kernel::measure_mass(&b.body).map_or(f64::NAN, |m| m.volume));
    let v0 = volume(&s);
    let across = json!({"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]});
    run(&mut s, "sketch.create", json!({"plane": across, "name": "Blades"}));
    for z in [-200.0, -100.0, 100.0, 200.0] {
        run(&mut s, "sketch.circle.center", json!({"center": [z, 3682.0], "radius": 2.25}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Blades", "start_offset": 1226.25, "distance": 5, "direction": "positive", "operation": "cut"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    let (taken, disc) = (v0 - volume(&s), PI * 2.25 * 2.25);
    assert!(taken > 4.0 * disc * 3.0 && taken < 4.0 * disc * 5.0, "{v0} took {taken}");
}

/// #1095: a 100 x 60 base flange on XY (T 2, R 2, K 0.5) with a 20 high flange on its edge
/// y = 60, unfolded, and a triangle cut through the flat whose corner lies on the flat's edge
/// x = 0 at the middle of the bend's zone: it touches the sheet's outline at that point only, so
/// it bounds the material with the outline there, never a hole clear inside it. It failed at the
/// cut ("a cut-out of the flat lost its piece"). By hand: the bend's setback is R + T = 4, so the
/// base keeps x 0..100, y 0..56 and the flange its 20 less 4, 16; the zone is the allowance
/// (π/2)(R + K T) = 3π/2 = 4.7123890 wide, y 56..60.7123890, its middle at y = 56 + 3π/4 =
/// 58.3561945. The flat holds 100 · (56 + 3π/2 + 16) = 7200 + 150π = 7671.2389 mm². The triangle
/// (0, yc), (3, yc − 1), (3, yc + 1) is 2 across and 3 deep, 3 mm², all in the zone (x 0..3,
/// y yc ± 1); the flat keeps 7668.2389 mm². At K 0.5 a bend keeps what its zone does flat: across
/// it, (π/4)((R + T)² − R²) = 3π = T · 3π/2 mm², and so does what is cut from it. Flat or folded,
/// the sheet holds T times its flat, 2 · 7668.2389 = 15336.4778 mm³.
#[test]
fn a_cut_out_with_a_corner_on_the_sheets_edge_at_a_bend_folds_with_the_sheet() {
    let mut s = session();
    rule(&mut s, "Rule", T, 0.5, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 60, T]], "height": 20, "angle": 90}));
    run(&mut s, "sheet.unfold", json!({}));
    let whole = 7200.0 + 150.0 * PI;
    let check = |s: &Session, want: f64, what: &str| {
        let (v, area) = (exact_volume(s), flat_exact(s).0);
        assert!((area - want).abs() < 1e-6 * want, "{what}: the flat holds {area} of {want}");
        assert!((v - T * want).abs() < 1e-6 * T * want, "{what}: {v} vs {}", T * want);
    };
    check(&s, whole, "unfolded");
    let yc = 56.0 + 0.75 * PI;
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cutout"}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, yc], [3.0, yc - 1.0], [3.0, yc + 1.0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cutout", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    check(&s, whole - 3.0, "cut on the flat");
    run(&mut s, "sheet.refold", json!({}));
    check(&s, whole - 3.0, "folded again");
}

/// What `sheet.hardware` refused with, and that it left the design as it was.
fn hardware_refused(s: &mut Session, p: Value) -> String {
    let before = s.doc.to_json();
    let e = s.execute("sheet.hardware", &p).expect_err(&format!("{p} should be refused")).to_string();
    assert_eq!(s.doc.to_json(), before, "{p}: refused, the design stays as it was");
    e
}

/// #17752: a nut's mounting hole is a plain through hole of the table's size (M3: 4.25), a cut-out
/// of the flat that the folded part, the flat pattern and the DXF all carry; the hole records the
/// hardware (kind, thread, part), and is no tapped hole.
#[test]
fn press_in_hardware_cuts_its_mounting_hole_and_records_the_hardware() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v0 = exact_volume(&s);
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 30, T], "name": "Nut"}));
    assert_eq!(reply["hardware"]["part"], "nut.m3");
    assert_eq!(reply["hardware"]["kind"], "nut");
    assert_eq!(reply["hardware"]["hole_diameter"].as_f64(), Some(4.25));
    assert_eq!(reply["hardware"]["min_edge_distance"].as_f64(), Some(4.8));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 2.125).abs() < 1e-9, "{circles:?}");
    let want = v0 - PI * 2.125 * 2.125 * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or("").to_string();
    assert!(dxf.contains("CIRCLE") || dxf.contains("ARC"), "the hole is in the DXF");
    // The record: the hole has no thread of its own.
    let id = reply["feature"].as_u64().unwrap();
    let Some(solidcraft_doc::FeatureKind::Hole { hardware: Some(h), thread, diameter, .. }) = s.doc.feature(id).map(|f| f.kind.clone()) else {
        panic!("not a hardware hole");
    };
    assert_eq!((h.thread.as_str(), h.part.as_str(), h.length.is_none()), ("M3", "nut.m3", true));
    assert!(thread.is_none() && diameter.as_str().starts_with("4.25"), "{thread:?} {diameter:?}");
    // Unfolded and folded again, the hole stays.
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want);
    assert_eq!(flat_circles(&mut s).len(), 1);
}

/// #41109: an M2 nut takes the hole two makers print for it, 4.25 mm.
#[test]
fn an_m2_nut_cuts_its_mounting_hole() {
    let mut s = plate();
    let v0 = exact_volume(&s);
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M2", "position": [50, 30, T]}));
    assert_eq!(reply["hardware"]["part"], "nut.m2");
    assert_eq!(warning(&reply), "", "a centre 30 mm from every edge");
    let want = v0 - PI * 2.125 * 2.125 * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// #9015: in an inch design, a stud's length `1 - w` (`w` 0.2 in) is saved as 0.8 in (20.32 mm),
/// what the command answered, and not as 1 mm less 5.08 mm.
#[test]
fn a_stud_length_beside_a_parameter_is_saved_as_the_command_read_it() {
    let mut s = plate();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "1 - w", "position": [30, 30, T]}));
    let answered = reply["hardware"]["length"].as_f64().unwrap();
    assert!((answered - 20.32).abs() < 1e-9, "{answered}");
    let Some(sk) = s.model.state().surface_sheets.first().cloned() else { panic!("the plate is a sheet") };
    let saved: Vec<Option<f64>> = sk.hardware.iter().map(|h| h.length).collect();
    assert!(matches!(saved.as_slice(), [Some(l)] if (l - 20.32).abs() < 1e-9), "{saved:?}");
}

/// #30852: `stud-length-beside-parameter-0.62.0.sc`, saved by 0.62.0: a 100 x 60 x 2 plate made a
/// sheet, then an inch design with `w` at 0.02 in and an M4 stud of length `1 - w` at (30, 30).
/// 0.62.0 read the bare 1 in millimetres and kept the stud 0.492 mm long. A window shows that at
/// once; the rebuild reads 0.98 in (24.892 mm) and says the hardware came out differently. The
/// plate is the same shape, so it is shown as rebuilt. The same file with its results numbered
/// as this build numbers them (a build after 0.62.0 and before this reading) is rebuilt too.
#[test]
fn a_stud_saved_by_0_62_with_a_length_beside_a_parameter_says_it_came_out_differently() {
    use std::io::{Read as _, Write as _};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stud-length-beside-parameter-0.62.0.sc");
    let lengths =
        |s: &Session| -> Vec<Option<f64>> { s.model.state().surface_sheets.iter().flat_map(|sk| sk.hardware.iter().map(|h| h.length)).collect() };
    // The same file with each feature's result tag at this build's numbers.
    let dir = tempfile::tempdir().unwrap();
    let retagged = dir.path().join("retagged.sc");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(&retagged).unwrap());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut cache: Value = serde_json::from_slice(&data).unwrap();
            for feature in cache["model"]["features"].as_array_mut().unwrap() {
                for (family, number) in feature["results"].as_object_mut().unwrap() {
                    let family = solidcraft_kernel::result_versions::Family::named(family).unwrap();
                    *number = json!(solidcraft_kernel::result_versions::version(family));
                }
            }
            data = serde_json::to_vec(&cache).unwrap();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap();
    for file in [path, retagged] {
        // Checked as 0.62.0's run checked it (each feature), so its model is taken at once.
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
        assert!(matches!(lengths(&s).as_slice(), [Some(l)] if (l - 0.492).abs() < 1e-9), "{file:?} shown as saved: {:?}", lengths(&s));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("press-in hardware (Hole1) came out differently"), "{file:?}: {said}");
        assert!(said.contains("length 0.492 mm saved, 24.892 mm rebuilt"), "{file:?}: {said}");
        assert!(matches!(lengths(&s).as_slice(), [Some(l)] if (l - 24.892).abs() < 1e-9), "{file:?} rebuilt: {:?}", lengths(&s));
        assert_eq!(s.doc.features.len(), 3, "{file:?}: the plate is the same shape, nothing is kept as saved");
    }
}

/// A stud's or standoff's length is saved with it and does not change the hole; a nut has none.
#[test]
fn a_stud_takes_its_length_and_a_nut_takes_none() {
    let mut s = plate();
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [30, 30, T]}));
    assert_eq!(reply["hardware"]["length"].as_f64(), Some(10.0));
    assert_eq!(reply["hardware"]["part"], "stud.m4");
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 2.0).abs() < 1e-9, "{circles:?}");
    let at = json!({"position": [70, 30, T]});
    let mut p = |extra: Value| {
        let mut q = at.clone();
        q.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        hardware_refused(&mut s, q)
    };
    assert!(p(json!({"kind": "stud", "thread": "M4"})).contains("needs its `length`"));
    assert!(p(json!({"kind": "nut", "thread": "M4", "length": "5 mm"})).contains("has no `length`"));
    assert!(p(json!({"kind": "stud", "thread": "M4", "length": "0 mm"})).contains("`length` must be more than 0"));
    assert!(p(json!({"kind": "stud", "thread": "M4", "length": "1e9 mm"})).contains("`length` must be more than 0"));
}

/// A size the table lacks, a hole outside the makers' tolerance, a point off the sheet's face and
/// a part that is no sheet are refused, and a refusal leaves the design as it was.
#[test]
fn press_in_hardware_refuses_what_the_table_or_the_sheet_cannot_hold() {
    let mut s = plate();
    let on = json!({"position": [50, 30, T]});
    let mut p = |extra: Value| {
        let mut q = on.clone();
        q.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        hardware_refused(&mut s, q)
    };
    assert!(p(json!({"kind": "nut", "thread": "M7"})).contains("the table has no nut in `M7`"));
    assert!(p(json!({"kind": "standoff", "thread": "M6", "length": "8 mm"})).contains("its sizes are M3, M4, M5"));
    assert!(p(json!({"kind": "flush_nut", "thread": "M2"})).contains("its sizes are M2.5, M3, M4, M5, M6"));
    assert!(p(json!({"kind": "nut", "thread": "1/4-20 UNC"})).contains("the table has no nut"));
    assert!(p(json!({"kind": "nut", "thread": "M3", "diameter": "4.5 mm"})).contains("an M3 nut takes a hole of 4.25 to 4.33 mm"));
    assert!(
        p(json!({"kind": "stud", "thread": "M8", "length": "10 mm"}))
            .contains("Plate is 2 mm thick: an M8 stud is made for a sheet of at least 2.4 mm"),
        "a 2 mm sheet is thinner than an M8 stud's 2.4, said without markdown marks and with the article an M8 takes"
    );
    // Off the face of every body.
    assert!(p(json!({"kind": "nut", "thread": "M3", "position": [50, 30, 50]})).contains("not on a face"));
    // Not a sheet.
    let mut plain = session();
    run(&mut plain, "solid.box", json!({"length": 100, "width": 60, "height": T, "body_name": "Block"}));
    let e = hardware_refused(&mut plain, json!({"kind": "nut", "thread": "M3", "position": [50, 30, T]}));
    assert!(e.contains("not in a sheet metal part"), "{e}");
}

/// #17752: in an inch design a bare `length` or `diameter` means inches, as it does for every other
/// command: the table's 4.25 to 4.33 mm check and the length in the reply read it so. A bare
/// `diameter: 4.3` is 109 mm, refused, not 4.3 mm; a bare `length: 10` is 254 mm.
#[test]
fn press_in_hardware_in_an_inch_design_reads_bare_numbers_as_inches() {
    let mut s = plate();
    run(&mut s, "document.units", json!({"units": "in"}));
    let on = |extra: Value| {
        let mut q = json!({"position": [50, 30, T]});
        q.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        q
    };
    let e = hardware_refused(&mut s, on(json!({"kind": "nut", "thread": "M3", "diameter": "4.3"})));
    assert!(e.contains("takes a hole of 4.25 to 4.33 mm") && e.contains("109"), "{e}");
    let reply = run(&mut s, "sheet.hardware", on(json!({"kind": "stud", "thread": "M4", "length": "10"})));
    assert_eq!(reply["hardware"]["length"].as_f64(), Some(254.0), "{reply}");
    let id = reply["feature"].as_u64().unwrap();
    let Some(solidcraft_doc::FeatureKind::Hole { hardware: Some(h), .. }) = s.doc.feature(id).map(|f| f.kind.clone()) else {
        panic!("not a hardware hole");
    };
    assert_eq!(h.length.map(|e| e.to_string()), Some("10 in".to_string()), "stored in the design's unit, as the check read it");
    // A length too long to be real is refused in millimetres as the design's unit converts it.
    let longest = hardware_refused(&mut s, on(json!({"kind": "stud", "thread": "M4", "length": "100"})));
    assert!(longest.contains("`length` must be more than 0 and at most 1000 mm, not 2540"), "{longest}");
}

/// Press-in hardware is a plain through hole: the keys that shape any other hole (a depth, a
/// counterbore, a thread, a clearance fit, ...) are refused, not passed on to a hole that then
/// records hardware it is not the mounting hole of.
#[test]
fn press_in_hardware_takes_no_key_that_shapes_the_hole() {
    let mut s = plate();
    for (key, value) in [("depth", json!("1 mm")), ("type", json!("counterbore")), ("tip_angle", json!("118 deg")), ("to", json!([50, 30, 0]))] {
        let mut p = json!({"kind": "nut", "thread": "M3", "position": [50, 30, T]});
        p[key] = value;
        let e = hardware_refused(&mut s, p);
        assert!(e.contains("plain through hole") && e.contains(&format!("`{key}`")), "{key}: {e}");
    }
}

/// The hole must lie in sheet metal and nowhere else: a solid block the hole also passes through
/// (named in `targets`) is refused, as a call aimed at the block alone is.
#[test]
fn press_in_hardware_refuses_a_hole_that_also_cuts_a_solid_block() {
    let mut s = plate();
    run(&mut s, "solid.box", json!({"corner": [40, 20, -20], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    let e = hardware_refused(&mut s, json!({"kind": "nut", "thread": "M3", "position": [50, 30, T], "targets": ["Plate", "Block"]}));
    assert!(e.contains("cuts only sheet metal bodies"), "{e}");
}

/// Redefining a hardware hole goes through `sheet.hardware`, which keeps (or changes) the record;
/// `solid.hole` would drop it, so it is refused.
#[test]
fn a_hardware_hole_is_redefined_by_sheet_hardware() {
    let mut s = plate();
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M4", "position": [50, 30, T]}));
    let id = reply["feature"].as_u64().unwrap();
    let e = s
        .execute("timeline.redefine", &json!({"feature": id, "command": "solid.hole", "params": {"position": [50, 30, T], "diameter": 5}}))
        .expect_err("a plain redefine would drop the hardware")
        .to_string();
    assert!(e.contains("the mounting hole of an M4 flush nut: redefine it with `sheet.hardware`"), "{e}");
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "sheet.hardware", "params": {"kind": "flush_nut", "thread": "M5", "position": [40, 30, T]}}),
    );
    let Some(solidcraft_doc::FeatureKind::Hole { hardware: Some(h), .. }) = s.doc.feature(id).map(|f| f.kind.clone()) else {
        panic!("the hardware is gone");
    };
    assert_eq!((h.thread.as_str(), h.part.as_str()), ("M5", "flush-nut.m5"));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 3.96).abs() < 1e-9, "{circles:?}");
}

fn warning(reply: &Value) -> String {
    reply["warning"].as_str().unwrap_or("").to_string()
}

/// A hole centre nearer a free edge than the hardware's minimum (M3 nut: 4.8 mm) is a warning, the
/// hole is cut all the same; one far enough has none.
#[test]
fn a_hardware_hole_near_an_edge_warns() {
    let mut s = plate();
    let far = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 30, T]}));
    assert_eq!(warning(&far), "", "a centre 30 mm from every edge");
    let near = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [3, 30, T]}));
    let w = warning(&near);
    assert!(w.starts_with("The hole at (3, 30) is 3 mm from the nearest edge, cut-out or other hole") && w.contains("an M3 nut needs 4.8 mm"), "{w}");
    assert!(!w.contains("from a bend"), "{w}");
    assert_eq!(flat_circles(&mut s).len(), 2, "the hole is cut");
    // Another hole's rim counts as an edge: 4.8 mm minimum from a cut-out too. The two holes are 6 mm
    // apart centre to centre, 6 - 2.125 = 3.875 mm from the first's rim to this centre, and clear of each other.
    let beside = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 36, T]}));
    assert!(warning(&beside).contains("3.88 mm from the nearest edge, cut-out or other hole"), "{}", warning(&beside));
}

/// A centre too near a bend is a warning measured to where the bend starts, the boundary of the
/// bend's zone (read here from the flat pattern's `bend_zones`); the same hole far from the bend has
/// none. The hole is clear of the zone, so the sheet cuts it, but its centre is nearer than 4.8 mm.
#[test]
fn a_hardware_hole_near_a_bend_warns() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let near = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 8, T]}));
    let w = warning(&near);
    assert!(w.contains("mm from a bend (to where the bend starts)") && w.contains("an M3 nut needs 4.8 mm"), "{w}");
    assert!(!w.contains("nearest edge"), "{w}");
    // The distance is the centre's from the nearest side of the bend's zone in the flat.
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let at = flat["cutout_shapes"][0]["circle"]["center"][1].as_f64().unwrap_or(f64::NAN);
    let zone = &flat["bend_zones"][0];
    let side = |i: usize| (at - zone[i].as_f64().unwrap_or(f64::NAN)).abs();
    let shown: f64 = w.split(" mm from a bend").next().and_then(|t| t.rsplit(' ').next()).and_then(|n| n.parse().ok()).unwrap_or(f64::NAN);
    assert!((shown - side(2).min(side(3))).abs() < 0.006, "{shown} vs the zone {zone} and the centre at {at}: {w}");
    let far = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 30, T]}));
    assert_eq!(warning(&far), "");
}

/// A pattern or mirror records hardware only when every hole it copies is the mounting hole of the
/// same hardware. Copying a hardware hole together with a plain hole records none of the copies, and
/// says so: the plain hole's copy is no nut, and the nut's copy is not guessed at.
#[test]
fn a_pattern_of_hardware_and_plain_holes_records_no_copy_and_says_so() {
    let mut s = plate();
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 15, T], "name": "Nut"}));
    run(&mut s, "solid.hole", json!({"position": [30, 45, T], "diameter": 3, "name": "Plain"}));
    let listed = |s: &mut Session| run(s, "sheet.flat_pattern", json!({}))["hardware"].as_array().cloned().unwrap_or_default();
    assert_eq!(listed(&mut s).len(), 1, "the nut");
    let reply = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Nut", "Plain"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    assert_eq!(flat_circles(&mut s).len(), 4, "every copy is cut");
    let w = warning(&reply);
    assert!(w.contains("different press-in hardware") && w.contains("not recorded"), "{w}");
    let now = listed(&mut s);
    assert_eq!(now.len(), 1, "no copy is recorded, least of all the plain hole's: {now:?}");
    assert!((now[0]["position"][0].as_f64().unwrap_or(f64::NAN) - 30.0).abs() < 1e-6, "{now:?}");
    // A pattern of one kind of hardware alone still records every copy.
    let mut s = plate();
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 15, T], "name": "Nut"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Nut"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    assert_eq!(listed(&mut s).len(), 2);
}

/// A centre inside a bend's zone is in the bend, however wide the zone is: a wide bend's middle is
/// farther than the minimum from both sides of its zone, and must warn all the same. Cut while the
/// sheet is unfolded (folded, the sheet refuses a hole through a bend).
#[test]
fn a_hardware_hole_inside_a_wide_bend_zone_warns() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20, "radius": "10 mm"}));
    run(&mut s, "sheet.unfold", json!({}));
    let zone = run(&mut s, "sheet.flat_pattern", json!({}))["bend_zones"][0].clone();
    let (y0, y1) = (zone[2].as_f64().unwrap_or(f64::NAN), zone[3].as_f64().unwrap_or(f64::NAN));
    let middle = (y0 + y1) / 2.0;
    assert!((y1 - y0) / 2.0 > 4.8 + 1.0, "the zone's middle is farther than the minimum from both sides: {zone}");
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, middle, T]}));
    let w = warning(&reply);
    assert!(w.contains("is in a bend") && w.contains("an M3 nut needs its centre 4.8 mm from where a bend starts"), "{w}");
    assert!(!w.contains("mm from a bend"), "{w}");
    // Clear of the zone by more than the minimum: none.
    let far = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, y1 + 12.0, T]}));
    assert_eq!(warning(&far), "");
}

/// A sheet that is rebuilt thinner than the hardware (the gauge changed) only warns: the timeline
/// still evaluates. (`sheet.hardware` run on a sheet that thin refuses.)
#[test]
fn a_sheet_made_thinner_than_its_hardware_warns_and_still_builds() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M3", "position": [50, 30, T]}));
    let id = reply["feature"].as_u64().unwrap();
    assert_eq!(warning(&reply), "");
    rule(&mut s, "Test", 1.0, 0.44, 1.0, 0.5);
    let result = s.model.result(id).cloned().expect("the hardware feature was evaluated");
    assert!(result.error.is_none(), "a thinner gauge must not break the timeline: {:?}", result.error);
    let w = result.warning.unwrap_or_default();
    assert!(w.contains("is 1 mm thick") && w.contains("an M3 flush nut is made for a sheet of at least 1.5 mm"), "{w}");
    assert!(w.starts_with("Body1 is 1 mm thick: ") && !w.contains('`'), "a message starts with a capital and has no markdown marks: {w}");
}

/// A mounting hole made from a parameter that is later changed out of the makers' tolerance (an M3
/// nut: 4.25 to 4.33 mm) warns on the rebuild and still builds; back in tolerance it has none.
#[test]
fn a_hardware_hole_changed_out_of_tolerance_warns_and_still_builds() {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "drill", "expression": "4.25 mm"}));
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 30, T], "diameter": "drill"}));
    let id = reply["feature"].as_u64().unwrap();
    assert_eq!(warning(&reply), "");
    run(&mut s, "parameters.change", json!({"name": "drill", "expression": "6 mm"}));
    let result = s.model.result(id).cloned().expect("the hardware feature was evaluated");
    assert!(result.error.is_none(), "{:?}", result.error);
    let w = result.warning.unwrap_or_default();
    assert!(w.starts_with("The hole at (50, 30) is 6 mm across") && w.contains("an M3 nut takes a hole of 4.25 to 4.33 mm"), "{w}");
    run(&mut s, "parameters.change", json!({"name": "drill", "expression": "4.3 mm"}));
    let result = s.model.result(id).cloned().expect("the hardware feature was evaluated");
    assert_eq!(result.warning.unwrap_or_default(), "");
}

/// A mirrored copy of a sheet is sheet metal with its flat pattern (`SurfaceSheet::copied`): the
/// hardware holes of the source are the copy's, at the mirror image of their centres, with the DXF
/// notes beside them.
#[test]
fn a_mirrored_sheet_copy_keeps_its_hardware() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [20, 30, T]}));
    run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [70, 40, T]}));
    let source = run(&mut s, "sheet.flat_pattern", json!({"body": "Plate"}));
    let listed = |f: &Value| f["hardware"].as_array().cloned().unwrap_or_default();
    assert_eq!(listed(&source).len(), 2, "{source}");
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ"}));
    let copy = s.model.state().bodies[1].name.clone();
    let mirrored = run(&mut s, "sheet.flat_pattern", json!({"body": copy}));
    let (was, now) = (listed(&source), listed(&mirrored));
    assert_eq!(now.len(), 2, "the copy keeps its hardware: {mirrored}");
    for (a, b) in was.iter().zip(&now) {
        assert_eq!((&a["part"], &a["thread"], &a["length"]), (&b["part"], &b["thread"], &b["length"]));
        let at = |v: &Value, i: usize| v["position"][i].as_f64().unwrap_or(f64::NAN);
        // The flat is turned over about its y axis: x becomes -x, y stays.
        assert!((at(a, 0) + at(b, 0)).abs() < 1e-9 && (at(a, 1) - at(b, 1)).abs() < 1e-9, "{a} against {b}");
    }
    let dxf = run(&mut s, "sheet.export_dxf", json!({"body": copy, "hardware_notes": true}))["dxf"].as_str().unwrap_or("").to_string();
    assert!(dxf.contains("M3 nut") && dxf.contains("M4 stud 10 mm"), "the copy's DXF names its hardware");
}

/// A sheet drawn at an angle has holes whose arcs went through float work (the sketch's rotation, the
/// panels' placement, an unfold and a fold, a mirror): they are still found, as the hardware they
/// are, with its DXF note and its edge warning, at every step. The whole-circle recognition the flat
/// is read by is exact, so this is where a rounding in a hole's arcs would drop it.
#[test]
fn hardware_in_a_sheet_drawn_at_an_angle_is_found_through_every_rebuild() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    let (sin, cos) = 33f64.to_radians().det_sin_cos();
    let turned = |x: f64, y: f64| json!([x * cos - y * sin, x * sin + y * cos]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Skew"}));
    run(&mut s, "sketch.line", json!({"points": [turned(0.0, 0.0), turned(100.0, 0.0), turned(100.0, 60.0), turned(0.0, 60.0)], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Skew"}));
    let place = |x: f64, y: f64| json!([x * cos - y * sin, x * sin + y * cos, T]);
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": place(50.0, 30.0)}));
    run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": place(75.0, 40.0)}));
    let near = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": place(3.0, 30.0)}));
    assert!(warning(&near).starts_with("The hole at"), "the edge warning in a turned frame: {}", warning(&near));
    let found = |s: &mut Session, body: &str| run(s, "sheet.flat_pattern", json!({"body": body}))["hardware"].as_array().map_or(0, Vec::len);
    let noted = |s: &mut Session, body: &str| {
        let dxf = run(s, "sheet.export_dxf", json!({"body": body, "hardware_notes": true}))["dxf"].as_str().unwrap_or("").to_string();
        ["M3 nut", "M4 stud 10 mm"].iter().all(|note| dxf.contains(note))
    };
    let body = s.model.state().surface_sheets[0].body.clone();
    assert_eq!(found(&mut s, &body), 3);
    assert!(noted(&mut s, &body));
    run(&mut s, "sheet.unfold", json!({}));
    assert_eq!(found(&mut s, &body), 3, "unfolded");
    run(&mut s, "sheet.refold", json!({}));
    assert_eq!(found(&mut s, &body), 3, "folded again");
    run(&mut s, "sheet.flange", json!({"edges": [place(50.0, 0.0)], "height": 15}));
    assert_eq!(found(&mut s, &body), 3, "after a flange on the edge");
    assert!(noted(&mut s, &body));
    run(&mut s, "solid.mirror", json!({"bodies": [body], "plane": "YZ"}));
    let copy = s.model.state().bodies[1].name.clone();
    assert_eq!(found(&mut s, &copy), 3, "the mirrored copy");
    assert!(noted(&mut s, &copy));
}

/// Hardware is kept by the sheet through what is done to it later: a flange on another edge, an
/// unfold and a refold, and a rule's gauge change. The list and the DXF notes are still there, the
/// holes where they were.
#[test]
fn hardware_survives_later_sheet_features_and_unfolding() {
    let mut s = plate();
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 30, T]}));
    let list = |s: &mut Session| run(s, "sheet.flat_pattern", json!({"body": "Plate"}))["hardware"].as_array().cloned().unwrap_or_default();
    let noted = |s: &mut Session| {
        run(s, "sheet.export_dxf", json!({"body": "Plate", "hardware_notes": true}))["dxf"].as_str().unwrap_or("").contains("M3 nut")
    };
    let first = list(&mut s);
    assert_eq!(first.len(), 1);
    assert!(noted(&mut s));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    assert_eq!(list(&mut s), first, "after a flange on another edge");
    assert!(noted(&mut s));
    run(&mut s, "sheet.unfold", json!({}));
    assert_eq!(list(&mut s), first, "unfolded");
    assert!(noted(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert_eq!(list(&mut s), first, "folded again");
    assert!(noted(&mut s));
    run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "8 mm", "position": [70, 30, T]}));
    assert_eq!(list(&mut s).len(), 2, "a second piece of hardware after the flange and the fold");
}

/// #17752: the flat pattern lists each press-in hardware hole (kind, thread, a stud's length, the
/// part id, the hole's centre and diameter) at the place of its cut-out, and no plain hole; a
/// design with no hardware has no `hardware` key; a pattern of a hardware hole lists every copy;
/// a hole a later cut takes away is not listed.
#[test]
fn the_flat_pattern_lists_each_hardware_hole() {
    let mut s = plate();
    assert!(flat(&mut s).get("hardware").is_none(), "no hardware, no key");
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 30, T], "name": "Nut"}));
    run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [70, 30, T]}));
    run(&mut s, "solid.hole", json!({"position": [50, 10, T], "diameter": 3}));
    let f = flat(&mut s);
    let listed = f["hardware"].as_array().cloned().unwrap_or_default();
    assert_eq!(listed.len(), 2, "{f}");
    let circles = flat_circles(&mut s);
    assert_eq!(circles.len(), 3, "the plain hole is a cut-out too");
    let at = |h: &Value| [h["position"][0].as_f64().unwrap_or(f64::NAN), h["position"][1].as_f64().unwrap_or(f64::NAN)];
    for h in &listed {
        let d = h["hole_diameter"].as_f64().unwrap_or(f64::NAN);
        assert!(
            circles.iter().any(|(r, c)| (r * 2.0 - d).abs() < 1e-9 && (c[0] - at(h)[0]).abs() < 1e-9 && (c[1] - at(h)[1]).abs() < 1e-9),
            "{h} is no cut-out of the flat"
        );
    }
    let (nut, stud) = (&listed[0], &listed[1]);
    assert_eq!((nut["kind"].as_str(), nut["thread"].as_str(), nut["part"].as_str()), (Some("nut"), Some("M3"), Some("nut.m3")));
    assert_eq!((nut["length"].is_null(), nut["hole_diameter"].as_f64()), (true, Some(4.25)));
    assert_eq!((stud["kind"].as_str(), stud["part"].as_str(), stud["length"].as_f64()), (Some("stud"), Some("stud.m4"), Some(10.0)));
    // The nut and the stud are 40 mm apart along x, as placed.
    assert!(((at(stud)[0] - at(nut)[0]).abs() - 40.0).abs() < 1e-9 && (at(stud)[1] - at(nut)[1]).abs() < 1e-9, "{listed:?}");
    // A pattern copies the hardware with the hole.
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Nut"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 12}));
    assert_eq!(flat(&mut s)["hardware"].as_array().map(Vec::len), Some(3), "the copy is listed too");
    // A cut that takes a hardware hole away takes it off the list.
    run(&mut s, "solid.box", json!({"corner": [60, 20, -5], "length": 20, "width": 20, "height": 20, "operation": "cut"}));
    assert_eq!(flat(&mut s)["hardware"].as_array().map(Vec::len), Some(2), "the stud's hole is gone");
}

/// Volume removed by a through countersunk hole of bore radius `r`, outer countersink radius `rc`,
/// included angle `angle_deg` through a flat panel `t` thick.
fn countersink_volume(r: f64, rc: f64, angle_deg: f64, t: f64) -> f64 {
    let tan_h = (angle_deg.to_radians() / 2.0).det_tan();
    let cs_depth = ((rc - r) / tan_h).min(t);
    let r_end = (rc - cs_depth * tan_h).max(r);
    let frustum = PI * cs_depth / 3.0 * (rc * rc + rc * r_end + r_end * r_end);
    let bore = PI * r * r * (t - cs_depth).max(0.0);
    frustum + bore
}

/// #22051: a countersunk hole on a bent 2 mm contour flange (created directly or edited from a
/// plain hole via `timeline.edit`) keeps its conical countersink in 3D, places its bore circle in
/// the flat pattern and DXF, survives Unfold / Refold, and lets later holes cut the same or other
/// panels cleanly.
#[test]
fn a_countersunk_hole_on_a_bent_sheet_and_timeline_edit_keep_its_cone_and_flat() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [60.0, 0.0], [60.0, 30.0]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "contour", "sketch": "Profile", "curves": ["l1", "l2"], "distance": 40, "body_name": "Plate"}));
    let v0 = exact_volume(&s);
    // Start with a plain hole on the first leg, then edit it to a 120 deg countersink.
    run(&mut s, "solid.hole", json!({"position": [20, 0, 20], "diameter": 4.1, "name": "RivetHoles"}));
    run(
        &mut s,
        "timeline.edit",
        json!({
            "feature": "RivetHoles",
            "set": {"diameter": "3.35", "hole": {"type": "countersink", "cs_diameter": "7.85", "cs_angle": "120 deg"}}
        }),
    );
    let (r, rc) = (3.35 / 2.0, 7.85 / 2.0);
    let want = v0 - countersink_volume(r, rc, 120.0, T);
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - r).abs() < 1e-6, "flat circles: {circles:?}");
    assert!(pockets(&mut s).is_empty(), "countersink is not a flat-bottomed pocket");
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert!(dxf.contains("CIRCLE"), "flat DXF carries the through-hole circle");
    // Unfold and refold preserve the 3D countersink.
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "after refold: {} vs {want}", exact_volume(&s));
    // A later plain hole on the same panel and another on the second leg keep the countersink.
    run(&mut s, "solid.hole", json!({"position": [40, 0, 20], "diameter": 4.0}));
    run(&mut s, "solid.hole", json!({"position": [60, 18, 20], "diameter": 5.0}));
    let want2 = want - PI * (2.0 * 2.0 + 2.5 * 2.5) * T;
    assert!((exact_volume(&s) - want2).abs() < 1e-6 * want2, "after later holes: {} vs {want2}", exact_volume(&s));
    let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert!(
        radii.len() == 3 && (radii[0] - r).abs() < 1e-6 && (radii[1] - 2.0).abs() < 1e-6 && (radii[2] - 2.5).abs() < 1e-6,
        "flat radii: {radii:?}"
    );
}

/// A full-thickness countersink (`cs_depth > T`, leaving a frustum from `rc` to `rc - T tan(half)`)
/// and a countersink drilled from the far face both keep their exact 3D cones and flat circles.
#[test]
fn a_countersunk_hole_deeper_than_the_sheet_and_from_the_far_face_stay_exact() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v0 = exact_volume(&s);
    // 90 deg countersink: cs_depth = (3.925 - 1.675) / tan(45 deg) = 2.25 > T = 2.0 -> exit radius 1.925.
    run(&mut s, "solid.hole", json!({"position": [30, 30, T], "type": "countersink", "diameter": 3.35, "cs_diameter": 7.85, "cs_angle": "90 deg"}));
    // Countersink from the far face (z = 0, drilling +Z): cs_depth = (3.5 - 2.0) / tan(45 deg) = 1.5 < T.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [70, 30, 0], "direction": [0, 0, 1], "type": "countersink", "diameter": 4, "cs_diameter": 7, "cs_angle": "90 deg"}),
    );
    let want = v0 - countersink_volume(1.675, 3.925, 90.0, T) - countersink_volume(2.0, 3.5, 90.0, T);
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 2 && (radii[0] - 1.925).abs() < 1e-6 && (radii[1] - 2.0).abs() < 1e-6, "flat radii: {radii:?}");
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "after refold: {} vs {want}", exact_volume(&s));
    // Verify the far-face countersink at (70, 30) opens on the far face (z = 0) and stays solid
    // near the near face (z = T) at radius 3 mm (between bore radius 2 mm and outer radius 3.5 mm).
    let st = s.model.state();
    let body = &st.bodies.iter().find(|b| b.name == "Plate").expect("Plate").body;
    assert_eq!(body.classify_point(Vec3::new(73.0, 30.0, 0.25)).expect("classify far"), solidcraft_kernel::PointClass::Outside);
    assert_eq!(body.classify_point(Vec3::new(73.0, 30.0, 1.75)).expect("classify near"), solidcraft_kernel::PointClass::Inside);
}

/// A countersunk hole drilled into a flange while the sheet is unfolded folds cleanly with its
/// panel on `sheet.refold`.
#[test]
fn a_countersunk_hole_cut_while_unfolded_folds_with_its_panel() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v0 = exact_volume(&s);
    run(&mut s, "sheet.unfold", json!({}));
    // Unfolded, the flange leg lies in y ∈ [-16.524, -0.524], x ∈ [0, 100], top at z = T.
    run(&mut s, "solid.hole", json!({"position": [50, -9, T], "type": "countersink", "diameter": 4, "cs_diameter": 7, "cs_angle": "90 deg"}));
    run(&mut s, "sheet.refold", json!({}));
    let want = v0 - countersink_volume(2.0, 3.5, 90.0, T);
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 2.0).abs() < 1e-6, "flat circles: {circles:?}");
}

/// A countersunk hole whose cone reaches into a bend zone is still refused, leaving the sheet
/// unchanged.
#[test]
fn a_countersunk_hole_across_a_bend_is_refused() {
    let mut s = wide_bend();
    let v = exact_volume(&s);
    // The plate's tangent line into the R 10 bend lies at y = 12; a 8 mm countersink centered at
    // y = 12.5 reaches to y = 8.5, well into the bend.
    let e = s
        .execute("solid.hole", &json!({"position": [50, 12.5, T], "type": "countersink", "diameter": 4, "cs_diameter": 8, "cs_angle": "90 deg"}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("not square to the sheet") || e.contains("don't run through"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// Adding a flange whose bend zone reaches an existing countersink's outer cone is refused (even
/// when the through-bore itself stays clear of the bend), leaving the sheet unchanged.
#[test]
fn a_flange_whose_bend_zone_reaches_an_existing_countersink_is_refused() {
    let mut s = plate();
    // Bend setback for R = 2, T = 2 at 90 deg is 4 mm (y <= 4). Bore radius 1.5 mm at y = 6.2 stays
    // clear (y >= 4.7), while the 6 mm countersink cone reaches to y = 3.2, inside the bend zone.
    run(&mut s, "solid.hole", json!({"position": [50, 6.2, T], "type": "countersink", "diameter": 3, "cs_diameter": 6, "cs_angle": "90 deg"}));
    let v = exact_volume(&s);
    let e = s
        .execute("sheet.flange", &json!({"edges": [[50, 0, T]], "height": 20}))
        .expect_err("flange whose bend zone overlaps an existing countersink must be refused")
        .to_string();
    assert!(e.contains("bend zone"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "sheet unchanged: {} vs {v}", exact_volume(&s));
    // A flange on the opposite edge stays clear of the countersink and succeeds.
    run(&mut s, "sheet.flange", json!({"edges": [[50, 60, T]], "height": 20}));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 1.5).abs() < 1e-6, "flat circles: {circles:?}");
}

/// Two overlapping countersinks from opposite faces whose combined cone depth exceeds the sheet
/// thickness open the flat pattern where they break through, while keeping material where the
/// overlap does not break through and around each single cone.
#[test]
fn overlapping_countersinks_from_opposite_faces_open_the_flat_where_they_break_through() {
    use solidcraft_geom::prelude::*;
    let mut s = plate();
    // Two 90 deg countersinks (bore r = 2.0, outer R = 3.5, depth = 1.5) 4.8 mm apart from opposite
    // faces of a 2.0 mm sheet: at the midpoint (50, 30) each removes 1.1 mm (combined 2.2 > 2.0);
    // at (50, 31) each removes 0.9 mm (combined 1.8 < 2.0, leaving a 0.2 mm web).
    run(&mut s, "solid.hole", json!({"position": [47.6, 30, T], "type": "countersink", "diameter": 4, "cs_diameter": 7, "cs_angle": "90 deg"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [52.4, 30, 0], "direction": [0, 0, 1], "type": "countersink", "diameter": 4, "cs_diameter": 7, "cs_angle": "90 deg"}),
    );
    let v = exact_volume(&s);
    let st = s.model.state();
    let body = &st.bodies.iter().find(|b| b.name == "Plate").expect("Plate").body;
    assert_eq!(body.classify_point(Vec3::new(50.0, 30.0, 1.0)).expect("classify midpoint"), solidcraft_kernel::PointClass::Outside);
    assert_eq!(body.classify_point(Vec3::new(50.0, 31.0, 1.0)).expect("classify web"), solidcraft_kernel::PointClass::Inside);
    let sk = &s.model.state().surface_sheets[0];
    let in_flat = |x: f64, y: f64| {
        let q = sk.flat.inverse().point(Vec3::new(x, y, T));
        let p = Vec2::new(q.x, q.y);
        sk.regions.iter().any(|r| r.contains(p))
    };
    assert!(!in_flat(50.0, 30.0), "midpoint where opposing cones break through must be open in the flat");
    assert!(in_flat(50.0, 31.0), "overlap web where combined cone depth < T must stay solid in the flat");
    assert!(in_flat(45.0, 30.0), "single-cone annulus away from the opposing hole must stay solid in the flat");
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1), "bores and breakthrough merge into one cutout");
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "after refold: {} vs {v}", exact_volume(&s));
}

/// Cuts through a flat flange of a sheet with mitered tear corners (ruled B-spline bend-end faces)
/// continue to succeed when shortening the sheet shifts its bounding-box centre past 1000 mm from
/// the world origin (triggering the boolean's temporary origin recentering and last-bit rounding on
/// untouched spline faces), while a genuine slanted cut across a bend reaching the sheet edge is
/// still refused.
#[test]
fn cuts_on_a_tear_corner_sheet_far_from_origin_succeed_and_slant_across_bend_is_refused() {
    let mut s = session();
    run(&mut s, "parameters.add", json!({"name": "web_len", "expression": "300"}));
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"action": "create", "name": "TearCorner", "thickness": T, "k_factor": 0.5, "bend_radius": 2.0, "gap": 0.1, "corner_relief_shape": "tear"}),
    );
    run(&mut s, "solid.box", json!({"corner": [-1140, 0, 0], "length": "web_len", "width": 60, "height": T, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [-1100, 30, T], "rule": "TearCorner"}));
    run(&mut s, "sheet.flange", json!({"edges": [[-1100, 0, T], [-1140, 30, T]], "height": 25}));

    // At web_len = 300 the box centre is around x = -990 (|centre| < 1000 mm).
    let hole = run(
        &mut s,
        "solid.hole",
        json!({"position": [-1140, 45, 15], "direction": [1, 0, 0], "type": "countersink", "diameter": 4, "cs_diameter": 6, "cs_angle": "90 deg"}),
    );
    let hole_id = hole["feature"].as_u64().expect("hole feature id");
    let cyl = run(&mut s, "solid.cylinder", json!({"base": [-1141, 25, 15], "axis": [1, 0, 0], "radius": 2.5, "height": 5, "operation": "cut"}));
    let cyl_id = cyl["feature"].as_u64().expect("cylinder feature id");

    // Shortening web_len to 260 moves the box centre past |centre| = 1000 mm (x ≈ -1010): the
    // boolean translates operands to the origin and back, rounding untouched B-spline bend-end
    // faces by a few ULPs. Both mid-flange cuts must still rebuild cleanly with a valid flat.
    run(&mut s, "parameters.change", json!({"name": "web_len", "expression": "260"}));
    let hole_res = s.model.result(hole_id).cloned().expect("hole evaluated");
    assert!(hole_res.error.is_none(), "hole failed after shortening: {:?}", hole_res.error);
    let cyl_res = s.model.result(cyl_id).cloned().expect("cylinder cut evaluated");
    assert!(cyl_res.error.is_none(), "cylinder cut failed after shortening: {:?}", cyl_res.error);

    let fp = flat(&mut s);
    assert_eq!(fp["bends"].as_array().map(Vec::len), Some(2), "{fp}");
    let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 2 && (radii[0] - 2.0).abs() < 1e-6 && (radii[1] - 2.5).abs() < 1e-6, "flat circles: {radii:?}");

    let v = exact_volume(&s);
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "after refold: {} vs {v}", exact_volume(&s));

    // A genuine slanted cut across the bend reaching the sheet edge must still be refused.
    let err = s
        .execute("solid.cylinder", &json!({"base": [-1142, 4, 2], "axis": [1, 1, 1], "radius": 4.0, "height": 20, "operation": "cut"}))
        .expect_err("slanted cut reaching bend edge must still be refused")
        .to_string();
    assert!(err.contains("not supported yet at a slant, on a roll or across a bend"), "{err}");
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "sheet changed after refused cut: {} vs {v}", exact_volume(&s));
}

/// A base flange 8 thick with its bends at 2, of the outline `points` on XY, z 0 to 8.
fn thick_plate(points: &Value) -> Session {
    let mut s = session();
    rule(&mut s, "R", 8.0, 0.4, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    s
}

/// The 70 x 50 plate of these tests: 28000 mm³.
fn plate_70_by_50() -> Session {
    thick_plate(&json!([[0, 0], [70, 0], [70, 50], [0, 50]]))
}

/// A hole of `diameter` halfway through the 8 mm, from (0, 26) on the rim x = 0 along the sheet,
/// `degrees` off square to that rim, through all with no `depth`.
fn hole_along(s: &mut Session, degrees: f64, diameter: f64, depth: Option<f64>) {
    let a = degrees.to_radians();
    let mut hole = json!({"position": [0, 26, 4], "direction": [a.det_cos(), a.det_sin(), 0], "diameter": diameter});
    if let Some(depth) = depth {
        hole["depth"] = json!(depth);
    }
    run(s, "solid.hole", hole);
}

/// What the plate lost since it weighed `before`, against `want`.
fn lost(s: &Session, before: f64, want: f64, what: &str) {
    let took = before - exact_volume(s);
    assert!((took - want).abs() < 1e-5 * want, "{what}: took {took}, not {want}");
}

/// #41520: a hole drilled along the sheet takes its whole width of it at a rim it meets at a
/// slant, as in a plain plate: a slanted flat end takes as much on one side of the axis as it
/// leaves on the other, so the hole is π r² times the length of its axis in the plate. The sheet
/// kept a wedge at the rim. Through all at 45° the axis comes out at y = 50, 24 √2 along, and at
/// 30° there too, 48 along: slanted rims at both ends.
#[test]
fn a_hole_along_the_sheet_takes_its_whole_width_at_a_slanted_rim() {
    let through = 24.0 * SQRT_2;
    for (degrees, diameter, depth, length) in [
        (0.0, 4.0, Some(18.0), 18.0),
        (15.0, 4.0, Some(18.0), 18.0),
        (30.0, 4.0, Some(18.0), 18.0),
        (45.0, 4.0, Some(18.0), 18.0),
        (-45.0, 4.0, Some(18.0), 18.0),
        (60.0, 4.0, Some(18.0), 18.0),
        (45.0, 6.0, Some(18.0), 18.0),
        (45.0, 2.0, Some(18.0), 18.0),
        (45.0, 4.0, None, through),
        (30.0, 4.0, None, 48.0),
    ] {
        let mut s = plate_70_by_50();
        hole_along(&mut s, degrees, diameter, depth);
        let r = diameter / 2.0;
        lost(&s, 28000.0, PI * r * r * length, &format!("{degrees}°, {diameter} wide, {depth:?} deep"));
        assert_eq!(s.model.state().surface_sheets[0].bores.len(), 1, "kept as a bore of the sheet");
    }
}

/// A hole square to the rim is the bore it always was: from the rim, a hundredth of the thickness
/// before it, to its floor 18 deep, 18.08 long.
#[test]
fn a_hole_square_to_the_rim_is_the_bore_it_was() {
    let mut s = plate_70_by_50();
    hole_along(&mut s, 0.0, 4.0, Some(18.0));
    let st = s.model.state();
    let [bore] = st.surface_sheets[0].bores.as_slice() else { panic!("one bore") };
    assert!((bore.height - 18.08).abs() < 1e-12 && (bore.radius - 2.0).abs() < 1e-12, "{bore:?}");
}

/// The hole at 45° comes out of the rim y = 50 at 24 √2 = 33.941 along its axis, and at `v` to one
/// side of it `v` sooner. Drilled 33 or 35 deep it ends within that slant, its axis still inside
/// the plate or out of it: it leaves what lies past its floor. With `c` = 33.941 less the depth,
/// that is π r² times the depth, less the integral of (v − c) over the drill's disc where v > c:
/// 2/3 (r² − c²)^(3/2) − c (r² acos(c / r) − c √(r² − c²)).
#[test]
fn a_hole_that_ends_within_the_slant_of_a_rim_leaves_what_lies_past_its_floor() {
    for depth in [33.0, 35.0] {
        let mut s = plate_70_by_50();
        hole_along(&mut s, 45.0, 4.0, Some(depth));
        let (r, c) = (2.0f64, 24.0 * SQRT_2 - depth);
        let half = (r * r - c * c).sqrt();
        let air = 2.0 / 3.0 * half * half * half - c * (r * r * (c / r).det_acos() - c * half);
        lost(&s, 28000.0, PI * r * r * depth - air, &format!("{depth} deep"));
    }
}

/// A plate with a notch 10 wide, x 30 to 40, down to y = 10: a hole at 15° through all crosses it,
/// in at x = 0 and out at x = 70, each rim and both sides of the notch at a slant. Its axis runs
/// 60 / cos 15° in the metal.
#[test]
fn a_hole_along_the_sheet_across_a_notch_takes_both_sides_of_it() {
    let mut s = thick_plate(&json!([[0, 0], [70, 0], [70, 50], [40, 50], [40, 10], [30, 10], [30, 50], [0, 50]]));
    let before = 28000.0 - 10.0 * 40.0 * 8.0;
    hole_along(&mut s, 15.0, 4.0, None);
    lost(&s, before, PI * 4.0 * 60.0 / 15f64.to_radians().det_cos(), "across the notch");
}

/// A plate that ends in a half round of radius 25 about (50, 25), and a hole through it along y = 40,
/// 15 off the round's middle: a side `v` off its axis is 50 + √(25² − (15 + v)²) long, its slice of
/// the drill 2 √(4 − v²) high. With v = 2 sin θ the volume is the integral of 8 cos² θ times that
/// length over θ = −π/2 to π/2.
#[test]
fn a_hole_along_the_sheet_out_of_a_round_rim_takes_its_whole_width() {
    let mut s = session();
    rule(&mut s, "R", 8.0, 0.4, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[50, 50], [0, 50], [0, 0], [50, 0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [50, 0], "end": [50, 50], "through": [75, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    let before = (2500.0 + PI * 625.0 / 2.0) * 8.0;
    run(&mut s, "solid.hole", json!({"position": [0, 40, 4], "direction": [1, 0, 0], "diameter": 4}));
    let slice = |turn: f64| {
        let (v, c) = (2.0 * turn.det_sin(), turn.det_cos());
        8.0 * c * c * (50.0 + (625.0 - (15.0 + v) * (15.0 + v)).sqrt())
    };
    lost(&s, before, simpson(slice, -PI / 2.0, PI / 2.0, 400), "out of the round rim");
}

/// A drill whose axis runs 1 beside the rim y = 50 cuts a groove into it: the segment of its disc
/// more than 1 off its middle, r² acos(1/2) − √3 = 4 π / 3 − √3, over the plate's 70. It starts 5
/// before the plate, where it is placed.
#[test]
fn a_hole_whose_axis_runs_beside_the_rim_cuts_a_groove() {
    let mut s = plate_70_by_50();
    run(&mut s, "solid.hole", json!({"position": [-5, 51, 4], "direction": [1, 0, 0], "diameter": 4, "depth": 90, "from_position": true}));
    lost(&s, 28000.0, (4.0 * PI / 3.0 - 3f64.sqrt()) * 70.0, "the groove");
}

/// The part of #46329: a base 80 x 50 x 2.5 with a flange 20 high up its edge y = 0, bent at 2.5 with
/// K = 0.44, and for each `(x0, x1, y0)` of `slots` a slot cut across the bend in the flat, from x0
/// to x1 and from y = 10 in the base to `y0`; folded again.
fn flanged_with_slots(slots: &[(f64, f64, f64)]) -> Session {
    let mut s = session();
    rule(&mut s, "R", 2.5, 0.44, 2.5, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[40, 0, 2.5]], "height": 20, "angle": "90 deg"}));
    run(&mut s, "sheet.unfold", json!({}));
    for (k, (x0, x1, y0)) in slots.iter().enumerate() {
        let name = format!("Slot {k}");
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x0, y0], "p1": [x1, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "direction": "positive", "through_all": true, "operation": "cut"}));
    }
    run(&mut s, "sheet.refold", json!({}));
    s
}

/// The slot of #46329: 10 wide, to y = -12 in the flat.
const SLOT: [(f64, f64, f64); 1] = [(35.0, 45.0, -12.0)];

/// How much of the 20 high flange is left over the end of [`SLOT`]. The bend takes the first 5 of
/// the base and of the flange, and 3.6 π / 2 of the flat: the flange lies there from
/// y = 5 - 3.6 π / 2 to 15 below that.
fn over_the_slot() -> f64 {
    15.0 - (5.0 - 3.6 * PI / 2.0 + 12.0)
}

/// A hole 1 wide along the sheet, from `at` toward `way`, through all with no `depth`.
fn hole_from(at: [f64; 3], way: [i32; 3], depth: Option<f64>) -> Value {
    let mut hole = json!({"position": at, "direction": way, "diameter": 1});
    if let Some(depth) = depth {
        hole["depth"] = json!(depth);
    }
    hole
}

/// Each hole `(at, way, depth, length)`, drilled alone into the folded sheet with `slots`, takes its
/// disc times `length` from it, folded, unfolded and refolded, as one bore, and leaves the flat
/// pattern's outline, cut-outs and bends as they were.
fn bored_beside_slots(slots: &[(f64, f64, f64)], holes: &[([f64; 3], [i32; 3], Option<f64>, f64)]) {
    let mut whole = flanged_with_slots(slots);
    let (folded, pattern) = (exact_volume(&whole), flat(&mut whole));
    run(&mut whole, "sheet.unfold", json!({}));
    let unfolded = exact_volume(&whole);
    for &(at, way, depth, length) in holes {
        let what = format!("from {at:?} toward {way:?}, {depth:?} deep");
        let mut s = flanged_with_slots(slots);
        run(&mut s, "solid.hole", hole_from(at, way, depth));
        let want = PI / 4.0 * length;
        lost(&s, folded, want, &what);
        assert_eq!(s.model.state().surface_sheets[0].bores.len(), 1, "{what}");
        let drilled = flat(&mut s);
        for key in ["outline", "cutouts", "bends", "bend_zones"] {
            assert_eq!(drilled[key], pattern[key], "{what}: {key}");
        }
        run(&mut s, "sheet.unfold", json!({}));
        lost(&s, unfolded, want, &format!("{what}, unfolded"));
        run(&mut s, "sheet.refold", json!({}));
        lost(&s, folded, want, &format!("{what}, refolded"));
    }
}

/// #46329: a hole along the sheet starts at, ends in and crosses a slot cut across a bend, as it does
/// a notch of the panel's outline: it takes its disc times its length in the metal.
#[test]
fn a_hole_along_the_sheet_starts_at_ends_in_and_crosses_a_slot_across_a_bend() {
    let top = over_the_slot();
    bored_beside_slots(
        &SLOT,
        &[
            // From the slot's end in the base, and from the far rim into the slot: to a floor in it,
            // and through all, out between the bend's two stretches.
            ([40.0, 10.0, 1.25], [0, 1, 0], Some(5.0), 5.0),
            ([40.0, 50.0, 1.25], [0, -1, 0], Some(43.0), 40.0),
            ([40.0, 50.0, 1.25], [0, -1, 0], None, 40.0),
            // From its end in the flange up through the top, and from the top down into it.
            ([40.0, 1.25, 20.0 - top], [0, 0, 1], None, top),
            ([40.0, 1.25, 20.0], [0, 0, -1], Some(10.0), top),
            ([40.0, 1.25, 20.0], [0, 0, -1], None, top),
            // From its sides, in the flange and in the base.
            ([35.0, 1.25, 10.0], [-1, 0, 0], Some(5.0), 5.0),
            ([45.0, 7.5, 1.25], [1, 0, 0], Some(5.0), 5.0),
            // Along the flange: to a floor in the slot, to one past it, and through all.
            ([80.0, 1.25, 10.0], [-1, 0, 0], Some(40.0), 35.0),
            ([80.0, 1.25, 10.0], [-1, 0, 0], Some(50.0), 40.0),
            ([80.0, 1.25, 10.0], [-1, 0, 0], None, 70.0),
        ],
    );
    // Across two slots.
    bored_beside_slots(&[(15.0, 25.0, -12.0), SLOT[0]], &[([80.0, 1.25, 10.0], [-1, 0, 0], None, 60.0)]);
}

/// A slot out through the flange's top leaves the flange in two parts: a hole along it goes from the
/// one into the other, as the bore of a hinge's pin does, and ends in the slot or in either part.
#[test]
fn a_hole_along_a_flange_goes_through_both_parts_a_slot_leaves_of_it() {
    bored_beside_slots(
        &[(35.0, 45.0, -40.0)],
        &[
            ([80.0, 1.25, 10.0], [-1, 0, 0], None, 70.0),
            ([0.0, 1.25, 18.0], [1, 0, 0], None, 70.0),
            ([80.0, 1.25, 10.0], [-1, 0, 0], Some(50.0), 40.0),
            ([80.0, 1.25, 10.0], [-1, 0, 0], Some(40.0), 35.0),
            ([35.0, 1.25, 10.0], [-1, 0, 0], Some(5.0), 5.0),
        ],
    );
}

/// A hole whose axis runs along the slot's side is open to the slot beside it: it takes half its
/// disc there.
#[test]
fn a_hole_along_the_side_of_a_slot_across_a_bend_is_half_a_hole_there() {
    let top = over_the_slot();
    bored_beside_slots(
        &SLOT,
        &[([45.0, 50.0, 1.25], [0, -1, 0], Some(43.0), 40.0 + 3.0 / 2.0), ([45.0, 1.25, 20.0], [0, 0, -1], Some(10.0), top + (10.0 - top) / 2.0)],
    );
}

/// Drilled in the flat, from the flange's rim into the slot, the hole is the one drilled folded from
/// the flange's top, and a saved design opens with it.
#[test]
fn a_hole_into_a_slot_across_a_bend_drilled_in_the_flat_folds_and_reopens() {
    let mut s = flanged_with_slots(&SLOT);
    let folded = exact_volume(&s);
    run(&mut s, "sheet.unfold", json!({}));
    let (unfolded, want) = (exact_volume(&s), PI / 4.0 * over_the_slot());
    run(&mut s, "solid.hole", hole_from([40.0, -12.0 - over_the_slot(), 1.25], [0, 1, 0], Some(10.0)));
    lost(&s, unfolded, want, "in the flat");
    run(&mut s, "sheet.refold", json!({}));
    lost(&s, folded, want, "refolded");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).expect("the saved design opens"));
    lost(&reopened, folded, want, "reopened");
}

/// What is more than a bore of one panel stays refused beside a slot across a bend, and changes
/// nothing: a hole that runs on into a stretch of the bend, all in the metal or half open to the
/// slot, folded or flat, and one into a pocket.
#[test]
fn a_hole_along_the_sheet_into_a_bend_or_a_pocket_beside_a_slot_is_refused() {
    let mut s = flanged_with_slots(&SLOT);
    engrave(&mut s, "Pocket", 2.5, [60.0, 20.0], [70.0, 30.0], 1.0, true);
    for state in ["folded", "flat"] {
        if state == "flat" {
            run(&mut s, "sheet.unfold", json!({}));
        }
        let before = exact_volume(&s);
        for (x, depth) in [(20.0, 48.0), (45.0, 48.0), (65.0, 25.0)] {
            let e = s.execute("solid.hole", &hole_from([x, 50.0, 1.25], [0, -1, 0], Some(depth))).expect_err("no bore of one panel").to_string();
            assert!(e.contains("not square to the sheet"), "{state}, x = {x}: {e}");
            assert!((exact_volume(&s) - before).abs() < 1e-9 * before, "{state}, x = {x}: the sheet changed");
            assert!(s.model.state().surface_sheets[0].bores.is_empty(), "{state}, x = {x}: a bore was left");
        }
    }
}

/// A hole along the sheet all in the air of a slot across a bend takes nothing and says so, folded
/// and flat; one that runs on into the metal is drilled there, its counterbore in the air or not.
#[test]
fn a_hole_along_the_sheet_all_in_the_air_of_a_slot_removes_no_material() {
    let mut s = flanged_with_slots(&SLOT);
    // From the middle of the slot, whose wall is 5 away.
    let in_air = |depth: f64| {
        let mut hole = hole_from([40.0, 7.5, 1.25], [1, 0, 0], Some(depth));
        hole["from_position"] = json!(true);
        hole
    };
    for state in ["folded", "flat"] {
        if state == "flat" {
            run(&mut s, "sheet.unfold", json!({}));
        }
        let before = exact_volume(&s);
        for depth in [1.0, 5.0] {
            let reply = run(&mut s, "solid.hole", in_air(depth));
            let said = reply["warning"].as_str().unwrap_or_default();
            assert!(said.contains("the hole removes no material"), "{state}, {depth} deep: {reply}");
            assert!((exact_volume(&s) - before).abs() < 1e-9 * before, "{state}, {depth} deep: the sheet changed");
            assert!(s.model.state().surface_sheets[0].bores.is_empty(), "{state}, {depth} deep: a bore was left");
        }
    }
    // On through the slot's wall, 3 into the metal: with a counterbore 1 deep it is two drills, the
    // counterbore's in the air, and with one 6 deep that takes 1 of the metal.
    let (plain, ring) = (PI / 4.0 * 3.0, PI / 4.0 * (2.0 * 2.0 - 1.0));
    for (counterbore, want, bores) in [(None, plain, 1), (Some(1.0), plain, 1), (Some(6.0), plain + ring, 2)] {
        let mut s = flanged_with_slots(&SLOT);
        let before = exact_volume(&s);
        let mut hole = in_air(8.0);
        if let Some(depth) = counterbore {
            hole["type"] = json!("counterbore");
            hole["cb_diameter"] = json!(2);
            hole["cb_depth"] = json!(depth);
        }
        run(&mut s, "solid.hole", hole);
        let what = format!("from the air into the metal, counterbore {counterbore:?}");
        lost(&s, before, want, &what);
        assert_eq!(s.model.state().surface_sheets[0].bores.len(), bores, "{what}");
    }
}

/// A bore runs a hundredth of the sheet's thickness past a wall it ends at. Across a slot narrower
/// than that, which leaves the flange in two parts, it stops short of the other part.
#[test]
fn a_hole_ending_at_a_very_narrow_slot_leaves_the_part_across_it_whole() {
    // 0.01 wide, and the hair is 0.025.
    let slots = [(40.0, 40.01, -40.0)];
    bored_beside_slots(
        &slots,
        &[
            ([80.0, 1.25, 10.0], [-1, 0, 0], Some(39.99), 39.99),
            ([0.0, 1.25, 10.0], [1, 0, 0], Some(40.0), 40.0),
            ([0.0, 1.25, 10.0], [1, 0, 0], Some(50.0), 49.99),
        ],
    );
}

/// The hole stays as it was drilled when the sheet is bent, unfolded and folded again: a flange on
/// the rim across the plate, and one put on the very rim the hole slants out of, its bend outside
/// it, which keeps all its metal. π 4 · 18 less than the same sheet with no hole.
#[test]
fn a_hole_along_the_sheet_leaves_a_bend_put_on_its_slanted_rim_whole() {
    let want = PI * 4.0 * 18.0;
    for edge in [[70, 25, 8], [0, 40, 8]] {
        let bent = |hole: bool| {
            let mut s = plate_70_by_50();
            if hole {
                hole_along(&mut s, 45.0, 4.0, Some(18.0));
            }
            run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [edge], "height": 25, "position": "outside"}));
            s
        };
        let (mut whole, mut drilled) = (bent(false), bent(true));
        lost(&drilled, exact_volume(&whole), want, &format!("folded, {edge:?}"));
        for s in [&mut whole, &mut drilled] {
            run(s, "sheet.unfold", json!({}));
        }
        lost(&drilled, exact_volume(&whole), want, &format!("unfolded, {edge:?}"));
        for s in [&mut whole, &mut drilled] {
            run(s, "sheet.refold", json!({}));
        }
        lost(&drilled, exact_volume(&whole), want, &format!("refolded, {edge:?}"));
    }
}

/// The same on a 4 mm sheet with a blind hole at 60° to the rim, the flange bent to either side of
/// the sheet: the hole takes its own cylinder, π 0.605² · 15.51, and nothing of the bend.
#[test]
fn a_slanted_blind_hole_leaves_a_bend_to_either_side_whole() {
    for flip in [false, true] {
        let bent = |hole: bool| {
            let mut s = session();
            rule(&mut s, "R", 4.0, 0.4, 2.0, 0.5);
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [62.72, 0], [62.72, 58.42], [0, 58.42]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
            if hole {
                let direction = [-0.5, 3f64.sqrt() / 2.0, 0.0];
                run(&mut s, "solid.hole", json!({"position": [31.67, 0, 2], "direction": direction, "diameter": 1.21, "depth": 15.51}));
            }
            run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 0, 4]], "height": 25, "position": "outside", "flip": flip}));
            s
        };
        let whole = exact_volume(&bent(false));
        lost(&bent(true), whole, PI * 0.605 * 0.605 * 15.51, &format!("flip {flip}"));
    }
}

/// `sheet-hole-along-slanted-rim-0.73.0.sc` was saved by the released SolidCraft 0.73.0
/// (`solidcraft-cli run --save`): the 70 x 50 x 8 plate with the hole at 45°, 4 wide and 18 deep.
/// That release left a wedge of 4.843 mm³ at the rim. It opens as saved, the rebuild says that the
/// plate came out differently, and Undo shows the whole hole, π 4 · 18.
#[test]
fn a_hole_along_the_sheet_saved_by_0_73_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-hole-along-slanted-rim-0.73.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = 28000.0 - exact_volume(&opened);
    assert!((saved - 221.3512).abs() < 1e-3, "opened as saved: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    run(&mut opened, "edit.undo", json!({}));
    lost(&opened, 28000.0, PI * 4.0 * 18.0, "rebuilt");
}

/// Issue #23743's part: a 1.6 mm rule (R 1, K 0.48), a 100 x 80 plate, a 60 mm wall on its x = 100
/// edge and an 8 mm lip on the wall's top; two 15 x 5 slots 10 mm up, cut symmetric 300 mm from a
/// plane through the origin square to the X axis but for a tilt, through the wall. Tilted by
/// 1e-7 to 2e-5 rad, the slots' walls move less across the thickness than the cut's outline is
/// joined within: the wall takes the slots as cut-outs, as from the square plane, 2 x (15 x 5 +
/// pi 2.5²) x 1.6 = 302.832 mm³ from 21229.423.
#[test]
fn slots_cut_from_a_plane_a_hair_off_square_go_through_the_wall_as_from_a_square_one() {
    for tilt in [0.0, 1e-7, 1e-6, 1e-5, 2e-5] {
        let mut s = session();
        run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "1.6 mm", "k_factor": 0.48, "bend_radius": "1 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 80]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut s, "sheet.flange", json!({"edges": [[100, 40, 0]], "height": "60 mm", "angle": "90 deg", "position": "outside", "flip": true}));
        run(&mut s, "sheet.flange", json!({"edges": [[101.8, 40, 60]], "height": "8 mm", "angle": "90 deg", "position": "inside"}));
        assert!((volume(&mut s) - 21229.423).abs() < 1e-3, "{}", volume(&mut s));
        let plane = json!({"origin": [0, 0, 0], "x_dir": [-2.0 * tilt, 1.0, -tilt], "y_dir": [-tilt, -2.0 * tilt, 1.0]});
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "Slots"}));
        for (a, b) in [(20.0, 35.0), (45.0, 60.0)] {
            run(&mut s, "sketch.line", json!({"points": [[a, 10.0], [b, 10.0]]}));
            run(&mut s, "sketch.arc.center_point", json!({"center": [b, 12.5], "start": [b, 10.0], "end": [b, 15.0]}));
            run(&mut s, "sketch.line", json!({"points": [[b, 15.0], [a, 15.0]]}));
            run(&mut s, "sketch.arc.center_point", json!({"center": [a, 12.5], "start": [a, 15.0], "end": [a, 10.0]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Slots", "distance": "300 mm", "direction": "symmetric", "operation": "cut"}));
        assert!((volume(&mut s) - 20926.591).abs() < 1e-3, "tilt {tilt}: {}", volume(&mut s));
        assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(2), "tilt {tilt}");
    }
}

/// #23744: an R8 corner round whose arc runs tangent a hair inside the plate's edge leaves a step
/// that short along the edge. Where the step was shorter than half the sewn body's tolerance
/// (1.2e-4 mm here, so from about 2e-5 to 6e-5 mm), SMLib's check refused the cut; a plain solid
/// plate took it. The corner is rounded at every offset, and the body takes a later hole.
#[test]
fn a_corner_round_tangent_a_hair_inside_the_edge_cuts_and_takes_a_later_hole() {
    for d in [1e-5, 3e-5, 5e-5, 6e-5, 1e-4] {
        let mut s = Session::default();
        s.set_validation(solidcraft_kernel::Validation::EachFeature);
        run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "1.6 mm", "k_factor": 0.48, "bend_radius": "1 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        let c = 8.0 + d;
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Corner"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [c, 8.3], "start": [d, 8.3], "end": [c, 0.3]}));
        run(&mut s, "sketch.line", json!({"points": [[c, 0.3], [c, -8.0], [-8.0, -8.0], [-8.0, 8.3], [d, 8.3]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Corner", "distance": "5 mm", "direction": "symmetric", "operation": "cut"}));
        let round = 9600.0 - (c * 8.3 - PI * 16.0) * 1.6;
        assert!((volume(&mut s) - round).abs() < 1e-3, "d {d}: {} vs {round}", volume(&mut s));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center": [50, 30], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": "5 mm", "direction": "symmetric", "operation": "cut"}));
        assert!((volume(&mut s) - (round - PI * 9.0 * 1.6)).abs() < 1e-3, "d {d}: {}", volume(&mut s));
        assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1), "d {d}");
    }
}

/// #19690: a 1 mm sheet whose outline is a closed spline about 1000 mm across has a notch whose
/// wall passes 0.00002 mm from the point where the spline closes. The notch leaves an edge of
/// about 1.8e-5 mm there, finer than the sheet body's own tolerance (its size times 1e-7, about
/// 7.9e-5 mm). Reading a later cut back onto the panel split that edge off the panel's outline
/// as a loop of its own, and the planar face builder refused it ("planar regions: solidcore
/// failed (status 1001)"). The sheet is folded, and three holes 0.4 mm deep, of radius 0.2 mm,
/// each take a pocket of pi 0.2^2 0.4 from the flat panel; moving the body keeps its volume.
#[test]
fn holes_in_a_folded_spline_sheet_with_a_notch_a_hair_from_its_seam_are_cut() {
    let part = |s: &Session| {
        let st = s.model.state();
        st.bodies.iter().find(|b| b.name == "Part").map_or(f64::NAN, |b| solidcraft_kernel::measure_mass(&b.body).map_or(f64::NAN, |m| m.volume))
    };
    let mut s = session();
    run(&mut s, "sheet.manage_rules", json!({"name": "Stock", "thickness": "1.0 mm", "k_factor": 0.44, "bend_radius": "1.0 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"name": "Base", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    let outline = json!([[500.0, 0.0], [379.0, 75.7], [0.0, 90.0], [-379.0, 75.7], [-500.0, 0.0], [-329.0, -65.7], [-0.0, -110.0], [329.0, -65.7]]);
    run(&mut s, "sketch.spline.fit_point", json!({"periodic": true, "points": outline}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Part"}));
    // the notch's circle passes 0.00002 mm clear of the spline's seam at (500, 0)
    let notch = json!({"radius": 0.24, "height": 0.5, "base": [499.97444631152314, 0.2386534453952397, 0.5], "axis": "Z", "operation": "cut", "targets": ["Part"]});
    run(&mut s, "solid.cylinder", notch);
    run(&mut s, "sheet.fold", json!({"points": [[200.0, -200.0, 1.0], [200.0, 200.0, 1.0]], "angle": "90 deg", "radius": "1.0 mm"}));
    let folded = part(&s);
    let pocket = PI * 0.2 * 0.2 * 0.4;
    let hole =
        json!({"radius": 0.2, "height": 0.4, "base": [-300.0, -0.6, 0.6], "axis": "Z", "operation": "cut", "targets": ["Part"], "name": "Hole1"});
    run(&mut s, "solid.cylinder", hole);
    let one = folded - pocket;
    assert!((part(&s) - one).abs() < 1e-6, "{} vs {one}", part(&s));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [0.0, 1.0, 0.0], "count1": 3, "spacing1": 0.6}));
    let three = folded - 3.0 * pocket;
    assert!((part(&s) - three).abs() < 1e-6, "{} vs {three}", part(&s));
    run(&mut s, "solid.move", json!({"bodies": ["Part"], "axis": [1.0, 0.0, 0.0], "angle": "17 deg", "origin": [0.0, 0.0, 0.0]}));
    run(&mut s, "solid.move", json!({"bodies": ["Part"], "axis": [0.0, 0.0, 1.0], "angle": "31 deg", "origin": [0.0, 0.0, 0.0]}));
    run(&mut s, "solid.move", json!({"bodies": ["Part"], "translate": [10000.0, 0.0, 0.0]}));
    assert!((part(&s) - three).abs() < 1e-6, "moved: {} vs {three}", part(&s));
}

/// #22817: a small blind hole drilled into a flat 60 x 40 x 1.5 sheet is a pocket of its flat.
/// The pocket's floor fills the hole in the face it is drilled from: the same circle, one of the
/// two a rounding larger. Where the floor came out the smaller, the sheet took the two for faces
/// apart and refused the cut ("the holes take all the material"). The first nine rows are the
/// sizes and places the issue found refused, drilled from the top; two the issue found built,
/// where the rounding goes the other way; two drilled from the bottom face.
#[test]
fn a_blind_hole_whose_floor_fills_its_rim_is_a_pocket_of_the_flat() {
    let t = 1.5;
    for (center, r, depth, top) in [
        ([0.0, 0.0], 0.3, 0.6, true),
        ([0.0, 0.0], 0.3, 0.3, true),
        ([0.0, 0.0], 0.3, 0.2, true),
        ([0.0, 0.0], 0.3, 0.15, true),
        ([0.0, 0.0], 0.3, 0.1, true),
        ([0.0, 0.0], 0.15, 0.6, true),
        ([5.0, 3.0], 0.1, 0.6, true),
        ([5.0, 3.0], 0.9, 0.6, true),
        ([-18.0, -0.9], 0.3, 0.6, true),
        ([0.0, 0.0], 0.3, 0.4, true),
        ([5.0, 3.0], 0.3, 0.6, true),
        ([0.0, 0.0], 0.3, 0.6, false),
        ([-18.0, -0.9], 0.3, 0.6, false),
    ] {
        let mut s = session();
        run(&mut s, "sheet.manage_rules", json!({"name": "Stock", "thickness": "1.5 mm", "k_factor": 0.44, "bend_radius": "1.5 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"name": "Base", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-30, -20], "p1": [30, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Part"}));
        let base = [center[0], center[1], if top { t - depth } else { 0.0 }];
        let hole = json!({"radius": r, "height": depth, "base": base, "axis": "Z", "operation": "cut", "targets": ["Part"], "name": "Hole1"});
        let case = format!("centre {center:?}, radius {r}, depth {depth}, from the top {top}");
        if let Err(e) = s.execute("solid.cylinder", &hole) {
            panic!("{case}: {e}");
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "{case}: {m}");
        // The sheet less the hole. The bound is far above the rounding of the volume integral and
        // far below the smallest hole here (0.0188 mm³).
        let want = 60.0 * 40.0 * t - PI * r * r * depth;
        assert!((volume(&mut s) - want).abs() < 1e-9 * want, "{case}: {} vs {want}", volume(&mut s));
        let p = pockets(&mut s);
        assert!(
            p.len() == 1
                && p[0]["side"] == (if top { "top" } else { "bottom" })
                && (p[0]["depth_mm"].as_f64().unwrap_or(f64::NAN) - depth).abs() < 1e-9
                && p[0]["cutouts"].as_array().is_some_and(Vec::is_empty),
            "{case}: {p:?}"
        );
        assert!(flat_circles(&mut s).is_empty(), "{case}");
        // The pocket is the hole's circle where the hole is: its outline (a polyline whose
        // corners lie on the circle, no more than 1e-3 from it between them) round its box's
        // centre, which lies as far from the flat's centre along each side of the flat as the
        // hole from the sheet's (the flat may lie turned or seen from its other face).
        let (lo, hi) = pocket_box(&p[0]);
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let outline: Vec<[f64; 2]> =
            p[0]["outline"].as_array().into_iter().flatten().filter_map(|q| Some([q[0].as_f64()?, q[1].as_f64()?])).collect();
        assert!(!outline.is_empty() && outline.iter().all(|q| ((q[0] - c[0]).det_hypot(q[1] - c[1]) - r).abs() < 2e-3), "{case}: {outline:?}");
        let corners: Vec<[f64; 2]> = flat(&mut s)["outline"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(|q| Some([q[0].as_f64()?, q[1].as_f64()?]))
            .collect();
        let mid = |i: usize| (corners.iter().map(|q| q[i]).fold(f64::MAX, f64::min) + corners.iter().map(|q| q[i]).fold(f64::MIN, f64::max)) / 2.0;
        assert!(
            ((c[0] - mid(0)).abs() - center[0].abs()).abs() < 2e-3 && ((c[1] - mid(1)).abs() - center[1].abs()).abs() < 2e-3,
            "{case}: pocket at {c:?}, flat's centre at {:?}",
            [mid(0), mid(1)]
        );
    }
}

/// `sheet-slot-equal-halves-0.62.0.sc` was saved by SolidCraft 0.62.0: a 20 x 10 x 1 panel read
/// with `sheet.recognize`, a 0.2 mm slot cut down its middle, then a flange on the edge at x = 20.
/// 0.62.0 kept the right half as the panel. The left half is kept now, so the flange's edge is on a
/// loose piece. Opened, the design says it came out differently and keeps what was saved.
#[test]
fn a_saved_flange_on_the_half_no_longer_kept_says_it_came_out_differently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slot-halves.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-slot-equal-halves-0.62.0.sc")).unwrap();
    let mut s = Session::default();
    let opened = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(opened.to_string().contains("came out differently"), "{opened}");
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or_default();
    assert!((volume(&mut s) - 231.562).abs() < 0.01, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(volume(&mut s) < 199.0, "rebuilt, the flange has no edge: {}", volume(&mut s));
    assert!(s.model.results.iter().any(|r| r.error.is_some()), "and says so");
}

/// The sheet of `a_cut_tangent_to_the_bend_line_refused_by_0_69_0_goes_through_when_opened`
/// without its hole, and with the circle at y = 4 cut through it (derived there).
fn tangent_hole_volumes() -> (f64, f64) {
    let whole = 60.0 * (40.0 * 2.5 + PI / 4.0 * 18.75);
    let n = 8192;
    let step = PI / f64::from(n);
    let sum: f64 = (0..=n)
        .map(|i| {
            let c = (-PI / 2.0 + f64::from(i) * step).det_cos();
            let weight = if i == 0 || i == n { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
            weight * c * (((1.0 + c) / 2.5).det_asin() - ((1.0 - c) / 5.0).det_asin())
        })
        .sum();
    let cut = whole - 9.375 * sum * step / 3.0;
    (whole, cut)
}

/// #31849: `sheet-cut-tangent-to-bend-refused-0.69.0.sc`, saved by the 0.69.0 release CLI, is a
/// 60 x 30 x 2.5 sheet with a flange 20 high bent up inside its edge at y = 0 (inner radius 2.5),
/// and a circle of radius 1 cut through it (`Hole`). The circle's centre was at y = 3.99, which
/// 0.69.0 cut, and then at y = 4, where it touches the bend line at y = 5 and 0.69.0 refused it.
///
/// The bend takes 5 mm of each leg, so the sheet holds 60 (25 + 15) 2.5 mm^3 flat and 60 pi/4 (5^2 -
/// 2.5^2) in the bend. The cut is square through the thickness: every fibre that meets the cylinder
/// goes. In the bend, fibres are radial from the axis y = 5, z = 5, at the angle u from the bend line,
/// and hold the points y = 5 - r sin u, r in [2.5, 5]. At x = 30 + sin a the cylinder spans
/// 4 - c .. 4 + c, c = cos a, so the fibres with 5 sin u >= 1 - c and 2.5 sin u <= 1 + c meet it. A radian of the
/// bend holds (5^2 - 2.5^2) / 2 = 9.375 mm^3 per mm of x, and dx = c da (Simpson). Nothing past the
/// bend line is cut. The design opens as saved, then shows it cut, the note naming the step that builds
/// now, and Undo shows it as saved.
#[test]
fn a_cut_tangent_to_the_bend_line_refused_by_0_69_0_goes_through_when_opened() {
    let (whole, cut) = tangent_hole_volumes();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-tangent-to-bend-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - whole).abs() < 1e-6, "shown as 0.69.0 saved it: {} vs {whole}", volume(&mut opened));
    assert!(opened.model.results.iter().any(|r| r.name == "Hole" && r.error.is_some()), "0.69.0 refused the cut");
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Body1");
    assert!((volume(&mut opened) - whole).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.redo", json!({}));
    // The outline's curves in the bend are fitted through points, not held exactly.
    assert!((volume(&mut opened) - cut).abs() < 5e-3, "rebuilt: {} vs {cut}", volume(&mut opened));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// Slanted holes of radius 1.5 through a bend, their axis on the bend line y = 46 or 0.01 mm
/// beside it. The plate is 100 x 50 x 2 with a flange up at y = 50 (inner radius 2, K 0.5). It
/// holds 100 (46 + h - 4) 2 mm^3 flat, h the flange's height, and 100 pi/4 (4^2 - 2^2) in the
/// bend: 17342.4778 mm^3 for h = 40 and 10542.4778 for h = 6. Before #31849 the holes at y = 46 left
/// 17287.6487 and 10520.5500.
///
/// The cut is square through the thickness, so every fibre that meets the cylinder goes. The flat
/// fibre at (x, y) holds z in 0 .. 2. The bend's fibre at the angle u holds y = 46 + r sin u,
/// z = 4 - r cos u, r in 2 .. 4. With (a, 0, c) the unit axis, the cylinder is
/// 2 sqrt(1.5^2 - (y - y0)^2) / |c| wide in x at (y, z), round x = 60 + (z - 8) a / c. What a fibre's
/// line along x loses is the reach of those widths over the fibre. Summed over y in the flat, at
/// 2 mm^3 per mm^2, and over u in the bend, at (4^2 - 2^2) / 2 = 6 mm^3 per radian and mm of x
/// (Simpson), the holes take 54.7487, 54.8380 and 54.9287 mm^3 at y0 = 45.99, 46 and 46.01, and
/// 21.9301 mm^3 on the 6 mm flange. The outline is fitted through points, its fold in the bend in
/// steps of 1 mm, which leaves about 0.01 mm^3.
#[test]
fn slanted_holes_centred_on_the_bend_line_are_cut() {
    let steep = [-0.866_025_4, 0.0, -0.5];
    let upright = [0.277_172_3, 0.0, -0.960_820_2];
    for (y, height, axis, whole, hole) in [
        (45.99, "40 mm", steep, 17_342.477_8, 54.748_7),
        (46.0, "40 mm", steep, 17_342.477_8, 54.838_0),
        (46.01, "40 mm", steep, 17_342.477_8, 54.928_7),
        (46.0, "6 mm", upright, 10_542.477_8, 21.930_1),
    ] {
        let mut s = session();
        run(
            &mut s,
            "sheet.manage_rules",
            json!({"name": "S2", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "2 mm", "gap": "2 mm", "active": true}),
        );
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 50, 2]], "angle": "90 deg", "height": height}));
        let before = exact_volume(&s);
        assert!((before - whole).abs() < 1e-3, "y={y} {height}: {before} vs {whole}");
        run(&mut s, "solid.cylinder", json!({"base": [60, y, 8], "radius": 1.5, "height": 60, "axis": axis, "operation": "cut"}));
        let took = before - exact_volume(&s);
        assert!((took - hole).abs() < 0.02, "y={y} {height}: {took} vs {hole}");
        let measure = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(measure["bodies"][0]["closed"], json!(true), "{measure}");
    }
}

/// #31849: slanted holes whose outline in the flat nearly follows their rim, or closes with a step
/// under a micron long in the middle of the bend. The first two (a hole of radius 1.4 centred
/// 0.01 mm before the bend line, leaning one way and the other) failed with "a loop whose turning
/// its area does not decide" when leaning towards +x. The other four lean along the flange and
/// took the whole bend with them, 952 mm^3 instead of 23. The volumes are summed over the fibres
/// as in the test above; a hole leaning along the flange also starts inside the sheet, so a fibre
/// counts where it meets the cylinder past its base.
#[test]
fn slanted_holes_near_the_bend_line_keep_the_bend() {
    let (diagonal, shallow) = ([0.0, FRAC_1_SQRT_2, -FRAC_1_SQRT_2], [0.0, 0.866_025_4, -0.5]);
    let lean = 0.277_170_43;
    for (width, height, base, radius, axis, hole) in [
        (120, 40, [60.0, 45.99, 8.0], 1.4, [lean, 0.0, -0.960_820_77], 19.0917),
        (120, 40, [60.0, 45.99, 8.0], 1.4, [-lean, 0.0, -0.960_820_77], 19.0917),
        (100, 20, [60.0, 44.0, 4.0], 1.5, diagonal, 23.1509),
        (100, 6, [60.0, 45.0, 4.4], 1.5, shallow, 22.7009),
        (100, 20, [60.0, 45.0, 4.79], 2.57, diagonal, 65.3712),
        (100, 40, [60.0, 46.0, 2.52], 3.19, shallow, 78.0232),
    ] {
        let mut s = session();
        run(
            &mut s,
            "sheet.manage_rules",
            json!({"name": "S2", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "2 mm", "gap": "2 mm", "active": true}),
        );
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [width, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 50, 2]], "angle": "90 deg", "height": format!("{height} mm")}));
        let before = exact_volume(&s);
        run(&mut s, "solid.cylinder", json!({"base": base, "radius": radius, "height": 60, "axis": axis, "operation": "cut"}));
        let took = before - exact_volume(&s);
        assert!((took - hole).abs() < 0.02, "{base:?} along {axis:?}: {took} vs {hole}");
        let measure = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(measure["bodies"][0]["closed"], json!(true), "{measure}");
    }
}

/// #31849: slanted holes whose outline crosses a bend line on a run of pieces a ten-thousandth of a
/// millimetre long. The flat cut lost the whole bend there, once the wall too, 4971 mm^3 for a hole
/// of 37. The first five are cut right, where main lost the bend as well (570 mm^3 and more), and
/// must stay so. The others may be refused, with the sheet as it was, until the flat cut is right.
/// The volumes are summed over the fibres as in the test above.
#[test]
fn a_slanted_hole_never_takes_the_bend_with_it() {
    for (must_cut, height, base, radius, axis, hole) in [
        (true, 40, [60.0, 46.0, 4.0], 1.83, [-0.347_580_2, 0.602_026_6, -0.718_854_7], 38.6932),
        (true, 20, [60.0, 45.99, 5.05], 2.02, [-0.584_020_9, 0.472_930_8, -0.659_739_4], 59.4489),
        (true, 20, [60.0, 45.0, 7.59], 1.86, [0.629_687_9, 0.502_673_3, -0.592_294_5], 53.9768),
        (true, 40, [60.0, 45.99, 4.0], 1.86, [0.304_410_4, 0.749_672_4, -0.587_644], 38.788),
        (true, 20, [60.0, 45.99, 4.0], 1.56, [-0.536_323_3, 0.536_323_3, -0.651_701_4], 33.8559),
        (false, 20, [60.0, 46.0, 8.0], 1.5, [-0.594_687_301_590_615_8, 0.594_687_301_590_615_9, -0.541_012_039_287_245_3], 36.9662),
        (false, 20, [60.0, 45.99, 8.0], 1.6, [-0.582_589_5, 0.603_289_1, -0.544_639], 40.1513),
        (false, 40, [60.0, 46.06, 6.04], 1.66, [-0.373_667_2, 0.647_210_6, -0.664_448_1], 32.9176),
        (false, 20, [60.0, 45.0, 4.0], 1.46, [0.504_257_7, 0.504_257_7, -0.701_033_7], 27.0174),
        (false, 20, [60.0, 45.0, 4.0], 1.25, [0.490_842_4, 0.490_842_4, -0.719_824_6], 20.2105),
    ] {
        let mut s = session();
        rule(&mut s, "S2", 2.0, 0.5, 2.0, 2.0);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [120, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 50, 2]], "angle": "90 deg", "height": height}));
        let before = exact_volume(&s);
        let made = s.execute("solid.cylinder", &json!({"base": base, "radius": radius, "height": 60, "axis": axis, "operation": "cut"}));
        assert!(made.is_ok() || !must_cut, "{base:?} along {axis:?}: {made:?}");
        let (took, want) = (before - exact_volume(&s), if made.is_ok() { hole } else { 0.0 });
        assert!((took - want).abs() < 0.1, "{base:?} along {axis:?}: {took} vs {want}, {made:?}");
    }
}

/// #31849: `sheet-cut-tangent-then-hole-0.70.0.sc`, saved by the 0.70.0 release CLI, is the sheet of
/// the test above with the radius 1 circle's y a parameter, set to 3.99 mm, cut (`Hole`), then a circle
/// of radius 3 at (15, 20) cut through the flat part (`Hole2`), and last the parameter set to 4 mm.
/// 0.70.0 refused `Hole` there and still built `Hole2`: the sheet less pi 9 2.5. The design opens as
/// saved, then shows both holes, the note naming the step that builds now, and Undo shows them as
/// saved.
#[test]
fn a_hole_after_a_cut_tangent_to_the_bend_line_is_kept_when_a_0_70_0_design_is_opened() {
    let (whole, cut) = tangent_hole_volumes();
    let hole = PI * 9.0 * 2.5;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-tangent-then-hole-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = whole - hole;
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.70.0 saved it: {} vs {saved}", volume(&mut opened));
    assert!(opened.model.results.iter().any(|r| r.name == "Hole" && r.error.is_some()), "0.70.0 refused the cut");
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Body1");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.redo", json!({}));
    // The outline's curves in the bend are fitted through points, not held exactly.
    let both = cut - hole;
    assert!((volume(&mut opened) - both).abs() < 5e-3, "rebuilt: {} vs {both}", volume(&mut opened));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// A Base Flange is a lone panel: a slot down its middle leaves two equal halves, and the panel
/// keeps the left one, so a flange goes on the edge at x = 0 (the right half's was kept before).
#[test]
fn a_slot_down_a_base_flange_keeps_its_left_half() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    engrave(&mut s, "Slot", 5.0, [9.9, -1.0], [10.1, 11.0], 10.0, true);
    run(&mut s, "sheet.flange", json!({"edges": [[0, 5, T]], "height": 5}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// A 100 x 50 base, T 2, R 2, K 0.5, with a 90° wall 40 high on y = 50.
/// The base keeps y 0..46, the bend is the quarter annulus y 46..50, and the
/// wall's flat leg is 36 high (z 4..40), so the part holds 16400 + 300π mm³.
fn bent_wall() -> Session {
    bent_wall_of("40 mm")
}

fn bent_wall_of(height: &str) -> Session {
    let mut s = session();
    // The rule's gap defaults to the thickness. One wall has no corner to close, so the gap
    // takes nothing from the solid. A gap of 0 is refused.
    rule(&mut s, "S2", T, 0.5, 2.0, T);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 50, T]], "angle": "90 deg", "height": height}));
    s
}

fn plate_bounds(s: &Session) -> (f64, f64, f64, f64) {
    let state = s.model.state();
    let body = &state.bodies.iter().find(|b| b.name == "Plate").expect("Plate").body;
    let o = body.outline_bounds();
    (o.min.y, o.max.y, o.max.z, o.min.z)
}

/// #34075: a window through the base and the bend, with one wall exactly on the
/// upright wall's inside face (y = 48), keeps that wall. The cut takes the base
/// under the window (20 × 16 × 2) and the bend under it (20 × π/4 × (4² − 2²)),
/// 640 + 60π, and leaves 15760 + 240π. The mirrored window, through the upright
/// wall and the bend with its floor exactly on the base's top (z = 2), takes the
/// same amount and keeps the base.
#[test]
fn a_cut_across_a_bend_that_lands_on_the_next_face_keeps_that_wall() {
    let whole = 16400.0 + 300.0 * PI;
    let want = 15760.0 + 240.0 * PI;
    let mut up = bent_wall();
    let before = exact_volume(&up);
    assert!((before - whole).abs() < 1e-6 * whole, "before the cut: {before} vs {whole}");
    run(&mut up, "solid.box", json!({"corner": [40, 30, -10], "length": 20, "width": 18, "height": 20, "operation": "cut", "name": "Cut"}));
    let got = exact_volume(&up);
    assert!((got - want).abs() < 1e-4 * want, "the upright wall stays: {got} vs {want}");
    let (_, max_y, max_z, _) = plate_bounds(&up);
    assert!((max_z - 40.0).abs() < 1e-6 && (max_y - 50.0).abs() < 1e-6, "the wall still stands: y {max_y} z {max_z}");

    let mut side = bent_wall();
    run(&mut side, "solid.box", json!({"corner": [40, 46, 2], "length": 20, "width": 9, "height": 18, "operation": "cut", "name": "Cut"}));
    let got = exact_volume(&side);
    assert!((got - want).abs() < 1e-4 * want, "the base stays: {got} vs {want}");
    let (min_y, _, max_z, _) = plate_bounds(&side);
    assert!(min_y.abs() < 1e-6 && (max_z - 40.0).abs() < 1e-6, "the base still lies on y = 0: y {min_y} z {max_z}");
}

/// The same window on a flange 6 mm high. Its flat leg is then the sheet's thickness, 2 mm, so
/// the width check would take the wall for a bore's band. The wall lies in the shadow as a whole,
/// and stays. Before the cut the part holds 9600 + 300π. The cut takes 640 + 60π and leaves
/// 8960 + 240π.
#[test]
fn a_cut_that_lands_on_a_6_mm_wall_keeps_that_wall() {
    let want = 8960.0 + 240.0 * PI;
    let mut s = bent_wall_of("6 mm");
    let before = exact_volume(&s);
    let whole = 9600.0 + 300.0 * PI;
    assert!((before - whole).abs() < 1e-6 * whole, "before the cut: {before} vs {whole}");
    run(&mut s, "solid.box", json!({"corner": [40, 30, -10], "length": 20, "width": 18, "height": 20, "operation": "cut", "name": "Cut"}));
    let got = exact_volume(&s);
    assert!((got - want).abs() < 1e-4 * want, "the short wall stays: {got} vs {want}");
    let (_, max_y, max_z, _) = plate_bounds(&s);
    assert!((max_z - 6.0).abs() < 1e-6 && (max_y - 50.0).abs() < 1e-6, "the wall still stands: y {max_y} z {max_z}");
}

/// A slanted hole through the bend of [`bent_wall`]. SolidCraft 0.69.0 and main both build it and
/// measure 17287.6487 mm³. A region step that cannot work the shadow out keeps the shadow, so
/// this cut still builds.
#[test]
fn a_slanted_hole_through_the_bend_builds_as_before() {
    let mut s = bent_wall();
    run(&mut s, "solid.cylinder", json!({"base": [60, 46, 8], "radius": 1.5, "height": 60, "axis": [-0.8660254, 0, -0.5], "operation": "cut"}));
    let got = exact_volume(&s);
    let want = 17287.6487;
    assert!((got - want).abs() < 1e-3, "the slanted hole builds: {got} vs {want}");
    let (_, max_y, max_z, _) = plate_bounds(&s);
    assert!((max_z - 40.0).abs() < 1e-6 && (max_y - 50.0).abs() < 1e-6, "the wall still stands: y {max_y} z {max_z}");
}

/// `sheet-cut-on-face-0.69.0.sc` was saved by the released SolidCraft 0.69.0 from [`bent_wall`]
/// with the window of [`a_cut_across_a_bend_that_lands_on_the_next_face_keeps_that_wall`]. That
/// release took the upright wall: 8560 + 240π mm³. Opened now, the design is shown as saved at
/// first, the rebuild says the plate came out differently and keeps it as saved, and Undo shows
/// the wall kept, 15760 + 240π mm³.
#[test]
fn a_cut_on_the_next_face_saved_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-on-face-0.69.0.sc");
    let saved_want = 8560.0 + 240.0 * PI;
    let rebuilt_want = 15760.0 + 240.0 * PI;
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = exact_volume(&opened);
    assert!((saved - saved_want).abs() < 1e-4 * saved_want, "shown as 0.69.0 saved it: {saved} vs {saved_want}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((exact_volume(&opened) - saved).abs() < 1e-6, "kept as saved: {}", exact_volume(&opened));
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = exact_volume(&opened);
    assert!((rebuilt - rebuilt_want).abs() < 1e-4 * rebuilt_want, "rebuilt, the wall stays: {rebuilt} vs {rebuilt_want}");
}

/// Cuts across a bend that reach the sheet's outline (#21602, #24897) are closed along the flat's
/// outline, on the hole's side, and take what they cut: a box notch from the plate's edge out
/// through the flange's top, a cut from a bend's end face along the bend, and a drill down through
/// the plate, its bend and out through the flange's end. Unfolded and folded again, the sheet
/// keeps them.
#[test]
fn cuts_reaching_sheet_edge_across_bend_succeed_and_refold() {
    // 1. The flange runs the whole edge y = 0, so the sheet's section is the same all along x: the
    // notch x 45 to 55, y up to 5, takes 10 / 100 of the body but the plate from y = 5 to 60.
    {
        let mut s = plate();
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
        let v0 = exact_volume(&s);
        run(&mut s, "solid.box", json!({"corner": [45, -10, -10], "length": 10, "width": 15, "height": 50, "operation": "cut"}));
        let v1 = exact_volume(&s);
        let removed = v0 / 10.0 - 10.0 * 55.0 * T;
        assert!(((v0 - v1) - removed).abs() < 1e-6 * v0, "removed {} vs {removed}", v0 - v1);
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{m}");
        assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
        assert!((exact_volume(&s) - v1).abs() < 1e-4 * v1, "after refold: {} vs {v1}", exact_volume(&s));
    }

    // 2. Cut starting on a bend's planar end face and running along the bend (#21602).
    {
        let mut s = session();
        rule(&mut s, "Steel", 2.5, 0.44, 2.5, 2.5);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Outline", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"edges": [[50, 60, 0]], "height": 20}));
        let v0 = exact_volume(&s);
        let d = std::f64::consts::FRAC_1_SQRT_2;
        run(&mut s, "solid.extrude", json!({"face": [0.0, 55.0 + 3.75 * d, -2.5 + 3.75 * d], "distance": "-4.5 mm", "operation": "cut"}));
        let v1 = exact_volume(&s);
        let removed_want = 4.5 * (PI / 4.0) * (5.0 * 5.0 - 2.5 * 2.5);
        assert!(((v0 - v1) - removed_want).abs() < 1e-3, "removed {} vs {removed_want}", v0 - v1);
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
        assert!((exact_volume(&s) - v1).abs() < 1e-4 * v1, "after refold: {} vs {v1}", exact_volume(&s));
    }

    // 3. #24897: the drill of `a_hole_cut_down_through_a_base_flange_into_its_bend_and_flange_is_cut_from_each`
    // (12 mm at (50, 56), square to the plate) cut 20 deep, on a 10 mm flange: it leaves through
    // the flange's end. It takes the same shadow: the disc's cap short of the tangent line y = 55
    // through the plate, each fibre of the bend it meets, and its chord at y = 57.5 all down the
    // flange, whose length is read from the section, the same all along x.
    {
        let mut s = session();
        rule(&mut s, "Steel", 2.5, 0.44, 2.5, 2.5);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Outline", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"edges": [[50, 60, 0]], "height": 10}));
        let v0 = exact_volume(&s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2.5, "name": "Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center": [50, 56], "radius": 6}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Hole", "profiles": [0], "operation": "cut", "direction": "negative", "distance": "20 mm", "exact_regions": true}),
        );
        let v1 = exact_volume(&s);
        let (r, d, t): (f64, f64, f64) = (6.0, 1.0, 2.5);
        let cap = r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
        let chord = |phi: f64| {
            let (near, far) = (2.5 * phi.det_cos() - d, 5.0 * phi.det_cos() - d);
            let gap = if near <= 0.0 && far >= 0.0 { 0.0 } else { near.abs().min(far.abs()) };
            2.0 * (r * r - gap * gap).max(0.0).sqrt()
        };
        let bend = simpson(chord, 0.0, PI / 2.0, 200_000) * (5.0 * 5.0 - 2.5 * 2.5) / 2.0;
        let flange_len = (v0 / 100.0 - 55.0 * t - PI / 4.0 * (5.0 * 5.0 - 2.5 * 2.5)) / t;
        let removed = cap * t + bend + 2.0 * (r * r - 1.5f64.det_powi(2)).sqrt() * flange_len * t;
        assert!(((v0 - v1) - removed).abs() < 1e-5 * removed, "removed {} vs {removed}", v0 - v1);
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{m}");
        assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
        assert!((exact_volume(&s) - v1).abs() < 1e-4 * v1, "after refold: {} vs {v1}", exact_volume(&s));
    }
}

/// A contour flange of a 40 mm line and a quarter arc of radius 20, 60 wide, T 2, K 0.5 and
/// R 2, laid flat. The arc is a roll: its inner radius is 20 - 2 = 18 and its neutral one 19, so
/// the flat is 40 + 19 π/2 long, and the roll lies from x = 40 to that end.
fn rolled_end_laid_flat() -> Session {
    let mut s = session();
    rule(&mut s, "Test", T, 0.5, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [40, -20], "start": [40, 0], "end": [60, -20], "clockwise": true}));
    run(&mut s, "sketch.finish", json!({}));
    let contour = json!({"type": "contour", "sketch": "Section", "curves": ["l1", "a1"], "distance": 60, "body_name": "Plate"});
    run(&mut s, "sheet.flange", contour);
    run(&mut s, "sheet.unfold", json!({}));
    s
}

/// The flat length of [`rolled_end_laid_flat`].
const ROLLED_END: f64 = 40.0 + 19.0 * PI / 2.0;

/// A cut through a sheet laid flat that stays on an unrolled roll, clear of the flat panel beside
/// it, is kept: a hole of the flat, or a notch out over its end, and folded again. It was refused
/// as reaching a bend or a seam; one across the tangent line at x = 40 was already kept. Each is
/// 20 wide, and takes its length up to the end of the sheet.
#[test]
fn a_cut_within_a_roll_laid_flat_is_kept() {
    let flat_area = 60.0 * ROLLED_END;
    // From, to, the length it takes, and the cut-outs it leaves in the flat: over the end it is a
    // notch of the outline.
    for (x0, x1, length, holes) in [(50.0, 60.0, 10.0, 1), (60.0, 75.0, ROLLED_END - 60.0, 0), (30.0, 55.0, 25.0, 1)] {
        let mut s = rolled_end_laid_flat();
        let v0 = exact_volume(&s);
        assert!((v0 - flat_area * T).abs() < 1e-6 * v0, "{v0}");
        engrave(&mut s, "Notch", T, [x0, 20.0], [x1, 40.0], T, true);
        let want = v0 - length * 20.0 * T;
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{x0}: {} vs {want}", exact_volume(&s));
        let (area, cutouts) = flat_outline(&mut s);
        let outline = if holes == 0 { flat_area - length * 20.0 } else { flat_area };
        assert!((area - outline).abs() < 1e-6 * outline && cutouts == holes, "{x0}: {area} vs {outline}, {cutouts}");
        run(&mut s, "sheet.refold", json!({}));
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{x0}, refolded: {} vs {want}", exact_volume(&s));
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
    }
}

/// Text cut through a sheet laid flat stays lettering in the flat DXF on a roll, wholly (x from
/// about 49 to 55) or across the tangent line at x = 40 (from about 38 to 44). An H has 12
/// straight edges, all on layer TEXT and none on CUT.
#[test]
fn text_cut_on_a_roll_laid_flat_stays_lettering() {
    for x in [48, 37] {
        let mut s = rolled_end_laid_flat();
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": T, "name": "Mark"}));
        run(&mut s, "sketch.text", json!({"text": "H", "at": [x, 25], "height": 8}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Mark", "distance": T, "operation": "cut", "direction": "negative"}));
        let out = run(&mut s, "sheet.export_dxf", json!({}));
        let codes: Vec<&str> = out["dxf"].as_str().unwrap_or_default().lines().map(str::trim).collect();
        let (mut entity, mut text, mut cut) = ("", 0, 0);
        for pair in codes.chunks(2) {
            match pair {
                ["0", kind] => entity = kind,
                ["8", "TEXT"] if entity == "LINE" => text += 1,
                ["8", "CUT"] if entity == "LINE" => cut += 1,
                _ => {}
            }
        }
        assert_eq!((text, cut), (12, 0), "at {x}");
    }
}

/// A pocket on the roll of a sheet laid flat has nowhere in the sheet: still refused, and the
/// sheet stays as it was.
#[test]
fn a_pocket_within_a_roll_laid_flat_is_refused() {
    let mut s = rolled_end_laid_flat();
    let v = exact_volume(&s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": T, "name": "Pocket"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [50, 20], "p1": [60, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    let p = json!({"sketch": "Pocket", "distance": 1, "operation": "cut", "direction": "negative"});
    let e = s.execute("solid.extrude", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.ends_with("can't be kept in the sheet yet: it reaches a bend or a seam"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// `sheet-cut-on-a-roll-laid-flat-0.69.0.sc` was saved by the released SolidCraft 0.69.0
/// (`solidcraft-cli run`, headless) from [`rolled_end_laid_flat`] (its body `S`), a box cut 10
/// long and 20 wide at x = 50 on the roll, and a refold. That release refused the cut, so the
/// sheet was saved whole. Opened now, it is shown as saved, then with the cut, 10 · 20 · 2 mm³, the
/// note naming the step that builds now, and Undo shows it as saved.
#[test]
fn a_cut_on_a_roll_laid_flat_that_0_69_0_refused_is_made_when_opened() {
    let whole = 60.0 * ROLLED_END * T;
    let volume =
        |s: &Session| s.model.state().bodies.first().map_or(f64::NAN, |b| solidcraft_kernel::measure_mass(&b.body).map_or(f64::NAN, |m| m.volume));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-on-a-roll-laid-flat-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&s) - whole).abs() < 1e-6 * whole, "shown as 0.69.0 saved it: {} vs {whole}", volume(&s));
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "S");
    assert!((volume(&s) - whole).abs() < 1e-6 * whole, "kept as saved: {} vs {whole}", volume(&s));
    run(&mut s, "edit.redo", json!({}));
    let cut = whole - 10.0 * 20.0 * T;
    assert!((volume(&s) - cut).abs() < 1e-6 * cut, "rebuilt: {} vs {cut}", volume(&s));
}

/// A circle of radius 1 at y = 4, or of radius 0.75 at y = 4.25, touches the bend/web line at
/// y = 5. Tangency must complete just as the neighbouring crossing and disjoint cuts do, and
/// leave a body that can be cut again. A circle of radius 1.1 at y = 3.89 stops 0.01 short.
#[test]
fn an_extrude_cut_tangent_to_the_bend_line_completes() {
    for (y, radius) in [(3.89, 1.1), (3.99, 1.0), (4.01, 1.0), (4.0, 1.0), (4.25, 0.75), (4.1, 0.9), (3.75, 1.25)] {
        let mut s = session();
        let volume = |s: &Session| solidcraft_kernel::measure_mass(&s.model.state().bodies.first().unwrap().body).unwrap().volume;
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[30, 0, 2]], "height": "20 mm", "angle": "90 deg", "position": "inside"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [30, y], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&s);
        run(&mut s, "solid.extrude", json!({"distance": "9 mm", "operation": "cut"}));
        // The sheet's cut is square through its thickness: every fibre that meets the cylinder
        // goes. In the bend, fibres are radial from the axis y = 5, z = 5, at the angle u from
        // the fibre at the bend line, and hold the points y = 5 - r sin u, r in [2.5, 5]. At
        // x = 30 + radius sin a the cylinder spans y - c .. y + c, c = radius cos a, so the fibres meeting it
        // have 5 sin u >= 5 - y - c and 2.5 sin u <= 5 - y + c. A radian of the bend holds
        // (5^2 - 2.5^2) / 2 = 9.375 mm^3 per mm of x. Past the bend line (y = 5) the 2.5 mm
        // web loses y + c - 5 of its width. Summed over x, dx = c da (Simpson).
        let n = 8192;
        let h = PI / n as f64;
        let mut integral = 0.0;
        for i in 0..=n {
            let a = -PI / 2.0 + i as f64 * h;
            let c = radius * a.det_cos();
            let bend = ((5.0 - y + c) / 2.5).det_asin() - ((5.0 - y - c).max(0.0) / 5.0).det_asin();
            let web = (y + c - 5.0).max(0.0);
            let weight = if i == 0 || i == n {
                1.0
            } else if i % 2 == 0 {
                2.0
            } else {
                4.0
            };
            integral += weight * c * (9.375 * bend + 2.5 * web);
        }
        let expected = before - integral * h / 3.0;
        // The outline's curves in the bend are fitted through points, not held exactly.
        assert!((volume(&s) - expected).abs() < 5e-3, "y={y} r={radius}: {} vs {expected}", volume(&s));
        let measure = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(measure["bodies"][0]["closed"], json!(true), "{measure}");
        // The body is fit to be cut again: a hole of radius 3 in the flat part takes pi 9 2.5.
        let cut_once = volume(&s);
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [15, 20], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": "9 mm", "operation": "cut"}));
        let hole = PI * 9.0 * 2.5;
        assert!((cut_once - volume(&s) - hole).abs() < 1e-3, "y={y} r={radius}: {} vs {hole}", cut_once - volume(&s));
        // And rounded: a fillet of radius 3 on the flat part's corner takes (1 - pi/4) 9 2.5.
        let cut_twice = volume(&s);
        run(&mut s, "solid.fillet", json!({"edges": [[60, 30, 1.25]], "radius": 3}));
        let round = (1.0 - PI / 4.0) * 9.0 * 2.5;
        assert!((cut_twice - volume(&s) - round).abs() < 1e-3, "y={y} r={radius}: {} vs {round}", cut_twice - volume(&s));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "y={y} r={radius}: {:?}", s.model.results);
    }
}

/// A 100 x 60 plate of 1 mm sheet with a 30 high flange on y = 0, bent R 2 (K 0.44): the bend is
/// the quarter ring between radius 2 and 3 about y = z = 3.
fn thin_bend() -> Session {
    bend_of(1.0, 0.44, 2.0)
}

/// [`thin_bend`]'s plate and flange, of sheet `t` thick, bent `radius` with K-factor `k`.
fn bend_of(t: f64, k: f64, radius: f64) -> Session {
    let mut s = session();
    rule(&mut s, "Q", t, k, radius, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, t]], "height": 30}));
    s
}

/// #38758: two 6 mm holes straight down through a bend, 4.5 apart, took the whole bend without a
/// message. The part keeps the bend: the second hole is refused, as 0.70.0 refused it, or cut
/// right, at 8486.63 mm³ (integrated apart from the kernel). Boxes that really take the bend,
/// both sides of a 10 mm stretch and then the stretch, still do: they leave 5700 - 90·3 - 10·2 mm³
/// of the plate and 2700 - 90·3 - 10·2 of the flange.
#[test]
fn overlapping_holes_through_a_bend_never_take_the_whole_bend() {
    let hole = |x: f64| json!({"radius": 3, "height": 43, "base": [x, 3, -10], "axis": "Z", "operation": "cut"});
    let whole = 100.0 * 57.0 + 100.0 * 27.0 + 100.0 * PI / 4.0 * 5.0;
    let mut s = thin_bend();
    assert!((exact_volume(&s) - whole).abs() < 1e-6 * whole);
    run(&mut s, "solid.cylinder", hole(40.0));
    let one = exact_volume(&s);
    match s.execute("solid.cylinder", &hole(44.5)) {
        Ok(_) => assert!((exact_volume(&s) - 8486.63).abs() < 0.05, "{}", exact_volume(&s)),
        Err(e) => {
            assert!(e.to_string().contains("would take bend 1"), "{e}");
            assert!((exact_volume(&s) - one).abs() < 1e-9 * one, "the part stays as it was");
        }
    }

    let mut s = thin_bend();
    for (x, length, to) in [(-5.0, 45.0, 6.0), (50.0, 55.0, 6.0), (38.0, 14.0, 5.0)] {
        run(&mut s, "solid.box", json!({"corner": [x, -5, -5], "length": length, "width": to + 5.0, "height": to + 5.0, "operation": "cut"}));
    }
    assert!((exact_volume(&s) - 7820.0).abs() < 1e-6 * 7820.0, "{}", exact_volume(&s));
}

/// #40451: a third hole through a bend brought back what the second one took of the wall, without a
/// message, in 0.71.0 too: it parts the wall in two, each half on its own stretch of the bend, and
/// the half away from the bend's middle was kept as a loose piece without the second hole. All three
/// are cut in any order, at the volumes worked out apart from the kernel. So is a slot that parts
/// the wall's upper half, which hangs on no bend, from the rest: that half keeps its hole.
/// `sheet-cut-parts-a-wall-0.72.0.sc` is the part saved by the 0.72.0 release with the first two
/// holes' material back: it opens as saved, says that it came out differently, and Undo shows it
/// with all three.
#[test]
fn a_cut_that_parts_a_wall_brings_no_earlier_hole_back() {
    let hole = |[x, y, r]: [f64; 3]| json!({"radius": r, "height": 70, "base": [x, y, -10], "axis": "Z", "operation": "cut"});
    let [a, b, c] = [[73.714, 4.576, 3.509], [78.692, 5.57, 3.697], [74.057, 1.575, 5.473]];
    for order in [[a, b, c], [b, a, c], [a, c, b], [c, b, a]] {
        let mut s = bend_of(2.0, 0.33, 2.0);
        for h in order {
            run(&mut s, "solid.cylinder", hole(h));
        }
        assert!((exact_volume(&s) - 16549.9417).abs() < 0.05, "{order:?}: {}", exact_volume(&s));
    }
    let mut s = bend_of(2.0, 0.33, 2.0);
    run(&mut s, "solid.cylinder", hole(b));
    let before = exact_volume(&s);
    run(&mut s, "solid.box", json!({"corner": [-1, -1, 15], "length": 102, "width": 4, "height": 2, "operation": "cut"}));
    // The hole is this wide where it leaves the wall, 3.57 mm off its axis.
    let wide = 2.0 * (3.697_f64.det_powi(2) - 3.57_f64.det_powi(2)).sqrt();
    let taken = (100.0 - wide) * 2.0 * 2.0;
    assert!((before - exact_volume(&s) - taken).abs() < 0.01, "{} vs {taken}", before - exact_volume(&s));

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-parts-a-wall-0.72.0.sc");
    let mut old = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut old, "doc.open", json!({"path": path}));
    let saved = 16671.7620;
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "opened as saved: {}", exact_volume(&old));
    let said = old.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "kept as saved: {}", exact_volume(&old));
    run(&mut old, "edit.undo", json!({}));
    assert!((exact_volume(&old) - 16549.9417).abs() < 0.05, "rebuilt: {}", exact_volume(&old));
}

/// Small holes straight down through a bend, each with its outline a hair from a point where the
/// bend is looked at for being lost (#38758): they are cut as before. The volumes are worked out
/// apart from the kernel.
#[test]
fn a_small_hole_through_a_bend_takes_no_more_than_itself() {
    for (t, k, radius, r, at, want) in
        [(1.0, 0.44, 2.0, 0.2, [70.893751, 2.24054487], 8792.425), (3.0, 0.5, 10.0, 0.4, [64.45375, 3.0628779], 24558.625)]
    {
        let mut s = bend_of(t, k, radius);
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": r, "height": radius + t + 40.0, "base": [at[0], at[1], -10], "axis": "Z", "operation": "cut"}),
        );
        assert!((exact_volume(&s) - want).abs() < 0.01, "{} vs {want}", exact_volume(&s));
    }
}

/// Holes straight down through a bend that meet older cuts there (#41632). The first: the last of
/// three holes runs from the bend onto the flat, where both edges of its rim show the one place at
/// which its wall stops leaning. The second: a hole across the strip, 0.189 wide, between two
/// slots, whose walls the slots part, so that no part's outline closes alone. The hole takes every
/// fibre of the sheet (a line square to it through its thickness) that it meets. The volumes are
/// what is left of those fibres, integrated over the bend and the flats apart from the kernel.
#[test]
fn a_hole_through_a_bend_that_meets_older_cuts_there_is_cut() {
    let hole = |x: f64, y: f64, r: f64| ("solid.cylinder", json!({"radius": r, "height": 70, "base": [x, y, -10], "axis": "Z", "operation": "cut"}));
    let slot = |x: f64, length: f64, width: f64| {
        ("solid.box", json!({"corner": [x, -5, -10], "length": length, "width": width, "height": 16, "operation": "cut"}))
    };
    let holes = [hole(253.947, 3.11, 4.102), hole(239.558, 8.302, 5.91), hole(245.548, 8.95, 3.988)];
    let slots = [slot(6.173, 3.661, 18.0), slot(16.971, 5.088, 18.0), slot(8.53, 8.252, 17.5), hole(15.861, 2.393, 2.059)];
    for (size, (t, k, radius), cuts, want) in
        [([400.0, 240.0], (1.0, 0.44, 10.0), &holes[..], 105_410.991), ([100.0, 60.0], (2.0, 0.33, 3.0), &slots[..], 16_587.250)]
    {
        let mut s = session();
        rule(&mut s, "Q", t, k, radius, 0.5);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": size}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"edges": [[size[0] / 2.0, 0, t]], "height": 30}));
        for (command, params) in cuts {
            run(&mut s, command, params.clone());
        }
        // The outlines' curves in the bend are fitted through points, not held exactly.
        assert!((exact_volume(&s) - want).abs() < 0.05, "{} vs {want}", exact_volume(&s));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    }
}

/// #39336: a second hole beside another through a bend, sharing its edge in the flat, was left out
/// without a message, depending on their order. Both are cut in both orders, at the volumes worked
/// out apart from the kernel; the second part is refused in the other order.
#[test]
fn a_second_hole_beside_another_through_a_bend_is_cut_too() {
    let hole = |[x, y, r]: [f64; 3]| json!({"radius": r, "height": 70, "base": [x, y, -10], "axis": "Z", "operation": "cut"});
    let parts = [
        ([1.0, 0.5, 2.0], [[8.677, 0.657, 1.446], [13.785, 0.429, 5.67]], 8394.1189, true),
        ([2.0, 0.44, 3.0], [[22.367, 1.593, 0.709], [24.361, 1.897, 2.592]], 16934.9565, false),
        ([0.8, 0.44, 5.0], [[38.315, -0.139, 3.556], [44.362, 0.688, 5.485]], 6572.5128, true),
    ];
    for ([t, k, radius], holes, want, either) in parts {
        for order in [holes, [holes[1], holes[0]]].into_iter().take(if either { 2 } else { 1 }) {
            let mut s = bend_of(t, k, radius);
            for h in order {
                run(&mut s, "solid.cylinder", hole(h));
            }
            assert!((exact_volume(&s) - want).abs() < 0.01, "{order:?}: {} vs {want}", exact_volume(&s));
        }
    }
}

/// #41033: a hole through a bend that ends at the edge of an older cut there. The cut before it
/// parts the hole's wall in two, or leaves it one of the sheet's faces only. The last part is two
/// holes, the larger one first (#41201). Volumes worked out apart from the kernel.
#[test]
fn a_hole_through_a_bend_at_the_edge_of_an_older_cut_is_cut() {
    let cut =
        |[x0, x1, y0, y1, z]: [f64; 5]| json!({"corner": [x0, y0, -10], "length": x1 - x0, "width": y1 - y0, "height": z + 10.0, "operation": "cut"});
    let hole = |[x, y, r]: [f64; 3]| json!({"radius": r, "height": 70, "base": [x, y, -10], "axis": "Z", "operation": "cut"});
    let parts: [([f64; 3], Vec<[f64; 5]>, Vec<[f64; 3]>, f64); 4] = [
        ([0.8, 0.33, 2.0], vec![[51.147, 69.907, 0.0, 3.8, 35.0], [38.38, 52.859, 0.0, 3.8, 3.8]], vec![[38.38, 0.537, 2.623]], 6395.24),
        ([1.5, 0.33, 5.0], vec![[33.77, 44.532, -5.0, 12.5, 7.5], [19.723, 34.603, -5.0, 12.5, 7.5]], vec![[19.723, 0.172, 3.148]], 12065.83),
        ([3.0, 0.44, 3.0], vec![[43.93, 54.695, -5.0, 8.0, 30.0], [35.475, 46.3, -5.0, 8.0, 5.687]], vec![[40.8875, 2.572, 2.119]], 23920.44),
        ([2.0, 0.44, 3.0], vec![], vec![[24.361, 1.897, 2.592], [22.367, 1.593, 0.709]], 16934.9565),
    ];
    let mut off = Vec::new();
    for (i, ([t, k, radius], boxes, holes, want)) in parts.into_iter().enumerate() {
        let mut s = bend_of(t, k, radius);
        let steps = boxes.into_iter().map(|b| ("solid.box", cut(b))).chain(holes.into_iter().map(|h| ("solid.cylinder", hole(h))));
        let said: Vec<String> = steps.filter_map(|(id, p)| s.execute(id, &p).err().map(|e| e.to_string())).collect();
        if !said.is_empty() || (exact_volume(&s) - want).abs() > 0.05 {
            off.push(format!("part {i}: {} vs {want} {said:?}", exact_volume(&s)));
        }
    }
    assert!(off.is_empty(), "{}", off.join("\n"));
}

/// #38758: two holes inside a bend of radius 10, whose outlines are right but which lost the whole
/// bend as they were cut from the flat, in 0.70.0 too. Refused, or cut right, at 8319.935 mm³
/// (integrated apart from the kernel). `sheet-cut-loses-a-bend-0.70.0.sc` is that part saved by the
/// 0.70.0 release, in three pieces: it opens as saved, says that it came out differently, and Undo
/// shows it with its bend.
#[test]
fn overlapping_holes_inside_a_wide_bend_never_take_the_whole_bend() {
    let mut s = bend_of(1.0, 0.33, 10.0);
    let hole = |x: f64, r: f64| json!({"radius": r, "height": 51, "base": [x, 3.441, -10], "axis": "Z", "operation": "cut"});
    run(&mut s, "solid.cylinder", hole(30.0, 2.19));
    let one = exact_volume(&s);
    let rebuilt = match s.execute("solid.cylinder", &hole(34.945, 2.76)) {
        Ok(_) => 8319.935,
        Err(e) => {
            assert!(e.to_string().contains("would take bend 1"), "{e}");
            one
        }
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-loses-a-bend-0.70.0.sc");
    let mut old = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut old, "doc.open", json!({"path": path}));
    let saved = 6751.0534;
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "opened as saved: {}", exact_volume(&old));
    let said = old.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "kept as saved: {}", exact_volume(&old));
    run(&mut old, "edit.undo", json!({}));
    assert!((exact_volume(&old) - rebuilt).abs() < 0.05, "rebuilt: {} against {rebuilt}", exact_volume(&old));
}

/// A 100 x 60 plate of `t` mm sheet, a flange `high` high along y = 0 (R 2, K 0.44), and the
/// lengths of its flat across the bend: the plate past the bend, the bend, the flange past it.
fn flanged(t: f64, high: f64) -> (Session, [f64; 3]) {
    let mut s = session();
    rule(&mut s, "Q", t, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, t]], "height": high}));
    (s, [58.0 - t, std::f64::consts::FRAC_PI_2 * (2.0 + 0.44 * t), high - 2.0 - t])
}

/// The flat pattern's two sides, the shorter first.
fn flat_sides(s: &mut Session) -> [f64; 2] {
    let size = run(s, "sheet.flat_pattern", json!({}))["flat_size_mm"].clone();
    let (a, b) = (size[0].as_f64().unwrap(), size[1].as_f64().unwrap());
    [a.min(b), a.max(b)]
}

/// Offset Face on a side of a flanged plate moves it in the plane of the sheet, and the flat
/// pattern follows, in and out: the plate's far side, the flange's top edge, and the end that the
/// plate, the bend and the flange share. Folded, the end's area is `t` times the plate and the
/// flange, and the bend's quarter ring.
#[test]
fn the_flat_pattern_follows_a_side_moved_in_the_plane_of_the_sheet() {
    for (t, high) in [(1.0, 15.0), (2.0, 30.0)] {
        let (_, [plate, bend, flange]) = flanged(t, high);
        let end = t * (plate + flange) + std::f64::consts::FRAC_PI_4 * ((2.0 + t) * (2.0 + t) - 4.0);
        for by in [-2.0, -1.0, 0.5, 3.0] {
            let (wide, long) = (plate + bend + flange, 100.0);
            for (face, wide, long, folded) in [
                ([40.0, 60.0, t / 2.0], wide + by, long, long * (end + t * by)),
                ([40.0, t / 2.0, high], wide + by, long, long * (end + t * by)),
                ([100.0, 30.0, t / 2.0], wide, long + by, (long + by) * end),
                ([0.0, t / 2.0, high - 3.0], wide, long + by, (long + by) * end),
            ] {
                let (mut s, _) = flanged(t, high);
                run(&mut s, "solid.offset_face", json!({"faces": [face], "distance": by}));
                let got = flat_sides(&mut s);
                assert!((got[0] - wide.min(long)).abs() < 1e-5 && (got[1] - wide.max(long)).abs() < 1e-5, "{face:?} by {by}: {got:?}");
                assert!((exact_volume(&s) - folded).abs() < 1e-6 * folded, "{face:?} by {by}: {} of {folded}", exact_volume(&s));
            }
        }
    }
}

/// After an end is moved out the sheet is as good as made so: a hole through the new stretch and
/// a second move keep the flat pattern, and it follows an edit of the distance. Both ends moved in
/// one feature do too.
#[test]
fn a_moved_side_can_be_cut_moved_again_and_edited() {
    let (mut s, [plate, bend, flange]) = flanged(2.0, 30.0);
    let wide = plate + bend + flange;
    run(&mut s, "solid.offset_face", json!({"faces": [[100, 30, 1]], "distance": 10, "name": "Out"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10, "base": [105, 30, -4], "axis": "Z", "operation": "cut"}));
    run(&mut s, "solid.offset_face", json!({"faces": [[110, 40, 1], [0, 30, 1]], "distance": 5}));
    let got = flat_sides(&mut s);
    assert!((got[0] - wide).abs() < 1e-5 && (got[1] - 120.0).abs() < 1e-5, "{got:?}");
    run(&mut s, "timeline.edit", json!({"feature": "Out", "set": {"distance": "20"}}));
    let got = flat_sides(&mut s);
    assert!((got[0] - wide).abs() < 1e-5 && (got[1] - 130.0).abs() < 1e-5, "{got:?}");
}

/// A move out of the sheet's plane still leaves a body the flat pattern can't show: refused, as
/// before, never a wrong one.
#[test]
fn a_face_moved_across_the_sheet_still_has_no_flat_pattern() {
    let (mut s, _) = flanged(2.0, 30.0);
    run(&mut s, "solid.offset_face", json!({"faces": [[50, 30, 0]], "distance": 1, "name": "Thick"}));
    let e = s.execute("sheet.flat_pattern", &json!({})).unwrap_err().to_string();
    assert!(e.contains("can't include Thick"), "{e}");
}

/// 0.70.0 kept a chamfer across the thickness of an end that Offset Face had moved, which the sheet
/// has no place for: it stays on the body, as it did, and the flat pattern is refused for it. The
/// chamfer runs along the plate, the bend and the flange on the outside of the end, 0.5 by 0.5 mm.
#[test]
fn a_chamfer_on_a_moved_end_stays_on_the_body() {
    let (mut s, _) = flanged(2.0, 30.0);
    run(&mut s, "solid.offset_face", json!({"faces": [[100, 30, 1]], "distance": 10}));
    let whole = exact_volume(&s);
    run(&mut s, "solid.chamfer", json!({"edges": [[110, 30, 2]], "distance": 0.5, "name": "Bevel"}));
    let off = whole - exact_volume(&s);
    assert!(off > 0.125 * 56.0 - 1e-6 && off < 0.125 * 90.0, "{off}");
    let e = s.execute("sheet.flat_pattern", &json!({})).unwrap_err().to_string();
    assert!(e.contains("can't include Bevel"), "{e}");
}

/// `sheet-side-moved-0.70.0.sc`, saved by 0.70.0: [`flanged`]'s 2 mm plate with its end moved out
/// 10 mm and a hole of radius 3 through it, which left no flat pattern. It opens as saved, and computed
/// again it is the same solid, with its flat pattern.
#[test]
fn a_moved_side_saved_by_0_70_0_opens_as_saved() {
    let (_, [plate, bend, flange]) = flanged(2.0, 30.0);
    let want = 110.0 * (2.0 * (plate + flange) + std::f64::consts::FRAC_PI_4 * 12.0) - PI * 9.0 * 2.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-side-moved-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let right = |s: &Session| assert!((exact_volume(s) - want).abs() < 1e-6 * want, "{} of {want}", exact_volume(s));
    right(&s);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said:?}");
    right(&s);
    run(&mut s, "timeline.compute_all", json!({}));
    right(&s);
    let got = flat_sides(&mut s);
    assert!((got[0] - (plate + bend + flange)).abs() < 1e-5 && (got[1] - 110.0).abs() < 1e-5, "{got:?}");
}

/// A hole leaning by 1 in 2 through a plate whose end was moved stays on the body as cut, as in
/// 0.70.0, and the flat pattern is refused for it: a sheet would have it square to itself. A round
/// tool of radius 2 along (1, 0, 2) takes the ellipse pi * 4 * sqrt(5) / 2 at every height.
#[test]
fn a_leaning_hole_beside_a_moved_end_keeps_its_shape() {
    let (mut s, _) = flanged(2.0, 30.0);
    run(&mut s, "solid.offset_face", json!({"faces": [[100, 30, 1]], "distance": 10}));
    let whole = exact_volume(&s);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2, "height": 40, "base": [60, 30, -15], "axis": [0.5, 0, 1], "operation": "cut", "name": "Leaning"}),
    );
    let off = whole - exact_volume(&s);
    assert!((off - PI * 4.0 * 5f64.sqrt() / 2.0 * 2.0).abs() < 1e-5, "{off}");
    let e = s.execute("sheet.flat_pattern", &json!({})).unwrap_err().to_string();
    assert!(e.contains("can't include Leaning"), "{e}");
}

/// The two pieces' volumes in `a_slanted_split_across_a_bend_loses_nothing`, the smaller first.
fn slanted_pieces() -> [f64; 2] {
    let area = 112.0 + 52.0 + 3.0 * PI;
    let moment = 112.0 * 32.0 + 52.0 + 3.0 * PI * (4.0 - 56.0 / (9.0 * PI));
    let lean = (moment - 30.0 * area) / 3f64.sqrt();
    let (one, other) = (50.0 * area + lean, 50.0 * area - lean);
    [one.min(other), one.max(other)]
}

/// The bodies' volumes, the smallest first.
fn piece_sizes(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let mut got: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    got.sort_by(f64::total_cmp);
    got
}

/// #38785. [`flanged`]'s plate split by an upright plane through (50, 30) that runs across the bend
/// at 30 degrees: the two pieces hold what the whole did, where 0.70.0 squared the first one's end
/// off in the bend and lost 33.1 mm³. The profile is the plate (y 4 to 60, 2 thick), a quarter ring of
/// radii 2 and 4 about (4, 4) and the wall (y 0 to 2, z 4 to 30); at y the plane is at
/// x = 50 - (y - 30) tan 30, so a piece follows from the profile's area and first moment in y.
#[test]
fn a_slanted_split_across_a_bend_loses_nothing() {
    let (mut s, _) = flanged(2.0, 30.0);
    run(&mut s, "solid.split_body", json!({"body": "Plate", "plane": {"origin": [50, 30, 0], "normal": [0.75_f64.sqrt(), 0.5, 0]}, "name": "Slant"}));
    let (got, want) = (piece_sizes(&mut s), slanted_pieces());
    assert!(got.len() == 2 && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6 * w), "{got:?} of {want:?}");
    let e = s.execute("sheet.flat_pattern", &json!({"body": "Plate"})).unwrap_err().to_string();
    assert!(e.contains("can't include Slant"), "{e}");
}

/// A split square to the bend still leaves two sheets, each with its flat pattern.
#[test]
fn a_square_split_across_a_bend_keeps_both_flat_patterns() {
    let (mut s, [plate, bend, flange]) = flanged(2.0, 30.0);
    run(&mut s, "solid.split_body", json!({"body": "Plate", "plane": {"origin": [40, 30, 0], "normal": [1, 0, 0]}}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let names: Vec<String> = m["bodies"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names.len(), 2, "{m}");
    let mut wide: Vec<f64> = Vec::new();
    for name in names {
        let flat = run(&mut s, "sheet.flat_pattern", json!({"body": name}));
        let size: Vec<f64> = flat["flat_size_mm"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        assert!((size[1] - (plate + bend + flange)).abs() < 1e-5, "{size:?}");
        wide.push(size[0]);
    }
    wide.sort_by(f64::total_cmp);
    assert!((wide[0] - 40.0).abs() < 1e-5 && (wide[1] - 60.0).abs() < 1e-5, "{wide:?}");
}

/// `sheet-slanted-split-0.70.0.sc`, the part of `a_slanted_split_across_a_bend_loses_nothing` as
/// 0.70.0 saved it, 33.1 mm³ short. It opens as saved and says that it came out differently; Undo
/// shows the rebuilt pieces, which are whole.
#[test]
fn a_slanted_split_saved_by_0_70_0_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-slanted-split-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let want = slanted_pieces();
    let short = |s: &mut Session| want.iter().sum::<f64>() - piece_sizes(s).iter().sum::<f64>();
    assert!((short(&mut s) - 33.102).abs() < 1e-3, "{}", short(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((short(&mut s) - 33.102).abs() < 1e-3, "{}", short(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let got = piece_sizes(&mut s);
    assert!(got.len() == 2 && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6 * w), "{got:?} of {want:?}");
}

/// How many faces of the plate's body lie square to X at `x`.
fn faces_at_x(s: &Session, x: f64) -> usize {
    let state = s.model.state();
    let b = &state.bodies.iter().find(|b| b.name == "Plate").unwrap().body;
    (0..b.face_count())
        .filter(|&f| match solidcraft_kernel::face_surface(b, f) {
            Some(solidcraft_kernel::FaceSurface::Plane { normal, point }) => normal.vec().x.abs() > 0.999 && (point.x - x).abs() < 1e-6,
            _ => false,
        })
        .count()
}

/// The end the plate, the bend and the flange share stays one face on the body when Offset Face moves
/// it, and after a hole, so that a later step still picks it whole, while the flat pattern follows
/// both. All its edges round by 0.4: (1 - pi / 4) r^2 along each, twice the strip's middle line and
/// twice its thickness, which the flat pattern can't show.
#[test]
fn a_moved_end_stays_one_face_and_has_its_flat_pattern() {
    for by in [-1.0, 10.0] {
        let (mut s, [plate, bend, flange]) = flanged(2.0, 30.0);
        let end = 100.0 + by;
        run(&mut s, "solid.offset_face", json!({"faces": [[100, 30, 1]], "distance": by}));
        assert_eq!(faces_at_x(&s, end), 1, "moved by {by}");
        run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10, "base": [90, 30, -4], "axis": "Z", "operation": "cut"}));
        assert_eq!(faces_at_x(&s, end), 1, "moved by {by}, with a hole");
        let got = flat_sides(&mut s);
        assert!((got[0] - (plate + bend + flange)).abs() < 1e-5 && (got[1] - end).abs() < 1e-5, "{by}: {got:?}");
        let whole = exact_volume(&s);
        run(&mut s, "solid.fillet", json!({"faces": [[end, 30, 1]], "radius": 0.4, "name": "Soft"}));
        let middle = plate + flange + std::f64::consts::FRAC_PI_2 * 3.0;
        let want = (1.0 - std::f64::consts::FRAC_PI_4) * 0.16 * 2.0 * (middle + 2.0);
        let off = whole - exact_volume(&s);
        assert!((off - want).abs() < 0.05 * want, "{by}: the rounds take {off}, not {want}");
        let e = s.execute("sheet.flat_pattern", &json!({})).unwrap_err().to_string();
        assert!(e.contains("can't include Soft"), "{e}");
    }
}

/// Two sides that share a corner, moved in one Offset Face or one after the other: the sheet's faces
/// have the same names once a flange builds the body from it again.
#[test]
fn two_sides_moved_together_keep_the_names_they_get_moved_apart() {
    let names = |moves: &[Value]| {
        let mut s = session();
        rule(&mut s, "Q", 2.0, 0.44, 2.0, 0.5);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
        for faces in moves {
            run(&mut s, "solid.offset_face", json!({"faces": faces, "distance": 1}));
        }
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20}));
        let state = s.model.state();
        // The flange's own faces are named by its number, which counts the moves before it.
        let flange = format!("F{}:", 3 + moves.len());
        let mut names: Vec<String> = solidcraft_doc::naming::face_names(state.bodies.iter().find(|b| b.name == "Plate").unwrap())
            .iter()
            .map(|n| n.replace(&flange, "flange:"))
            .collect();
        names.sort();
        names
    };
    let apart = names(&[json!([[100, 30, 1]]), json!([[50, 60, 1]])]);
    assert_eq!(names(&[json!([[100, 30, 1], [50, 60, 1]])]), apart);
    assert_eq!(names(&[]), apart, "as if they had not moved");
}

/// A plate 87.534 x 55.655 x 2 with a flange on each long side, whose end at x = 87.534 is moved in
/// by 1.386 and then again by 0.884. The first move edited, the body is the profile times what both
/// leave of the length, and so is the flat pattern. Edited to 2.122, the second move no longer finds
/// its face, as before a moved side had a flat pattern: it is named, and the body is without it.
#[test]
fn the_first_of_two_moves_of_an_end_can_be_edited() {
    let mut s = session();
    rule(&mut s, "Q", 2.0, 0.5, 3.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [87.534, 55.655]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[43.767, 0, 2]], "height": 16.287}));
    run(&mut s, "sheet.flange", json!({"edges": [[43.767, 55.655, 2]], "height": 12.572}));
    let profile = exact_volume(&s) / 87.534;
    run(&mut s, "solid.offset_face", json!({"faces": [[87.534, 27.8275, 1]], "distance": -1.386, "name": "Move"}));
    run(&mut s, "solid.offset_face", json!({"faces": [[86.148, 27.8275, 1]], "distance": -0.884, "name": "Again"}));
    for by in [2.27, 2.122, 1.0, 1.386] {
        let r = run(&mut s, "timeline.edit", json!({"feature": "Move", "set": {"distance": -by}}));
        let failing = r["failing"].as_array().cloned().unwrap_or_default();
        let lost = failing.iter().any(|f| f["feature"] == "Again");
        assert!(!lost || by == 2.122, "{by}: {r}");
        let long = 87.534 - by - if lost { 0.0 } else { 0.884 };
        assert!((exact_volume(&s) - profile * long).abs() < 1e-6 * profile * long, "{by}: {} of {}", exact_volume(&s), profile * long);
        assert!((flat_sides(&mut s)[1] - long).abs() < 1e-5, "{by}");
    }
}

/// A perforated sheet has the holes it was made with when a side of it is moved out: the sheet
/// doesn't follow the move, so its flat pattern is refused. The plate is 100 x 60 x 3, its 1 mm
/// margin and 10 mm grid of 2 mm holes give 16 more in the 20 mm added at x = 100.
#[test]
fn a_perforated_sheet_gains_no_holes_when_its_side_is_moved() {
    for perforated in [false, true] {
        let mut s = session();
        rule(&mut s, "Q", 3.0, 0.44, 2.0, 0.5);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 3]], "height": 30, "angle": "35 deg"}));
        if perforated {
            run(&mut s, "sheet.perforate", json!({"diameter": 2, "pitch": 10, "margin": 1, "pattern": "square"}));
        }
        let total = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let (body, all) = (exact_volume(&s), total(&mut s));
        assert_eq!(perforated, body - all > 1.0, "the holes come off the measure: {body}, {all}");
        run(&mut s, "solid.offset_face", json!({"faces": [[100, 30, 1.5]], "distance": 20}));
        let grown = body * 0.2;
        assert!((exact_volume(&s) - body - grown).abs() < 1e-6 * body);
        assert!((total(&mut s) - all - grown).abs() < 1e-6 * body, "{} vs {}", total(&mut s), all + grown);
        assert_eq!(s.execute("sheet.flat_pattern", &json!({})).is_err(), perforated);
    }
}

/// `sheet-perforated-side-moved-*.sc`, saved by 0.71.0 and 0.72.0: the perforated plate above with
/// its side moved out 20 mm. It opens with the holes it was made with, and has the same when
/// computed again and when the move is edited: 2 mm more adds the plate's section over 2 mm.
#[test]
fn a_saved_perforated_sheet_with_a_moved_side_gains_no_holes() {
    let total = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    for release in ["0.71.0", "0.72.0"] {
        let file = format!("src/tests/fixtures/sheet-perforated-side-moved-{release}.sc");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let saved = 31280.632323;
        assert!((total(&mut s) - saved).abs() < 1e-3, "{release}: {}", total(&mut s));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{release}: {said:?}");
        run(&mut s, "timeline.compute_all", json!({}));
        assert!((total(&mut s) - saved).abs() < 1e-3, "{release}, computed: {}", total(&mut s));
        let section = exact_volume(&s) / 120.0;
        run(&mut s, "timeline.edit", json!({"feature": "Move", "set": {"distance": 22}}));
        assert!((total(&mut s) - saved - 2.0 * section).abs() < 1e-3, "{release}, edited: {}", total(&mut s));
    }
}

/// #39520: a box that takes a whole bend and ends exactly where the bend does, `radius + t` from
/// the corner, takes no more than the bend. The bend came back whole, without a message. What is
/// left is the flat of the plate and of the flange, 100 long and `t` thick: 60 and 30 less where
/// the bend ends, and less what a box goes past it on one side.
#[test]
fn a_cut_that_ends_where_a_bend_does_takes_the_bend() {
    // (The last bend ends at no round number: there its end is read a rounding inside it or out.)
    for (t, k, radius) in [(3.0, 0.44, 1.0), (1.0, 0.44, 10.0), (2.057254237, 0.33, 3.189016338)] {
        let end = radius + t;
        let left = 100.0 * t * (60.0 - end + 30.0 - end);
        let cut = |s: &mut Session, x: f64, length: f64, y: f64, z: f64| {
            run(s, "solid.box", json!({"corner": [x, -5, -5], "length": length, "width": y + 5.0, "height": z + 5.0, "operation": "cut"}));
        };
        let near = |s: &Session, want: f64, what: &str| {
            let v = exact_volume(s);
            assert!((v - want).abs() < 1e-6 * want, "{what}, {t} thick, radius {radius}: {v} vs {want}");
        };

        let mut s = bend_of(t, k, radius);
        cut(&mut s, -5.0, 110.0, end, end);
        near(&s, left, "ending with the bend");
        run(&mut s, "sheet.unfold", json!({}));
        near(&s, left, "unfolded");
        run(&mut s, "sheet.refold", json!({}));
        near(&s, left, "refolded");

        // 1 mm into the plate, or into the flange, and ending with the bend on the other side.
        for (y, z) in [(end + 1.0, end), (end, end + 1.0)] {
            let mut s = bend_of(t, k, radius);
            cut(&mut s, -5.0, 110.0, y, z);
            near(&s, left - 100.0 * t, "past the bend on one side");
        }
    }

    // One half of the bend, whose end is a wall across it, and then the other half.
    let mut s = bend_of(1.0, 0.44, 10.0);
    for (x, want) in [(-5.0, 6800.0 + 50.0 * PI / 4.0 * 21.0), (50.0, 6800.0)] {
        run(&mut s, "solid.box", json!({"corner": [x, -5, -5], "length": 55, "width": 16, "height": 16, "operation": "cut"}));
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "from x = {x}: {} vs {want}", exact_volume(&s));
    }
}

/// #43023: on a sheet with a flange on two sides, set back from the ends with torn reliefs, a cut
/// off one corner and then one off the other take what each box and the sheet share: the flat strip
/// beside a flange, 1 thick, and of the second flange its last 0.5. The second cut took the whole bend
/// of the first flange with it, or was refused.
#[test]
fn a_corner_cut_beside_a_torn_relief_leaves_the_bend() {
    let corner = |s: &mut Session, x: f64, y: f64| {
        let y = if y > 25.0 { json!([x, y, -1]) } else { json!([x, y - 20.0, -1]) };
        run(s, "solid.box", json!({"corner": y, "length": 20, "width": 20, "height": 20, "operation": "cut"}));
    };
    for (wide, back) in [(80.0, 4.0), (90.0, 10.0)] {
        let mut s = session();
        rule(&mut s, "Q", 1.0, 0.44, 1.0, 0.5);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [wide, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
        for y in [50.0, 0.0] {
            let edge = json!([[wide / 2.0, y, 1]]);
            run(
                &mut s,
                "sheet.flange",
                json!({"type": "edge", "edges": edge, "height": 10, "start_setback": back, "end_setback": back, "bend_relief_shape": "tear"}),
            );
        }
        // The first box takes a rectangle of the strip beside a flange, clear of the flange's end.
        // The second takes the other strip whole, 6 deep, and 0.5 off the flange beside it: 4 of the
        // plate, the bend's quarter ring between radius 1 and 2, and 8 of the wall past the bend.
        let whole = exact_volume(&s);
        let (first, second) = (wide - back + 0.5, wide - back - 0.5);
        corner(&mut s, first, 44.0);
        let one = whole - (wide - first) * 6.0;
        assert!((exact_volume(&s) - one).abs() < 1e-6, "{wide} wide, set back {back}, one: {} vs {one}", exact_volume(&s));
        corner(&mut s, second, 6.0);
        let two = one - back * 6.0 - 0.5 * (4.0 + PI / 4.0 * 3.0 + 8.0);
        assert!((exact_volume(&s) - two).abs() < 1e-6, "{wide} wide, set back {back}, two: {} vs {two}", exact_volume(&s));
    }

    // The second corner in one cut with a window of 40 by 26 in the plate, which weighs far more
    // than a bend: there how much the cut took does not tell that the bend stayed.
    let mut s = session();
    rule(&mut s, "Q", 1.0, 0.44, 1.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    for y in [50.0, 0.0] {
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [[40, y, 1]], "height": 10, "start_setback": 4, "end_setback": 4, "bend_relief_shape": "tear"}),
        );
    }
    let whole = exact_volume(&s);
    corner(&mut s, 76.5, 44.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Both"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [75.5, -10], "p1": [90, 6]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 12], "p1": [60, 38]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Both", "distance": 20, "operation": "cut"}));
    let left = whole - 3.5 * 6.0 - 4.0 * 6.0 - 0.5 * (4.0 + PI / 4.0 * 3.0 + 8.0) - 40.0 * 26.0;
    assert!((exact_volume(&s) - left).abs() < 1e-6, "with a window: {} vs {left}", exact_volume(&s));
}

/// `sheet-corners-beside-torn-reliefs-0.75.0.sc` is the part of #43023 as the 0.75.0 release saved
/// it, without the bend of the other flange, which its second cut took (72 mm of the quarter ring
/// between radius 1 and 2): it opens as saved, says that it came out differently, and Undo shows it
/// with the bend.
#[test]
fn a_design_saved_without_the_bend_a_corner_cut_took_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-corners-beside-torn-reliefs-0.75.0.sc");
    let mut old = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut old, "doc.open", json!({"path": path}));
    // The plate, 80 by 50, is flat to 2 from its long edges and out to them for 4 at either end of
    // the flanges; each flange, 72 long, stands 8 past its bend. The first box takes 3.5 by 6.04 of
    // the plate's corner. The second takes 4 by 6.04 of the other one, and 0.5 off the plate, the
    // bend and the flange beside it.
    let ring = PI / 4.0 * 3.0;
    let whole = 80.0 * 46.0 + 4.0 * 4.0 * 2.0 + 2.0 * 72.0 * (8.0 + ring);
    let rebuilt = whole - 3.5 * 6.04 - 4.0 * 6.04 - 0.5 * (6.04 - 2.0 + 8.0 + ring);
    let saved = rebuilt - 72.0 * ring;
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "opened as saved: {}", exact_volume(&old));
    let said = old.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "kept as saved: {}", exact_volume(&old));
    run(&mut old, "edit.undo", json!({}));
    assert!((exact_volume(&old) - rebuilt).abs() < 1e-3, "rebuilt: {}", exact_volume(&old));
}

/// `sheet-cut-flush-with-a-bend-0.71.0.sc` is the part of #39520 as the 0.71.0 release saved it,
/// its bend still there after the cut that took it (100 mm of the quarter ring between radius 1 and
/// 4): it opens as saved, says that it came out differently, and Undo shows it without the bend.
#[test]
fn a_design_saved_with_a_bend_its_cut_took_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-cut-flush-with-a-bend-0.71.0.sc");
    let mut old = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut old, "doc.open", json!({"path": path}));
    let saved = 24600.0 + 100.0 * PI / 4.0 * 15.0;
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "opened as saved: {}", exact_volume(&old));
    let said = old.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((exact_volume(&old) - saved).abs() < 1e-3, "kept as saved: {}", exact_volume(&old));
    run(&mut old, "edit.undo", json!({}));
    assert!((exact_volume(&old) - 24600.0).abs() < 1e-3, "rebuilt: {}", exact_volume(&old));
}

/// #42830: a thin extrude along an open line, joined to or cut from a sheet made from surfaces, was
/// refused with "has no closed profiles", as if `thin` had not been given: the sheet's join and cut
/// readers took the sketch's closed profiles. It is built, as on a solid.
#[test]
fn a_thin_extrude_along_an_open_line_joins_and_cuts_a_sheet() {
    for operation in ["join", "cut"] {
        let mut s = plate();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wall line"}));
        run(&mut s, "sketch.line", json!({"points": [[30, 30], [70, 30]], "closed": false}));
        run(&mut s, "sketch.finish", json!({}));
        let p = json!({"sketch": "Wall line", "operation": operation, "thin": true, "thickness": "2 mm", "side": "center", "distance": 10});
        let before = exact_volume(&s);
        run(&mut s, "solid.extrude", p);
        // A wall 40 x 2 x 10 from the underside of the 2 mm sheet: 8 mm of it stands above.
        let want = before + if operation == "join" { 640.0 } else { -160.0 };
        assert!((exact_volume(&s) - want).abs() < 1e-3, "{operation}: {} vs {want}", exact_volume(&s));
    }
}

/// #42830: a thin cut along a closed profile takes its wall from the sheet, not the whole inside.
#[test]
fn a_thin_cut_along_a_closed_profile_takes_only_its_wall_from_a_sheet() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 90, "width": 60, "height": T, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [45, 30, T]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [11, 11], "p1": [79, 49]}));
    run(&mut s, "sketch.finish", json!({}));
    let p = json!({"sketch": "Frame", "operation": "cut", "thin": true, "thickness": "2 mm", "side": "center", "distance": 10});
    run(&mut s, "solid.extrude", p);
    let want = (90.0 * 60.0 - (70.0 * 40.0 - 66.0 * 36.0)) * T;
    assert!((exact_volume(&s) - want).abs() < 1e-3, "{} vs {want}", exact_volume(&s));
}

/// #41748: two holes that overlap, both straight down through one bend, were refused at the second
/// one: where their outlines cross next to a corner, the joined outline had an edge too short to be
/// one, or stood open by a hair. The issue's sixteen pairs, with the volumes it gives, and two whose
/// outline stood open by a little less than the sew joins, which the bend's outside stretches past
/// it. All are worked out apart from the kernel: a hole takes, at each depth of the plate and the
/// flange and at each angle round the bend, the widest strip it reaches within the thickness. (The
/// outline on a bend is a curve through points: one hole alone is up to 0.09 mm³ off on the plate
/// 400 mm wide, so the margin goes with the plate's width.) Then four rows of three holes, cut from
/// the middle one: at the third, the outlines are joined two by two, and the first two's stood open
/// for the join with the third. These weigh up to 0.24 mm³ less than worked out, as they do where the
/// second and third hole change places.
#[test]
fn holes_that_overlap_through_a_bend_are_all_cut() {
    // The plate's size, its thickness, bend radius and K, the holes (x, y, radius), what is left.
    type Plate = ([f64; 2], [f64; 3], &'static [[f64; 3]], f64);
    let plates: [Plate; 22] = [
        ([100.0, 60.0], [1.0, 5.0, 0.5], &[[57.14, 3.6532, 0.6998], [58.6369, 4.0183, 1.015]], 8657.344),
        ([100.0, 60.0], [1.5, 2.0, 0.5], &[[59.47, 3.1539, 0.8944], [58.1237, 3.0738, 1.245]], 13084.501),
        ([20.0, 20.0], [0.8, 1.0, 0.33], &[[7.25, 2.4208, 1.4265], [5.5924, 2.4208, 1.3259]], 768.345),
        ([400.0, 240.0], [3.0, 10.0, 0.44], &[[175.84, 5.6908, 7.6194], [182.7026, 6.6332, 3.259]], 312918.638),
        ([20.0, 20.0], [1.0, 1.0, 0.33], &[[11.276, 1.5062, 0.6677], [12.1954, 1.5062, 0.6677]], 913.251),
        ([20.0, 20.0], [1.0, 2.0, 0.33], &[[7.444, 2.4765, 0.3429], [7.9488, 2.37, 0.3429]], 957.494),
        ([20.0, 20.0], [0.8, 2.0, 0.33], &[[8.35, 1.1132, 1.5702], [6.9917, 1.2633, 0.4751]], 694.920),
        ([400.0, 240.0], [1.0, 5.0, 0.44], &[[222.36, 8.5459, 9.4421], [235.6045, 11.3505, 9.4421]], 105829.484),
        ([20.0, 20.0], [0.5, 2.0, 0.44], &[[7.368, 1.4603, 1.3738], [5.695, 1.4603, 0.7274]], 452.879),
        ([20.0, 20.0], [0.5, 1.0, 0.33], &[[11.166, 1.42, 0.9306], [12.8379, 1.4863, 0.9306]], 482.162),
        ([20.0, 20.0], [0.8, 0.5, 0.44], &[[7.58, 0.7072, 1.6657], [5.2796, 0.7072, 0.6673]], 667.516),
        ([20.0, 20.0], [0.5, 2.0, 0.44], &[[10.008, 2.6849, 0.7395], [11.3181, 2.6849, 1.0694]], 482.756),
        ([20.0, 20.0], [0.8, 1.0, 0.33], &[[7.418, 0.5009, 0.3062], [8.0954, 0.7578, 0.5743]], 740.414),
        ([400.0, 240.0], [5.0, 10.0, 0.33], &[[224.76, 5.947, 1.5562], [221.9221, 6.6508, 1.5562]], 518747.549),
        ([100.0, 60.0], [1.0, 10.0, 0.33], &[[38.29, 9.6306, 1.0346], [40.1916, 9.2004, 1.0346]], 8441.948),
        ([20.0, 20.0], [0.5, 1.0, 0.44], &[[7.276, 1.9029, 1.5862], [10.3205, 1.9029, 1.5862]], 437.837),
        ([100.0, 60.0], [2.0, 2.0, 0.5], &[[63.598, 2.5719, 0.5606], [64.12, 2.8504, 0.5606]], 17333.160),
        ([20.0, 20.0], [0.8, 1.0, 0.33], &[[9.087, 1.1364, 0.1455], [9.2168, 1.1364, 0.1455]], 777.303),
        ([100.0, 60.0], [1.0, 10.0, 0.44], &[[56.086, 8.3626, 8.6088], [71.0556, 8.3626, 6.7023], [44.5508, 8.3626, 5.7071]], 7710.431),
        ([400.0, 240.0], [1.0, 10.0, 0.33], &[[250.566, 5.2725, 7.9484], [262.6125, 2.2795, 6.5392], [237.5528, 5.2725, 9.7531]], 104335.764),
        ([400.0, 240.0], [1.0, 10.0, 0.33], &[[200.92, 5.2728, 9.7479], [214.3975, 5.2728, 4.4292], [185.8935, 5.2728, 8.6548]], 104459.338),
        ([20.0, 20.0], [0.5, 2.0, 0.33], &[[10.306, 1.5901, 1.0037], [12.6961, 1.5901, 1.4877], [8.322, 1.5901, 1.2227]], 431.487),
    ];
    for ([wide, long], [t, radius, k], holes, want) in plates {
        let mut s = session();
        rule(&mut s, "Q", t, k, radius, t / 4.0);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [wide, long]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
        run(&mut s, "sheet.flange", json!({"edges": [[wide / 2.0, 0, t]], "height": 30}));
        for &[x, y, r] in holes {
            run(&mut s, "solid.cylinder", json!({"radius": r, "height": 70, "base": [x, y, -10], "axis": [0, 0, 1], "operation": "cut"}));
        }
        let margin = if holes.len() == 3 { (0.001 * wide).max(0.07) } else { 0.001 * wide };
        let near = |s: &Session, what: &str| {
            let got = exact_volume(s);
            assert!((got - want).abs() < margin, "{holes:?} {what}: {got} vs {want}");
        };
        near(&s, "cut");
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "sheet.refold", json!({}));
        near(&s, "refolded");
    }
}

/// #41748, another way to the same message: one cut whose outline has an arc of radius 30 tangent to
/// the wall's top end and to a line leaning 15 degrees. The arc's end just past the wall's left a
/// piece in the cut's outline too short to be an edge. The part is an L, 200 by 100 outside and 120
/// long, 1 thick, its bend of radius 1 to 2; the cut takes a strip from the end z = 0, whose width
/// grows with the height. In the plate and round the bend it is as wide as at the highest point
/// within the thickness.
#[test]
fn a_cut_whose_arc_is_tangent_to_a_walls_end_is_cut() {
    let mut s = session();
    let set = json!({"name": "R", "thickness": 1, "bend_radius": 1, "k_factor": 0.4, "active": true});
    run(&mut s, "sheet.manage_rules", set);
    run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [200, 0], [200, 100]]}));
    run(&mut s, "sketch.finish", json!({}));
    let contour = json!({"type": "contour", "sketch": "S", "curves": ["l1", "l2"], "distance": 120, "orientation": "side2", "body_name": "Plate"});
    run(&mut s, "sheet.flange", contour);
    run(&mut s, "sketch.create", json!({"name": "T", "plane": {"origin": [200, 0, 0], "x_dir": [0, 0, -1], "y_dir": [0, 1, 0]}}));
    let (touch, foot) = ([-51.022225211, 77.764571353], [0.0, -112.652965451]);
    run(&mut s, "sketch.arc.center_point", json!({"center": [-80, 70], "start": touch, "end": [-80, 100], "clockwise": false}));
    for points in [[foot, touch], [[-80.0, 100.0], [0.0, 100.0]], [[0.0, 100.0], foot]] {
        run(&mut s, "sketch.line", json!({"points": points}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "T", "operation": "cut", "through_all": true, "direction": "negative"}));

    let lean = (PI / 12.0).det_tan();
    let wide = |y: f64| lean * (y - foot[1]);
    let bend = PI / 4.0 * 3.0;
    let whole = (198.0 + 98.0 + bend) * 120.0;
    // Round the bend the highest point is on its inside, 2 - cos(angle) up.
    let below = 198.0 * wide(1.0) + bend * wide(2.0 - 2.0 / PI);
    let line = (wide(2.0) + wide(touch[1])) / 2.0 * (touch[1] - 2.0);
    // From 15 degrees round the arc to its top, 80 - 30 cos(angle) wide.
    let arc = 80.0 * (100.0 - touch[1]) - 900.0 * (PI * 5.0 / 24.0 - 0.125);
    let want = whole - below - line - arc;
    assert!((want - 25302.110).abs() < 1e-3, "{want}");
    assert!((exact_volume(&s) - want).abs() < 0.001, "{} vs {want}", exact_volume(&s));
}

/// #42424: an L, shortened by a cut across its bend, a flange on the cut edge and a flange on the
/// end of that one. Laid flat the second reaches over what the cut took, and was clipped or lost.
#[test]
fn a_flange_on_a_flange_on_a_cut_edge_is_whole() {
    for cut in [5.0, 25.0, 30.0] {
        let mut s = session();
        rule(&mut s, "R", 1.0, 0.3, 1.0, 0.5);
        run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}}));
        run(&mut s, "sketch.line", json!({"points": [[0, 30], [0, 0], [100, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "contour", "sketch": "S", "curves": ["l1", "l2"], "distance": "100 mm", "orientation": "side1", "name": "Base"}),
        );
        run(&mut s, "sketch.create", json!({"name": "C", "plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[-5, -5], [105, -5], [105, cut], [-5, cut]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "C", "operation": "cut", "through_all": true, "through_all2": true, "name": "Cut"}));
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [[50, cut, -1]], "angle": "90 deg", "height": "20 mm", "position": "inside", "start_setback": "20 mm", "end_setback": "20 mm", "name": "F1"}),
        );
        let volume = |s: &Session| solidcraft_kernel::measure_mass(&s.model.state().bodies[0].body).map_or(f64::NAN, |m| m.volume);
        let before = volume(&s);
        run(
            &mut s,
            "sheet.flange",
            json!({"type": "edge", "edges": [[50, cut, -20]], "angle": "90 deg", "height": "12 mm", "position": "inside", "name": "F2"}),
        );
        let added = volume(&s) - before;
        assert!((added - 611.02).abs() < 0.05, "cut to {cut}: F2 adds {added}");
    }
}

/// A plate 80 x 50, `t` thick, with a flange 14 high at `angle` on its edges y = 50 and y = 0,
/// each set back 4 at both ends with a torn relief: the bends run from x = 4 to x = 76, their ends
/// on the sides of the strips of plate beside them.
fn torn_flanges(t: f64, radius: f64, angle: f64) -> Session {
    let mut s = session();
    rule(&mut s, "Q", t, 0.44, radius, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    for y in [50, 0] {
        run(
            &mut s,
            "sheet.flange",
            json!({"edges": [[40, y, t]], "height": 14, "angle": angle, "start_setback": 4, "end_setback": 4, "bend_relief_shape": "tear"}),
        );
    }
    s
}

/// #43023: a second corner cut off a sheet whose bends end at torn reliefs took the whole bend of
/// the other flange as well, or was refused for it. The first cut leaves a strip of plate beside
/// its bend's end. What each box takes, by hand: `4.5 x 20` of plate less the part of it the bend
/// stands in for, with the 4 mm of plate beside the bend, and the last 0.5 mm of bend and flange.
#[test]
fn a_cut_leaves_a_bend_standing_at_a_torn_relief() {
    let cut = |s: &mut Session, corner: [f64; 3], size: [f64; 3]| {
        run(s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "cut"}));
    };
    for angle in [60.0, 90.0, 120.0_f64] {
        for (t, radius) in [(1.0, 0.05), (1.0, 0.12), (1.0, 0.5), (1.0, 1.0), (1.0, 1.5), (2.0, 2.0)] {
            let half = (angle / 2.0).to_radians();
            // From the plate's edge to the bend, and from the flange's virtual corner to it.
            let back = (radius + t) * half.det_tan();
            let ring = half * t * (2.0 * radius + t);
            // The second cut: through the end of the flange too, or through the plate alone.
            for (x, flange) in [(75.5, true), (77.0, false)] {
                let what = format!("{angle} degrees, {t} thick, radius {radius}, from x = {x}");
                let mut s = torn_flanges(t, radius, angle);
                let v0 = exact_volume(&s);
                cut(&mut s, [76.5, 30.0, -5.0], [8.5, 45.0, 30.0]);
                let v1 = exact_volume(&s);
                assert!((v0 - v1 - 3.5 * 20.0 * t).abs() < 1e-3, "{what}: the first cut took {}", v0 - v1);
                cut(&mut s, [x, -25.0, -5.0], [85.0 - x, 45.0, 30.0]);
                let taken = v1 - exact_volume(&s);
                let want = if flange { t * (4.5 * (20.0 - back) + 4.0 * back + 0.5 * (14.0 - back)) + 0.5 * ring } else { 3.0 * 20.0 * t };
                assert!((taken - want).abs() < 1e-3, "{what}: the second cut took {taken} vs {want}");
            }
        }
    }
}

/// The other way round (#39520 at a torn relief): a box that takes a whole bend and ends where the
/// bend does takes it, however small the bend's radius: the bend, and as much of the plate beside
/// it as is there, 8 mm of its length, or 4.5 with one corner cut to x = 76.5 before.
#[test]
fn a_cut_that_ends_with_a_bend_at_a_torn_relief_takes_the_bend() {
    for radius in [0.5, 1.0, 1.5] {
        for corner in [false, true] {
            let end = radius + 1.0;
            let mut s = torn_flanges(1.0, radius, 90.0);
            if corner {
                run(&mut s, "solid.box", json!({"corner": [76.5, 30, -5], "length": 8.5, "width": 45, "height": 30, "operation": "cut"}));
            }
            let before = exact_volume(&s);
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-5, 50.0 - end, -5], "length": 90, "width": end + 5.0, "height": end + 5.0, "operation": "cut"}),
            );
            let want = 72.0 * PI / 4.0 * (end * end - radius * radius) + if corner { 4.5 } else { 8.0 } * end;
            let taken = before - exact_volume(&s);
            assert!((taken - want).abs() < 1e-3, "radius {radius}, corner {corner}: took {taken} vs {want}");
        }
    }
}

/// The plate of [`plate`], drawn as a base flange.
fn base_plate() -> Session {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    s
}

/// #42939: a slot inside a frame was lost, without a message, when one cut took both: the piece
/// inside the frame came back whole. So was everything inside the outer one of two frames, one in
/// the other. Areas by hand: the frame 80 x 40 less 74 x 34, the one inside it 60 x 20 less
/// 56 x 16, the slot 40 x 3, a notch 5 x 4 in the plate's edge.
#[test]
fn a_slot_inside_a_cut_frame_is_cut_with_it() {
    type Rect = [[f64; 2]; 2];
    let frame: [Rect; 2] = [[[10.0, 10.0], [90.0, 50.0]], [[13.0, 13.0], [87.0, 47.0]]];
    let inner: [Rect; 2] = [[[20.0, 20.0], [80.0, 40.0]], [[22.0, 22.0], [78.0, 38.0]]];
    let slot: Rect = [[30.0, 28.0], [70.0, 31.0]];
    let notch: Rect = [[-5.0, 20.0], [5.0, 24.0]];
    let cases: [(&str, Vec<Rect>, f64); 6] = [
        ("a slot in a frame", vec![frame[0], frame[1], slot], 684.0 + 120.0),
        ("the slot drawn first", vec![slot, frame[0], frame[1]], 684.0 + 120.0),
        ("a slot in a frame in a frame", vec![frame[0], frame[1], inner[0], inner[1], slot], 684.0 + 304.0 + 120.0),
        ("a slot in a frame, and a notch", vec![frame[0], frame[1], slot, notch], 684.0 + 120.0 + 20.0),
        ("a frame alone", frame.to_vec(), 684.0),
        ("a slot alone", vec![slot], 120.0),
    ];
    let cut = |s: &mut Session, rects: &[Rect]| {
        run(s, "sketch.create", json!({"plane": "XY", "offset": -1, "name": "Cut"}));
        for [p0, p1] in rects {
            run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        }
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Cut", "distance": 4, "operation": "cut"}));
    };
    for (sheet, made) in [("converted", plate as fn() -> Session), ("a base flange", base_plate)] {
        for (what, rects, area) in &cases {
            let mut s = made();
            cut(&mut s, rects);
            let want = 12000.0 - area * T;
            assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{sheet}, {what}: {} vs {want}", exact_volume(&s));
            // Cut in the flat, and folded again.
            let mut s = made();
            run(&mut s, "sheet.flange", json!({"edges": [[100, 30, T]], "height": 20}));
            let want = exact_volume(&s) - area * T;
            run(&mut s, "sheet.unfold", json!({}));
            cut(&mut s, rects);
            run(&mut s, "sheet.refold", json!({}));
            assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{sheet}, {what}, unfolded: {} vs {want}", exact_volume(&s));
        }
        // The frame and the slot as bodies that one Combine cuts with.
        let mut s = made();
        run(&mut s, "solid.box", json!({"corner": [10, 10, -1], "length": 80, "width": 40, "height": 4, "operation": "new", "body_name": "Frame"}));
        run(&mut s, "solid.box", json!({"corner": [13, 13, -1], "length": 74, "width": 34, "height": 4, "operation": "cut", "targets": ["Frame"]}));
        run(&mut s, "solid.box", json!({"corner": [30, 28, -1], "length": 40, "width": 3, "height": 4, "operation": "new", "body_name": "Slot"}));
        run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Frame", "Slot"], "operation": "cut"}));
        let want = 12000.0 - (684.0 + 120.0) * T;
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{sheet}, combined: {} vs {want}", exact_volume(&s));
    }
}

/// `sheet-slot-in-a-cut-frame-lost-0.76.0.sc` is the converted plate of
/// [`a_slot_inside_a_cut_frame_is_cut_with_it`] with the frame and the slot in one cut, as the
/// 0.76.0 release saved it, the slot's 240 mm³ still there: it opens as saved, says that it came
/// out differently, and Undo shows it with the slot.
#[test]
fn a_design_saved_without_the_slot_in_its_frame_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-slot-in-a-cut-frame-lost-0.76.0.sc");
    let mut old = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut old, "doc.open", json!({"path": path}));
    assert!((exact_volume(&old) - 10632.0).abs() < 1e-3, "opened as saved: {}", exact_volume(&old));
    let said = old.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    run(&mut old, "edit.undo", json!({}));
    assert!((exact_volume(&old) - 10392.0).abs() < 1e-3, "rebuilt: {}", exact_volume(&old));
}
