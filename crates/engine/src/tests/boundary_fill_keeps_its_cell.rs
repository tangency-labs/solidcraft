use super::*;
use solidcraft_doc::{Document, FeatureKind, FillCell};

/// The part of #45357: a 40 x 30 x 10 mm `Block` as wide as the parameter W along x, and a `Post`
/// 50 x 10 x 20 mm from x = 10 and z = 5 that stands in it. `F` fills the cell at `cell`.
fn block_and_post(cell: [f64; 3], more: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [10, 5, 5], "length": 50, "width": 10, "height": 20, "operation": "new", "body_name": "Post"}));
    let mut fill = json!({"tools": ["Block", "Post"], "cells": [cell], "operation": "new", "body_name": "Fill", "name": "F"});
    for (key, value) in more.as_object().unwrap() {
        fill[key.as_str()] = value.clone();
    }
    run(&mut s, "solid.boundary_fill", fill);
    s
}

/// A point of the post outside the block of 40 mm, and one inside both.
const OUTSIDE: [f64; 3] = [50.0, 10.0, 7.0];
const INSIDE: [f64; 3] = [20.0, 10.0, 7.0];

fn set(s: &mut Session, name: &str, mm: f64) {
    run(s, "parameters.change", json!({"name": name, "expression": format!("{mm} mm")}));
}

/// The post outside a block `w` wide: 10,000 mm³ less the 10 x 5 mm they share from x = 10 on.
fn post_outside(w: f64) -> f64 {
    10_000.0 - (w.min(60.0) - 10.0) * 50.0
}

fn said(s: &Session) -> (Option<String>, Option<String>) {
    let id = s.doc.find_feature("F").unwrap().id;
    let r = s.model.result(id).unwrap();
    (r.error.clone(), r.warning.clone())
}

#[track_caller]
fn assert_fill(s: &Session, want: f64, when: &str) {
    assert_eq!(said(s), (None, None), "{when}");
    let got = sound_volume(s, "Fill");
    assert!((got - want).abs() < 1e-6, "{when}: {got} for {want}");
}

fn saved_and_opened(s: &Session) -> Session {
    Session::new(Document::from_json(&s.doc.to_json()).unwrap())
}

fn kept(s: &Session) -> Vec<FillCell> {
    match &s.doc.find_feature("F").unwrap().kind {
        FeatureKind::BoundaryFill { cell_sides, .. } => cell_sides.clone(),
        other => panic!("{other:?}"),
    }
}

/// The block grows past the point that picked the post outside it: the fill stays the post outside
/// the block, on the point's edge too, also with its tools removed and after the design is saved and
/// opened. It took the post inside the block, 2,100 mm³ for 7,900 at 52 mm, with nothing said.
#[test]
fn a_fill_keeps_its_cell_when_a_tool_grows_over_its_point() {
    for remove_tools in [false, true] {
        let mut s = block_and_post(OUTSIDE, json!({"remove_tools": remove_tools}));
        for w in [40.0, 48.0, 50.0, 52.0, 60.0, 70.0, 40.0] {
            set(&mut s, "W", w);
            assert_fill(&s, post_outside(w), &format!("W {w}, tools removed {remove_tools}"));
            assert_fill(&saved_and_opened(&s), post_outside(w), &format!("W {w}, opened"));
            assert_eq!(s.model.state().bodies.len(), if remove_tools { 1 } else { 3 });
        }
    }
}

/// The part of the post in the block, the block made shorter than the point and than the post's start:
/// the fill gets smaller, then says that its cell is gone. It never becomes the post outside.
#[test]
fn a_fill_whose_cell_is_gone_says_so() {
    let mut s = block_and_post(INSIDE, json!({}));
    for (w, want) in [(40.0, 1500.0), (15.0, 250.0)] {
        set(&mut s, "W", w);
        assert_fill(&s, want, &format!("W {w}"));
    }
    set(&mut s, "W", 8.0);
    let (error, _) = said(&s);
    assert!(error.as_ref().is_some_and(|e| e.contains("the cell picked at [20, 10, 7] is gone")), "{error:?}");
    assert!(s.model.state().body("Fill").is_none());
    set(&mut s, "W", 40.0);
    assert_fill(&s, 1500.0, "back");
}

/// Edits while the point is in the other cell: of the operation, of the tools' order, and a tool
/// renamed. The cell stays, also when the same cell is sent again with every parameter.
#[test]
fn a_fill_keeps_its_cell_through_edits_made_while_its_point_is_elsewhere() {
    let mut s = block_and_post(OUTSIDE, json!({}));
    set(&mut s, "W", 52.0);
    let want = post_outside(52.0);
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"remove_tools": true}}));
    assert_fill(&s, want, "tools removed");
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"remove_tools": false}}));
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Slab"}));
    assert_fill(&s, want, "a tool renamed");
    assert!(kept(&s)[0].is_inside("Slab") == Some(false) && kept(&s)[0].is_inside("Post") == Some(true), "{:?}", kept(&s));
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"tools": ["Post", "Slab"]}}));
    assert_fill(&s, want, "the tools in another order");
    let params = json!({"tools": ["Slab", "Post"], "cells": [OUTSIDE], "operation": "new", "body_name": "Fill"});
    run(&mut s, "timeline.redefine", json!({"feature": "F", "command": "solid.boundary_fill", "params": params}));
    assert_fill(&s, want, "made again with the same point");
    // Another point picks its cell anew.
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"cells": [[51, 10, 8]]}}));
    assert_fill(&s, 2100.0, "a point in the block");
    set(&mut s, "W", 40.0);
    assert_fill(&s, 1500.0, "and it keeps that cell");
}

/// A tool added by an edit has no saved side: the point tells it while it is in its cell, else the
/// fill says that the cell may be another one. A tool taken away is dropped.
#[test]
fn a_tool_added_to_a_fill_is_asked_by_the_point_and_one_taken_away_is_dropped() {
    let with_end = |w: f64| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
        run(&mut s, "solid.box", json!({"length": "W", "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"corner": [10, 5, 5], "length": 50, "width": 10, "height": 20, "operation": "new", "body_name": "Post"}));
        // 5 x 10 x 5 mm of the post's far end.
        run(&mut s, "solid.box", json!({"corner": [55, 5, 20], "length": 9, "width": 10, "height": 9, "operation": "new", "body_name": "End"}));
        run(
            &mut s,
            "solid.boundary_fill",
            json!({"tools": ["Block", "Post"], "cells": [OUTSIDE], "operation": "new", "body_name": "Fill", "name": "F"}),
        );
        set(&mut s, "W", w);
        run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"tools": ["Block", "Post", "End"]}}));
        s
    };
    let mut s = with_end(40.0);
    assert_fill(&s, post_outside(40.0) - 250.0, "the point still in its cell");
    set(&mut s, "W", 52.0);
    assert_fill(&s, post_outside(52.0) - 250.0, "and then not");
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"tools": ["Post"]}}));
    assert_fill(&s, 10_000.0, "the post alone");
    assert!(kept(&s)[0].outside.is_empty());

    let s = with_end(52.0);
    let (error, warning) = said(&s);
    assert!(error.is_none() && warning.as_ref().is_some_and(|w| w.contains("may be another one now")), "{error:?} {warning:?}");
    assert!((sound_volume(&s, "Fill") - (post_outside(52.0) - 250.0)).abs() < 1e-6);
}

/// The bore of a cup under a plane, the plane moved below the point: still the bore up to the plane.
/// With the plane under the bore's floor nothing closed is left, and the fill says so. The side of the
/// plane is kept as a direction, so the plane turned over changes nothing.
#[test]
fn a_fill_keeps_its_side_of_a_plane_that_passes_its_point() {
    let mut s = Session::default();
    plane_fill_cup(&mut s);
    run(
        &mut s,
        "solid.boundary_fill",
        json!({"tools": ["Cup"], "planes": ["Cap"], "cells": [[0, 0, 20]], "operation": "new", "body_name": "Fill", "name": "F"}),
    );
    let bore = |cap: f64| PI * 36.0 * (cap - 10.0);
    for cap in [30.0, 15.0, 20.0, 38.0] {
        set(&mut s, "cap_z", cap);
        assert_eq!(said(&s), (None, None), "cap {cap}");
        assert!(rel(sound_volume(&s, "Fill"), bore(cap)) < 1e-9, "cap {cap}");
    }
    set(&mut s, "cap_z", 8.0);
    let (error, _) = said(&s);
    assert!(error.as_ref().is_some_and(|e| e.contains("is gone")), "{error:?}");
    set(&mut s, "cap_z", 15.0);
    let cell = kept(&s).remove(0);
    let plane = cad_values::Plane::named("XY").unwrap();
    assert_eq!(cell.is_above(0, &plane), Some(false));
    let turned = cad_values::Plane { y: plane.y * -1.0, ..plane };
    assert_eq!(cell.is_above(0, &turned), Some(true));
}

/// A design 0.78.0 saved keeps only the point: it opens and saves as it did, and goes by the point.
/// An edit of the fill keeps the cell the point is in then.
#[test]
fn a_fill_saved_by_0_78_0_goes_by_its_point_until_it_is_edited() {
    let saved = include_str!("fixtures/boundary-fill-post-0.78.0.json");
    let mut s = Session::new(Document::from_json(saved).unwrap());
    assert_fill(&s, post_outside(40.0), "as saved");
    assert!(kept(&s).is_empty() && !s.doc.to_json().contains("cell_sides"));
    set(&mut s, "W", 52.0);
    assert_fill(&s, 2100.0, "by its point, as in 0.78.0");
    set(&mut s, "W", 40.0);
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"remove_tools": true}}));
    set(&mut s, "W", 52.0);
    assert_fill(&s, post_outside(52.0), "once edited");
}

/// The tools go into a component of their own that stands elsewhere: the points and the ways to the
/// planes move with them, so the cell stays when the plane then passes the point.
#[test]
fn a_fill_keeps_its_cell_when_its_features_move_to_a_component() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "X", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": "X", "name": "Cut"}));
    run(
        &mut s,
        "solid.boundary_fill",
        json!({"tools": ["Cube"], "planes": ["Cut"], "cells": [[15, 10, 10]], "operation": "new", "body_name": "Fill", "name": "F"}),
    );
    let made = run(&mut s, "component.create", json!({"name": "Half"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let turn = json!({"occurrence": made["occurrence"], "axis": [0, 0, 1], "angle": "90 deg", "translate": [50, 0, 0], "capture": true, "move_grounded": true});
    run(&mut s, "occurrence.move", turn);
    let ids: Vec<u64> = ["F", "Cut"].iter().map(|n| s.doc.find_feature(n).unwrap().id).collect();
    let cube = s.model.state().body("Cube").unwrap().feature;
    run(&mut s, "component.move_features", json!({"features": [cube, ids[1], ids[0]], "component": "Half"}));
    assert_fill(&s, 4000.0, "in the component");
    set(&mut s, "X", 17.0);
    assert_fill(&s, 1200.0, "the plane past the point");
}

/// The fill is made again with a new point while the timeline is rolled back to before the post: the new
/// point's cell is kept as well, and stays when the block grows over the point.
#[test]
fn a_fill_picked_anew_behind_the_marker_keeps_its_cell() {
    let mut s = block_and_post(INSIDE, json!({}));
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    let params = json!({"tools": ["Block", "Post"], "cells": [[51, 10, 8]], "operation": "new", "body_name": "Fill"});
    run(&mut s, "timeline.redefine", json!({"feature": "F", "command": "solid.boundary_fill", "params": params}));
    run(&mut s, "timeline.roll_to", json!({}));
    assert_fill(&s, post_outside(40.0), "rolled forward");
    set(&mut s, "W", 52.0);
    assert_fill(&s, post_outside(52.0), "the block over the point");
}

/// `B` is the part of the cube `A` from (1, 2, 2) to (19, 18, 18). It stands in a component turned half round the x
/// axis, and `F` fills both below the plane at z = Z. With `B` as the first tool the saved point and the way to the
/// plane are measured from there, where down is up: the fill stays below, also while the plane is past the point.
#[test]
fn a_fill_keeps_its_side_of_a_plane_when_a_turned_tool_comes_first() {
    let made = |z: f64, later: f64| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "Z", "expression": "12 mm"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "A"}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "Z", "name": "Cut"}));
        let part = run(&mut s, "component.create", json!({"name": "Turned", "activate": true}));
        run(&mut s, "solid.box", json!({"length": 18, "width": 16, "height": 16, "corner": [1, 2, 2], "operation": "new", "body_name": "B"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let turn = json!({"occurrence": part["occurrence"], "axis": [1, 0, 0], "angle": "180 deg", "translate": [0, 20, 20], "capture": true, "move_grounded": true});
        run(&mut s, "occurrence.move", turn);
        let fill = json!({"tools": ["A", "B"], "planes": ["Cut"], "cells": [[15, 10, z]], "operation": "new", "body_name": "Fill", "name": "F"});
        run(&mut s, "solid.boundary_fill", fill);
        assert_fill(&s, 18.0 * 16.0 * 10.0, "as made");
        set(&mut s, "Z", later);
        assert_fill(&s, 18.0 * 16.0 * (later - 2.0), "the plane moved");
        s
    };
    // The point at z = 10 has the same numbers seen from either tool.
    for (z, later) in [(10.0, 12.0), (10.0, 6.0), (5.0, 4.0)] {
        let mut s = made(z, later);
        let params = json!({"tools": ["B", "A"], "planes": ["Cut"], "cells": [[15, 10, z]], "operation": "new", "body_name": "Fill"});
        run(&mut s, "timeline.redefine", json!({"feature": "F", "command": "solid.boundary_fill", "params": params}));
        assert_fill(&s, 18.0 * 16.0 * (later - 2.0), &format!("made again, the point at {z}, the plane at {later}"));
        let mut s = made(z, later);
        run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"tools": ["B", "A"]}}));
        assert_fill(&s, 18.0 * 16.0 * (later - 2.0), &format!("only the tools changed, the point at {z}, the plane at {later}"));
    }
}

/// Plane `P` at z = 20 stands on the post's top and comes after the fill, as an older design can hold it:
/// the fill uses it where it was saved. A cell picked anew by an edit is kept there too, and stays when
/// the block grows over its point.
#[test]
fn an_edited_fill_on_a_later_plane_on_a_face_keeps_its_cell() {
    let mut s = block_and_post(INSIDE, json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [50, 10, 25]}, "offset": -5, "name": "P"}));
    run(&mut s, "timeline.delete", json!({"feature": "F"}));
    let fill = json!({"tools": ["Block", "Post"], "planes": ["P"], "cells": [INSIDE], "operation": "new", "body_name": "Fill", "name": "F"});
    run(&mut s, "solid.boundary_fill", fill);
    run(&mut s, "timeline.reorder", json!({"feature": "P", "position": 3, "allow_errors": true}));
    let order: Vec<&str> = s.doc.features.iter().rev().take(2).map(|f| f.name.as_str()).collect();
    assert_eq!(order, ["P", "F"]);
    assert_fill(&s, 1500.0, "the plane behind it");
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"cells": [OUTSIDE]}}));
    // The post below the plane, 50 x 10 x 15 mm, less the 10 x 5 mm it shares with the block.
    let below = |w: f64| 7500.0 - (w - 10.0) * 50.0;
    assert_fill(&s, below(40.0), "another cell");
    set(&mut s, "W", 52.0);
    assert_fill(&s, below(52.0), "the block over its point");
}
