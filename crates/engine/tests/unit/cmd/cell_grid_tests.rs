use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn volume(s: &Session) -> f64 {
    let st = s.model.state();
    st.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum()
}

/// A `side` x `side` plate, `thick` thick, and a sketch of the same square on its bottom face.
fn plate(side: f64, thick: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": side, "width": side, "height": thick, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [side, side]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn cut(s: &mut Session, extra: Value) -> Result<Value, crate::EngineError> {
    let mut p = json!({"sketch": "Field", "shape": "square", "size": 10, "web": 2, "clip": "whole", "anchor": [6, 6, 0]});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    s.execute("solid.cell_grid", &p)
}

#[test]
fn square_cells_cut_to_a_depth_remove_exactly_their_volume() {
    // 62 x 62 x 3 plate; 10 mm cells on a 12 mm pitch centred at 6 + 12k: 25 whole cells.
    let mut s = plate(62.0, 3.0);
    cut(&mut s, json!({"depth": 1.5})).unwrap();
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 1.5)).abs() < 1e-6, "{}", volume(&s));
}

#[test]
fn through_all_cuts_the_whole_plate_and_gives_the_same_as_a_deep_depth() {
    let mut s = plate(62.0, 3.0);
    cut(&mut s, json!({"through_all": true})).unwrap();
    let through = volume(&s);
    assert!((through - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 3.0)).abs() < 1e-6, "{through}");
    let mut t = plate(62.0, 3.0);
    cut(&mut t, json!({"depth": 10})).unwrap();
    assert!((volume(&t) - through).abs() < 1e-6);
}

#[test]
fn a_keep_out_loses_the_cells_it_touches() {
    // A 12 mm square keep-out at 20..32 touches the cells centred 18 and 30 in both axes.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 20], "p1": [32, 32]}));
    run(&mut s, "sketch.finish", json!({}));
    cut(&mut s, json!({"through_all": true})).unwrap();
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 21.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));
}

#[test]
fn the_grid_follows_its_parameters() {
    let mut s = plate(62.0, 3.0);
    run(&mut s, "parameters.add", json!({"name": "cell", "expression": "10 mm"}));
    let r = cut(&mut s, json!({"through_all": true, "size": "cell"})).unwrap();
    let before = volume(&s);
    assert!((before - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 3.0)).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "cell", "expression": "4 mm"}));
    // 4 mm cells on a 6 mm pitch centred at 6 + 6k, the last at 60: 10 x 10 whole cells.
    let after = volume(&s);
    assert!((after - (62.0 * 62.0 * 3.0 - 100.0 * 16.0 * 3.0)).abs() < 1e-6, "{after} {r}");
}

#[test]
fn square_cells_turned_45_degrees_make_a_diamond_layout() {
    // A 62 mm plate, 10 mm cells on a 12 mm pitch, anchored at the middle (31, 31). Turned 45 degrees
    // each cell is a diamond with a half-diagonal of 5 * sqrt(2) = 7.07 and the lattice steps 8.49
    // along the diagonals, so a diamond is whole when its centre is within 31 - 7.07 = 23.9 of the
    // middle on both axes: the centres (u, v) * 8.49 with u, v both even or both odd and |u|, |v| <= 2.
    let mut s = plate(62.0, 3.0);
    cut(&mut s, json!({"through_all": true, "anchor": [31, 31, 0], "angle": "45 deg"})).unwrap();
    let diamonds = 9.0 + 4.0;
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - diamonds * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));
    // Straight, the same cells give the 5 x 5 square layout.
    let mut t = plate(62.0, 3.0);
    cut(&mut t, json!({"through_all": true, "anchor": [31, 31, 0]})).unwrap();
    assert!((volume(&t) - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&t));
}

#[test]
fn a_diamond_layout_follows_the_clip_at_the_edge() {
    let removed = |clip: &str| {
        let mut s = plate(62.0, 3.0);
        cut(&mut s, json!({"through_all": true, "anchor": [31, 31, 0], "angle": "45 deg", "clip": clip})).unwrap();
        62.0 * 62.0 * 3.0 - volume(&s)
    };
    let (whole, snap, free) = (removed("whole"), removed("snap"), removed("free"));
    assert!((whole - 13.0 * 100.0 * 3.0).abs() < 1e-6, "{whole}");
    assert!(snap > whole + 1.0, "snap keeps the edge cells cut along the grid's lines: {snap} vs {whole}");
    assert!(free > whole + 1.0, "free trims the edge cells to the field: {free} vs {whole}");
    assert!(free <= 62.0 * 62.0 * 3.0, "{free}");
}

#[test]
fn an_angle_driven_by_a_parameter_turns_the_grid_and_the_cut_follows() {
    let mut s = plate(62.0, 3.0);
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "0 deg"}));
    cut(&mut s, json!({"through_all": true, "anchor": [31, 31, 0], "angle": "turn"})).unwrap();
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));
    run(&mut s, "parameters.change", json!({"name": "turn", "expression": "45 deg"}));
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 13.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));
    run(&mut s, "parameters.change", json!({"name": "turn", "expression": "0 deg"}));
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));
}

#[test]
fn the_command_help_reads_the_real_cap_and_names_the_diamond_layout() {
    let help = crate::cmd::find_command("solid.cell_grid").map(|c| c.params).unwrap_or_default();
    assert!(help.contains(&format!("at most {} cells", solidcraft_doc::MAX_CUT_CELLS)), "{help}");
    assert!(!help.contains("10,000"), "{help}");
    assert!(help.contains("45 deg") && help.contains("diamond"), "{help}");
}

#[test]
fn a_symmetric_through_all_cut_goes_all_the_way_through_on_both_sides() {
    // The sketch is on the plate's bottom face: the whole thickness lies on one side of it, so a
    // reach halved between the two sides would stop short of the top.
    let mut s = plate(62.0, 10.0);
    cut(&mut s, json!({"through_all": true, "direction": "symmetric"})).unwrap();
    assert!((volume(&s) - (62.0 * 62.0 * 10.0 - 25.0 * 100.0 * 10.0)).abs() < 1e-6, "{}", volume(&s));
}

#[test]
fn every_body_as_the_target_is_reached_by_a_through_all_cut() {
    let mut s = plate(62.0, 3.0);
    cut(&mut s, json!({"through_all": true, "targets": ["*"]})).unwrap();
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));
}

#[test]
fn a_grid_that_cuts_nothing_says_so() {
    // The field is a sketch 10 mm above the plate and the cells run up from it, away from the plate.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = cut(&mut s, json!({"depth": 2})).unwrap();
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("removes no material")), "{r}");
    assert!((volume(&s) - 62.0 * 62.0 * 3.0).abs() < 1e-6);
    // Cut down to the plate, the same grid takes material and says nothing of the kind.
    let r = cut(&mut s, json!({"depth": 10 + 2, "direction": "negative"})).unwrap();
    assert!(r["warning"].as_str().is_none_or(|w| !w.contains("removes no material")), "{r}");
    assert!(volume(&s) < 62.0 * 62.0 * 3.0 - 1.0);
}

#[test]
fn a_bare_size_in_an_inch_design_is_checked_as_inches() {
    // 0.0001 in is 0.00254 mm: over the least size, so it is no longer refused for its size.
    let mut s = plate(62.0, 3.0);
    run(&mut s, "document.units", json!({"units": "in"}));
    let e = cut(&mut s, json!({"through_all": true, "size": "0.0001", "web": "0.0001"})).unwrap_err().to_string();
    assert!(!e.contains("must be at least"), "{e}");
    // The same bare number in a millimetre design is.
    let mut t = plate(62.0, 3.0);
    let e = cut(&mut t, json!({"through_all": true, "size": "0.0001"})).unwrap_err().to_string();
    assert!(e.contains("must be at least"), "{e}");
}

#[test]
fn only_the_bodies_the_grid_reaches_decide_whether_it_meets_sheet_metal() {
    let mut s = plate(62.0, 3.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [162, 62]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Flat"}));
    assert!(cut(&mut s, json!({"through_all": true})).is_err(), "no targets: every body is in reach");
    cut(&mut s, json!({"through_all": true, "targets": ["Plate"]})).unwrap();
}

#[test]
fn a_margin_keeps_whole_cells_clear_of_the_edge_and_zero_is_plain_whole() {
    // 10 mm cells centred 6 + 12k in a 62 mm field: the first column and row lie 1 mm from the
    // field's edge, the last 3 mm.
    let removed = |extra: Value| {
        let mut s = plate(62.0, 3.0);
        cut(&mut s, extra).unwrap();
        62.0 * 62.0 * 3.0 - volume(&s)
    };
    let all = 25.0 * 100.0 * 3.0;
    let plain = removed(json!({"through_all": true}));
    assert!((plain - all).abs() < 1e-6, "{plain}");
    assert!((removed(json!({"through_all": true, "margin": 0})) - plain).abs() < 1e-9);
    assert!((removed(json!({"through_all": true, "margin": 0.5})) - all).abs() < 1e-6);
    // Past 1 mm the first column and row go: 4 x 4 cells are left.
    assert!((removed(json!({"through_all": true, "margin": 1.5})) - 16.0 * 100.0 * 3.0).abs() < 1e-6);
    // Past 3 mm the last ones too: 3 x 3.
    assert!((removed(json!({"through_all": true, "margin": 3.5})) - 9.0 * 100.0 * 3.0).abs() < 1e-6);
}

#[test]
fn a_margin_follows_its_parameter() {
    let mut s = plate(62.0, 3.0);
    run(&mut s, "parameters.add", json!({"name": "clear", "expression": "0.5 mm"}));
    cut(&mut s, json!({"through_all": true, "margin": "clear"})).unwrap();
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 3.0)).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "clear", "expression": "1.5 mm"}));
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 16.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));
}

#[test]
fn a_margin_that_is_negative_huge_or_without_whole_cells_is_refused() {
    let mut s = plate(62.0, 3.0);
    for extra in [
        json!({"margin": -1}),
        json!({"margin": "x"}),
        json!({"margin": 1e300}),
        json!({"margin": 1, "clip": "snap"}),
        json!({"margin": 1, "clip": "free"}),
    ] {
        let mut p = json!({"through_all": true});
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            p[k] = v;
        }
        assert!(cut(&mut s, p.clone()).is_err(), "{p}");
    }
    assert!((volume(&s) - 62.0 * 62.0 * 3.0).abs() < 1e-6, "a refused grid cuts nothing");
}

#[test]
fn a_built_in_shape_still_needs_its_size() {
    // The schema leaves `size` optional, since a sketched cell has none, so the handler is what
    // refuses a built-in shape without one: each of the five shapes, with every other field given.
    let mut s = plate(62.0, 3.0);
    for shape in ["hexagon", "square", "triangle", "circle", "polygon"] {
        let p = json!({"sketch": "Field", "shape": shape, "web": 2, "depth": 1.5});
        let e = s.execute("solid.cell_grid", &p).unwrap_err().to_string();
        assert!(e.contains("size"), "{shape}: {e}");
    }
    assert!((volume(&s) - 62.0 * 62.0 * 3.0).abs() < 1e-6, "a refused grid cuts nothing");
}

#[test]
fn the_grid_is_rebuilt_when_the_sketch_changes() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "62 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": r["corners"]["bottom_left"], "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [r["sides"]["bottom"]], "value": "w"}));
    run(&mut s, "sketch.dimension", json!({"entities": [r["sides"]["left"]], "value": "w"}));
    run(&mut s, "sketch.finish", json!({}));
    cut(&mut s, json!({"through_all": true})).unwrap();
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));
    // A 38 mm field holds the cells centred at 6, 18 and 30: 3 x 3.
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "38 mm"}));
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 9.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));
}

#[test]
fn a_grid_over_the_warning_size_says_it_is_slow() {
    // 8 mm cells on a 12 mm pitch from (6, 6): 12 columns by 10 rows, 120 cells.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 146, "width": 122, "height": 3, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [146, 122]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = cut(&mut s, json!({"through_all": true, "size": 8, "web": 4, "anchor": [6, 6, 0]})).unwrap();
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("cells") && w.contains(&solidcraft_doc::SLOW_CUT_CELLS.to_string())), "{r}");
}

#[test]
fn more_cells_than_the_cap_are_refused_with_the_count_and_the_limit() {
    let mut s = plate(62.0, 3.0);
    let e = cut(&mut s, json!({"through_all": true, "size": 0.5, "web": 0.1})).unwrap_err().to_string();
    assert!(e.contains(&solidcraft_doc::MAX_CUT_CELLS.to_string()) && e.contains("cells") && e.contains("larger cells"), "{e}");
    assert!((volume(&s) - 62.0 * 62.0 * 3.0).abs() < 1e-6, "a refused grid cuts nothing");
}

#[test]
fn sheet_metal_is_refused_and_points_to_perforate() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Field"}));
    let e = cut(&mut s, json!({"through_all": true})).unwrap_err().to_string();
    assert!(e.contains("sheet.perforate"), "{e}");
}

#[test]
fn bad_parameters_are_refused_before_a_feature_is_made() {
    let mut s = plate(62.0, 3.0);
    for p in [
        json!({"depth": 0}),
        json!({"depth": -1}),
        json!({}),
        json!({"depth": 1, "size": 0}),
        json!({"depth": 1, "web": 0}),
        json!({"depth": 1, "shape": "polygon", "sides": 2}),
        json!({"depth": 1, "shape": "blob"}),
        json!({"depth": 1, "mode": "flat"}),
        json!({"through_all": true, "mode": "raised"}),
        json!({"depth": 1, "clip": "x"}),
    ] {
        assert!(cut(&mut s, p.clone()).is_err(), "{p}");
    }
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. })));
}

#[test]
fn raised_cells_add_the_volume_a_cut_of_the_same_field_removes() {
    // Same field and plan: the cut goes up into the plate, the raised cells stand below it.
    let mut s = plate(62.0, 3.0);
    let r = cut(&mut s, json!({"mode": "raised", "depth": 1.5, "direction": "negative"})).unwrap();
    assert!(r["warning"].is_null(), "{r}");
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 + 25.0 * 100.0 * 1.5)).abs() < 1e-6, "{}", volume(&s));
    assert_eq!(s.model.state().bodies.len(), 1, "the cells join the plate");
}

#[test]
fn raised_and_cut_cells_have_the_same_shape_and_count_in_every_clip() {
    for (shape, clip) in [("hexagon", "snap"), ("hexagon", "free"), ("circle", "whole"), ("triangle", "snap")] {
        let mut a = plate(62.0, 3.0);
        cut(&mut a, json!({"shape": shape, "clip": clip, "depth": 1.5})).unwrap();
        let removed = 62.0 * 62.0 * 3.0 - volume(&a);
        let mut b = plate(62.0, 3.0);
        cut(&mut b, json!({"shape": shape, "clip": clip, "mode": "raised", "depth": 1.5, "direction": "negative"})).unwrap();
        let added = volume(&b) - 62.0 * 62.0 * 3.0;
        assert!(removed > 1.0, "{shape} {clip}");
        assert!((removed - added).abs() < 1e-6 * removed, "{shape} {clip}: cut {removed} raised {added}");
    }
}

#[test]
fn raised_cells_with_no_body_to_join_are_a_new_body() {
    let field = || {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    let mut s = field();
    cut(&mut s, json!({"mode": "raised", "depth": 2})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&s) - 25.0 * 100.0 * 2.0).abs() < 1e-6, "{}", volume(&s));
    // A cut has nothing to cut there.
    assert!(cut(&mut field(), json!({"depth": 2})).is_err());
}

#[test]
fn raised_cells_stand_as_deep_as_depth_and_never_through_all() {
    let mut s = plate(62.0, 3.0);
    let e = cut(&mut s, json!({"mode": "raised", "through_all": true})).unwrap_err().to_string();
    assert!(e.contains("through_all") && e.contains("depth"), "{e}");
    assert!(cut(&mut s, json!({"mode": "raised"})).is_err(), "raised needs a depth");
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. })));
    // Symmetric: half the depth each side of the plane, so half of it stands outside the plate.
    cut(&mut s, json!({"mode": "raised", "depth": 2, "direction": "symmetric"})).unwrap();
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 + 25.0 * 100.0)).abs() < 1e-6, "{}", volume(&s));
}

/// Two plates 3 thick side by side, `a` long from x = 0 and the rest of 62 from `b_from`, 62 wide, and the
/// 62 x 62 field sketched over both: 25 whole 10 mm cells on a 12 mm pitch, centred at 6 + 12k.
fn two_plates(a: f64, b_from: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": a, "width": 62, "height": 3, "body_name": "A"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [b_from, 0, 0], "length": 62.0 - b_from, "width": 62, "height": 3, "body_name": "B", "operation": "new_body"}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn volume_of(s: &Session, name: &str) -> f64 {
    let st = s.model.state();
    let b = st.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
    solidcraft_kernel::measure(&b.body).unwrap().volume
}

#[test]
fn raised_cells_over_two_separate_plates_leave_two_bodies_each_with_its_own_cells() {
    // Plate A spans x 0..30, B x 40..62. Cell columns span 1..11, 13..23, 25..35, 37..47, 49..59:
    // three columns meet only A, two only B, and none bridges the gap.
    let mut s = two_plates(30.0, 40.0);
    cut(&mut s, json!({"mode": "raised", "depth": 1.5, "direction": "negative", "targets": ["A", "B"]})).unwrap();
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2, "{:?}", st.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>());
    let cell = 100.0 * 1.5;
    assert!((volume_of(&s, "A") - (30.0 * 62.0 * 3.0 + 15.0 * cell)).abs() < 1e-6, "{}", volume_of(&s, "A"));
    assert!((volume_of(&s, "B") - (22.0 * 62.0 * 3.0 + 10.0 * cell)).abs() < 1e-6, "{}", volume_of(&s, "B"));
}

#[test]
fn a_raised_cell_that_bridges_two_plates_joins_them() {
    // The gap is 30..32: the column 25..35 meets both plates, so it makes them one body.
    let mut s = two_plates(30.0, 32.0);
    cut(&mut s, json!({"mode": "raised", "depth": 1.5, "direction": "negative", "targets": ["A", "B"]})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&s) - (60.0 * 62.0 * 3.0 + 25.0 * 100.0 * 1.5)).abs() < 1e-6, "{}", volume(&s));
}

/// Cuts grids of square cells (10 mm on a 12 mm pitch) through a 3 mm plate, from 250 to 1000
/// cells (a tool of more than 1024 cells fails in the kernel: 39 x 38 ended in "shell count"), and prints what each took. Cells are whole, so a `cols` x `rows` plate cuts exactly that many.
/// Run by hand, on a quiet machine: `cargo test --profile ci -p solidcraft-engine cell_grid_speed -- --ignored --nocapture`.
/// `CELL_GRID_SPEED=cols x rows,...` (for example `16x16,45x44`) picks other grids.
#[test]
#[ignore = "timing: run by hand"]
fn cell_grid_speed() {
    let spec = std::env::var("CELL_GRID_SPEED").unwrap_or_else(|_| "16x16,22x23,32x31".into());
    for grid in spec.split(',') {
        let Some((cols, rows)) = grid.split_once('x').and_then(|(c, r)| Some((c.trim().parse::<usize>().ok()?, r.trim().parse::<usize>().ok()?)))
        else {
            panic!("CELL_GRID_SPEED wants cols x rows, got {grid:?}");
        };
        let (w, h) = (12.0 * cols as f64, 12.0 * rows as f64);
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": w, "width": h, "height": 3, "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [w, h]}));
        run(&mut s, "sketch.finish", json!({}));
        let t = std::time::Instant::now();
        let r = cut(&mut s, json!({"through_all": true}));
        let secs = t.elapsed().as_secs_f64();
        let removed = w * h * 3.0 - volume(&s);
        eprintln!("{cols}x{rows} = {} cells: cut in {secs:.2} s (volume removed {removed:.0}); {:?}", cols * rows, r.map(|v| v["warning"].clone()));
    }
}

/// Cuts hexagons of 5 mm through a 3 mm plate, from a few to about 300, and prints what it took.
/// Run by hand, on a quiet machine: `cargo test --profile ci -p solidcraft-engine cell_grid_hex_speed -- --ignored --nocapture`.
#[test]
#[ignore = "timing: run by hand"]
fn cell_grid_hex_speed() {
    for side in [40.0, 70.0, 100.0, 140.0] {
        let mut s = plate(side, 3.0);
        let t = std::time::Instant::now();
        let r = run(&mut s, "solid.cell_grid", json!({"sketch": "Field", "shape": "hexagon", "size": 5, "web": 1, "depth": 3, "clip": "whole"}));
        let secs = t.elapsed().as_secs_f64();
        let removed = 3.0 * side * side - volume(&s);
        let cells = (removed / (3.0 * 25.0 * 3f64.sqrt() / 2.0)).round();
        eprintln!("side {side}: ~{cells} cells cut in {secs:.2} s; warning {:?}; feature ms {:?}", r["warning"], r["ms"]);
    }
}

#[test]
fn a_grid_over_the_old_cap_is_cut_and_one_over_the_cap_is_refused() {
    // 12 mm pitch from (6, 6): a plate 12 x CAP+1 mm holds one row of CAP+1 cells, which is refused
    // before any cutting. 256 cells (16 x 16) were refused when the cap was 250; they are cut now.
    let mut s = plate(192.0, 3.0);
    cut(&mut s, json!({"through_all": true})).unwrap();
    assert!((volume(&s) - (192.0 * 192.0 * 3.0 - 256.0 * 100.0 * 3.0)).abs() < 1e-6, "{}", volume(&s));

    let over = solidcraft_doc::MAX_CUT_CELLS + 1;
    let len = 12.0 * over as f64;
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": len, "width": 12, "height": 3, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [len, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = cut(&mut s, json!({"through_all": true})).unwrap_err().to_string();
    assert!(e.contains(&format!("{over} cells")) && e.contains(&solidcraft_doc::MAX_CUT_CELLS.to_string()), "{e}");
}

#[test]
fn keepout_clip_trims_round_a_keep_out_and_defaults_to_clip() {
    let build = |extra: Value| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 62, "width": 62, "height": 3, "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [62, 62]}));
        run(&mut s, "sketch.circle.center", json!({"center": [31, 31], "diameter": 14.2}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Field", "shape": "hexagon", "size": 8, "web": 2, "through_all": true, "clip": "snap"});
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            p[k] = v;
        }
        run(&mut s, "solid.cell_grid", p);
        volume(&s)
    };
    let (plain, same, free) = (build(json!({})), build(json!({"keepout_clip": "snap"})), build(json!({"keepout_clip": "free"})));
    assert_eq!(plain, same);
    assert!(free < plain - 1.0, "free cuts into the keep-out's neighbours: {free} vs {plain}");
}

#[test]
fn keepout_clip_is_checked() {
    let mut s = plate(62.0, 3.0);
    assert!(cut(&mut s, json!({"through_all": true, "keepout_clip": "x"})).is_err());
    assert!(cut(&mut s, json!({"through_all": true, "margin": 1, "keepout_clip": "free"})).is_err());
}

#[test]
fn snap_inset_leaves_a_thicker_rim_and_needs_snap() {
    let build = |extra: Value| {
        let mut s = plate(62.0, 3.0);
        let mut p = json!({"sketch": "Field", "shape": "hexagon", "size": 8, "web": 2, "through_all": true, "clip": "snap"});
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            p[k] = v;
        }
        let r = s.execute("solid.cell_grid", &p);
        (r.map(|_| volume(&s)), s)
    };
    let (plain, _) = build(json!({}));
    let (same, _) = build(json!({"snap_inset": 0}));
    let (inset, _) = build(json!({"snap_inset": 1}));
    assert_eq!(plain.as_ref().unwrap(), same.as_ref().unwrap());
    assert!(inset.unwrap() > plain.unwrap() + 1.0, "an inset cuts fewer cells");
    assert!(build(json!({"snap_inset": 1, "clip": "free"})).0.is_err());
    assert!(build(json!({"snap_inset": 1.5})).0.is_err());
    assert!(build(json!({"snap_inset": -1})).0.is_err());
}

/// A sketch `name` holding the cell, in its own coordinates, 500 mm above the plane (away from the
/// plate, so nothing is projected into it): an L of lines with a semicircular arc closing its
/// tall arm.
///
///   (0,0) -> (8,0) -> (8,3) -> (3,3) -> (3,8), the arc through (1.5,9.5) to (0,8), (0,8) -> (0,0).
///
/// Area: the bar 8 x 3 = 24, the arm 3 x 5 = 15 and the half disc of radius 1.5, 9 pi / 8 = 3.534,
/// so A = 39 + 9 pi / 8 = 42.534. The centroid (the origin of a cell when `cell_origin` is not
/// given) is x = (24 * 4 + 15 * 1.5 + 3.534 * 1.5) / A = 2.9107 and, taking the half disc's first
/// moment about y = 8 as 2/3 r^3 = 2.25, y = (24 * 1.5 + 15 * 5.5 + 3.534 * 8 + 2.25) / A = 3.5036.
fn l_cell(s: &mut Session, name: &str) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": 500, "name": name}));
    run(s, "sketch.line", json!({"points": [[0, 0], [8, 0], [8, 3], [3, 3], [3, 8]]}));
    run(s, "sketch.arc.three_point", json!({"start": [3, 8], "end": [0, 8], "through": [1.5, 9.5]}));
    run(s, "sketch.line", json!({"points": [[0, 8], [0, 0]]}));
    run(s, "sketch.finish", json!({}));
}

fn l_area() -> f64 {
    39.0 + 9.0 * std::f64::consts::PI / 8.0
}

/// A 100 x 100 x 3 plate with the field sketched on its bottom face and the L cell in "Cell".
fn l_plate() -> Session {
    let mut s = plate(100.0, 3.0);
    l_cell(&mut s, "Cell");
    s
}

/// A sketched grid on the plate: pitch 20 x 20, stagger 0.5, web 2, cell (0,0) with its origin at
/// (3, 4), so each cell spans x -2.9107..5.0893 and y -3.5036..5.9964 about its origin. Whole clip is
/// the default for a sketched cell and is not given.
fn sketched(s: &mut Session, extra: Value) -> Result<Value, crate::EngineError> {
    let mut p = json!({"sketch": "Field", "shape": "sketch", "cell_sketch": "Cell", "pitch_x": 20, "pitch_y": 20, "stagger": 0.5, "web": 2, "anchor": [3, 4, 0]});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    s.execute("solid.cell_grid", &p)
}

/// `base` with the keys of `extra` set over it.
fn with(mut base: Value, extra: Value) -> Value {
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        base[k] = v;
    }
    base
}

fn cell_grid_clip(s: &Session) -> Option<solidcraft_feature_cell_grid::data::Clip> {
    s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::CellGrid { clip, .. } => Some(*clip),
        _ => None,
    })
}

#[test]
fn a_sketched_l_cell_cut_on_a_staggered_lattice_removes_exactly_its_volume() {
    // Rows are 20 apart and row j is shifted 10 j along; origins are (3 + 20 i + 10 j, 4 + 20 j).
    // Whole cells in the 100 x 100 field: rows j = 0..4 (the cell spans y 0.4964 + 20 j to
    // 9.9964 + 20 j; row 5 would end at 109.99, row -1 starts below 0). In an even row x runs
    // 0.0893 + 20 k to 8.0893 + 20 k: k = 0..4 (k = 5 ends at 108), five cells. In an odd row the
    // shift of 10 gives 10.0893 + 20 k to 18.0893 + 20 k: k = 0..4 ends at 98.09, five cells, and
    // k = -1 starts at -9.9. So 5 x 5 = 25 cells and the cut takes 25 * A * 1.5 from the
    // 100 x 100 x 3 plate.
    let mut s = l_plate();
    sketched(&mut s, json!({"depth": 1.5})).unwrap();
    let expect = 100.0 * 100.0 * 3.0 - 25.0 * l_area() * 1.5;
    assert!((volume(&s) - expect).abs() < 1e-3, "{} vs {expect}", volume(&s));
    assert_eq!(cell_grid_clip(&s), Some(solidcraft_feature_cell_grid::data::Clip::Whole), "a sketched cell defaults to whole");
}

#[test]
fn a_sketched_l_cell_raised_adds_the_volume_the_cut_removes() {
    // The same 25 cells, standing below the plate's bottom face and joined to it.
    let mut s = l_plate();
    sketched(&mut s, json!({"mode": "raised", "depth": 1.5, "direction": "negative"})).unwrap();
    let expect = 100.0 * 100.0 * 3.0 + 25.0 * l_area() * 1.5;
    assert!((volume(&s) - expect).abs() < 1e-3, "{} vs {expect}", volume(&s));
    assert_eq!(s.model.state().bodies.len(), 1, "the cells join the plate");
}

#[test]
fn a_sketched_cell_follows_its_sketch_and_its_parameters() {
    let mut s = l_plate();
    run(&mut s, "parameters.add", json!({"name": "px", "expression": "20 mm"}));
    sketched(&mut s, json!({"depth": 1.5, "pitch_x": "px"})).unwrap();
    // Pitch 25: even rows x 0.0893 + 25 k (k = 0..3, k = 4 ends at 108), odd rows 12.5 shifted:
    // 12.5 + 0.0893 + 25 k ends at 8.0893 + 12.5 + 25 k <= 100 for k = 0..3: 4 cells per row,
    // 20 cells in the five rows.
    run(&mut s, "parameters.change", json!({"name": "px", "expression": "25 mm"}));
    let expect = 100.0 * 100.0 * 3.0 - 20.0 * l_area() * 1.5;
    assert!((volume(&s) - expect).abs() < 1e-3, "{} vs {expect}", volume(&s));
}

#[test]
fn a_cell_sketch_must_hold_exactly_one_closed_profile() {
    let mut s = l_plate();
    // Two separate squares: two profiles.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 600, "name": "Two"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [4, 4]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [14, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = sketched(&mut s, json!({"depth": 1, "cell_sketch": "Two"})).unwrap_err().to_string();
    assert!(e.contains("Two") && e.contains("2 closed profiles"), "{e}");
    // A sketch with only an open line: no profile.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 700, "name": "Open"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [5, 0], [5, 5]]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = sketched(&mut s, json!({"depth": 1, "cell_sketch": "Open"})).unwrap_err().to_string();
    assert!(e.contains("Open"), "{e}");
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. })));
}

#[test]
fn a_cell_sketch_bounded_by_an_ellipse_or_a_spline_is_refused_naming_the_curve_kind() {
    // The sketch draws these as polylines; a cell is made of lines and arcs.
    let mut s = l_plate();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 600, "name": "Oval"}));
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [8, 0], "minor_radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    let e = sketched(&mut s, json!({"depth": 1, "cell_sketch": "Oval"})).unwrap_err().to_string();
    assert!(e.contains("Oval") && e.contains("an ellipse"), "{e}");
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 700, "name": "Blob"}));
    let ring = [[0, 0], [6, -2], [10, 3], [5, 8], [-2, 5]];
    run(&mut s, "sketch.spline.fit_point", json!({"points": ring, "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    let e = sketched(&mut s, json!({"depth": 1, "cell_sketch": "Blob"})).unwrap_err().to_string();
    assert!(e.contains("Blob") && e.contains("a spline"), "{e}");
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. })));
}

#[test]
fn a_sketched_cell_needs_its_sketch_and_its_pitch() {
    let mut s = l_plate();
    let mut p = json!({"sketch": "Field", "shape": "sketch", "cell_sketch": "Cell", "pitch_x": 20, "pitch_y": 20, "web": 2, "depth": 1});
    for gone in ["cell_sketch", "pitch_x", "pitch_y"] {
        let mut q = p.clone();
        q.as_object_mut().unwrap().remove(gone);
        let e = s.execute("solid.cell_grid", &q).unwrap_err().to_string();
        assert!(e.contains(gone), "{gone}: {e}");
    }
    p["cell_sketch"] = json!("Nowhere");
    assert!(s.execute("solid.cell_grid", &p).unwrap_err().to_string().contains("Nowhere"));
    // The field's own sketch is a sketch with a profile, so it is a cell (a 100 mm square the lattice cannot hold).
    p["cell_sketch"] = json!("Field");
    assert!(s.execute("solid.cell_grid", &p).is_err());
    // The sketch-only parameters are refused with a built-in shape.
    for extra in [
        json!({"cell_sketch": "Cell"}),
        json!({"pitch_x": 20}),
        json!({"stagger": 0.5}),
        json!({"flip": true}),
        json!({"cell_angle": 10}),
        json!({"cell_origin": [0, 0]}),
    ] {
        let e = cut(&mut s, with(json!({"depth": 1, "shape": "hexagon"}), extra.clone())).unwrap_err().to_string();
        assert!(e.contains("shape: sketch"), "{extra}: {e}");
    }
}

#[test]
fn a_pitch_too_tight_for_the_cell_and_the_web_is_refused_as_a_layout() {
    // The cell is 8 wide: at pitch 9 the neighbours are 1 mm apart, closer than the 2 mm web.
    let mut s = l_plate();
    let e = sketched(&mut s, json!({"depth": 1, "pitch_x": 9, "pitch_y": 40, "stagger": 0})).unwrap_err().to_string();
    assert!(e.contains("the layout"), "{e}");
    // A pitch smaller than the cell's width overlaps outright.
    let e = sketched(&mut s, json!({"depth": 1, "pitch_x": 5, "pitch_y": 40, "stagger": 0})).unwrap_err().to_string();
    assert!(e.contains("the layout"), "{e}");
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. })));
}

#[test]
fn snap_is_refused_for_a_sketched_cell_and_free_is_allowed() {
    let mut s = l_plate();
    for p in [json!({"clip": "snap"}), json!({"keepout_clip": "snap"}), json!({"clip": "free", "keepout_clip": "snap"})] {
        let e = sketched(&mut s, with(json!({"depth": 1}), p.clone())).unwrap_err().to_string();
        assert!(e.contains("snap") && e.contains("whole or free"), "{p}: {e}");
    }
    sketched(&mut s, json!({"depth": 1, "clip": "free"})).unwrap();
    assert_eq!(cell_grid_clip(&s), Some(solidcraft_feature_cell_grid::data::Clip::Free));
    // No cell of this lattice crosses the field's edge, so free keeps the same 25 whole cells.
    assert!((volume(&s) - (100.0 * 100.0 * 3.0 - 25.0 * l_area())).abs() < 1e-3, "{}", volume(&s));
}

#[test]
fn a_sketched_grids_size_sides_and_dot_grid_are_not_used() {
    let mut s = l_plate();
    sketched(&mut s, json!({"depth": 1.5, "size": 0, "sides": 1, "dot_grid": "square"})).unwrap();
    let expect = 100.0 * 100.0 * 3.0 - 25.0 * l_area() * 1.5;
    assert!((volume(&s) - expect).abs() < 1e-3, "{} vs {expect}", volume(&s));
}

#[test]
fn a_sketched_cell_turned_flipped_or_given_an_origin_is_still_planned_exactly() {
    // A cell origin at the profile's corner (0, 0) and the anchor at (3, 4): the cell spans x 3..11,
    // y 4..13.5, so every cell is 8 wide and 9.5 tall as before and the count follows from it.
    // Rows 4 + 20 j .. 13.5 + 20 j: j = 0..4 (j = 4 ends at 93.5; the next starts at 104). Even rows
    // 3 + 20 k .. 11 + 20 k, k = 0..4 (ends 91); odd rows 13 + 20 k .. 21 + 20 k, k = 0..4 (ends
    // 101: out), so k = 0..3: 4 cells. Rows 0, 2, 4 have 5, rows 1, 3 have 4: 5 * 3 + 4 * 2 = 23.
    let mut s = l_plate();
    sketched(&mut s, json!({"depth": 1.5, "cell_origin": [0, 0]})).unwrap();
    let expect = 100.0 * 100.0 * 3.0 - 23.0 * l_area() * 1.5;
    assert!((volume(&s) - expect).abs() < 1e-3, "{} vs {expect}", volume(&s));
    // Flipped (alternate cells mirrored) and turned cells keep the area of every cell: the planner
    // checks them exactly, so the volume is a whole number of cell areas, and the count follows
    // from the cell's spans about its origin (2.9107 left and 5.0893 right of it, 3.5036 below and
    // 5.9964 above) on the 30 pitch from the anchor (3, 4), rows j = 0..=3 and columns i = 0..=3,
    // 16 cells as they are. Mirrored when i + j is odd, a cell reaches 2.09 left of x = 0 in
    // column 0, so rows 1 and 3 lose it: 14. Turned by 90 degrees, a cell spans x -5.9964..3.5036
    // about its origin, so column 0 starts at -2.99 and goes: 3 columns of 4 rows, 12.
    for (extra, count) in [(json!({"flip": true}), 14.0), (json!({"cell_angle": 90}), 12.0)] {
        let mut t = l_plate();
        sketched(&mut t, with(json!({"depth": 1.5, "pitch_x": 30, "pitch_y": 30, "stagger": 0}), extra.clone())).unwrap();
        let removed = 100.0 * 100.0 * 3.0 - volume(&t);
        let cells = removed / (l_area() * 1.5);
        assert!((cells - count).abs() < 1e-6, "{extra}: {cells} cells, not {count}");
    }
}

#[test]
fn hostile_sketched_cell_parameters_are_refused_without_a_feature() {
    let mut s = l_plate();
    for p in [
        json!({"pitch_x": -20}),
        json!({"pitch_x": 0}),
        json!({"pitch_y": 0}),
        json!({"pitch_y": -1}),
        json!({"pitch_x": f64::NAN}),
        json!({"pitch_y": f64::INFINITY}),
        json!({"pitch_x": 1e300}),
        json!({"pitch_x": 1e-9}),
        json!({"pitch_x": "twenty"}),
        json!({"stagger": 1.5}),
        json!({"stagger": -0.1}),
        json!({"stagger": "2 mm"}),
        json!({"cell_angle": "ten"}),
        json!({"cell_angle": 1e300}),
        json!({"flip": "yes"}),
        json!({"cell_origin": [1]}),
        json!({"cell_origin": [1, 2, 3]}),
        json!({"cell_origin": [1e12, 0]}),
        json!({"cell_origin": ["a", "b"]}),
        json!({"cell_origin": 5}),
        json!({"cell_sketch": true}),
        json!({"cell_sketch": 999}),
        json!({"web": -1}),
        json!({"web": f64::NAN}),
        json!({"depth": f64::NAN}),
        json!({"clip": "snap"}),
    ] {
        assert!(sketched(&mut s, with(json!({"depth": 1}), p.clone())).is_err(), "{p}");
    }
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. })));
}

#[test]
fn the_command_help_names_the_sketched_cell() {
    let help = crate::cmd::find_command("solid.cell_grid").map(|c| c.params).unwrap_or_default();
    for word in ["sketch", "cell_sketch", "pitch_x", "pitch_y", "stagger", "cell_angle", "flip", "cell_origin", "whole with shape sketch"] {
        assert!(help.contains(word), "{word}: {help}");
    }
}

// A grid on a cylinder wall (#23010). The tube stands on XY round Z: outer radius 30, bore 27,
// 40 high, so the wall is t = 3 thick and V0 = pi (30² - 27²) 40 = 6840 pi = 21488.5.

/// The tube: outer radius 30, bore 27, from z 0 to 40.
fn tube() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 40, "base": [0, 0, 0], "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"radius": 27, "height": 50, "base": [0, 0, -5], "operation": "cut", "targets": ["Tube"]}));
    s
}

const TUBE_V0: f64 = 6840.0 * std::f64::consts::PI;

/// The pitch of 18 cells round a wall of radius `r`: 2 pi r / 18, so a web of 2 leaves the size
/// 2 pi r / 18 - 2 (8.47198 on the outside, r = 30; 7.42478 in the bore, r = 27).
fn pitch_18(r: f64) -> f64 {
    2.0 * std::f64::consts::PI * r / 18.0
}

/// Square cells, 18 round the outside wall (the size is the expression of [`pitch_18`] less the
/// web), whole cells only, with the keys of `extra` set over them.
fn wall(s: &mut Session, extra: Value) -> Result<Value, crate::EngineError> {
    let base = json!({"face": [30, 0, 20], "shape": "square", "size": "2 * pi * 30 mm / 18 - 2 mm", "web": 2, "clip": "whole"});
    s.execute("solid.cell_grid", &with(base, extra))
}

fn no_cell_grid(s: &Session) -> bool {
    s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. }))
}

#[test]
fn square_cells_through_a_tubes_outside_wall_remove_exactly_their_sectors() {
    // p = 2 pi 30 / 18 = 10.47198, s = p - 2 = 8.47198. The default anchor puts a cell centre at
    // x = p/2 round the wall and z = 20: rows at z = 20 + k p. Rows k = -1, 0, 1 span 5.29..34.71;
    // k = ±2 would reach z = -5.18 and 45.18, so whole cells are 3 rows x 18 = 54. Each is a
    // sector of s / 30 rad, s high, through the wall: s / 30 / 2 (30² - 27²) s = 2.85 s².
    // V = 21488.5 - 54 x 2.85 x 71.7744 = 10442.4.
    let mut s = tube();
    let faces_before: usize = s.model.state().bodies.iter().map(|b| b.body.face_count()).sum();
    // Angle 0 is the record's own frame x axis, where the outside's seam edge lies: the kernel
    // does not put it on +X, so it is read off the wall before the cut.
    let seam = {
        let st = s.model.state();
        let [b] = st.bodies.as_slice() else { panic!("one tube") };
        let w = (0..b.body.face_count())
            .filter_map(|f| solidcraft_kernel::cylinder_wall(&b.body, f).ok())
            .find(|w| (w.radius - 30.0).abs() < 1e-6)
            .expect("the outside wall");
        assert_eq!(w.axis, [0.0, 0.0, 1.0], "{w:?}");
        w.x_dir[1].atan2(w.x_dir[0])
    };
    wall(&mut s, json!({})).unwrap();
    let size = pitch_18(30.0) - 2.0;
    let expect = TUBE_V0 - 54.0 * 2.85 * size * size;
    assert!((expect - 10442.4).abs() < 0.1, "{expect}");
    assert!((volume(&s) - expect).abs() < 1e-6 * expect, "{} vs {expect}", volume(&s));
    let st = s.model.state();
    let [body] = st.bodies.as_slice() else { panic!("one body: {}", st.bodies.len()) };
    assert_eq!(body.body.shell_count(), 1);
    assert!(body.body.validity().is_empty(), "{:?}", body.body.validity());
    // The tube's faces (4: outside, bore, two ends, unless the kernel splits a cylinder at its
    // seam, so counted before) and 4 cut faces per cell: its two sides and its top and bottom.
    // The outside and the bore are not split by the holes.
    assert_eq!(body.body.face_count(), faces_before + 4 * 54);
    // The seam sits mid-web, and the first cell's centre is p/2 round from it, at 10 deg. Both
    // at R = 28.5, inside the wall.
    let at = |deg: f64| {
        let a = seam + deg.to_radians();
        solidcraft_kernel::api::record::Vec3::new(28.5 * a.cos(), 28.5 * a.sin(), 20.0)
    };
    assert_eq!(body.body.classify_point(at(10.0)).unwrap(), solidcraft_kernel::PointClass::Outside, "a cell centre is cut");
    assert_eq!(body.body.classify_point(at(0.0)).unwrap(), solidcraft_kernel::PointClass::Inside, "the web at the seam stays");
    // The feature keeps the pick and the body, and no sketch.
    let kept = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::CellGrid { sketch, face, body, .. } => Some((*sketch, *face, body.clone())),
        _ => None,
    });
    assert!(matches!(kept, Some((None, Some(_), _))), "{kept:?}");
}

#[test]
fn through_all_and_no_depth_both_cut_through_the_wall() {
    let mut s = tube();
    wall(&mut s, json!({})).unwrap();
    let mut t = tube();
    wall(&mut t, json!({"through_all": true})).unwrap();
    assert!((volume(&s) - volume(&t)).abs() < 1e-6, "{} vs {}", volume(&s), volume(&t));
}

#[test]
fn square_cells_through_the_bore_remove_their_sectors_of_the_bore() {
    // In the bore, r = 27: p = 2 pi 27 / 18 = 9.42478, s = 7.42478. Rows at z = 20 + k p; k = ±2
    // would reach z = -2.56 and 42.56, so again 3 rows x 18 = 54 cells. Each is a sector of
    // s / 27 rad: s / 27 / 2 (30² - 27²) s = (171 / 54) s², so V = V0 - 171 s².
    let mut s = tube();
    wall(&mut s, json!({"face": [27, 0, 20], "size": "2 * pi * 27 mm / 18 - 2 mm"})).unwrap();
    let size = pitch_18(27.0) - 2.0;
    let expect = TUBE_V0 - 54.0 * (171.0 / 54.0) * size * size;
    assert!((volume(&s) - expect).abs() < 1e-6 * expect, "{} vs {expect}", volume(&s));
    let st = s.model.state();
    assert!(st.bodies.iter().all(|b| b.body.validity().is_empty() && b.body.shell_count() == 1));
}

#[test]
fn square_cells_cut_to_a_depth_leave_the_rest_of_the_wall() {
    // 1.5 deep from the outside: the sectors span r 28.5..30, s / 30 / 2 (30² - 28.5²) s =
    // (87.75 / 60) s² = 1.4625 s² each, 54 of them.
    let mut s = tube();
    wall(&mut s, json!({"depth": 1.5})).unwrap();
    let size = pitch_18(30.0) - 2.0;
    let expect = TUBE_V0 - 54.0 * 1.4625 * size * size;
    assert!((volume(&s) - expect).abs() < 1e-6 * expect, "{} vs {expect}", volume(&s));
    // A depth of the whole wall cuts as through does.
    let mut t = tube();
    wall(&mut t, json!({"depth": 3})).unwrap();
    let through = TUBE_V0 - 54.0 * 2.85 * size * size;
    assert!((volume(&t) - through).abs() < 1e-6 * through, "{} vs {through}", volume(&t));
}

#[test]
fn free_cells_at_an_open_end_are_notches_out_of_the_end() {
    // With clip free the rows k = ±2 are trimmed to the wall: row -2 spans z 20 - 2p ± s/2, its
    // top at 20 - 2p + (p - 2)/2 = 19 - 1.5 p = 3.29204, so 18 notches h = 19 - 1.5 p high open
    // at z = 0, and 18 the same at z = 40. Each notch is s / 30 / 2 (30² - 27²) h = 2.85 s h.
    let mut s = tube();
    wall(&mut s, json!({"clip": "free"})).unwrap();
    let p = pitch_18(30.0);
    let (size, h) = (p - 2.0, 19.0 - 1.5 * p);
    let expect = TUBE_V0 - 54.0 * 2.85 * size * size - 36.0 * 2.85 * size * h;
    assert!((volume(&s) - expect).abs() < 1e-6 * expect, "{} vs {expect}", volume(&s));
    let st = s.model.state();
    assert!(st.bodies.iter().all(|b| b.body.validity().is_empty() && b.body.shell_count() == 1));
}

#[test]
fn a_rod_takes_a_grid_to_a_depth_and_refuses_one_through_it() {
    // A solid rod of radius 30: 1.5 deep the sectors are 1.4625 s² each, as on the tube.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 40, "base": [0, 0, 0], "body_name": "Rod"}));
    let before = volume(&s);
    assert!(wall(&mut s, json!({})).is_err(), "no bore under the wall to cut through to");
    assert!(wall(&mut s, json!({"through_all": true})).is_err());
    assert!(no_cell_grid(&s));
    wall(&mut s, json!({"depth": 1.5})).unwrap();
    let size = pitch_18(30.0) - 2.0;
    let expect = before - 54.0 * 1.4625 * size * size;
    assert!((volume(&s) - expect).abs() < 1e-6 * expect, "{} vs {expect}", volume(&s));
}

#[test]
fn a_size_that_does_not_go_round_names_the_two_nearest_that_do() {
    // Size 8 and web 2 (pitch 10) round 188.50: 18 cells close at size 8.472, 19 at 7.921.
    let mut s = tube();
    let e = wall(&mut s, json!({"size": 8})).unwrap_err().to_string();
    assert!(e.contains("8.472") && e.contains("7.921"), "{e}");
    assert!(no_cell_grid(&s));
    assert!((volume(&s) - TUBE_V0).abs() < 1e-6 * TUBE_V0);
}

#[test]
fn what_a_wall_grid_does_not_take_is_refused_before_a_feature_is_made() {
    let mut s = tube();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    for p in [
        json!({"shape": "hexagon"}),
        json!({"shape": null}),
        json!({"mode": "raised", "depth": 1}),
        json!({"direction": "negative"}),
        json!({"sketch": "Field"}),
        json!({"profiles": [0]}),
        json!({"depth": 4}),
        json!({"depth": 0}),
        json!({"angle": "30 deg"}),
        json!({"targets": ["Tube", "Other"]}),
        json!({"targets": ["*"]}),
        json!({"face": [28.5, 0, 40]}),
        json!({"face": null}),
        json!({"face": [1, 2]}),
        json!({"face": "no such face"}),
    ] {
        assert!(wall(&mut s, p.clone()).is_err(), "{p}");
    }
    assert!(no_cell_grid(&s));
    // A turn of 90 deg is the same lattice.
    wall(&mut s, json!({"angle": "90 deg"})).unwrap();
}

#[test]
fn a_cone_a_sphere_and_a_mesh_are_not_cylinder_walls() {
    let mut cone = Session::default();
    run(&mut cone, "solid.cone", json!({"radius": 30, "top_radius": 20, "height": 40, "body_name": "Cone"}));
    // Half way up the side is at radius 25.
    assert!(wall(&mut cone, json!({"face": [25, 0, 20], "depth": 1})).is_err());
    assert!(no_cell_grid(&cone));
    let mut ball = Session::default();
    run(&mut ball, "solid.sphere", json!({"radius": 30, "center": [0, 0, 0], "body_name": "Ball"}));
    assert!(wall(&mut ball, json!({"face": [30, 0, 0], "depth": 1})).is_err());
    assert!(no_cell_grid(&ball));
    // The tube through STL is a mesh body: its wall has no exact cylinder.
    let dir = std::env::temp_dir().join(format!("solidcraft-23010-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("Tube.stl");
    let mut s = tube();
    run(&mut s, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut mesh = Session::default();
    run(&mut mesh, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(wall(&mut mesh, json!({})).is_err());
    assert!(no_cell_grid(&mesh));
}

#[test]
fn the_command_help_names_the_wall_face() {
    let help = crate::cmd::find_command("solid.cell_grid").map(|c| c.params).unwrap_or_default();
    assert!(help.contains("face?: [x,y,z]|name") && help.contains("cylinder wall"), "{help}");
}

#[test]
fn the_voronoi_parameters_are_refused_with_any_other_shape() {
    // A typo or a wrong shape gets an error, not a silently different part: each of the three,
    // with each built-in shape and with a sketched cell.
    let mut s = plate(62.0, 3.0);
    for shape in ["hexagon", "square", "triangle", "circle", "polygon", "sketch"] {
        for (key, value) in [("seed", json!(7)), ("irregularity", json!(0.4)), ("corner_radius", json!("0.5 mm"))] {
            let e = cut(&mut s, json!({"depth": 1.5, "shape": shape, key: value})).unwrap_err().to_string();
            assert!(e.contains(&format!("`{key}` is for `shape: voronoi`")), "{shape} {key}: {e}");
        }
    }
    // No shape given is the default hexagon.
    let p = json!({"sketch": "Field", "size": 10, "web": 2, "depth": 1.5, "seed": 7});
    let e = s.execute("solid.cell_grid", &p).unwrap_err().to_string();
    assert!(e.contains("`seed` is for `shape: voronoi`"), "{e}");
    assert!((volume(&s) - 62.0 * 62.0 * 3.0).abs() < 1e-6, "a refused grid cuts nothing");
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. })));
}

#[test]
fn the_voronoi_parameters_given_as_null_are_no_parameters() {
    let mut s = plate(62.0, 3.0);
    cut(&mut s, json!({"depth": 1.5, "seed": null, "irregularity": null, "corner_radius": null})).unwrap();
    assert!((volume(&s) - (62.0 * 62.0 * 3.0 - 25.0 * 100.0 * 1.5)).abs() < 1e-6, "{}", volume(&s));
}

#[test]
fn voronoi_cells_take_their_three_parameters() {
    let mut s = plate(62.0, 3.0);
    cut(&mut s, json!({"depth": 1.5, "shape": "voronoi", "seed": 7, "irregularity": 0.4, "corner_radius": "0.5 mm"})).unwrap();
    assert!(volume(&s) < 62.0 * 62.0 * 3.0 - 1.0, "{}", volume(&s));
    let kept = s
        .doc
        .features
        .iter()
        .any(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::CellGrid { seed: Some(_), irregularity: Some(_), corner_radius: Some(_), .. }));
    assert!(kept, "the feature keeps the three values");
}

#[test]
fn a_snap_inset_is_refused_with_voronoi_cells() {
    // A voronoi grid has no lattice lines to move an edge in along: an inset would be ignored.
    let mut s = plate(62.0, 3.0);
    let e = cut(&mut s, json!({"depth": 1.5, "shape": "voronoi", "clip": "snap", "snap_inset": 1})).unwrap_err().to_string();
    assert!(e.contains("`snap_inset` is not for `shape: voronoi`"), "{e}");
    assert!((volume(&s) - 62.0 * 62.0 * 3.0).abs() < 1e-6, "a refused grid cuts nothing");
    // An inset of 0 is no inset.
    cut(&mut s, json!({"depth": 1.5, "shape": "voronoi", "clip": "snap", "snap_inset": 0})).unwrap();
}

#[test]
fn the_help_says_the_voronoi_parameters_are_refused_with_other_shapes() {
    let help = crate::cmd::find_command("solid.cell_grid").map(|c| c.params).unwrap_or_default();
    assert!(help.contains("seed, irregularity and corner_radius are refused with any other shape"), "{help}");
}

#[test]
fn adding_the_voronoi_parameters_keeps_the_margin_and_depth_names() {
    // The three voronoi inputs come before Margin and Depth in the input list, so giving them
    // moves those inputs' slots: each name must stay with its own input, not its old slot.
    let mut s = plate(62.0, 3.0);
    cut(&mut s, json!({"depth": 1.5, "margin": 1, "shape": "voronoi"})).unwrap();
    let names = |s: &Session| -> std::collections::BTreeMap<&'static str, String> {
        let f = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. })).unwrap();
        f.kind.inputs().into_iter().zip(&f.param_names).map(|((label, _, _), name)| (label, name.clone())).collect()
    };
    let before = names(&s);
    let grid = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CellGrid { .. })).unwrap().name.clone();
    let params = json!({"sketch": "Field", "shape": "voronoi", "size": 10, "web": 2, "clip": "whole", "anchor": [6, 6, 0],
        "depth": 1.5, "margin": 1, "seed": 7, "irregularity": 0.4, "corner_radius": "0.5 mm"});
    run(&mut s, "timeline.redefine", json!({"feature": grid, "command": "solid.cell_grid", "params": params}));
    let after = names(&s);
    for label in ["Margin", "Depth"] {
        assert_eq!(after[label], before[label], "{label}: {before:?} -> {after:?}");
    }
    for label in ["Seed", "Irregularity", "Corner radius"] {
        assert!(!after[label].is_empty() && !before.values().any(|n| *n == after[label]), "{label}: {after:?}");
    }
}

/// Cuts square cells through the outside wall of a tube (radius 30, bore 27) of about 100, 500
/// and 1000 cells (#23010), and prints the cell count, the time the plan on the unrolled wall
/// takes (the kernel's `plan_wall_cell_grid`, as the feature calls it) and the whole command's.
/// `n` cells round the wall, `rows` whole rows: the tube is `rows` pitches tall and 2 mm more,
/// and the default anchor puts a row at mid-height, so an odd `rows` gives `n x rows` cells.
/// Run by hand, on a quiet machine: `cargo test --release -p solidcraft-engine --lib
/// cell_grid_wall_speed -- --ignored --nocapture`.
#[test]
#[ignore = "timing: run by hand"]
fn cell_grid_wall_speed() {
    use solidcraft_feature_cell_grid::data::{CellGridSpec, CellShape, Clip};
    use solidcraft_kernel::api::record::cell_grid_wall::WallDepth;
    for (n, rows) in [(20usize, 5usize), (20, 25), (40, 25)] {
        let pitch = 2.0 * std::f64::consts::PI * 30.0 / n as f64;
        let h = pitch * rows as f64 + 2.0;
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 30, "height": h, "base": [0, 0, 0], "body_name": "Tube"}));
        run(&mut s, "solid.cylinder", json!({"radius": 27, "height": h + 10.0, "base": [0, 0, -5], "operation": "cut", "targets": ["Tube"]}));
        let v0 = volume(&s);
        let (cells, plan_secs) = {
            let st = s.model.state();
            let [b] = st.bodies.as_slice() else { panic!("one tube") };
            let wall = (0..b.body.face_count())
                .filter_map(|f| solidcraft_kernel::cylinder_wall(&b.body, f).ok())
                .find(|w| (w.radius - 30.0).abs() < 1e-6)
                .expect("the outside wall");
            let mut spec = CellGridSpec {
                shape: CellShape::Square,
                size: pitch - 2.0,
                web: 2.0,
                clip: Clip::Whole,
                ..solidcraft_feature_cell_grid::route::default_cell_grid()
            };
            let t = std::time::Instant::now();
            spec.anchor = solidcraft_feature_cell_grid::route::default_wall_anchor(&wall, &spec).unwrap();
            let plan = solidcraft_feature_cell_grid::route::plan_wall_cell_grid(&wall, &spec, WallDepth::Through).unwrap();
            (plan.sectors.len(), t.elapsed().as_secs_f64())
        };
        let size = format!("2 * pi * 30 mm / {n} - 2 mm");
        let t = std::time::Instant::now();
        let r = s.execute("solid.cell_grid", &json!({"face": [30, 0, h / 2.0], "shape": "square", "size": size, "web": 2, "clip": "whole"})).unwrap();
        let secs = t.elapsed().as_secs_f64();
        let removed = v0 - volume(&s);
        eprintln!(
            "{n} round x {rows} rows, tube {h:.1} high: {cells} cells; plan {:.1} ms; command {secs:.2} s (feature ms {:?}); volume removed {removed:.0}; warning {:?}",
            plan_secs * 1000.0,
            r["ms"],
            r["warning"]
        );
    }
}

/// Two grids of about 500 cells on one tube (#23010): the outside wall (radius 30, 20 round) and
/// the bore (radius 27, 20 round), each 1 mm deep so that the two never meet in the 3 mm wall.
/// The wall grid fills its whole wall, so two grids at different heights of one wall are not a
/// case it has. Times each grid alone on a fresh tube, then the outside and the bore one after
/// the other on one tube, so the second grid's time can be set against its time alone.
/// Run by hand, on a quiet machine: `cargo test --release -p solidcraft-engine --lib
/// cell_grid_wall_speed_two_grids -- --ignored --nocapture`.
#[test]
#[ignore = "timing: run by hand"]
fn cell_grid_wall_speed_two_grids() {
    let p = 2.0 * std::f64::consts::PI * 30.0 / 20.0;
    let h = p * 25.0 + 2.0;
    let tube = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 30, "height": h, "base": [0, 0, 0], "body_name": "Tube"}));
        run(&mut s, "solid.cylinder", json!({"radius": 27, "height": h + 10.0, "base": [0, 0, -5], "operation": "cut", "targets": ["Tube"]}));
        s
    };
    // One grid on the wall of radius `r`: its cells (from the kernel's plan, as the feature
    // makes it), the command's time and the feature's ms.
    let grid = |s: &mut Session, r: f64| {
        use solidcraft_feature_cell_grid::data::{CellGridSpec, CellShape, Clip};
        use solidcraft_kernel::api::record::cell_grid_wall::WallDepth;
        let cells = {
            let st = s.model.state();
            let [b] = st.bodies.as_slice() else { panic!("one tube") };
            let wall = (0..b.body.face_count())
                .filter_map(|f| solidcraft_kernel::cylinder_wall(&b.body, f).ok())
                .find(|w| (w.radius - r).abs() < 1e-6)
                .expect("the wall");
            let pitch = 2.0 * std::f64::consts::PI * r / 20.0;
            let mut spec = CellGridSpec {
                shape: CellShape::Square,
                size: pitch - 2.0,
                web: 2.0,
                clip: Clip::Whole,
                ..solidcraft_feature_cell_grid::route::default_cell_grid()
            };
            spec.anchor = solidcraft_feature_cell_grid::route::default_wall_anchor(&wall, &spec).unwrap();
            solidcraft_feature_cell_grid::route::plan_wall_cell_grid(&wall, &spec, WallDepth::Through).unwrap().sectors.len()
        };
        let size = format!("2 * pi * {r} mm / 20 - 2 mm");
        let t = std::time::Instant::now();
        let out = s
            .execute("solid.cell_grid", &json!({"face": [r, 0, h / 2.0], "shape": "square", "size": size, "web": 2, "clip": "whole", "depth": 1}))
            .unwrap();
        let secs = t.elapsed().as_secs_f64();
        (cells, secs, out["ms"].clone())
    };
    let mut total = 0.0;
    for (label, radii) in [("outside alone", &[30.0][..]), ("bore alone", &[27.0][..]), ("outside then bore", &[30.0, 27.0][..])] {
        let mut s = tube();
        let mut sum = 0.0;
        for (i, &r) in radii.iter().enumerate() {
            let (cells, secs, ms) = grid(&mut s, r);
            sum += secs;
            eprintln!("{label}: grid {} (r {r}): {cells} cells; command {secs:.2} s (feature ms {ms:?})", i + 1);
        }
        let st = s.model.state();
        assert!(st.bodies.iter().all(|b| b.body.validity().is_empty() && b.body.shell_count() == 1));
        eprintln!("{label}: total {sum:.2} s");
        total += sum;
    }
    eprintln!("all runs: {total:.2} s");
}

/// A Cell Grid cut drawn on a plate's top face in the outward (positive) direction touches the
/// face without removing material and must warn, including with `through_all: true` and alongside
/// the >100-cell warning (#25112).
#[test]
fn a_cell_grid_cut_touching_a_face_without_removing_material_warns() {
    let make_plate_with_top_sketch = || {
        let mut s = crate::session();
        run(
            &mut s,
            "solid.box",
            json!({"name": "Plate", "body_name": "Plate", "corner": [0, 0, 0], "length": 200, "width": 120, "height": 4, "operation": "new_body"}),
        );
        run(&mut s, "sketch.create", json!({"name": "Field", "plane": "XY", "offset": 4}));
        run(&mut s, "sketch.rectangle.rounded", json!({"p0": [10, 10], "p1": [190, 110], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };

    // Default positive direction cuts upward into air from z = 4: warns and leaves volume intact.
    let mut s = make_plate_with_top_sketch();
    let r = run(
        &mut s,
        "solid.cell_grid",
        json!({"name": "Hex", "sketch": "Field", "size": 20, "web": 3, "depth": 4, "clip": "whole", "targets": ["Plate"]}),
    );
    let w = r["warning"].as_str().unwrap_or("");
    assert!(w.contains("the cut removes no material"), "expected no-material warning, got {r}");
    assert!((volume(&s) - 96_000.0).abs() < 1e-6, "{}", volume(&s));

    // Cutting into the plate (negative direction) removes material with no warning.
    let mut s = make_plate_with_top_sketch();
    let r = run(
        &mut s,
        "solid.cell_grid",
        json!({"name": "Hex", "sketch": "Field", "size": 20, "web": 3, "depth": 4, "direction": "negative", "clip": "whole", "targets": ["Plate"]}),
    );
    assert!(r["warning"].is_null(), "a cut that removes material must not warn: {r}");
    assert!(volume(&s) < 96_000.0 - 100.0, "{}", volume(&s));

    // `through_all: true` cutting upward into air also warns.
    let mut s = make_plate_with_top_sketch();
    let r = run(
        &mut s,
        "solid.cell_grid",
        json!({"name": "Hex", "sketch": "Field", "size": 20, "web": 3, "through_all": true, "clip": "whole", "targets": ["Plate"]}),
    );
    let w = r["warning"].as_str().unwrap_or("");
    assert!(w.contains("the cut removes no material"), "through_all into air must warn: {r}");

    // Over 100 cells into air keeps both the large-count warning and the no-material warning.
    let mut s = make_plate_with_top_sketch();
    let r = run(
        &mut s,
        "solid.cell_grid",
        json!({"name": "Dense", "sketch": "Field", "size": 10, "web": 2, "depth": 4, "clip": "whole", "targets": ["Plate"]}),
    );
    let w = r["warning"].as_str().unwrap_or("");
    assert!(w.contains("takes a while") && w.contains("the cut removes no material"), "both warnings expected, got {r}");
}

/// #25863: Voronoi cells snapped to the outline keep sharp or tighter corners there; the grid
/// says so instead of nothing.
#[test]
fn voronoi_corners_a_bit_of_the_corner_radius_cannot_cut_are_warned_of() {
    let grid = |clip: &str| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"body_name":"Plate","corner":[0,0,0],"length":200,"width":120,"height":6,"operation":"new_body"}));
        run(&mut s, "sketch.create", json!({"name":"Field","plane":"XY","offset":6}));
        run(&mut s, "sketch.rectangle.rounded", json!({"p0":[15,15],"p1":[185,105],"radius":8}));
        run(&mut s, "sketch.finish", json!({}));
        let r = run(
            &mut s,
            "solid.cell_grid",
            json!({"sketch":"Field","size":25,"web":5,"through_all":true,"direction":"negative","targets":["Plate"],"shape":"voronoi","corner_radius":3.5,"clip":clip}),
        );
        r["warning"].as_str().unwrap_or("").to_string()
    };
    let snapped = grid("snap");
    assert!(snapped.contains("corner radius of 3.5 mm"), "{snapped}");
    assert!(!grid("whole").contains("corner radius"), "whole cells are all rounded as asked");
}

#[test]
fn timeline_edit_refuses_voronoi_fields_on_another_shape() {
    let mut s = plate(62.0, 3.0);
    let f = cut(&mut s, json!({"shape": "hexagon", "size": 12, "web": 3, "depth": 1.5, "name": "Vents"})).unwrap()["feature"].clone();
    let before = s.doc.to_json();
    for set in [json!({"corner_radius": 3.3}), json!({"seed": 4}), json!({"irregularity": 0.5})] {
        let e = s.execute("timeline.edit", &json!({"feature": f, "set": set})).unwrap_err().to_string();
        assert!(e.contains("is for `shape: voronoi`"), "{set}: {e}");
    }
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "timeline.edit", json!({"feature": f, "set": {"web": 4}}));
    // Giving a voronoi grid another shape drops its own fields.
    run(&mut s, "timeline.edit", json!({"feature": f, "set": {"shape": "voronoi", "seed": 2, "corner_radius": 0.5}}));
    run(&mut s, "timeline.edit", json!({"feature": f, "set": {"shape": "hexagon"}}));
    let def = run(&mut s, "timeline.inspect", json!({"feature": f})).to_string();
    assert!(!def.contains("\"seed\":\"") && !def.contains("\"corner_radius\":\""), "{def}");
}
