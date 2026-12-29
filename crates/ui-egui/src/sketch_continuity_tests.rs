//! The Continuity Analysis toolbar tool (#770): the button shades every seam, a click on an edge
//! pins its numbers, the button again turns the analysis off, and a legend names the colours.
//! Also the labels of the other analysis markers (Center of Mass, Minimum Radius).

use super::*;

fn marks() -> Vec<String> {
    MARKS.with(|m| m.borrow().iter().map(|(_, label)| label.clone()).collect())
}

/// The button measures every edge of the shown bodies and leaves the tool picking edges; a
/// click on an edge pins its class and numbers without dropping the other seams; the button
/// again clears the shading and ends the tool. Without bodies it starts nothing.
#[test]
fn the_button_shades_every_seam_pins_an_edge_and_turns_off() {
    let mut h = crate::scenario::Harness::new();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert!(h.app.tool.is_none() && h.app.session.continuity.is_empty(), "nothing to measure");
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert_eq!(h.app.session.continuity.len(), 12, "every edge of the box");
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("inspect.continuity"));
    h.step(&json!({"click": {"world": [10, 0, 20]}})).unwrap();
    assert_eq!(marks(), ["Crease 90.000\u{b0}"], "{:?}", h.app.status);
    assert_eq!(h.app.session.continuity.len(), 12, "the clicked edge is measured again, not added twice");
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert!(h.app.session.continuity.is_empty() && h.app.tool.is_none());
    h.frame();
    assert!(marks().is_empty(), "the markers go with the tool");
}

/// A round's tangent seam reads Tangent with its curvature jump (1 / 4 mm against the flat side).
#[test]
fn a_tangent_seam_is_labelled_with_its_curvature_jump() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 4})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    // The seam where the round meets the front face (y = 0), halfway up.
    h.step(&json!({"click": {"world": [16, 0, 10]}})).unwrap();
    let labels = marks();
    assert_eq!(labels.len(), 1, "{labels:?} {:?}", h.app.status);
    assert!(labels[0].starts_with("Tangent 0.000\u{b0} \u{394}k 0.2500/mm"), "{labels:?}");
}

/// The legend shows while seams are shaded and goes with the analysis.
#[test]
fn the_legend_shows_while_seams_are_shaded() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.viewport_status_details = false;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.settle();
    assert!(crate::scenario::rect_of("continuity_legend").is_none());
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    h.frame();
    let legend = crate::scenario::rect_of("continuity_legend").expect("the legend is drawn");
    assert!(legend.height() > 4.0 * 18.0, "four rows: {legend:?}");
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    h.frame();
    assert!(crate::scenario::rect_of("continuity_legend").is_none(), "gone with the analysis");
}

/// Center of Mass's marker reads the centre's coordinates in the design's units, as Design
/// Properties does, not only its name (#15233).
#[test]
fn the_mass_center_marker_shows_its_coordinates() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 40})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.center_of_mass"})).unwrap();
    h.frame();
    let at = |v: f64| crate::prefs::show_mm_bare(&h.app, v);
    let unit = crate::prefs::unit_scale(&h.app.session.doc.units).1;
    let want = format!("Center of mass ({}, {}, {}) {unit}", at(10.0), at(5.0), at(20.0));
    assert_eq!(marks(), [want], "{:?}", h.app.status);
}

/// While the tool runs, only what its click takes lights up under the pointer: an edge, never
/// the face around it, whose outline would paint over the seam colours.
#[test]
fn only_edges_light_up_under_the_tool() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    h.step(&json!({"move": {"world": [10, 10, 20]}})).unwrap();
    assert_eq!(h.app.viewport.hover, None, "the top face is not lit");
    h.step(&json!({"move": {"world": [10, 0, 20]}})).unwrap();
    assert!(matches!(h.app.viewport.hover, Some(Hit::Edge { .. })), "{:?}", h.app.viewport.hover);
}

/// Minimum Radius takes a click on a 3D sketch curve in an open sketch and marks its radius: 13 mm
/// for an arc 1 high over a chord of 10, (25 + 1)/2.
#[test]
fn minimum_radius_marks_a_clicked_3d_sketch_curve() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create3d", json!({})).unwrap();
    h.app.run("sketch.arc3d", json!({"start": [25, 0, 8], "through": [30, 0, 9], "end": [35, 0, 8]})).unwrap();
    h.call("ui.view", json!({"view": "home"}));
    h.settle();
    h.step(&json!({"start": "inspect.minimum_radius"})).unwrap();
    h.step(&json!({"click": {"world": [30, 0, 9]}})).unwrap();
    assert_eq!(marks(), ["R min 13.00 mm"], "{:?}", h.app.status);
}
