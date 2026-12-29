//! An infinite line (#1359) is drawn across the whole view and picked along its whole line,
//! and the Sketch Palette's Infinite mode draws one.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

use crate::scenario::Harness;
use crate::viewport::{Hit, pick, projection};

/// An XY sketch with a short line from (0, 0) to (2, 0) made infinite, the view zoomed out.
fn short_infinite_line() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [2, 0]], "ids": ["inf"]})).unwrap();
    h.app.run("sketch.infinite", json!({"curves": ["inf"]})).unwrap();
    h.app.cam.distance = 400.0;
    h.settle();
    h
}

#[test]
fn it_is_drawn_from_edge_to_edge_of_the_view() {
    let h = short_infinite_line();
    let rect = h.app.viewport.rect.unwrap();
    let proj = projection(&h.app, rect);
    let st = h.app.session.world_state().unwrap();
    let ss = st.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let i = ss.sketch.curve_index("inf").unwrap();
    let parts = super::curve_parts(&ss.sketch, i, &ss.plane, &proj, 1.0);
    let screen: Vec<_> = parts.iter().flatten().filter_map(|p| proj.to_screen(*p)).collect();
    let (first, last) = (screen.first().unwrap(), screen.last().unwrap());
    // Its two defining points are a few pixels apart; drawn, it spans the view. At the
    // default isometric angle a wide viewport clips the line at the top and bottom instead
    // of the left and right, so either pair of edges is valid.
    for point in [first, last] {
        assert!(rect.expand(2.0).contains(*point) && !rect.shrink(2.0).contains(*point), "endpoint {point:?} must reach an edge of {rect:?}");
    }
    assert!(first.distance(*last) >= rect.width().min(rect.height()) - 4.0, "line must span the view: {screen:?} in {rect:?}");
}

#[test]
fn it_is_picked_far_beyond_its_two_points() {
    let h = short_infinite_line();
    let rect = h.app.viewport.rect.unwrap();
    let proj = projection(&h.app, rect);
    let ss_plane = h.app.session.world_state().unwrap().sketch(h.app.session.active_sketch.unwrap()).unwrap().plane;
    let far = proj.to_screen(ss_plane.to_world(cad_values::Vec2::new(150.0, 0.0))).unwrap();
    assert!(rect.contains(far));
    let hits = pick(&h.app, &proj, far);
    assert!(hits.iter().any(|h| matches!(h, Hit::SketchCurve { id, .. } if id == "inf")), "{hits:?}");
}

#[test]
fn infinite_mode_draws_infinite_lines() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.settle();
    crate::sketch_palette::set_mode(&mut h.app, 3);
    let r = h.app.run("sketch.line", json!({"points": [[0, 0], [10, 5]]})).unwrap();
    crate::sketch_palette::apply_mode(&mut h.app, "sketch.line", &r);
    let id = r["curves"][0].as_str().unwrap().to_string();
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let c = sk.curves.get(sk.curve_index(&id).unwrap()).unwrap();
    assert!(c.infinite && c.construction, "{c:?}");
}

/// Where each whole dash of the drawn line starts, as a distance along the line from its first
/// defining point (0, 0): the scene's dashing of every drawn piece, cut to the view.
fn dash_starts(h: &Harness) -> (Vec<f64>, f64) {
    let rect = h.app.viewport.rect.unwrap();
    let proj = projection(&h.app, rect);
    let st = h.app.session.world_state().unwrap();
    let ss = st.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let i = ss.sketch.curve_index("inf").unwrap();
    let unit = crate::viewport::dash_unit(h.app.cam.half_height());
    let dash = 0.3 * unit;
    let mut starts = Vec::new();
    for part in super::curve_parts(&ss.sketch, i, &ss.plane, &proj, 1.0) {
        let phase = crate::sketch_display::dash_phase(&ss.sketch, i, &ss.plane, &part);
        for (a, b) in crate::viewport::sketch_segments(&part, 1, unit, phase) {
            // `a` is where the dash begins in the direction the line is drawn.
            // A dash cut short by the view's edge is not whole; it starts at the edge.
            if (a.dist(b) - dash).abs() < 1e-6 * unit {
                starts.push(ss.plane.to_local(a).x);
            }
        }
    }
    starts.sort_by(f64::total_cmp);
    (starts, unit)
}

#[test]
fn its_dashes_stay_put_on_the_line_while_the_view_pans() {
    let mut h = short_infinite_line();
    let (before, unit) = dash_starts(&h);
    let period = 0.5 * unit;
    assert!(before.len() > 4, "{before:?}");
    // Pan by a distance that is no whole number of dash periods along the line.
    let (right, up, _) = h.app.cam.basis();
    h.app.cam.target += right * (period * 3.37) + up * (period * 1.21);
    h.settle();
    let (after, unit_after) = dash_starts(&h);
    assert_eq!(unit, unit_after, "a pan must not change the dash length");
    // Every whole dash starts a whole number of periods from the line's point, either way it is
    // drawn, so a dash seen before and after the pan is in the same place on the line.
    for s in before.iter().chain(&after) {
        let off = s.rem_euclid(period).min(period - s.rem_euclid(period));
        assert!(off < 1e-6 * unit, "dash at {s} is {off} off the pattern (period {period})");
    }
    let shared = before.iter().filter(|s| after.iter().any(|t| (*s - t).abs() < 1e-6 * unit)).count();
    assert!(shared > 2, "the pan must keep dashes it still shows where they were: {before:?} vs {after:?}");
}

/// #37053: a dash is about as long on screen at every zoom, with any grid: between 1.2 and 3 % of
/// the way from the middle of the view to its top edge.
#[test]
fn dashes_keep_their_length_on_screen_at_every_zoom() {
    for step in -120..=160 {
        let half_height = 10f64.det_powf(f64::from(step) / 40.0);
        let unit = crate::viewport::dash_unit(half_height);
        let line = [Vec3::ZERO, Vec3::X * (10.0 * unit)];
        let (a, b) = crate::viewport::sketch_segments(&line, 1, unit, 0.0)[0];
        let share = a.dist(b) / half_height;
        assert!((0.0119..=0.0301).contains(&share), "{half_height} mm: {share}");
    }
    assert_eq!([29.0, 99.0].map(crate::viewport::dash_unit), [2.0, 5.0], "as before 0.69.0");
    for none in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(crate::viewport::dash_unit(none), 1.0);
    }
}
