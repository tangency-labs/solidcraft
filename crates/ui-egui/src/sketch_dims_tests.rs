//! Real keyboard input must stay inside the dimensions of the shape being drawn.

use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

use super::{BOX, Room, apart, in_view};
use crate::scenario::Harness;

fn drawing(command: &str) -> Harness {
    let h = drawing_from_origin(command);
    assert_focus(&h, 0);
    h
}

/// `command` with its first point at the origin, whether or not it shows a box yet.
fn drawing_from_origin(command: &str) -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": command})).unwrap();
    h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [20, 10, 0]}})).unwrap();
    h
}

fn assert_focus(h: &Harness, index: usize) {
    let expected = egui::Id::unique(("sc_dim", index));
    assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(expected), "focus must stay in inline dimension {index}");
}

fn tab(h: &mut Harness, backwards: bool) {
    h.step(&json!({"key": "Tab", "shift": backwards})).unwrap();
}

fn type_value(h: &mut Harness, text: &str) {
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": text})).unwrap();
}

#[test]
fn tabs_cycle_rectangle_dimensions_indefinitely_and_enter_commits_values() {
    for command in ["sketch.rectangle.two_point", "sketch.rectangle.center"] {
        let mut h = drawing(command);
        type_value(&mut h, "30");
        tab(&mut h, false);
        assert_focus(&h, 1);
        type_value(&mut h, "12");
        for i in 0..8 {
            tab(&mut h, false);
            assert_focus(&h, i % 2);
        }
        for i in 0..8 {
            tab(&mut h, true);
            assert_focus(&h, i % 2);
        }
        // Revisited locked dimensions are selected, so another value replaces them directly.
        h.step(&json!({"text": "14"})).unwrap();
        tab(&mut h, true);
        assert_focus(&h, 0);
        h.step(&json!({"text": "32"})).unwrap();
        let dims = &h.app.tool.as_ref().unwrap().dims;
        assert_eq!(dims.iter().map(|d| d.value.as_str()).collect::<Vec<_>>(), ["32", "14"]);
        assert!(dims.iter().all(|d| d.locked));
        h.step(&json!({"key": "Enter"})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert_eq!(sketch.sketch.curves.iter().filter(|curve| !curve.construction).count(), 4);
        assert_eq!(sketch.profiles.len(), 1);
        assert!((sketch.profiles[0].area - 448.0).abs() < 1e-6, "{command}: {}", sketch.profiles[0].area);
    }
}

#[test]
fn line_dimensions_wrap_both_directions_and_enter_uses_length_and_angle() {
    let mut h = drawing("sketch.line");
    type_value(&mut h, "10");
    tab(&mut h, false);
    type_value(&mut h, "45 deg");
    for i in 0..6 {
        tab(&mut h, false);
        assert_focus(&h, i % 2);
    }
    tab(&mut h, true);
    assert_focus(&h, 0);
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sketch.sketch.curves.len(), 1);
    let points: Vec<_> = sketch.sketch.points.iter().map(|point| point.pos).collect();
    assert!(points.iter().any(|point| (point.x - 10.0 / 2f64.sqrt()).abs() < 1e-6 && (point.y - 10.0 / 2f64.sqrt()).abs() < 1e-6));
}

#[test]
fn single_dimension_keeps_focus_for_tab_and_shift_tab() {
    let mut h = drawing("sketch.circle.center");
    type_value(&mut h, "8");
    for backwards in [false, false, true, true, false] {
        tab(&mut h, backwards);
        assert_focus(&h, 0);
    }
    assert_eq!(h.app.tool.as_ref().unwrap().dims[0].value, "8");
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sketch.profiles.len(), 1);
    assert!((sketch.profiles[0].area - std::f64::consts::PI * 16.0).abs() < 1e-6);
}

#[test]
fn forward_tab_completes_expression_then_cycles_and_shift_tab_moves_back() {
    let mut h = drawing("sketch.rectangle.two_point");
    h.app.run("parameters.add", json!({"name": "width", "expression": "24 mm"})).unwrap();
    h.frames(2);
    type_value(&mut h, "wid");
    tab(&mut h, false);
    assert_focus(&h, 0);
    assert_eq!(h.app.tool.as_ref().unwrap().dims[0].value, "width");
    tab(&mut h, false);
    assert_focus(&h, 1);
    type_value(&mut h, "5");
    tab(&mut h, true);
    assert_focus(&h, 0);
    type_value(&mut h, "wid");
    tab(&mut h, true);
    assert_focus(&h, 1);
    assert_eq!(h.app.tool.as_ref().unwrap().dims[0].value, "wid", "Shift+Tab must navigate rather than accepting a completion");
    tab(&mut h, true);
    assert_focus(&h, 0);
    tab(&mut h, false);
    assert_focus(&h, 0);
    assert_eq!(h.app.tool.as_ref().unwrap().dims[0].value, "width");
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sketch.profiles.len(), 1);
    assert!((sketch.profiles[0].area - 120.0).abs() < 1e-6);
}

/// #3257: clicking a parameter suggestion under a line's length box puts the name in the box,
/// which keeps the focus; the click places nothing, and Enter draws the line that long.
#[test]
fn clicking_a_parameter_suggestion_fills_the_length_box() {
    let mut h = drawing("sketch.line");
    h.app.run("parameters.add", json!({"name": "width", "expression": "24 mm"})).unwrap();
    h.frames(2);
    type_value(&mut h, "wid");
    h.frames(1);
    h.step(&json!({"click": {"handle": "dialog:suggestion:0"}})).unwrap();
    h.frames(1);
    assert_focus(&h, 0);
    assert_eq!(h.app.tool.as_ref().unwrap().dims[0].value, "width");
    let sketch =
        |h: &Harness| crate::open_meshing::session_world(&h.app.session).sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.curves.len();
    assert_eq!(sketch(&h), 0, "the click on the list placed no point");
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.curves.len(), 1);
    let length = sk.shape(0).map(|s| match s {
        solidcraft_engine::sketch::Shape::Line { a, b } => a.dist(b),
        _ => 0.0,
    });
    assert!(length.is_some_and(|l| (l - 24.0).abs() < 1e-6), "{length:?}");
}

/// #3278: after the 2-point circle's first point, a Diameter box takes the keyboard; the typed
/// diameter sets the second point along the cursor's direction, and Enter draws that circle.
#[test]
fn two_point_circle_takes_a_typed_diameter() {
    let mut h = drawing("sketch.circle.two_point");
    assert_eq!(h.app.tool.as_ref().unwrap().dims.iter().map(|b| b.label).collect::<Vec<_>>(), ["Diameter"]);
    type_value(&mut h, "30");
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.curves.len(), 1, "{:?}", h.app.status);
    assert!(sk.radius(0).is_some_and(|r| (r - 15.0).abs() < 1e-6), "{:?}", sk.radius(0));
    let c = sk.center(0).unwrap();
    // From the first point (the origin) toward the cursor at (20, 10).
    let dir = cad_values::Vec2::new(20.0, 10.0).normalized().unwrap();
    assert!((c - dir * 15.0).len() < 1e-6, "{c:?}");
}

/// #10279: the Ellipse tool shows a Major radius box after the centre and a Minor radius box after
/// the end of the major axis. The typed values size the ellipse and become its two dimensions,
/// the major radius one kept from the first stage.
#[test]
fn an_ellipse_takes_a_typed_major_and_minor_radius() {
    use solidcraft_engine::doc::expr::Kind;
    use solidcraft_engine::sketch::CurveKind;
    let labels = |h: &Harness| h.app.tool.as_ref().unwrap().dims.iter().map(|b| b.label).collect::<Vec<_>>();
    let mut h = drawing("sketch.ellipse");
    assert_eq!(labels(&h), ["Major radius"]);
    type_value(&mut h, "25");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.step(&json!({"move": {"world": [0, 30, 0]}})).unwrap();
    assert_eq!(labels(&h), ["Minor radius"]);
    assert_focus(&h, 0);
    type_value(&mut h, "8");
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    // The ellipse and its two axes (the default ellipse_axes preference).
    assert_eq!(sk.curves.len(), 3, "{:?}", h.app.status);
    let Some(CurveKind::Ellipse { c, m, r }) = sk.curves.iter().map(|k| k.kind.clone()).find(|k| matches!(k, CurveKind::Ellipse { .. })) else {
        panic!("{:?}", sk.curves)
    };
    let (c, m) = (sk.point(c).unwrap(), sk.point(m).unwrap());
    // From the centre (the origin) toward the cursor at (20, 10).
    let dir = cad_values::Vec2::new(20.0, 10.0).normalized().unwrap();
    assert!(c.len() < 1e-6 && (m - dir * 25.0).len() < 1e-6, "{c:?} {m:?}");
    assert!((r - 8.0).abs() < 1e-6, "{r}");
    let doc = &h.app.session.doc;
    let mut sizes: Vec<f64> = doc.params.iter().filter(|p| p.model).filter_map(|p| doc.eval(&p.name, Kind::Length).ok()).collect();
    sizes.sort_by(f64::total_cmp);
    assert_eq!(sizes.len(), 2, "{sizes:?}");
    assert!((sizes[0] - 8.0).abs() < 1e-6 && (sizes[1] - 25.0).abs() < 1e-6, "{sizes:?}");
}

#[test]
fn inch_live_lengths_use_design_units_and_typed_four_digits_commit_in_inches() {
    let mut h = Harness::new();
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.step(&json!({"start":"sketch.rectangle.two_point"})).unwrap();
    h.step(&json!({"click":{"world":[0,0,0]}})).unwrap();
    h.step(&json!({"move":{"world":[25.4,12.7,0]}})).unwrap();
    let dims = &h.app.tool.as_ref().unwrap().dims;
    // Pointer snapping rounds in model space; displayed values must still be inches.
    assert!((dims[0].value.parse::<f64>().unwrap() - 1.0).abs() < 0.01);
    assert!((dims[1].value.parse::<f64>().unwrap() - 0.5).abs() < 0.01);
    type_value(&mut h, "1.2345");
    tab(&mut h, false);
    type_value(&mut h, "0.500");
    let tool = h.app.tool.as_ref().unwrap();
    assert!((crate::sketch_dims::locked_value(&h.app, tool, "Width").unwrap() - 31.3563).abs() < 1e-6);
    assert!((crate::sketch_dims::locked_value(&h.app, tool, "Height").unwrap() - 12.7).abs() < 1e-6);
    h.step(&json!({"key":"Enter"})).unwrap();
    let st = h.app.session.world_state().unwrap();
    let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert!(sk.constraints.iter().any(|c| c.kind.value().is_some_and(|v| (v - 31.3563).abs() < 1e-6)));
}

/// A conic's fullness is a typed value as well as a drag. The Rho box takes the keyboard once
/// the chord is down, shows the parabola the command would otherwise default to, and the value
/// typed into it reaches the command when the apex is placed.
#[test]
fn a_typed_rho_shapes_the_conic_whose_apex_is_placed_next() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": "sketch.conic"})).unwrap();
    h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [40, 0, 0]}})).unwrap();
    // One point down is a chord with one end: there is no shape to put a number on yet.
    assert!(h.app.tool.as_ref().unwrap().dims.is_empty());
    h.step(&json!({"click": {"world": [40, 0, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [20, 20, 0]}})).unwrap();
    assert_focus(&h, 0);
    let dims = &h.app.tool.as_ref().unwrap().dims;
    assert_eq!(dims.iter().map(|d| d.label).collect::<Vec<_>>(), ["Rho"]);
    assert_eq!(dims[0].value, "0.5", "the live box reads as a ratio, not as a rounded count");
    assert!(!dims[0].locked);

    type_value(&mut h, "0.8");
    assert!(h.app.tool.as_ref().unwrap().dims[0].locked);
    h.step(&json!({"key": "Enter"})).unwrap();

    let state = h.app.session.world_state().unwrap();
    let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let (apex, rho) = sketch
        .curves
        .iter()
        .find_map(|curve| match curve.kind {
            solidcraft_engine::sketch::CurveKind::Conic { apex, rho, .. } => Some((apex, rho)),
            _ => None,
        })
        .expect("the typed value placed a conic");
    assert!((rho - 0.8).abs() < 1e-9, "typed rho reached the command: {rho}");
    // The apex lands where the cursor was, within the pixel the cursor was converted through.
    assert!(sketch.point(apex).unwrap().dist(cad_values::Vec2::new(20.0, 20.0)) < 0.5, "{:?}", sketch.point(apex));
}

/// A rho the command would refuse stays in its box to be corrected, and places nothing.
#[test]
fn a_rho_outside_zero_to_one_is_refused_before_it_reaches_the_command() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": "sketch.conic"})).unwrap();
    h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
    h.step(&json!({"click": {"world": [40, 0, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [20, 20, 0]}})).unwrap();
    type_value(&mut h, "5");
    h.step(&json!({"key": "Enter"})).unwrap();

    let state = h.app.session.world_state().unwrap();
    let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert!(sketch.curves.is_empty(), "a refused rho must place nothing");
    let tool = h.app.tool.as_ref().expect("the tool stays active for a correction");
    assert_eq!(tool.pts.len(), 2, "the chord stays down");
    assert_eq!(tool.dims.iter().map(|d| d.value.as_str()).collect::<Vec<_>>(), ["5"], "the refused value stays in its box");
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "the refusal is reported");
}

/// Rounded Rectangle (#891): typed width, height and corner radius make one profile whose
/// size is the typed overall size; the radius stays its own parameter.
#[test]
fn rounded_rectangle_takes_typed_width_height_and_radius() {
    let mut h = drawing("sketch.rectangle.rounded");
    assert_eq!(h.app.tool.as_ref().unwrap().dims.iter().map(|d| d.label).collect::<Vec<_>>(), ["Width", "Height", "Radius"]);
    type_value(&mut h, "30");
    tab(&mut h, false);
    type_value(&mut h, "16");
    tab(&mut h, false);
    assert_focus(&h, 2);
    type_value(&mut h, "4");
    let undo = h.app.session.undo.len();
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let kinds: Vec<_> = sketch.sketch.curves.iter().map(|c| matches!(c.kind, solidcraft_engine::sketch::CurveKind::Arc { .. })).collect();
    assert_eq!(kinds.iter().filter(|arc| **arc).count(), 4, "four corner arcs");
    assert_eq!(kinds.len(), 9, "four sides, four arcs and the centre's construction diagonal");
    assert_eq!(sketch.sketch.curves.iter().filter(|c| c.construction).count(), 1, "only the diagonal is construction");
    assert_eq!(sketch.profiles.len(), 1);
    let want = 30.0 * 16.0 - (4.0 - std::f64::consts::PI) * 16.0;
    assert!((sketch.profiles[0].area - want).abs() < 1e-6, "area {} want {want}", sketch.profiles[0].area);
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

/// #43711: in an inch design the Radius box of a Rounded Rectangle makes the size its preview shows,
/// typed as `0.25` or as `1/4`. The command reads both in millimetres, so the box sends the unit.
#[test]
fn a_rounded_rectangles_radius_box_makes_the_inches_its_preview_shows() {
    use solidcraft_engine::sketch::CurveKind;
    for text in ["0.25", "1/4", "(1 + 1) / 8", "6.35 mm"] {
        let mut h = Harness::new();
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.step(&json!({"start": "sketch.rectangle.rounded"})).unwrap();
        h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
        h.step(&json!({"move": {"world": [60, 40, 0]}})).unwrap();
        type_value(&mut h, "3");
        tab(&mut h, false);
        type_value(&mut h, "2");
        tab(&mut h, false);
        type_value(&mut h, text);
        let shown = crate::sketch_dims::locked_value(&h.app, h.app.tool.as_ref().unwrap(), "Radius").unwrap();
        assert!((shown - 6.35).abs() < 1e-9, "{text}: the preview's radius is {shown}");
        h.step(&json!({"key": "Enter"})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let arcs: Vec<f64> = sketch
            .curves
            .iter()
            .filter_map(|c| if let CurveKind::Arc { c, a, .. } = c.kind { Some(sketch.points[c].pos.dist(sketch.points[a].pos)) } else { None })
            .collect();
        assert!(arcs.len() == 4 && arcs.iter().all(|r| (r - 6.35).abs() < 1e-6), "{text}: {arcs:?}, {:?}", h.app.status);
    }
}

/// Without a typed radius the corners get a fifth of the shorter side.
#[test]
fn rounded_rectangle_clicks_use_a_default_radius() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": "sketch.rectangle.rounded"})).unwrap();
    h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
    h.step(&json!({"click": {"sketch": [40, 20]}})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sketch.profiles.len(), 1, "{:?}", h.app.status);
    let (w, hh) = (40.0, 20.0);
    let r: f64 = 0.2 * 20.0;
    let want = w * hh - (4.0 - std::f64::consts::PI) * r * r;
    assert!((sketch.profiles[0].area - want).abs() < 0.05 * want, "area {} want about {want}", sketch.profiles[0].area);
}

#[test]
fn a_typed_rectangle_side_still_previews_while_the_other_side_is_collapsed() {
    let h = Harness::new();
    crate::tool_modifiers::set_square_rectangle(false);
    for command in ["sketch.rectangle.two_point", "sketch.rectangle.center", "sketch.rectangle.rounded"] {
        for axis in 0..2 {
            let mut tool = crate::tools::Tool::for_command(command).unwrap();
            tool.pts.push((super::Vec2::ZERO, None));
            tool.dims = super::boxes_for(command, 1);
            tool.dims[axis].value = "10".into();
            tool.dims[axis].locked = true;
            let extent = if command == "sketch.rectangle.center" { 5.0 } else { 10.0 };
            let (pointer, expected) = if axis == 0 {
                (super::Vec2::new(20.0, 0.0), super::Vec2::new(extent, 0.0))
            } else {
                (super::Vec2::new(0.0, 20.0), super::Vec2::new(0.0, extent))
            };
            assert_eq!(super::effective(&h.app, &tool, pointer), expected, "{command}: typed axis {axis}");
        }
    }
}

#[test]
fn a_typed_square_side_drops_a_matching_corner_snap_so_the_size_can_change() {
    let h = Harness::new();
    for command in ["sketch.rectangle.two_point", "sketch.rectangle.center", "sketch.rectangle.rounded"] {
        let mut tool = crate::tools::Tool::for_command(command).unwrap();
        tool.pts.push((super::Vec2::ZERO, None));
        tool.dims = super::boxes_for(command, 1);
        tool.dims[0].value = "10".into();
        tool.dims[0].locked = true;
        tool.square = true;
        let extent = if command == "sketch.rectangle.center" { 5.0 } else { 10.0 };
        let corner = super::Vec2::new(extent, extent);
        let snapped = (corner, Some(format!("on:side:{extent},{extent}")));
        assert_eq!(super::placed(&h.app, &tool, &snapped), (corner, None), "{command}: the typed side must remain free to resize");
        tool.dims[0].locked = false;
        assert_eq!(super::placed(&h.app, &tool, &snapped), snapped, "{command}: an untyped square keeps a corner already on its snap");
    }
}

#[test]
fn square_rectangle_keeps_a_single_typed_size_after_shift_is_released() {
    for command in ["sketch.rectangle.two_point", "sketch.rectangle.center", "sketch.rectangle.rounded"] {
        let mut h = drawing(command);
        h.app.preferences.sketch_square_rectangles = true;
        h.step(&json!({"move": {"world": [20, 10, 0]}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"move": {"world": [20, 10, 0]}, "shift": true})).unwrap();
        h.step(&json!({"text": "10", "shift": true})).unwrap();
        h.step(&json!({"move": {"world": [25, 4, 0]}})).unwrap();
        let undo = h.app.session.undo.len();
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{command}: {:?}", h.app.status);
        assert!(!h.app.tool.as_ref().unwrap().square, "{command}: the next shape starts without a latched modifier");
        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let want = if command == "sketch.rectangle.rounded" { 100.0 - (4.0 - std::f64::consts::PI) * 4.0 } else { 100.0 };
        assert_eq!(sketch.profiles.len(), 1, "{command}");
        assert!((sketch.profiles[0].area - want).abs() < 1e-6, "{command}: area {} want {want}", sketch.profiles[0].area);
        assert!(sketch.sketch.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Equal { .. })), "{command}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "{command}: one undo step");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.world_state().unwrap().sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.curves.is_empty());
    }
}

#[test]
fn a_typed_square_keeps_the_rectangles_can_turn_option_after_shift_is_released() {
    use solidcraft_engine::sketch::ConstraintKind;

    for command in ["sketch.rectangle.two_point", "sketch.rectangle.center"] {
        let mut h = drawing(command);
        h.app.preferences.sketch_square_rectangles = true;
        h.app.tool.as_mut().unwrap().rotatable = true;
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"move": {"world": [20, 10, 0]}, "shift": true})).unwrap();
        h.step(&json!({"text": "10", "shift": true})).unwrap();
        assert!(h.app.tool.as_ref().unwrap().square, "{command}: typing under Shift holds the square action");
        h.step(&json!({"move": {"world": [25, 4, 0]}})).unwrap();
        let undo = h.app.session.undo.len();
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{command}: {:?}", h.app.status);

        let tool = h.app.tool.as_ref().unwrap();
        assert!(tool.pts.is_empty() && !tool.square, "{command}: the next rectangle starts without a latched square");
        assert!(tool.rotatable, "{command}: finishing a square keeps Can turn selected");
        assert_eq!(h.app.session.undo.len(), undo + 1, "{command}: the square and its typed side share one undo step");

        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert!(sketch.report.ok(), "{command}: {:?}", sketch.report);
        assert_eq!(sketch.profiles.len(), 1, "{command}");
        assert!((sketch.profiles[0].area - 100.0).abs() < 1e-6, "{command}: the single typed 10 mm side sets both sides");
        let count = |kind: fn(&ConstraintKind) -> bool| sketch.sketch.constraints.iter().filter(|constraint| kind(&constraint.kind)).count();
        let horizontal = count(|kind| matches!(kind, ConstraintKind::Horizontal { .. }));
        let vertical = count(|kind| matches!(kind, ConstraintKind::Vertical { .. }));
        let parallel = count(|kind| matches!(kind, ConstraintKind::Parallel { .. }));
        let perpendicular = count(|kind| matches!(kind, ConstraintKind::Perpendicular { .. }));
        let equal = count(|kind| matches!(kind, ConstraintKind::Equal { .. }));
        // Can turn supplies one removable horizontal constraint and relative side constraints.
        // The typed square adds Equal; neither option may replace the other in run_shape.
        assert_eq!((horizontal, vertical, parallel, perpendicular, equal), (1, 0, 2, 1, 1), "{command}: {:?}", sketch.sketch.constraints);
    }
}

#[test]
fn releasing_shift_before_typing_keeps_a_rectangle_and_two_typed_sizes_override_a_square() {
    for both in [false, true] {
        let mut h = drawing("sketch.rectangle.two_point");
        h.app.preferences.sketch_square_rectangles = true;
        h.step(&json!({"move": {"world": [20, 10, 0]}, "shift": true})).unwrap();
        h.step(&json!({"move": {"world": [20, 10, 0]}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        if both {
            h.step(&json!({"move": {"world": [20, 10, 0]}, "shift": true})).unwrap();
        }
        h.step(&json!({"text": "30", "shift": both})).unwrap();
        if both {
            tab(&mut h, false);
            type_value(&mut h, "12");
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let want = if both { 360.0 } else { 300.0 };
        assert!((sketch.profiles[0].area - want).abs() < 1e-6, "area {} want {want}", sketch.profiles[0].area);
        assert!(!sketch.sketch.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Equal { .. })));
    }
}

#[test]
fn shift_makes_rounded_and_rotated_three_point_rectangles_square() {
    for command in ["sketch.rectangle.rounded", "sketch.rectangle.three_point"] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.preferences.sketch_square_rectangles = true;
        h.step(&json!({"start": command})).unwrap();
        h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
        if command == "sketch.rectangle.three_point" {
            h.step(&json!({"click": {"sketch": [6, 8]}})).unwrap();
        }
        h.step(&json!({"move": {"sketch": [20, -3]}, "shift": true})).unwrap();
        h.step(&json!({"click": {"sketch": [20, -3]}, "shift": true})).unwrap();
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{command}: {:?}", h.app.status);
        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let want = if command == "sketch.rectangle.rounded" { 400.0 - (4.0 - std::f64::consts::PI) * 16.0 } else { 100.0 };
        assert_eq!(sketch.profiles.len(), 1, "{command}");
        assert!((sketch.profiles[0].area - want).abs() < 1e-6, "{command}: area {} want {want}", sketch.profiles[0].area);
        assert!(sketch.sketch.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Equal { .. })), "{command}");
    }
}

#[test]
fn automatic_dimensions_give_a_square_one_driving_side_and_one_undo_step() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.preferences.sketch_square_rectangles = true;
    h.app.preferences.sketch_auto_dimensions = true;
    h.step(&json!({"start": "sketch.rectangle.two_point"})).unwrap();
    h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
    let undo = h.app.session.undo.len();
    h.step(&json!({"click": {"sketch": [20, 10]}, "shift": true})).unwrap();
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.params.iter().filter(|p| p.model).count(), 1, "one side defines a square");
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!((sketch.profiles[0].area - 400.0).abs() < 1e-6);
    assert!(sketch.sketch.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Equal { .. })));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.params.iter().all(|p| !p.model));
}

/// "Dimension new shapes" (Preferences › Sketch) is off by default: shapes drawn by clicks get no
/// dimensions. On, every size of the shape is dimensioned at its size as drawn, in the same undo
/// step as the shape.
#[test]
fn dimension_new_shapes_dimensions_every_size_only_when_on() {
    use solidcraft_engine::doc::expr::Kind;
    let dimensions = |h: &Harness| -> Vec<f64> {
        let doc = &h.app.session.doc;
        let mut values: Vec<f64> = doc.params.iter().filter(|p| p.model).filter_map(|p| doc.eval(&p.name, Kind::Length).ok()).collect();
        values.sort_by(f64::total_cmp);
        values
    };
    let rectangle = |h: &mut Harness| {
        h.step(&json!({"start": "sketch.rectangle.two_point"})).unwrap();
        h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
        h.step(&json!({"click": {"sketch": [40, 20]}})).unwrap();
    };

    let mut h = Harness::new();
    assert!(!h.app.preferences.sketch_auto_dimensions, "Dimension new shapes is on by default");
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    rectangle(&mut h);
    assert!(dimensions(&h).is_empty(), "off, yet the rectangle has dimensions {:?}", dimensions(&h));

    let mut h = Harness::new();
    h.app.preferences.sketch_auto_dimensions = true;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    rectangle(&mut h);
    let sizes = dimensions(&h);
    assert_eq!(sizes.len(), 2, "width and height: {sizes:?} {:?}", h.app.status);
    assert!((sizes[0] - 20.0).abs() < 0.5 && (sizes[1] - 40.0).abs() < 0.5, "{sizes:?}");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.step(&json!({"start": "sketch.circle.center"})).unwrap();
    h.step(&json!({"click": {"sketch": [70, 10]}})).unwrap();
    h.step(&json!({"click": {"sketch": [80, 10]}})).unwrap();
    assert_eq!(dimensions(&h).len(), 3, "the circle's diameter joins: {:?} {:?}", dimensions(&h), h.app.status);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(dimensions(&h).len(), 2, "one undo removes the circle with its dimension");
}

/// "Also place them from the origin" finishes the job: a rectangle drawn away from the origin
/// gets its width, height and place, and the sketch is fully constrained. On its own (without
/// "Dimension new shapes") it does nothing.
#[test]
fn place_from_the_origin_fully_constrains_new_shapes() {
    let draw = |dimension: bool, locate: bool| -> (usize, u64) {
        let mut h = Harness::new();
        assert!(!h.app.preferences.sketch_auto_locate, "Also place them from the origin is on by default");
        h.app.preferences.sketch_auto_dimensions = dimension;
        h.app.preferences.sketch_auto_locate = locate;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.step(&json!({"start": "sketch.rectangle.two_point"})).unwrap();
        h.step(&json!({"click": {"sketch": [10, 10]}})).unwrap();
        h.step(&json!({"click": {"sketch": [50, 30]}})).unwrap();
        let dimensions = h.app.session.doc.params.iter().filter(|p| p.model).count();
        let dof = h.app.run("sketch.solve", json!({})).unwrap()["dof"].as_u64().unwrap();
        (dimensions, dof)
    };
    assert_eq!(draw(true, true), (4, 0), "width, height and two distances from the origin");
    assert_eq!(draw(true, false), (2, 2), "sizes only: the rectangle can still move");
    assert_eq!(draw(false, true), (0, 4), "placing needs Dimension new shapes");
}

/// A line ended on a spline, between its fit points (#9321): the cursor snaps On the spline as it
/// does on a line or a circle, and the click ties the end to the spline.
#[test]
fn a_line_end_on_a_spline_snaps_on_it_and_stays_on_it() {
    use solidcraft_engine::sketch::{ConstraintKind, CurveKind};
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.spline.fit_point", json!({"points": [[-30, 0], [-10, 18], [10, 6], [30, 20]]})).unwrap();
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    let (spline, on) = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let sk = &st.sketch(sid).unwrap().sketch;
        let ci = sk.curves.iter().position(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap();
        let poly = sk.polyline(ci);
        // Partway along the spline, away from its fit points.
        let w = poly.len() * 3 / 8;
        (ci, (poly[w] + poly[w + 1]) * 0.5)
    };
    h.step(&json!({"start": "sketch.line"})).unwrap();
    h.step(&json!({"click": {"world": [0, -25, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [on.x, on.y, 0]}})).unwrap();
    let hover = h.app.tool.as_ref().unwrap().hover.clone().unwrap();
    assert!(hover.1.as_deref().is_some_and(|s| s.starts_with("on:")), "{hover:?}");
    h.step(&json!({"click": {"world": [on.x, on.y, 0]}})).unwrap();
    let st = crate::open_meshing::session_world(&h.app.session);
    let sk = &st.sketch(sid).unwrap().sketch;
    let b = sk
        .curves
        .iter()
        // The line drawn, not a tangent handle line of the spline (#6502).
        .find_map(|c| if let CurveKind::Line { b, .. } = c.kind { c.spline_handle_of.is_none().then_some(b) } else { None })
        .unwrap_or_else(|| panic!("no line, {:?}", h.app.status));
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c } if p == b && c == spline)),
        "the end is not tied to the spline: {:?}",
        sk.constraints
    );
    let end = sk.point(b).unwrap();
    let to_segment = |a: cad_values::Vec2, b: cad_values::Vec2| {
        let ab = b - a;
        let t = ((end - a).dot(ab) / ab.len2().max(1e-300)).clamp(0.0, 1.0);
        (a + ab * t).dist(end)
    };
    // The constraint puts the end on the spline itself; the polyline it is drawn with lies within
    // a few µm of it between its samples.
    let off = sk.polyline(spline).windows(2).map(|w| to_segment(w[0], w[1])).fold(f64::MAX, f64::min);
    assert!(off < 0.02, "the end is {off} mm off the spline at {end:?}");
    assert!(end.dist(on) < 0.5, "the end moved from the cursor {on:?} to {end:?}");
}

/// A line from a circle's centre to the circle, ending a little off the quadrant: the preview
/// snaps to horizontal or vertical, so the click must place exactly that line, on the circle.
#[test]
fn a_line_end_on_a_circle_within_the_axis_snap_lands_on_the_quadrant_the_preview_shows() {
    use cad_values::Vec2;
    use solidcraft_engine::sketch::{ConstraintKind, CurveKind};
    let r = 30.0_f64;
    for (deg, end, horizontal) in [(-1.5_f64, Vec2::new(r, 0.0), true), (91.8, Vec2::new(0.0, r), false), (178.0, Vec2::new(-r, 0.0), true)] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": r})).unwrap();
        h.settle();
        let sid = h.app.session.active_sketch.unwrap();
        h.step(&json!({"start": "sketch.line"})).unwrap();
        h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
        let at = Vec2::from_angle(deg.to_radians()) * r;
        h.step(&json!({"move": {"world": [at.x, at.y, 0]}})).unwrap();
        let tool = h.app.tool.as_ref().unwrap();
        let hover = tool.hover.clone().unwrap();
        assert!(hover.1.as_deref().is_some_and(|s| s.starts_with("on:")), "{deg}: {hover:?}");
        let shown = crate::sketch_dims::shown(&h.app, tool, &hover);
        assert!(shown.dist(end) < 1e-9, "{deg}: preview at {shown:?}");
        h.step(&json!({"click": {"world": [at.x, at.y, 0]}})).unwrap();
        let st = h.app.session.world_state().unwrap();
        let sk = &st.sketch(sid).unwrap().sketch;
        let (line, a, b) = sk
            .curves
            .iter()
            .enumerate()
            .find_map(|(i, c)| if let CurveKind::Line { a, b } = c.kind { Some((i, a, b)) } else { None })
            .unwrap_or_else(|| panic!("{deg}: no line, {:?}", h.app.status));
        assert!(sk.point(a).unwrap().dist(Vec2::ZERO) < 1e-9, "{deg}");
        assert!(sk.point(b).unwrap().dist(end) < 1e-9, "{deg}: placed at {:?}", sk.point(b));
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c: 0 } if p == b)), "{deg}: end not on the circle");
        let axis = |k: &ConstraintKind| {
            if horizontal {
                matches!(k, ConstraintKind::Horizontal { l } if *l == line)
            } else {
                matches!(k, ConstraintKind::Vertical { l } if *l == line)
            }
        };
        assert!(sk.constraints.iter().any(|c| axis(&c.kind)), "{deg}: axis constraint missing");
    }
}

/// Outside the axis snap a line end on a circle stays where the cursor meets the circle.
#[test]
fn a_line_end_on_a_circle_outside_the_axis_snap_stays_at_the_cursor() {
    use cad_values::Vec2;
    use solidcraft_engine::sketch::CurveKind;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 30})).unwrap();
    h.settle();
    let sid = h.app.session.active_sketch.unwrap();
    h.step(&json!({"start": "sketch.line"})).unwrap();
    h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
    let at = Vec2::from_angle(20f64.to_radians()) * 30.0;
    h.step(&json!({"move": {"world": [at.x, at.y, 0]}})).unwrap();
    h.step(&json!({"click": {"world": [at.x, at.y, 0]}})).unwrap();
    let st = h.app.session.world_state().unwrap();
    let sk = &st.sketch(sid).unwrap().sketch;
    let b = sk.curves.iter().find_map(|c| if let CurveKind::Line { b, .. } = c.kind { Some(b) } else { None }).unwrap();
    let end = sk.point(b).unwrap();
    assert!((end.len() - 30.0).abs() < 1e-9 && end.dist(at) < 0.5, "{end:?}");
}

/// #6198: the Midpoint Line tool shows the same Length/Angle readout as the Line tool while
/// the line is being drawn.
#[test]
fn a_midpoint_line_shows_its_length_and_angle_while_it_is_drawn() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": "sketch.line.midpoint"})).unwrap();
    h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [10, 0, 0]}})).unwrap();
    let tool = h.app.tool.as_ref().unwrap();
    assert_eq!(tool.dims.iter().map(|d| d.label).collect::<Vec<_>>(), ["Length", "Angle"], "the midpoint line shows the line tool's boxes");
    // The line runs from the cursor's mirror image through the clicked middle to the
    // cursor: its length is twice the middle-to-cursor distance.
    let length: f64 = tool.dims[0].value.parse().unwrap_or_default();
    assert!((length - 20.0).abs() < 0.01, "the whole line's length: {}", tool.dims[0].value);
    let angle: f64 = tool.dims[1].value.trim_end_matches(" deg").parse().unwrap_or_default();
    assert!(angle.abs() < 0.1, "the line's angle: {}", tool.dims[1].value);
}

/// #6198: a typed length and angle drive the midpoint line that is drawn.
#[test]
fn a_midpoint_line_takes_a_typed_length_and_angle() {
    use solidcraft_engine::sketch::ConstraintKind;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": "sketch.line.midpoint"})).unwrap();
    h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [10, 0, 0]}})).unwrap();
    type_value(&mut h, "20");
    tab(&mut h, false);
    type_value(&mut h, "45 deg");
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.curves.len(), 1, "{:?}", h.app.status);
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Length { value, .. } if (value - 20.0).abs() < 1e-9)),
        "the typed length is a driving dimension: {:?}",
        sk.constraints
    );
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::LineAngle { value, .. } if (value - 45f64.to_radians()).abs() < 1e-9)),
        "the typed angle is a driving dimension: {:?}",
        sk.constraints
    );
}

/// A click on a line type in the palette switches the drawing mode; it must not take the keyboard
/// away from the dimension box of the shape being drawn (#2927).
#[test]
fn a_palette_linetype_click_leaves_the_dimension_box_focused() {
    let mut h = drawing("sketch.rectangle.two_point");
    type_value(&mut h, "30");
    assert_focus(&h, 0);
    let at = h.widget("construction").expect("the palette's construction button");
    h.call("ui.click", json!({"x": at[0], "y": at[1]}));
    h.settle();
    assert_focus(&h, 0);
    // The keyboard still reaches the box: typing keeps editing the dimension (a locked box keeps
    // its caret, so the text is appended), and Tab still moves to the next box.
    h.step(&json!({"text": "4"})).unwrap();
    assert_focus(&h, 0);
    assert_eq!(h.app.tool.as_ref().unwrap().dims[0].value, "304");
    tab(&mut h, false);
    assert_focus(&h, 1);
    assert_eq!(crate::sketch_palette::mode(&h.app), 1, "the click still switched the drawing line type");
}

/// A box moved into the free region keeps its margin on every side (#17992): the region's
/// placement already sets the box in by the margin at its own size.
#[test]
fn a_box_moved_into_the_free_region_keeps_its_margin() {
    let domain = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
    let free = crate::panel_runtime::resolve_usable_region(crate::panel_runtime::logical_rect(domain), &[]).unwrap();
    let room = Room::new(domain, Some(&free)).inset(4.0);
    let moved = room.clamp(egui::Rect::from_min_size(egui::pos2(740.0, 300.0), egui::vec2(100.0, 24.0)));
    assert_eq!(moved, egui::Rect::from_min_size(egui::pos2(696.0, 300.0), egui::vec2(100.0, 24.0)));
    // One already clear of the edges stays where it is.
    let clear = egui::Rect::from_min_size(egui::pos2(200.0, 300.0), egui::vec2(100.0, 24.0));
    assert_eq!(room.clamp(clear), clear);
}

/// A value box set off the cursor stays in the drawing area (#2201): past an edge it goes to the
/// cursor's other side, still clear of it; with no room either side it is pushed inside.
#[test]
fn value_boxes_stay_in_view_and_off_the_cursor() {
    let view = egui::Rect::from_min_max(egui::pos2(250.0, 130.0), egui::pos2(1650.0, 960.0));
    let cursor = egui::pos2(565.0, 142.0);
    // 50 px above the cursor: over the ribbon.
    let above = cursor + egui::vec2(-34.0, -11.0 - 50.0);
    let p = in_view(above, Some(Room::new(view, None)), Some(cursor));
    let rect = egui::Rect::from_min_size(p, BOX);
    assert!(view.contains_rect(rect), "{rect:?} in {view:?}");
    assert!(!rect.expand(2.0).contains(cursor), "{rect:?} clear of {cursor:?}");
    assert!(rect.min.y > cursor.y, "below the cursor now");
    // A box that fits stays where it is; without a view nothing moves.
    let inside = egui::pos2(700.0, 500.0);
    assert_eq!(in_view(inside, Some(Room::new(view, None)), Some(cursor)), inside);
    assert_eq!(in_view(above, None, Some(cursor)), above);
    // No room on either side: inside the view all the same.
    let tiny = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(80.0, 30.0));
    assert!(tiny.contains_rect(egui::Rect::from_min_size(
        in_view(egui::pos2(-200.0, -200.0), Some(Room::new(tiny, None)), Some(egui::pos2(40.0, 15.0))),
        BOX
    )));
}

/// #17992: a rectangle's Width and Height boxes sit in the same place beside it wherever it is
/// drawn in the open view. Drawn in the space between the Browser and the panel on the right,
/// which the largest free rectangle (`drawable`) leaves out, they were moved away from it: the
/// Width box from above the top edge to inside the rectangle, the Height box below it.
#[test]
fn rectangle_boxes_sit_beside_it_between_the_panels_too() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.settle();
    let layout = h.app.viewport.layout.clone().unwrap();
    let open = |rect: egui::Rect| layout.usable.as_ref().is_some_and(|u| u.contains_rect(crate::panel_runtime::logical_rect(rect.expand(30.0))));
    let at_top = |top: f32| egui::Rect::from_two_pos(egui::pos2(400.0, top), egui::pos2(900.0, top + 200.0));
    // One rectangle inside `drawable` and one in the open view outside it, wherever the
    // panels leave those (the Sketch Options column starts below the navigator).
    let inside = (0..60).map(|i| 100.0 + i as f32 * 10.0).find(|top| open(at_top(*top)) && layout.drawable.contains_rect(at_top(*top)));
    // Well inside the open view, so a box beside it is never pushed back by the view's edge.
    let roomy = |rect: egui::Rect| layout.usable.as_ref().is_some_and(|u| u.contains_rect(crate::panel_runtime::logical_rect(rect.expand(90.0))));
    let outside = (0..60).map(|i| 100.0 + i as f32 * 10.0).find(|top| roomy(at_top(*top)) && !layout.drawable.contains_rect(at_top(*top)));
    let (inside, outside) = (inside.expect("a rectangle inside drawable"), outside.expect("a rectangle in the open view outside drawable"));
    let mut offsets = Vec::new();
    for top in [outside, inside] {
        let (a, b) = (egui::pos2(400.0, top), egui::pos2(900.0, top + 200.0));
        h.step(&json!({"start":"sketch.rectangle.two_point"})).unwrap();
        h.step(&json!({"click": [a.x, a.y]})).unwrap();
        h.step(&json!({"move": [b.x, b.y]})).unwrap();
        h.frames(3);
        let boxes: Vec<egui::Vec2> =
            (0..2usize).map(|i| h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i)))).expect("value box shown").min - a).collect();
        offsets.push(boxes);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
    }
    for (high, low) in offsets[0].iter().zip(&offsets[1]) {
        assert!((*high - *low).length() < 6.0, "the boxes sit the same way beside both rectangles: {offsets:?}");
    }
}

/// #19669: crossing a window border must not reflect an edge's dimension through the
/// pointer to a distant part of the view. The field stays beside the edge it measures.
#[test]
fn rectangle_boxes_stay_near_their_edges_at_window_borders() {
    for command in ["sketch.rectangle.two_point", "sketch.rectangle.center", "sketch.rectangle.rounded"] {
        for (a, b, dimension) in
            [(egui::pos2(400.0, 230.0), egui::pos2(900.0, 450.0), 0usize), (egui::pos2(450.0, 650.0), egui::pos2(10.0, 850.0), 1usize)]
        {
            let mut h = Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.call("ui.view", json!({"view":"top"}));
            h.step(&json!({"start":command})).unwrap();
            let first = if command == "sketch.rectangle.center" { a + (b - a) * 0.5 } else { a };
            h.step(&json!({"click":[first.x, first.y]})).unwrap();
            h.step(&json!({"move":[b.x, b.y]})).unwrap();
            h.frames(3);
            let field = h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", dimension)))).expect("dimension is visible");
            let edge = if dimension == 0 { egui::pos2((a.x + b.x) * 0.5, a.y) } else { egui::pos2(b.x, (a.y + b.y) * 0.5) };
            // A border may move the box inward by its own size, but not along the edge
            // by half the rectangle's width or height as a pointer reflection does.
            assert!(field.distance_to_pos(edge) <= 40.0, "{command}: {field:?} is far from its edge midpoint {edge:?}");
            assert!(in_open_view(&h, field), "{command}: {field:?} leaves the open view");
            assert!(!field.expand(2.0).contains(b), "{command}: {field:?} covers the next corner {b:?}");
        }
    }
}

#[test]
fn small_rounded_rectangle_boxes_at_borders_fit_without_overlap() {
    for [width, height] in [[1280, 720], [800, 600]] {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":width,"height":height}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.rectangle.rounded"})).unwrap();
        // Keep the corners left of the axes navigator in the narrow window.
        for point in [egui::pos2(300.0, 230.0), egui::pos2(380.0, 270.0)] {
            assert!(in_open_view(&h, egui::Rect::from_center_size(point, egui::vec2(1.0, 1.0))), "{width}x{height}: {point:?} is drawable");
        }
        h.step(&json!({"click":[300,230]})).unwrap();
        h.step(&json!({"move":[380,270]})).unwrap();
        h.frames(3);
        let fields: Vec<_> =
            (0..3usize).map(|i| h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i)))).expect("dimension is visible")).collect();
        for (i, field) in fields.iter().enumerate() {
            assert!(in_open_view(&h, *field), "{width}x{height}: {field:?} leaves the open view");
            assert!(!field.expand(2.0).contains(egui::pos2(380.0, 270.0)), "{width}x{height}: {field:?} covers the next corner");
            assert!(fields[..i].iter().all(|previous| !previous.intersects(*field)), "{width}x{height}: fields overlap: {fields:?}");
        }
        // The preview's final click must still reach the sketch.
        h.step(&json!({"click":[380,270]})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert_eq!(sketch.profiles.len(), 1, "{width}x{height}: the click finishes the rectangle");
    }
}

/// Whether `rect` is in the open view: the layout's free region, clear of the panels and the view's
/// controls, or the drawing area without one (#17992).
fn in_open_view(h: &Harness, rect: egui::Rect) -> bool {
    let layout = h.app.viewport.layout.as_ref().unwrap();
    layout.usable.as_ref().map_or(layout.drawable.contains_rect(rect), |u| u.contains_rect(crate::panel_runtime::logical_rect(rect)))
}

// Independent slab clipping grades the rendered rectangles, not the placement algorithm.
fn segment_intersects_input([a, b]: [egui::Pos2; 2], rect: egui::Rect) -> bool {
    let mut interval = [0.0_f32, 1.0_f32];
    for (start, end, low, high) in [(a.x, b.x, rect.min.x, rect.max.x), (a.y, b.y, rect.min.y, rect.max.y)] {
        let delta = end - start;
        if delta == 0.0 {
            if start < low || start > high {
                return false;
            }
        } else {
            let p = (low - start) / delta;
            let q = (high - start) / delta;
            interval[0] = interval[0].max(p.min(q));
            interval[1] = interval[1].min(p.max(q));
            if interval[0] > interval[1] {
                return false;
            }
        }
    }
    true
}

fn assert_live_line_inputs_are_clear(h: &Harness) {
    let tool = h.app.tool.as_ref().unwrap();
    let point = tool.pts.last().unwrap().0;
    let end = crate::sketch_dims::shown(&h.app, tool, tool.hover.as_ref().unwrap());
    let start = if tool.cmd == "sketch.line.midpoint" { point * 2.0 - end } else { point };
    assert!(start.dist(end) > 1e-9, "{}: the input-clearance check needs a nonzero preview: {start:?} to {end:?}", tool.cmd);
    let state = crate::open_meshing::session_world(&h.app.session);
    let plane = state.sketch(h.app.session.active_sketch.unwrap()).unwrap().plane;
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let segment = [proj.to_screen(plane.to_world(start)).unwrap(), proj.to_screen(plane.to_world(end)).unwrap()];
    let boxes: Vec<_> = (0..2usize).map(|i| h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i)))).unwrap()).collect();
    assert!(!boxes[0].intersects(boxes[1]), "{}: inputs overlap: {boxes:?}", tool.cmd);
    for rect in boxes {
        assert!(!segment_intersects_input(segment, rect), "{}: {rect:?} covers {segment:?}", tool.cmd);
        assert!(in_open_view(h, rect), "{rect:?} outside the open view");
    }
    assert_focus(h, 0);
}

#[test]
fn line_inputs_clear_the_preview_in_all_directions() {
    for command in ["sketch.line", "sketch.line.midpoint"] {
        for view in ["top", "iso"] {
            for [dx, dy] in [[2, 0], [0, 2], [2, 2], [-2, 2], [-2, 0], [0, -2], [-2, -2], [2, -2]] {
                let mut h = Harness::new();
                h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
                h.call("ui.view", json!({"view":view}));
                h.step(&json!({"start":command})).unwrap();
                h.step(&json!({"click":{"sketch":[10,10]}})).unwrap();
                // Approach along the drawing direction so an initial editor does not own the hover.
                h.step(&json!({"move":{"sketch":[10 + dx * 10,10 + dy * 10]}})).unwrap();
                h.step(&json!({"move":{"sketch":[10 + dx,10 + dy]}})).unwrap();
                h.frames(3);
                let tool = h.app.tool.as_ref().unwrap();
                let end = crate::sketch_dims::shown(&h.app, tool, tool.hover.as_ref().unwrap());
                let target = super::Vec2::new(f64::from(10 + dx), f64::from(10 + dy));
                assert!(end.dist(target) < 1e-8, "{command}, {view}: preview {end:?} must reach {target:?}");
                assert_live_line_inputs_are_clear(&h);
            }
        }
    }
}

#[test]
fn line_inputs_at_drawing_area_edges_clear_the_preview() {
    for command in ["sketch.line", "sketch.line.midpoint"] {
        for corner in 0..4 {
            let mut h = Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.call("ui.view", json!({"view":"top"}));
            h.step(&json!({"start":command})).unwrap();
            // Dismiss the startup hint so the bottom-right click reaches the canvas.
            h.step(&json!({"click":{"handle":"toast:status:close"}})).unwrap();
            h.frames(3);
            assert!(h.app.status.is_none());
            let view = h.app.viewport.layout.as_ref().unwrap().drawable.shrink(20.0);
            let (start, offset) = match corner {
                0 => (view.left_top(), egui::vec2(0.0, 14.0)),
                1 => (view.right_top(), egui::vec2(-14.0, 0.0)),
                2 => (view.left_bottom(), egui::vec2(14.0, -14.0)),
                _ => (view.right_bottom(), egui::vec2(-14.0, -14.0)),
            };
            let end = start + offset;
            h.step(&json!({"click":[start.x,start.y]})).unwrap();
            assert!(!h.app.tool.as_ref().unwrap().pts.is_empty(), "{command}, corner {corner}: click at {start:?} must place the first point");
            let approach = start + offset * 10.0;
            h.step(&json!({"move":[approach.x,approach.y]})).unwrap();
            h.step(&json!({"move":[end.x,end.y]})).unwrap();
            h.frames(3);
            assert_live_line_inputs_are_clear(&h);
        }
    }
}

#[test]
fn line_input_placement_measures_each_field_and_handles_tiny_views() {
    let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
    let sizes = [egui::vec2(170.0, 24.0), egui::vec2(82.0, 30.0)];
    for segment in [
        [egui::pos2(400.0, 300.0), egui::pos2(400.0, 314.0)],
        [egui::pos2(20.0, 20.0), egui::pos2(34.0, 34.0)],
        [egui::pos2(780.0, 580.0), egui::pos2(766.0, 566.0)],
        [egui::pos2(400.0, 300.0), egui::pos2(400.0, 300.0)],
    ] {
        let positions = super::line_inputs_off_pointer(segment, &sizes, Some(Room::new(view, None)), 8.0, None);
        let rects: Vec<_> = positions.iter().zip(sizes).map(|(p, size)| egui::Rect::from_min_size(*p, size)).collect();
        assert!(!rects[0].intersects(rects[1]), "{rects:?}");
        for rect in rects {
            assert!(view.contains_rect(rect));
            assert!(!segment_intersects_input(segment, rect), "{segment:?}: {rect:?}");
        }
    }
    let tiny = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(3.0, 3.0));
    let positions = super::line_inputs_off_pointer([egui::pos2(1.0, 1.0); 2], &sizes, Some(Room::new(tiny, None)), 8.0, None);
    assert_eq!(positions.len(), 2);
    assert!(positions.iter().all(|p| p.is_finite()));
}

#[test]
fn line_inputs_retry_the_first_position_when_both_fit_in_a_shallow_view() {
    let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(220.0, 70.0));
    let segment = [egui::pos2(100.0, 55.0), egui::pos2(120.0, 55.0)];
    let sizes = [egui::vec2(100.0, 24.0); 2];
    // A constructive witness establishes that overlapping is not forced by the small view.
    let witness = [egui::Rect::from_min_size(egui::pos2(4.0, 4.0), sizes[0]), egui::Rect::from_min_size(egui::pos2(112.0, 4.0), sizes[1])];
    assert!(!witness[0].intersects(witness[1].expand(4.0)));
    for rect in witness {
        assert!(view.contains_rect(rect));
        assert!(!segment_intersects_input(segment, rect.expand(4.0)));
    }
    let positions = super::line_inputs_off_pointer(segment, &sizes, Some(Room::new(view, None)), 8.0, None);
    let rects: Vec<_> = positions.iter().zip(sizes).map(|(p, size)| egui::Rect::from_min_size(*p, size)).collect();
    assert!(!rects[0].intersects(rects[1].expand(4.0)), "fields overlap: {rects:?}");
    for rect in rects {
        assert!(view.contains_rect(rect), "{rect:?} outside {view:?}");
        assert!(!segment_intersects_input(segment, rect.expand(4.0)), "{rect:?} covers {segment:?}");
    }
}

#[test]
fn line_inputs_slide_clear_of_slanted_previews_in_small_views() {
    for (view_size, segment, size, witness_positions) in [
        (
            egui::vec2(180.0, 60.0),
            [egui::pos2(0.0, 15.0), egui::pos2(-8.742278e-07, 35.0)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(4.0, 20.8), egui::pos2(94.0, 4.0)],
        ),
        (
            egui::vec2(180.0, 60.0),
            [egui::pos2(0.0, 15.0), egui::pos2(-3.4969112e-06, 95.0)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(4.0, 20.8), egui::pos2(94.0, 4.0)],
        ),
        (
            egui::vec2(220.0, 70.0),
            [egui::pos2(0.0, 0.0), egui::pos2(173.20508, 100.0)],
            egui::vec2(100.0, 24.0),
            [egui::pos2(60.0, 4.0), egui::pos2(116.0, 34.4)],
        ),
        (
            egui::vec2(220.0, 70.0),
            [egui::pos2(0.0, 70.0), egui::pos2(173.20506, -30.000038)],
            egui::vec2(100.0, 24.0),
            [egui::pos2(60.0, 42.0), egui::pos2(116.0, 11.6)],
        ),
        (
            egui::vec2(220.0, 70.0),
            [egui::pos2(220.0, 0.0), egui::pos2(46.79492, 100.000015)],
            egui::vec2(100.0, 24.0),
            [egui::pos2(4.0, 4.0), egui::pos2(4.0, 34.4)],
        ),
        (
            egui::vec2(220.0, 70.0),
            [egui::pos2(220.0, 70.0), egui::pos2(46.79492, -29.999992)],
            egui::vec2(100.0, 24.0),
            [egui::pos2(4.0, 11.6), egui::pos2(4.0, 42.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(0.0, 3e+01), egui::pos2(17.320507, 4e+01)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(94.0, 4.0), egui::pos2(7.474098, 4.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(0.0, 3e+01), egui::pos2(69.28203, 7e+01)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(94.0, 4.0), egui::pos2(7.474098, 4.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(0.0, 3e+01), egui::pos2(173.20508, 1.3e+02)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(7.474098, 4.0), egui::pos2(94.0, 4.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(0.0, 3e+01), egui::pos2(17.320507, 19.999996)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(94.0, 4.0), egui::pos2(7.474098, 32.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(0.0, 3e+01), egui::pos2(69.28203, -10.000015)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(94.0, 4.0), egui::pos2(7.474098, 32.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(0.0, 3e+01), egui::pos2(173.20506, -70.00004)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(94.0, 4.0), egui::pos2(7.474098, 32.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(1.8e+02, 3e+01), egui::pos2(162.67949, 4e+01)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(4.0, 4.0), egui::pos2(90.52591, 4.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(1.8e+02, 3e+01), egui::pos2(110.71797, 7e+01)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(4.0, 4.0), egui::pos2(90.52591, 4.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(1.8e+02, 3e+01), egui::pos2(6.794922, 130.00002)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(4.0, 4.0), egui::pos2(90.52591, 4.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(1.8e+02, 3e+01), egui::pos2(162.67949, 2e+01)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(4.0, 4.0), egui::pos2(90.52591, 32.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(1.8e+02, 3e+01), egui::pos2(110.71797, -9.999996)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(4.0, 4.0), egui::pos2(90.52591, 32.0)],
        ),
        (
            egui::vec2(1.8e+02, 6e+01),
            [egui::pos2(1.8e+02, 3e+01), egui::pos2(6.794922, -69.99999)],
            egui::vec2(82.0, 24.0),
            [egui::pos2(4.0, 4.0), egui::pos2(90.52591, 32.0)],
        ),
    ] {
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, view_size);
        let sizes = [size; 2];
        // These known clear layouts show that the viewport has enough room.
        let witness = witness_positions.map(|p| egui::Rect::from_min_size(p, size));
        assert!(!witness[0].intersects(witness[1].expand(4.0)));
        for rect in witness {
            assert!(view.contains_rect(rect));
            assert!(!segment_intersects_input(segment, rect.expand(4.0)));
        }
        let positions = super::line_inputs_off_pointer(segment, &sizes, Some(Room::new(view, None)), 8.0, None);
        let rects: Vec<_> = positions.iter().map(|p| egui::Rect::from_min_size(*p, size)).collect();
        assert!(!rects[0].intersects(rects[1].expand(4.0)), "fields overlap: {segment:?}, {rects:?}");
        for rect in rects {
            assert!(view.contains_rect(rect), "{rect:?} outside {view:?}");
            assert!(!segment_intersects_input(segment, rect.expand(4.0)), "{rect:?} covers {segment:?}");
        }
    }
}

#[test]
fn polygon_inputs_clear_each_other_and_the_preview() {
    for command in ["sketch.polygon.inscribed", "sketch.polygon.circumscribed"] {
        for (view, corner) in [("top", false), ("iso", false), ("top", true)] {
            let mut h = Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.call("ui.view", json!({"view":view}));
            h.step(&json!({"start":command})).unwrap();
            if corner {
                let view = h.app.viewport.layout.as_ref().unwrap().drawable.shrink(20.0);
                let center = view.left_top();
                let end = center + egui::vec2(16.0, 0.0);
                h.step(&json!({"click":[center.x,center.y]})).unwrap();
                h.step(&json!({"move":[end.x,end.y],"alt":true})).unwrap();
            } else {
                h.step(&json!({"click":{"sketch":[0,0]}})).unwrap();
                h.step(&json!({"move":{"sketch":[2,0]},"alt":true})).unwrap();
            }
            h.frames(3);
            let boxes: Vec<_> = (0..2usize)
                .map(|i| {
                    h.ctx
                        .memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i))))
                        .unwrap_or_else(|| panic!("{command}, {view}, {corner:?}: input {i} missing"))
                })
                .collect();
            assert!(!boxes[0].intersects(boxes[1]), "{command}: inputs overlap: {boxes:?}");
            let tool = h.app.tool.as_ref().unwrap();
            let end = crate::sketch_dims::shown(&h.app, tool, tool.hover.as_ref().unwrap());
            let outline = crate::tools::polygon_outline(tool, end, 6.0).unwrap();
            let state = crate::open_meshing::session_world(&h.app.session);
            let plane = state.sketch(h.app.session.active_sketch.unwrap()).unwrap().plane;
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let points: Vec<_> = outline.iter().map(|p| proj.to_screen(plane.to_world(*p)).unwrap()).collect();
            let bounds = egui::Rect::from_points(&points);
            for rect in boxes {
                assert!(!rect.intersects(bounds), "{command}: input {rect:?} covers polygon {bounds:?}");
                assert!(in_open_view(&h, rect), "{command}: input {rect:?} outside the open view");
            }
            assert_focus(&h, 0);
            type_value(&mut h, "2");
            tab(&mut h, false);
            assert_focus(&h, 1);
            type_value(&mut h, "6");
            h.step(&json!({"key":"Enter"})).unwrap();
            let state = crate::open_meshing::session_world(&h.app.session);
            let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
            assert_eq!(sketch.sketch.curves.iter().filter(|c| !c.construction).count(), 6);
            assert_eq!(sketch.profiles.len(), 1);
            let expected = if command == "sketch.polygon.inscribed" { 6.0 * 3f64.sqrt() } else { 8.0 * 3f64.sqrt() };
            assert!((sketch.profiles[0].area - expected).abs() < 1e-6, "{command}: {}", sketch.profiles[0].area);
        }
    }
}

/// A polygon's first click, then the pointer in one move to a spot just above it, where the
/// Radius and Sides boxes wait beside the still tiny preview, and a click there. The boxes have to
/// be off the pointer by then, so the click makes the polygon as it does anywhere else.
#[test]
fn polygon_boxes_move_off_a_pointer_that_arrives_on_them_in_one_move() {
    for command in ["sketch.polygon.inscribed", "sketch.polygon.circumscribed", "sketch.polygon.edge"] {
        for [dx, dy] in [[0.0, -30.0], [0.0, -45.0], [20.0, -30.0], [-20.0, -30.0]] {
            let mut h = Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.call("ui.view", json!({"view":"top"}));
            h.step(&json!({"start":command})).unwrap();
            h.step(&json!({"click":{"sketch":[0,0]}})).unwrap();
            h.frames(3);
            let curves = |h: &Harness| {
                let state = h.app.session.world_state().unwrap();
                let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
                sketch.sketch.curves.iter().filter(|curve| !curve.construction).count()
            };
            assert_eq!(curves(&h), 0, "{command}: nothing is drawn after the first click");
            let state = crate::open_meshing::session_world(&h.app.session);
            let plane = state.sketch(h.app.session.active_sketch.unwrap()).unwrap().plane;
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let first = proj.to_screen(plane.to_world(super::Vec2::new(0.0, 0.0))).unwrap();
            let spot = first + egui::vec2(dx, dy);
            h.step(&json!({"move":[spot.x,spot.y]})).unwrap();
            h.frames(3);
            for i in 0..2usize {
                let rect = h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i)))).unwrap();
                assert!(!rect.expand(2.0).contains(spot), "{command}, ({dx}, {dy}): box {i} at {rect:?} is under the pointer at {spot:?}");
            }
            h.step(&json!({"click":[spot.x,spot.y]})).unwrap();
            h.frames(3);
            assert!(curves(&h) >= 3, "{command}, ({dx}, {dy}): the click just above the first point makes the polygon");
        }
    }
}

/// The polygon stack keeps off the pointer without giving up its place: with the pointer on the
/// preview, where it is while a polygon is drawn, nothing moves, and with no side clear of the
/// pointer the stack goes where it went before.
#[test]
fn polygon_inputs_keep_off_the_pointer_and_stay_put_when_it_is_on_the_preview() {
    let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
    let sizes = [egui::vec2(86.0, 24.0), egui::vec2(70.0, 24.0)];
    let room = || Some(Room::new(view, None));
    let tiny = egui::Rect::from_center_size(egui::pos2(400.0, 300.0), egui::vec2(2.0, 2.0));
    let before = super::polygon_input_positions(tiny, &sizes, room(), 8.0, None);
    let pointer = egui::pos2(400.0, 270.0);
    assert!(egui::Rect::from_min_size(before[1], sizes[1]).contains(pointer), "the Sides box is above the first point without a pointer");
    let positions = super::polygon_input_positions(tiny, &sizes, room(), 8.0, Some(pointer));
    for (pos, size) in positions.iter().zip(sizes) {
        let rect = egui::Rect::from_min_size(*pos, size);
        assert!(!rect.expand(2.0).contains(pointer), "{rect:?} is under {pointer:?}");
        assert!(!rect.intersects(tiny), "{rect:?} covers {tiny:?}");
        assert!(view.contains_rect(rect));
    }
    let drawn = egui::Rect::from_min_max(egui::pos2(370.0, 270.0), egui::pos2(430.0, 330.0));
    for pointer in [drawn.center_top(), drawn.right_center(), drawn.left_top(), drawn.center()] {
        assert_eq!(
            super::polygon_input_positions(drawn, &sizes, room(), 8.0, Some(pointer)),
            super::polygon_input_positions(drawn, &sizes, room(), 8.0, None),
            "{pointer:?}"
        );
    }
    let small = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(3.0, 3.0));
    let at = egui::pos2(1.0, 1.0);
    assert_eq!(
        super::polygon_input_positions(egui::Rect::from_center_size(at, egui::vec2(1.0, 1.0)), &sizes, Some(Room::new(small, None)), 8.0, Some(at)),
        super::polygon_input_positions(egui::Rect::from_center_size(at, egui::vec2(1.0, 1.0)), &sizes, Some(Room::new(small, None)), 8.0, None)
    );
}

/// A typed Radius or Sides keeps its value while the pointer moves onto its box: the box moves
/// off the pointer, as the untyped ones do, and still holds what was typed.
#[test]
fn a_typed_polygon_value_keeps_it_when_the_pointer_lands_on_its_box() {
    for (i, typed) in [(0usize, "7"), (1, "5")] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.polygon.inscribed"})).unwrap();
        h.step(&json!({"click":{"sketch":[0,0]}})).unwrap();
        h.step(&json!({"move":{"sketch":[4,0]}})).unwrap();
        h.frames(3);
        if i == 1 {
            tab(&mut h, false);
        }
        type_value(&mut h, typed);
        h.frames(3);
        let field = h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i)))).unwrap();
        let spot = field.center();
        h.step(&json!({"move":[spot.x,spot.y]})).unwrap();
        h.frames(3);
        for j in 0..2usize {
            let moved = h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", j)))).unwrap();
            assert!(!moved.expand(2.0).contains(spot), "box {j} at {moved:?} is under the pointer at {spot:?}");
        }
        let value = &h.app.tool.as_ref().unwrap().dims[i];
        assert_eq!((value.value.as_str(), value.locked), (typed, true), "{}", value.label);
    }
}

/// `name = expression` in a value box, as in the Dimension tool's: the shape takes the
/// expression's size while it is typed and when placed, and the new parameter `name` drives its
/// dimension (#7567).
#[test]
fn a_box_typed_name_equals_value_defines_the_parameter_driving_the_dimension() {
    let mut h = drawing("sketch.circle.center");
    type_value(&mut h, "width=20");
    let tool = h.app.tool.as_ref().unwrap();
    assert_eq!(crate::sketch_dims::locked_value(&h.app, tool, "Diameter"), Some(20.0), "the preview follows the typed size");
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.curves.len(), 1, "{:?}", h.app.status);
    assert!(sk.radius(0).is_some_and(|r| (r - 10.0).abs() < 1e-6), "{:?}", sk.radius(0));
    let width = h.app.session.doc.param("width").expect("the parameter is defined");
    assert_eq!((width.expr.as_str(), width.unit.as_str(), width.model), ("20", "mm", false));
    let dimension = sk.constraints.iter().find_map(|c| c.param.as_deref()).expect("a driving dimension");
    assert_eq!(h.app.session.doc.param(dimension).unwrap().expr, "width");
    assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some(("Parameter `width` defined", false)));

    // In an inch design the right-hand side is in inches, while typing too.
    let mut h = Harness::new();
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.step(&json!({"start":"sketch.rectangle.two_point"})).unwrap();
    h.step(&json!({"click":{"world":[0,0,0]}})).unwrap();
    h.step(&json!({"move":{"world":[25.4,12.7,0]}})).unwrap();
    type_value(&mut h, "#w = 2");
    tab(&mut h, false);
    type_value(&mut h, "h = 1");
    let tool = h.app.tool.as_ref().unwrap();
    assert!((crate::sketch_dims::locked_value(&h.app, tool, "Width").unwrap() - 50.8).abs() < 1e-6);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param("w").map(|p| p.unit.as_str()), Some("in"), "{:?}", h.app.status);
    assert!(h.app.session.doc.param("h").is_some());
    assert_eq!(h.app.status.as_ref().map(|(text, _, _)| text.as_str()), Some("Parameters `h`, `w` defined"));
}

/// #8899: after a centre-point circle is placed, another circle started on the same centre must
/// keep its Diameter field after the button is released. A press places the centre for
/// drag-to-draw (#1630); letting go on that same centre or a short drift off it (a click, or a
/// short drag) must not clear the Diameter box (#2448 / #8899).
#[test]
fn a_second_circle_on_the_same_centre_keeps_its_diameter_box_after_release() {
    for (label, drive) in [("short-drag", "short"), ("zero-move", "zero"), ("click", "click")] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.cam.distance = 120.0;
        h.settle();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
        h.settle();
        h.step(&json!({"start": "sketch.circle.center"})).unwrap();

        let p = h.call("ui.at", json!({"sketch": [0.0, 0.0]}))["result"].clone();
        let (x, y) = (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
        match drive {
            "short" => {
                // Pressed on the centre and let go 12 points off it: the press places the point
                // (#35751), so the press is on the centre.
                h.call("ui.drag", json!({"x0": x, "y0": y, "x1": x + 12.0, "y1": y, "steps": 4}));
            }
            "zero" => {
                h.call("ui.drag", json!({"x0": x, "y0": y, "x1": x, "y1": y, "steps": 1, "hold": 5}));
            }
            _ => {
                h.call("ui.click", json!({"x": x, "y": y}));
            }
        }
        h.settle();

        let tool = h.app.tool.as_ref().unwrap_or_else(|| panic!("{label}: tool ended; status={:?}", h.app.status));
        assert_eq!(tool.pts.len(), 1, "{label}: pts={:?} status={:?}", tool.pts, h.app.status);
        assert!(tool.pts[0].0.len() < 1e-9, "{label}: the centre is the existing one: {:?}", tool.pts);
        assert_eq!(
            tool.dims.iter().map(|d| d.label).collect::<Vec<_>>(),
            ["Diameter"],
            "{label}: dims={:?} hover={:?} status={:?}",
            tool.dims,
            tool.hover,
            h.app.status
        );
        assert!(
            h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", 0usize)))).is_some(),
            "{label}: Diameter field missing; focused={:?} hover={:?}",
            h.ctx.memory(|m| m.focused()),
            tool.hover
        );
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sk.curves.len(), 1, "{label}: unexpected curves {}", sk.curves.len());
    }
}

/// #8899: same as above, but the first circle was drawn with a typed Diameter (so egui's text
/// edit for `sc_dim` still has state when the second centre is placed).
#[test]
fn a_typed_first_circle_then_same_centre_keeps_the_diameter_box() {
    let mut h = drawing("sketch.circle.center");
    type_value(&mut h, "20");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.circle.center"));
    assert!(h.app.tool.as_ref().unwrap().pts.is_empty());

    let p = h.call("ui.at", json!({"sketch": [0.0, 0.0]}))["result"].clone();
    let (x, y) = (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
    h.call("ui.drag", json!({"x0": x, "y0": y, "x1": x, "y1": y, "steps": 1, "hold": 8}));
    h.settle();
    // Do not move away: the Diameter field must remain with the keyboard at the shared centre.
    let tool = h.app.tool.as_ref().expect("tool");
    assert_eq!(tool.pts.len(), 1, "pts={:?} status={:?}", tool.pts, h.app.status);
    assert_eq!(tool.dims.iter().map(|d| d.label).collect::<Vec<_>>(), ["Diameter"]);
    assert!(
        h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", 0usize)))).is_some(),
        "Diameter field gone; focused={:?} hover={:?} dims={:?}",
        h.ctx.memory(|m| m.focused()),
        tool.hover,
        tool.dims
    );
    assert_focus(&h, 0);
}

/// A box that is not a dimension (a polygon's sides, a rounded rectangle's corner radius) has
/// nothing for a parameter to drive: `name = ...` there is refused, not quietly dropped.
#[test]
fn a_definition_in_a_box_that_is_not_a_dimension_is_refused() {
    for (command, tabs, text, says) in [
        ("sketch.polygon.inscribed", 1, "n = 6", "Sides: only a box that becomes a dimension can define `n`"),
        ("sketch.rectangle.rounded", 2, "r = 2", "Radius: only a box that becomes a dimension can define `r`"),
        ("sketch.circle.center", 0, "w =", "Diameter: `w =` needs a value after the `=`"),
    ] {
        let mut h = drawing(command);
        for _ in 0..tabs {
            tab(&mut h, false);
        }
        type_value(&mut h, text);
        h.step(&json!({"key": "Enter"})).unwrap();
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(sk.curves.is_empty(), "{command} {text}: placed {:?}", h.app.status);
        assert!(h.app.session.doc.params.iter().all(|p| p.model), "{command} {text}: no user parameter");
        let status = h.app.status.as_ref().expect("the refusal is reported");
        assert!(status.2 && status.0.starts_with(says), "{command} {text}: {status:?}");
        assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1, "{command} {text}: the first point stays down");
    }
}

/// #10543: in a tilted view the Length and Angle boxes of a line landed on each other on the
/// screen (only the last digit of the length showed). Boxes that overlap are moved apart; boxes
/// already apart, and the first of an overlapping pair, stay where they are.
#[test]
fn overlapping_value_boxes_are_moved_apart_on_the_screen() {
    let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
    let first = egui::pos2(300.0, 200.0);
    let out = apart(&[Some(first), Some(egui::pos2(310.0, 205.0))], Some(Room::new(view, None)));
    let (a, b) = (out[0].unwrap(), out[1].unwrap());
    assert_eq!(a, first);
    assert_eq!(b, egui::pos2(310.0, 200.0 + BOX.y + 2.0));
    // Already apart: untouched. A box not shown stays absent.
    let apart_already = [Some(egui::pos2(100.0, 100.0)), None, Some(egui::pos2(300.0, 300.0))];
    assert_eq!(apart(&apart_already, Some(Room::new(view, None))), apart_already.to_vec());
    // At the bottom edge the second box goes above instead of leaving the view.
    let low = egui::pos2(300.0, 600.0 - BOX.y);
    let out = apart(&[Some(low), Some(egui::pos2(305.0, low.y + 3.0))], Some(Room::new(view, None)));
    assert_eq!(out[1].unwrap(), egui::pos2(305.0, low.y - BOX.y - 2.0));
}

/// In an isometric view the Length and Angle boxes of a line, placed apart in the sketch, must
/// not land on each other on the screen (#10543). Lines of several lengths and directions from
/// the origin: no end point leaves the two boxes overlapping.
#[test]
fn a_lines_length_and_angle_boxes_do_not_overlap_in_an_isometric_view() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.step(&json!({"start":"sketch.line"})).unwrap();
    h.step(&json!({"click":{"sketch":[0,0]}})).unwrap();
    for length in [4.0, 8.0, 15.0] {
        for deg in (0..360).step_by(15) {
            let t = f64::from(deg).to_radians();
            h.step(&json!({"move":{"sketch":[length * t.det_cos(), length * t.det_sin()]}})).unwrap();
            h.frames(3);
            let boxes: Vec<_> =
                (0..2usize).map(|i| h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i)))).expect("value box shown")).collect();
            assert!(!boxes[0].intersects(boxes[1]), "line of {length} at {deg} deg: the boxes overlap {boxes:?}");
        }
    }
}

/// The rectangle's corner coordinates (sorted) after the tool finished.
fn drawn_corners(h: &Harness, anchor: (i64, i64)) -> Vec<(i64, i64)> {
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sketch.profiles.len(), 1);
    assert_eq!(sketch.sketch.curves.iter().filter(|curve| !curve.construction).count(), 4);
    let mut corners: Vec<_> = sketch.sketch.points.iter().map(|p| (p.pos.x.round() as i64, p.pos.y.round() as i64)).collect();
    corners.sort_unstable();
    corners.dedup();
    // The anchor stays as the midpoint of the first edge, and the sketch has its origin.
    corners.retain(|c| *c != anchor && *c != (0, 0));
    corners
}

#[test]
fn edge_center_rectangle_takes_its_direction_from_the_second_click_and_previews_at_every_stage() {
    // (middle, edge end, corner clicked for the width, expected corners)
    let cases: [([i32; 2], [i32; 2], [i32; 2], [(i64, i64); 4]); 3] = [
        // The edge runs along y from -4 to 4; the width goes right.
        ([0, 0], [0, -4], [6, 1], [(0, -4), (0, 4), (6, -4), (6, 4)]),
        // Same edge, the width goes left.
        ([0, 0], [0, 4], [-6, 1], [(-6, -4), (-6, 4), (0, -4), (0, 4)]),
        // A horizontal edge centred off the origin, the width going down.
        ([5, 2], [8, 2], [5, -3], [(2, -3), (2, 2), (8, -3), (8, 2)]),
    ];
    for (mid, end, corner, expected) in cases {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.cam.distance = 50.0;
        h.step(&json!({"start": "sketch.rectangle.edge_center"})).unwrap();
        h.step(&json!({"click": {"world": [mid[0], mid[1], 0]}})).unwrap();
        // Right after the first click there are boxes and the edge follows the cursor.
        h.step(&json!({"move": {"world": [end[0], end[1], 0]}})).unwrap();
        assert_eq!(h.app.tool.as_ref().unwrap().dims.iter().map(|d| d.label).collect::<Vec<_>>(), ["Length"]);
        h.step(&json!({"click": {"world": [end[0], end[1], 0]}})).unwrap();
        // Right after the second click the rectangle follows the cursor and asks for the width.
        h.step(&json!({"move": {"world": [corner[0], corner[1], 0]}})).unwrap();
        assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 2);
        assert_eq!(h.app.tool.as_ref().unwrap().dims.iter().map(|d| d.label).collect::<Vec<_>>(), ["Width"]);
        h.step(&json!({"click": {"world": [corner[0], corner[1], 0]}})).unwrap();
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
        let mut expected = expected.to_vec();
        expected.sort_unstable();
        assert_eq!(drawn_corners(&h, (i64::from(mid[0]), i64::from(mid[1]))), expected);
    }
}

#[test]
fn edge_center_rectangle_typed_length_and_width_become_dimensions() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": "sketch.rectangle.edge_center"})).unwrap();
    h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [0, -3, 0]}})).unwrap();
    type_value(&mut h, "10");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 2);
    h.step(&json!({"move": {"world": [7, 1, 0]}})).unwrap();
    type_value(&mut h, "6");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
    // A 10 long edge centred on the origin (running down the y axis), 6 wide, to the right.
    assert_eq!(drawn_corners(&h, (0, 0)), [(0, -5), (0, 5), (6, -5), (6, 5)]);
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sketch.sketch.constraints.iter().filter(|c| c.kind.is_dimension()).count(), 2);
}

/// #29733: the 3-Point Rectangle shows Length and Angle for its first edge and the Width across
/// it, and typed values place the edge and the rectangle as the boxes say.
#[test]
fn a_three_point_rectangle_shows_its_edge_length_angle_and_width_boxes() {
    use solidcraft_engine::sketch::ConstraintKind;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": "sketch.rectangle.three_point"})).unwrap();
    h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
    h.step(&json!({"move": {"sketch": [10, 5]}})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().dims.iter().map(|d| d.label).collect::<Vec<_>>(), ["Length", "Angle"]);
    type_value(&mut h, "30");
    tab(&mut h, false);
    type_value(&mut h, "0 deg");
    h.step(&json!({"key": "Enter"})).unwrap();
    // The typed length and angle place the first edge exactly as a line's would.
    let t = h.app.tool.as_ref().unwrap();
    assert_eq!(t.pts.len(), 2);
    let b = t.pts[1].0;
    assert!((b.x - 30.0).abs() < 1e-6 && b.y.abs() < 1e-6, "{b:?}");
    // Once the edge is placed the Width box asks for the width across it.
    h.step(&json!({"move": {"sketch": [30, 9]}})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().dims.iter().map(|d| d.label).collect::<Vec<_>>(), ["Width"]);
    type_value(&mut h, "12");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    // The cursor at (30, 9) only picked the side: 30 long, 12 wide, above the edge.
    let mut corners: Vec<_> = sk.points.iter().map(|p| (p.pos.x.round() as i64, p.pos.y.round() as i64)).collect();
    corners.sort_unstable();
    corners.dedup();
    assert_eq!(corners, [(0, 0), (0, 12), (30, 0), (30, 12)], "{corners:?}");
    assert_eq!(sk.constraints.iter().filter(|c| c.kind.is_dimension()).count(), 3, "length, angle and width drive it: {:?}", sk.constraints);
    assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Equal { .. })), "a typed width fixes the shape on its own");
}

/// #20719: the third point of a typed sweep keeps its height off the chord for a tiny sweep, where
/// `1 - cos` would round to zero and leave the three points on one line.
#[test]
fn a_tiny_typed_sweep_keeps_the_third_point_off_the_chord() {
    use cad_values::Vec2;
    let (s, e, h) = (Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.5, 1.0));
    let ordinary = super::arc_through(s, e, h, None, Some(std::f64::consts::FRAC_PI_2)).unwrap();
    assert!((ordinary.x - 0.5).abs() < 1e-12 && (ordinary.y - (0.5f64.sqrt() * (1.0 - 0.5f64.sqrt()))).abs() < 1e-12, "{ordinary:?}");
    // R = 1e8, height = R (1 - cos 5e-9) = 1.25e-9.
    let tiny = super::arc_through(s, e, h, None, Some(1e-8)).unwrap();
    assert!((tiny.y - 1.25e-9).abs() < 1e-14, "{tiny:?}");
}

/// #20719: the dotted guides of a 3-Point Arc go from its centre to each end it is level or plumb
/// with, and only those.
#[test]
fn the_arc_centre_guides_join_the_ends_it_lines_up_with() {
    use cad_values::Vec2;
    let at = Vec2::new;
    // The corner of an L: level with one end and plumb with the other.
    let l = super::centre_guides(at(0.0, 0.0), [at(0.0, 50.0), at(50.0, 0.0)], 0.1);
    assert_eq!(l, vec![(at(0.0, 0.0), at(0.0, 50.0)), (at(0.0, 0.0), at(50.0, 0.0))]);
    // Level with the start only.
    assert_eq!(super::centre_guides(at(10.0, 5.0), [at(-20.0, 5.05), at(30.0, 40.0)], 0.1), vec![(at(10.0, 5.0), at(-20.0, 5.05))]);
    // Lined up with neither, or too far off the line.
    assert!(super::centre_guides(at(10.0, 5.0), [at(0.0, 9.0), at(30.0, 40.0)], 0.1).is_empty());
}

/// A chain of lines: the pointer arrives in one move at a spot just above and left of the point
/// placed last, where the next segment's Length box waits, and clicks. The box has to be off the
/// pointer by then, so the click places the third point as it does after a slow move.
#[test]
fn line_boxes_move_off_a_pointer_that_arrives_on_them_in_one_move() {
    for [dx, dy] in [[-20.0, -20.0], [-30.0, -12.0], [-12.0, -28.0]] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.line"})).unwrap();
        h.step(&json!({"click":{"sketch":[-31,-17]}})).unwrap();
        h.step(&json!({"click":{"sketch":[3,7]}})).unwrap();
        h.frames(3);
        let lines = |h: &Harness| {
            let state = h.app.session.world_state().unwrap();
            let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
            sketch.sketch.curves.iter().filter(|curve| !curve.construction).count()
        };
        assert_eq!(lines(&h), 1, "the first segment is drawn");
        let state = crate::open_meshing::session_world(&h.app.session);
        let plane = state.sketch(h.app.session.active_sketch.unwrap()).unwrap().plane;
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let last = proj.to_screen(plane.to_world(super::Vec2::new(3.0, 7.0))).unwrap();
        let spot = last + egui::vec2(dx, dy);
        h.step(&json!({"move":[spot.x,spot.y]})).unwrap();
        h.frames(3);
        for i in 0..2usize {
            let rect = h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i)))).unwrap();
            assert!(!rect.expand(2.0).contains(spot), "({dx}, {dy}): box {i} at {rect:?} is under the pointer at {spot:?}");
        }
        h.step(&json!({"click":[spot.x,spot.y]})).unwrap();
        h.frames(3);
        assert_eq!(lines(&h), 2, "({dx}, {dy}): the click near the last point places the third point");
    }
}

/// The Line fields keep off the pointer without giving up their place beside the preview: with
/// the pointer on the preview's end, where it is while a line is drawn, nothing moves.
#[test]
fn line_inputs_keep_off_the_pointer_and_stay_put_when_it_is_on_the_preview() {
    let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
    let sizes = [egui::vec2(86.0, 24.0), egui::vec2(70.0, 24.0)];
    let room = || Some(Room::new(view, None));
    // The preview left at the last point while the pointer rests on a field.
    let resting = [egui::pos2(400.0, 300.0), egui::pos2(404.0, 300.0)];
    let before = super::line_inputs_off_pointer(resting, &sizes, room(), 8.0, None);
    for offset in [egui::vec2(-20.0, -20.0), egui::vec2(-30.0, -12.0), egui::vec2(-12.0, -28.0)] {
        let pointer = resting[0] + offset;
        assert!(egui::Rect::from_min_size(before[0], sizes[0]).contains(pointer), "{offset:?} is on the Length field without a pointer");
        let positions = super::line_inputs_off_pointer(resting, &sizes, room(), 8.0, Some(pointer));
        let rects: Vec<_> = positions.iter().zip(sizes).map(|(p, size)| egui::Rect::from_min_size(*p, size)).collect();
        assert!(!rects[0].intersects(rects[1]), "{rects:?}");
        for rect in rects {
            assert!(!rect.expand(2.0).contains(pointer), "{rect:?} is under {pointer:?}");
            assert!(view.contains_rect(rect));
            assert!(!segment_intersects_input(resting, rect), "{rect:?} covers {resting:?}");
        }
    }
    for end in [egui::pos2(460.0, 300.0), egui::pos2(400.0, 240.0), egui::pos2(380.0, 280.0), egui::pos2(414.0, 310.0)] {
        let segment = [egui::pos2(400.0, 300.0), end];
        assert_eq!(
            super::line_inputs_off_pointer(segment, &sizes, room(), 8.0, Some(end)),
            super::line_inputs_off_pointer(segment, &sizes, room(), 8.0, None),
            "{segment:?}"
        );
    }
    // No room clear of the pointer: the fields go where they went before.
    let tiny = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(3.0, 3.0));
    let segment = [egui::pos2(1.0, 1.0); 2];
    assert_eq!(
        super::line_inputs_off_pointer(segment, &sizes, Some(Room::new(tiny, None)), 8.0, Some(egui::pos2(1.0, 1.0))),
        super::line_inputs_off_pointer(segment, &sizes, Some(Room::new(tiny, None)), 8.0, None)
    );
}

/// A typed length keeps its value while the pointer moves onto its field: the field moves off the
/// pointer, as the untyped ones do, and the box still holds what was typed.
#[test]
fn a_typed_line_length_keeps_its_value_when_the_pointer_lands_on_its_field() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.step(&json!({"start":"sketch.line"})).unwrap();
    h.step(&json!({"click":{"sketch":[-31,-17]}})).unwrap();
    h.step(&json!({"click":{"sketch":[3,7]}})).unwrap();
    h.step(&json!({"move":{"sketch":[18,15]}})).unwrap();
    h.frames(3);
    h.step(&json!({"text":"25"})).unwrap();
    h.frames(3);
    let field = h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", 0usize)))).unwrap();
    let spot = field.center();
    h.step(&json!({"move":[spot.x,spot.y]})).unwrap();
    h.frames(3);
    let moved = h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", 0usize)))).unwrap();
    assert!(!moved.expand(2.0).contains(spot), "the typed field at {moved:?} is under the pointer at {spot:?}");
    let length = &h.app.tool.as_ref().unwrap().dims[0];
    assert_eq!((length.label, length.value.as_str(), length.locked), ("Length", "25", true));
}

#[test]
fn newly_activated_dimension_preserves_focus_through_area_sizing() {
    for command in ["sketch.line", "sketch.rectangle.two_point", "sketch.circle.center", "sketch.arc.center_point"] {
        let mut h = drawing(command);
        let mut tool = h.app.tool.take().unwrap();
        tool.dims_focus = true;
        // A fresh context forces the inline areas through their initial invisible layout.
        let ctx = egui::Context::default();
        ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 600.0));
        let cam = h.app.cam;
        let proj = crate::viewport::Proj { cam, vp: cam.view_proj(960.0 / 600.0, 100.0), rect, bounds: None };
        ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            super::boxes(&h.app, ui, &proj, &mut tool);
        })
        .textures_delta
        .clear();
        let pending = ctx.data_mut(|data| data.get_temp::<Option<egui::Id>>(egui::Id::unique("sc_dim_refocus"))).flatten();
        assert_eq!(pending, Some(crate::sketch_dims::box_id(0)), "{command}: initial focus must survive sizing");
        ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            super::boxes(&h.app, ui, &proj, &mut tool);
        })
        .textures_delta
        .clear();
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(crate::sketch_dims::box_id(0)), "{command}");
        ctx.run_ui(egui::RawInput { screen_rect: Some(rect), events: vec![egui::Event::Text("25".to_owned())], ..Default::default() }, |ui| {
            super::boxes(&h.app, ui, &proj, &mut tool);
        })
        .textures_delta
        .clear();
        assert_eq!(tool.dims[0].value, "25", "{command}: typing must reach the newly visible field");
        assert!(tool.dims[0].locked, "{command}: typing must lock the dimension");
    }
}

/// #26206: placing a line in a chain, finishing a chain and starting another line, or undoing a
/// line must leave the next segment's Length box ready for typed input before its second click.
#[test]
fn consecutive_lines_accept_typed_length_before_second_click() {
    let mut h = drawing("sketch.line");
    h.step(&json!({"click": {"world": [20, 0, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [20, 15, 0]}})).unwrap();
    assert_focus(&h, 0);
    h.step(&json!({"text": "15"})).unwrap();
    let length = &h.app.tool.as_ref().unwrap().dims[0];
    assert_eq!((length.label, length.value.as_str(), length.locked), ("Length", "15", true));
    h.step(&json!({"key": "Enter"})).unwrap();

    // End the chain, start a separate line, and type before its second click.
    h.step(&json!({"key": "Escape"})).unwrap();
    h.step(&json!({"click": {"world": [10, -10, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [10, 5, 0]}})).unwrap();
    assert_focus(&h, 0);
    h.step(&json!({"text": "12"})).unwrap();
    let length = &h.app.tool.as_ref().unwrap().dims[0];
    assert_eq!((length.label, length.value.as_str(), length.locked), ("Length", "12", true));
    h.step(&json!({"key": "Enter"})).unwrap();

    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sketch.sketch.curves.len(), 3);
}

#[test]
fn undo_during_line_keeps_typed_length_input_working() {
    let mut h = drawing("sketch.line");
    h.step(&json!({"click": {"world": [20, 0, 0]}})).unwrap();
    assert_focus(&h, 0);

    // Ctrl+Z while the unlocked Length box is focused must undo the placed line, not be swallowed.
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.step(&json!({"move": {"world": [10, 10, 0]}})).unwrap();
    {
        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert_eq!(sketch.sketch.curves.len(), 0);
    }
    assert_focus(&h, 0);
    h.step(&json!({"text": "18"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    {
        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert_eq!(sketch.sketch.curves.len(), 1);
        assert!(sketch.sketch.points.iter().any(|p| (p.pos.len() - 18.0).abs() < 1e-6));
    }

    // Undo triggered outside the viewport (such as the Undo button) still restores focus cleanly.
    h.ctx.memory_mut(|m| m.surrender_focus(super::box_id(0)));
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(1);
    h.step(&json!({"move": {"world": [0, 12, 0]}})).unwrap();
    assert_focus(&h, 0);
    h.step(&json!({"text": "22"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sketch.sketch.curves.len(), 1);
    assert!(sketch.sketch.points.iter().any(|p| (p.pos.len() - 22.0).abs() < 1e-6));
}

fn right_click(h: &mut Harness, at: [f64; 3]) {
    h.step(&json!({"click": {"world": at}, "button": "right"})).unwrap();
    h.frames(2);
}

fn menu_open(h: &Harness) -> bool {
    h.app.viewport.context_menu.is_some()
}

fn switch_item(h: &Harness) -> crate::ui_kit::Item {
    crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport).remove(0)
}

/// Click the menu's Switch to Radius / Diameter row where it is drawn.
fn click_switch_row(h: &mut Harness) {
    assert_eq!(switch_item(h).id, "ui.togglePlacementDiameter");
    h.step(&json!({"click": {"handle": "menu:ui.togglePlacementDiameter"}})).unwrap();
    h.frames(2);
    assert!(!menu_open(h), "the row closes the menu");
}

fn box_labels(h: &Harness) -> Vec<&'static str> {
    h.app.tool.as_ref().unwrap().dims.iter().map(|b| b.label).collect()
}

fn sketch_constraints(h: &Harness) -> Vec<solidcraft_engine::sketch::ConstraintKind> {
    let sid = h.app.session.active_sketch.unwrap();
    h.app.session.model.state().sketch(sid).unwrap().sketch.constraints.iter().map(|c| c.kind.clone()).collect()
}

/// #26227: a right-click while a circle is being placed keeps the circle and opens the normal
/// menu with Switch to Radius on top; the switch turns the Diameter box into a Radius box.
#[test]
fn right_click_while_drawing_a_circle_keeps_it_and_offers_radius() {
    use solidcraft_engine::sketch::ConstraintKind;
    let mut h = drawing("sketch.circle.center");
    right_click(&mut h, [20.0, 10.0, 0.0]);
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1), "the tool and its first point stay");
    assert!(menu_open(&h));
    assert_eq!(h.app.menu.target, crate::context_menu::Target::Viewport);
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert_eq!((menu[0].id.as_str(), menu[0].label.as_str()), ("ui.togglePlacementDiameter", "Switch to Radius"));
    assert_eq!((menu[1].id.as_str(), menu[1].label.as_str()), ("ui.cancelShape", "Cancel Circle"));
    assert_eq!(menu[2].id, "-");
    assert!(menu.iter().any(|i| i.id == "ui.finishSketch"), "the whole sketch menu follows");
    click_switch_row(&mut h);
    assert_eq!(box_labels(&h), ["Radius"]);
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1), "the row click places no point");
    let state = crate::open_meshing::session_world(&h.app.session);
    assert!(state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.curves.is_empty(), "the row click placed a circle");
    assert_eq!(switch_item(&h).label, "Switch to Diameter");
    type_value(&mut h, "5");
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.curves.len(), 1, "{:?}", h.app.status);
    assert!(sk.radius(0).is_some_and(|r| (r - 5.0).abs() < 1e-6), "{:?}", sk.radius(0));
    assert!(sketch_constraints(&h).iter().any(|k| matches!(k, ConstraintKind::Radius { value, .. } if (*value - 5.0).abs() < 1e-6)));
}

/// #26227: the same for a centre-point arc, whose Radius box switches to Diameter and whose
/// typed value stays a Diameter dimension once the sweep is placed.
#[test]
fn right_click_while_drawing_a_center_arc_offers_diameter() {
    use solidcraft_engine::sketch::ConstraintKind;
    let mut h = drawing("sketch.arc.center_point");
    assert_eq!(box_labels(&h), ["Radius"]);
    right_click(&mut h, [20.0, 10.0, 0.0]);
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1));
    assert_eq!(switch_item(&h).label, "Switch to Diameter");
    click_switch_row(&mut h);
    assert_eq!(box_labels(&h), ["Diameter"]);
    type_value(&mut h, "10");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(2), "{:?}", h.app.status);
    h.step(&json!({"click": {"world": [0, 5, 0]}})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!(sk.curves.len(), 1, "{:?}", h.app.status);
    assert!(sk.radius(0).is_some_and(|r| (r - 5.0).abs() < 1e-6), "{:?}", sk.radius(0));
    assert!(sketch_constraints(&h).iter().any(|k| matches!(k, ConstraintKind::Diameter { value, .. } if (*value - 10.0).abs() < 1e-6)));
}

/// #38400: the menu over a half-drawn circle or arc has a row that drops the shape, as Esc does:
/// the tool stays for the next one, nothing is placed, and the next right-click ends the tool.
#[test]
fn the_placement_menu_cancels_the_circle_or_arc_being_drawn() {
    for (tool, label) in
        [("sketch.circle.center", "Cancel Circle"), ("sketch.circle.two_point", "Cancel Circle"), ("sketch.arc.center_point", "Cancel Arc")]
    {
        let mut h = drawing_from_origin(tool);
        right_click(&mut h, [20.0, 10.0, 0.0]);
        assert!(menu_open(&h), "{tool}");
        let row = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport).remove(1);
        assert_eq!((row.id.as_str(), row.label.as_str(), row.shortcut.as_str()), ("ui.cancelShape", label, "Esc"), "{tool}");
        h.step(&json!({"click": {"handle": "menu:ui.cancelShape"}})).unwrap();
        h.frames(2);
        assert!(!menu_open(&h), "{tool}: the row closes the menu");
        assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some((tool, 0)), "the shape goes, the tool stays");
        let state = crate::open_meshing::session_world(&h.app.session);
        assert!(state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.curves.is_empty(), "{tool}: nothing is placed");
        right_click(&mut h, [20.0, 10.0, 0.0]);
        assert!(h.app.tool.is_none() && !menu_open(&h), "{tool}: with nothing drawn, a right-click ends the tool");
    }
}

/// #26227: the click that closes the menu only closes it, and Escape closes the menu before it
/// ends the shape and then the tool.
#[test]
fn closing_the_placement_menu_does_not_place_a_point_and_escape_exits_in_steps() {
    let mut h = drawing("sketch.circle.center");
    right_click(&mut h, [20.0, 10.0, 0.0]);
    assert!(menu_open(&h));
    h.step(&json!({"click": {"world": [-30, -30, 0]}})).unwrap();
    h.frames(2);
    assert!(!menu_open(&h));
    let state = crate::open_meshing::session_world(&h.app.session);
    assert!(state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.curves.is_empty(), "no circle was placed");
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1));

    right_click(&mut h, [20.0, 10.0, 0.0]);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!menu_open(&h), "Escape closes the menu");
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1), "and only the menu");
    h.step(&json!({"key": "Escape"})).unwrap();
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(0));
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.tool.is_none());
}

/// #28157: clearing a Sketch draw tool's dimension box (Length on Line, Width on Two-Point
/// Rectangle) means "not typed" rather than an empty-expression error: clicking or pressing
/// Enter places the geometry freely without a bogus dimension or `expression: empty expression`.
#[test]
fn clearing_sketch_draw_dim_box_does_not_error_and_draws_freely() {
    let no_error = |h: &Harness| h.app.status.as_ref().is_none_or(|(_, _, err)| !*err);

    // 1. Line tool: type a length, clear it with Backspace, press Enter -> draws freely at cursor.
    let mut h = drawing("sketch.line");
    h.step(&json!({"move": {"world": [24, 0, 0]}})).unwrap();
    assert_focus(&h, 0);
    h.step(&json!({"text": "15"})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"key": "Backspace"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(no_error(&h), "clearing Line Length must not report an error: {:?}", h.app.status);
    {
        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert_eq!(sketch.sketch.curves.len(), 1, "Line should be placed freely after clearing Length");
        assert!(
            !sketch.sketch.constraints.iter().any(|c| c.kind.is_dimension()),
            "cleared Length must not create a dimension constraint: {:?}",
            sketch.sketch.constraints
        );
    }

    // 2. Two-Point Rectangle: clear Width, Tab to Height (Width unlocks cleanly), enter Height,
    //    then press Enter -> places rectangle freely along X with Height=10 and no error.
    let mut h = drawing("sketch.rectangle.two_point");
    h.step(&json!({"move": {"world": [30, 18, 0]}})).unwrap();
    assert_focus(&h, 0);
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"key": "Backspace"})).unwrap();
    assert!(no_error(&h), "clearing Rectangle Width must not error: {:?}", h.app.status);
    assert!(!super::has_locked(h.app.tool.as_ref().unwrap(), "Width"), "cleared Width must not count as a typed lock");
    h.step(&json!({"key": "Tab"})).unwrap();
    assert!(!h.app.tool.as_ref().unwrap().dims[0].locked, "Tabbing away from cleared Width unlocks it so cursor tracking resumes");
    h.step(&json!({"text": "10"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(no_error(&h), "finishing Rectangle after clearing Width must not error: {:?}", h.app.status);
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sketch.sketch.curves.len(), 4, "Two-Point Rectangle should place all 4 edges");
}

/// With Dimension values on In a window the boxes of a tool stay in one place under each other,
/// named, wherever the pointer and the shape go, and take values as they do beside the shape
/// (#20014).
#[test]
fn values_in_a_window_keep_their_place_while_a_shape_is_drawn() {
    let area = |h: &Harness, i: usize| h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i)))).unwrap();
    let to = |h: &mut Harness, x: i32, y: i32| {
        for _ in 0..2 {
            h.step(&json!({"move": {"world": [x, y, 0]}})).unwrap();
        }
    };
    for (command, count) in [
        ("sketch.line", 2),
        ("sketch.circle.center", 1),
        ("sketch.rectangle.two_point", 2),
        ("sketch.rectangle.rounded", 3),
        ("sketch.polygon.inscribed", 2),
        ("sketch.arc.center_point", 1),
    ] {
        for window in [false, true] {
            let mut h = Harness::new();
            if window {
                h.app.preferences.dimension_input = crate::prefs::DimensionInput::Window;
            }
            h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
            h.step(&json!({"start": command})).unwrap();
            h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
            to(&mut h, 20, 10);
            assert_eq!(h.app.tool.as_ref().unwrap().dims.len(), count, "{command}");
            assert_focus(&h, 0);
            let before: Vec<_> = (0..count).map(|i| area(&h, i)).collect();
            to(&mut h, 30, -15);
            let after: Vec<_> = (0..count).map(|i| area(&h, i)).collect();
            let moved = before.iter().zip(&after).any(|(a, b)| a.min.distance(b.min) > 1.0);
            assert_eq!(moved, !window, "{command}: {before:?} {after:?}");
            if window {
                let left = after[0].left();
                assert!(after.iter().all(|r| (r.left() - left).abs() < 0.6), "{command}: one column {after:?}");
                assert!(after.windows(2).all(|two| two[1].top() >= two[0].bottom()), "{command}: under each other {after:?}");
            }
        }
    }

    let mut h = Harness::new();
    h.app.preferences.dimension_input = crate::prefs::DimensionInput::Window;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": "sketch.rectangle.two_point"})).unwrap();
    h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
    to(&mut h, 20, 10);
    let switch = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_rectangle_switch"))).unwrap();
    assert!(switch.top() >= area(&h, 1).bottom(), "the Fixed/Can turn switch is under both boxes");
    type_value(&mut h, "30");
    tab(&mut h, false);
    assert_focus(&h, 1);
    type_value(&mut h, "12");
    h.step(&json!({"key": "Enter"})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!((sketch.profiles[0].area - 360.0).abs() < 1e-6, "{}", sketch.profiles[0].area);
}
