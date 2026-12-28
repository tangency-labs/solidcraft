//! Profile library tests. Expected values are worked out by hand: rectangles and circles, and
//! composite rectangles by the parallel-axis theorem; each fillet adds or removes a spandrel of
//! (1 − π/4) r².
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::PI;

const SPANDREL: f64 = 1.0 - PI / 4.0;

fn close(got: f64, want: f64, what: &str) {
    let tol = 1e-9 * (1.0 + want.abs());
    assert!((got - want).abs() <= tol, "{what}: got {got}, want {want}");
}

fn profile(json: serde_json::Value) -> Profile {
    serde_json::from_value(json).unwrap()
}

fn sec(p: &Profile) -> Section {
    let r = p.region().unwrap();
    assert!(r.outer.is_closed(1e-9), "{} outline is closed", p.kind());
    assert!(r.outer.is_ccw(), "{} outline runs counter-clockwise", p.kind());
    for h in &r.holes {
        assert!(h.is_closed(1e-9) && !h.is_ccw(), "{} holes are closed and clockwise", p.kind());
    }
    // The exact boundary integral agrees with the region's own area.
    let s = section(&r);
    close(s.area, r.area(), "area against Region2::area");
    s
}

/// Area, centroid (in the profile's centred frame) and centroidal Ixx, Iyy of rectangles
/// given as (x0, y0, x1, y1), combined.
fn rects(parts: &[(f64, f64, f64, f64)]) -> (f64, f64, f64, f64, f64) {
    let a: f64 = parts.iter().map(|&(x0, y0, x1, y1)| (x1 - x0) * (y1 - y0)).sum();
    let cx = parts.iter().map(|&(x0, y0, x1, y1)| (x1 - x0) * (y1 - y0) * (x0 + x1) / 2.0).sum::<f64>() / a;
    let cy = parts.iter().map(|&(x0, y0, x1, y1)| (x1 - x0) * (y1 - y0) * (y0 + y1) / 2.0).sum::<f64>() / a;
    let ixx = parts
        .iter()
        .map(|&(x0, y0, x1, y1)| {
            let (b, h) = (x1 - x0, y1 - y0);
            b * h * h * h / 12.0 + b * h * ((y0 + y1) / 2.0 - cy).det_powi(2)
        })
        .sum();
    let iyy = parts
        .iter()
        .map(|&(x0, y0, x1, y1)| {
            let (b, h) = (x1 - x0, y1 - y0);
            h * b * b * b / 12.0 + b * h * ((x0 + x1) / 2.0 - cx).det_powi(2)
        })
        .sum();
    (a, cx, cy, ixx, iyy)
}

fn check_rects(s: &Section, parts: &[(f64, f64, f64, f64)], what: &str) {
    let (a, cx, cy, ixx, iyy) = rects(parts);
    close(s.area, a, &format!("{what} area"));
    close(s.centroid[0], cx, &format!("{what} centroid x"));
    close(s.centroid[1], cy, &format!("{what} centroid y"));
    close(s.ixx, ixx, &format!("{what} Ixx"));
    close(s.iyy, iyy, &format!("{what} Iyy"));
}

#[test]
fn bar_is_a_rectangle() {
    let s = sec(&profile(serde_json::json!({"kind": "bar", "width": 40, "height": 10})));
    close(s.area, 400.0, "area");
    close(s.ixx, 40.0 * 1000.0 / 12.0, "Ixx = b h³ / 12");
    close(s.iyy, 10.0 * 64_000.0 / 12.0, "Iyy = h b³ / 12");
    close(s.ixy, 0.0, "Ixy");
    close(s.width, 40.0, "width");
    close(s.height, 10.0, "height");
}

#[test]
fn rounded_bar_loses_four_spandrels() {
    let s = sec(&profile(serde_json::json!({"kind": "bar", "width": 30, "height": 20, "corner_radius": 4})));
    close(s.area, 600.0 - 4.0 * SPANDREL * 16.0, "area");
    // Fully rounded: a 20 × 20 bar with radius 10 is a circle.
    let s = sec(&profile(serde_json::json!({"kind": "bar", "width": 20, "height": 20, "corner_radius": 10})));
    close(s.area, PI * 100.0, "fully rounded area");
    close(s.ixx, PI * 10f64.det_powi(4) / 4.0, "fully rounded Ixx");
}

#[test]
fn round_bar_and_tube() {
    let s = sec(&Profile::RoundBar { diameter: 20.0 });
    close(s.area, PI * 100.0, "bar area");
    close(s.ixx, PI * 20f64.det_powi(4) / 64.0, "bar Ixx = π d⁴ / 64");
    close(s.iyy, s.ixx, "bar Iyy");
    let s = sec(&Profile::RoundTube { diameter: 42.4, wall: 3.2 });
    let d = 42.4 - 6.4;
    close(s.area, PI / 4.0 * (42.4f64.det_powi(2) - d * d), "tube area");
    close(s.ixx, PI / 64.0 * (42.4f64.det_powi(4) - d.det_powi(4)), "tube Ixx = π (D⁴ − d⁴) / 64");
}

#[test]
fn rect_tube_sharp_and_rounded() {
    let s = sec(&profile(serde_json::json!({"kind": "rect_tube", "width": 60, "height": 40, "wall": 3, "outer_radius": 0})));
    close(s.area, 60.0 * 40.0 - 54.0 * 34.0, "sharp area");
    close(s.ixx, (60.0 * 40f64.det_powi(3) - 54.0 * 34f64.det_powi(3)) / 12.0, "sharp Ixx");
    close(s.iyy, (40.0 * 60f64.det_powi(3) - 34.0 * 54f64.det_powi(3)) / 12.0, "sharp Iyy");
    // Defaults: outer radius 2 t = 6, inner radius 3.
    let p = profile(serde_json::json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}));
    assert_eq!(p.filled(), Profile::RectTube { width: 40.0, height: 40.0, wall: 3.0, outer_radius: Some(6.0), inner_radius: Some(3.0) });
    let s = sec(&p);
    let outer = 1600.0 - 4.0 * SPANDREL * 36.0;
    let inner = 34.0 * 34.0 - 4.0 * SPANDREL * 9.0;
    close(s.area, outer - inner, "rounded area");
    close(s.centroid[0], 0.0, "centroid x");
    close(s.ixy, 0.0, "Ixy");
}

#[test]
fn angle_sharp_matches_two_rectangles() {
    let (a, b, t) = (60.0, 40.0, 5.0);
    let s = sec(&profile(serde_json::json!({"kind": "angle", "width": a, "height": b, "thickness": t, "root_radius": 0, "toe_radius": 0})));
    let (x0, y0) = (-a / 2.0, -b / 2.0);
    check_rects(&s, &[(x0, y0, x0 + a, y0 + t), (x0, y0 + t, x0 + t, y0 + b)], "angle");
    assert!(s.ixy.abs() > 1.0, "an unequal angle has a product of inertia");
}

#[test]
fn angle_root_adds_and_toes_remove_spandrels() {
    let (a, b, t) = (50.0, 50.0, 5.0);
    let p = profile(serde_json::json!({"kind": "angle", "width": a, "height": b, "thickness": t}));
    let s = sec(&p);
    // Defaults: root radius t, toe radius t / 2.
    close(s.area, t * (a + b - t) + SPANDREL * t * t - 2.0 * SPANDREL * (t / 2.0).det_powi(2), "area");
    // An equal angle is symmetric about its diagonal.
    close(s.centroid[0], s.centroid[1], "centroid on the diagonal");
    close(s.ixx, s.iyy, "Ixx = Iyy");
}

#[test]
fn channel_and_i_beam_sharp_match_rectangles() {
    let (h, b, tw, tf) = (100.0, 50.0, 6.0, 8.0);
    let s = sec(&profile(serde_json::json!({"kind": "channel", "height": h, "width": b, "web": tw, "flange": tf, "root_radius": 0})));
    let (x0, y0) = (-b / 2.0, -h / 2.0);
    let parts = [(x0, y0, x0 + b, y0 + tf), (x0, y0 + tf, x0 + tw, y0 + h - tf), (x0, y0 + h - tf, x0 + b, y0 + h)];
    check_rects(&s, &parts, "channel");
    close(s.ixy, 0.0, "channel Ixy");

    let (h, b, tw, tf) = (100.0, 50.0, 4.5, 7.0);
    let s = sec(&profile(serde_json::json!({"kind": "i_beam", "height": h, "width": b, "web": tw, "flange": tf, "root_radius": 0})));
    close(s.area, 2.0 * b * tf + (h - 2.0 * tf) * tw, "I area");
    close(s.ixx, (b * h.det_powi(3) - (b - tw) * (h - 2.0 * tf).det_powi(3)) / 12.0, "I Ixx");
    close(s.iyy, (2.0 * tf * b.det_powi(3) + (h - 2.0 * tf) * tw.det_powi(3)) / 12.0, "I Iyy");
}

#[test]
fn profiles_name_the_point_they_were_drawn_about() {
    let angle = profile(serde_json::json!({"kind": "angle", "width": 20, "height": 20, "thickness": 3}));
    assert_eq!(angle.origin(), Vec2::new(-10.0, -10.0));
    let channel = profile(serde_json::json!({"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8}));
    assert_eq!(channel.origin(), Vec2::new(-25.0, 0.0));
    let tube = profile(serde_json::json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}));
    assert_eq!(tube.origin(), Vec2::ZERO);
}

#[test]
fn a_located_member_keeps_its_profile_point_when_the_section_grows() {
    // A member placed at a profile point (here 3 mm across and 4 mm down from the channel's web
    // back) keeps that point on its line when the section is made larger: the point on the line
    // is the profile's origin plus `locate`, and the origin moves with the size in the
    // bounding-box-centred coordinates the region is drawn in.
    let locate = Vec2::new(3.0, -4.0);
    for (width, height) in [(50.0, 100.0), (75.0, 150.0)] {
        let p = Profile::Channel { height, width, web: 6.0, flange: 8.0, root_radius: None, toe_radius: None, flange_slope: None };
        p.region().expect("a channel");
        let at = p.origin() + locate;
        close(at.x, -width / 2.0 + 3.0, "point on the line, x");
        close(at.y, -4.0, "point on the line, y");
        // Measured from the web back, the point on the line is the same for both sizes.
        close((at - p.origin()).x, locate.x, "locate x");
        close((at - p.origin()).y, locate.y, "locate y");
    }
}

#[test]
fn i_beam_root_radii_add_four_spandrels() {
    let (h, b, tw, tf, r) = (100.0, 50.0, 4.5, 7.0, 7.0);
    let s = sec(&profile(serde_json::json!({"kind": "i_beam", "height": h, "width": b, "web": tw, "flange": tf, "root_radius": r})));
    close(s.area, 2.0 * b * tf + (h - 2.0 * tf) * tw + 4.0 * SPANDREL * r * r, "area");
    close(s.centroid[0], 0.0, "centroid x");
    close(s.centroid[1], 0.0, "centroid y");
}

#[test]
fn every_kind_example_builds() {
    for k in profile_kinds() {
        assert_eq!(k.example.kind(), k.kind);
        let s = sec(&k.example);
        assert!(s.area > 0.0 && s.ixx > 0.0 && s.iyy > 0.0, "{}: {s:?}", k.kind);
        let (w, h) = k.example.size();
        close(s.width, w, &format!("{} width", k.kind));
        close(s.height, h, &format!("{} height", k.kind));
    }
}

#[test]
fn dimensions_that_do_not_fit_are_refused() {
    let bad = [
        serde_json::json!({"kind": "bar", "width": f64::MAX, "height": 1}),
        serde_json::json!({"kind": "bar", "width": -1, "height": 1}),
        serde_json::json!({"kind": "bar", "width": 0, "height": 1}),
        serde_json::json!({"kind": "bar", "width": 10, "height": 10, "corner_radius": 6}),
        serde_json::json!({"kind": "round_bar", "diameter": 1e300}),
        serde_json::json!({"kind": "rect_tube", "width": 10, "height": 10, "wall": 5}),
        serde_json::json!({"kind": "rect_tube", "width": 10, "height": 10, "wall": 1, "outer_radius": -1}),
        serde_json::json!({"kind": "round_tube", "diameter": 10, "wall": 5}),
        serde_json::json!({"kind": "angle", "width": 10, "height": 10, "thickness": 10}),
        serde_json::json!({"kind": "angle", "width": 10, "height": 10, "thickness": 2, "root_radius": 9}),
        serde_json::json!({"kind": "angle", "width": 10, "height": 10, "thickness": 2, "toe_radius": 3}),
        serde_json::json!({"kind": "channel", "height": 10, "width": 10, "web": 2, "flange": 5}),
        serde_json::json!({"kind": "channel", "height": 10, "width": 10, "web": 10, "flange": 2}),
        serde_json::json!({"kind": "i_beam", "height": 100, "width": 50, "web": 5, "flange": 7, "root_radius": 30}),
    ];
    for j in bad {
        let p: Profile = serde_json::from_value(j.clone()).unwrap();
        assert!(p.region().is_err(), "{j} is refused");
    }
    for j in [
        serde_json::json!({"kind": "bar", "width": 1}),
        serde_json::json!({"kind": "bar", "width": 1, "height": 1, "colour": 2}),
        serde_json::json!({"kind": "hexagon"}),
    ] {
        assert!(serde_json::from_value::<Profile>(j.clone()).is_err(), "{j} is not a profile");
    }
}

#[test]
fn non_finite_dimensions_are_refused() {
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(Profile::RoundBar { diameter: v }.region().is_err());
        assert!(Profile::RectTube { width: 40.0, height: 40.0, wall: 3.0, outer_radius: Some(v), inner_radius: None }.region().is_err());
    }
}

#[test]
fn placing_moves_the_anchor_onto_the_point() {
    let p = profile(serde_json::json!({"kind": "angle", "width": 60, "height": 40, "thickness": 5}));
    let r = p.region().unwrap();
    let s0 = section(&r);
    let anchor = anchor_point(std::slice::from_ref(&r), Anchor::BottomLeft);
    close(anchor.x, -30.0, "bottom left x");
    close(anchor.y, -20.0, "bottom left y");
    let at = Vec2::new(100.0, 50.0);
    let moved = placed(&r, anchor, at, PI / 2.0);
    let s1 = section(&moved);
    close(s1.area, s0.area, "area is kept");
    // Turned a quarter: the heel stays on `at`, the 60 mm leg now runs up and the 40 mm one left.
    close(s1.width, 40.0, "turned width");
    close(s1.height, 60.0, "turned height");
    let c = at + Vec2::new(-(s0.centroid[1] + 20.0), s0.centroid[0] + 30.0);
    close(s1.centroid[0], c.x, "centroid x");
    close(s1.centroid[1], c.y, "centroid y");
    close(s1.ixx, s0.iyy, "Ixx after a quarter turn");
    let centre = anchor_point(std::slice::from_ref(&r), Anchor::Centroid);
    let s2 = section(&placed(&r, centre, Vec2::ZERO, 0.0));
    close(s2.centroid[0], 0.0, "centroid anchor x");
    close(s2.centroid[1], 0.0, "centroid anchor y");
}

#[test]
fn member_axes_are_square_to_the_line_and_keep_up() {
    for d in [Vec3::X, Vec3::new(0.0, -3.0, 0.0), Vec3::new(1.0, 2.0, 3.0), Vec3::Z, Vec3::new(0.0, 0.0, -2.0), Vec3::new(1e-12, 0.0, 1.0)] {
        for angle in [0.0, 0.3, -PI / 2.0] {
            let (x, y) = member_axes(d, angle, UpAxis::Z).unwrap();
            let n = d.normalized().unwrap();
            close(x.len(), 1.0, "|x|");
            close(y.len(), 1.0, "|y|");
            close(x.dot(y), 0.0, "x ⟂ y");
            close(x.cross(y).dist(n), 0.0, "x × y runs along the line");
        }
    }
    // Unturned: a horizontal member's y is world up; a vertical one's x is world X.
    let (_, y) = member_axes(Vec3::new(1.0, 1.0, 0.0), 0.0, UpAxis::Z).unwrap();
    close(y.dist(Vec3::Z), 0.0, "horizontal y");
    let (x, _) = member_axes(Vec3::Z, 0.0, UpAxis::Z).unwrap();
    close(x.dist(Vec3::X), 0.0, "vertical x");
    let (x, _) = member_axes(Vec3::new(0.0, 0.0, -1.0), 0.0, UpAxis::Z).unwrap();
    close(x.dist(Vec3::X), 0.0, "downward x");
    // A quarter turn takes x to where y was.
    let (_, y0) = member_axes(Vec3::X, 0.0, UpAxis::Z).unwrap();
    let (x1, _) = member_axes(Vec3::X, PI / 2.0, UpAxis::Z).unwrap();
    close(x1.dist(y0), 0.0, "quarter turn");
    assert!(member_axes(Vec3::ZERO, 0.0, UpAxis::Z).is_none());
}

/// A part drawn with Y up (as parts read from other CAD often are) gives its members `up: Y`: a
/// horizontal member's y is world Y with no `angle`, and a line along Y is the vertical one, its x
/// world X, while a line along Z is horizontal. Every other up is square and right-handed too.
#[test]
fn member_axes_follow_the_up_axis() {
    let (x, y) = member_axes(Vec3::X, 0.0, UpAxis::Y).unwrap();
    close(y.dist(Vec3::Y), 0.0, "along X: y up");
    close(x.dist(-Vec3::Z), 0.0, "along X: x = y × d");
    let (x, y) = member_axes(Vec3::new(0.0, 0.0, -1.0), 0.0, UpAxis::Y).unwrap();
    close(y.dist(Vec3::Y), 0.0, "along -Z: y up");
    close(x.dist(-Vec3::X), 0.0, "along -Z: x = y × d");
    let (x, y) = member_axes(Vec3::Y, 0.0, UpAxis::Y).unwrap();
    close(x.dist(Vec3::X), 0.0, "post along Y: x is world X");
    close(y.dist(-Vec3::Z), 0.0, "post along Y: y = d × x");
    // Z up is the default: the same axes as before the setting existed.
    assert_eq!(UpAxis::default(), UpAxis::Z);
    for up in [UpAxis::X, UpAxis::NegX, UpAxis::Y, UpAxis::NegY, UpAxis::Z, UpAxis::NegZ] {
        for d in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, -1.0, 1e-12)] {
            let (x, y) = member_axes(d, 0.4, up).unwrap();
            close(x.dot(y), 0.0, "x ⟂ y");
            close(x.cross(y).dist(d.normalized().unwrap()), 0.0, "x × y runs along the line");
        }
        // Unturned, a line square to up has its y exactly up.
        let flat = up.across().cross(up.up());
        let (_, y) = member_axes(flat, 0.0, up).unwrap();
        close(y.dist(up.up()), 0.0, "square to up: y up");
    }
    // Spelled as a design saves it.
    let names: Vec<String> = [UpAxis::X, UpAxis::NegX, UpAxis::Y, UpAxis::NegY, UpAxis::Z, UpAxis::NegZ]
        .iter()
        .map(|u| serde_json::to_value(u).unwrap().as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, UP_AXES);
}

#[test]
fn mirroring_keeps_the_section_and_flips_x() {
    let p = profile(serde_json::json!({"kind": "angle", "width": 60, "height": 40, "thickness": 5}));
    let r = p.region().unwrap();
    let m = mirrored(&r);
    assert!(m.outer.is_ccw() && m.outer.is_closed(1e-9), "the outline still runs counter-clockwise");
    let (a, b) = (section(&r), section(&m));
    close(b.area, a.area, "area");
    close(b.centroid[0], -a.centroid[0], "centroid x");
    close(b.centroid[1], a.centroid[1], "centroid y");
    close(b.ixy, -a.ixy, "Ixy changes sign");
    let tube = mirrored(&profile(serde_json::json!({"kind": "rect_tube", "width": 40, "height": 20, "wall": 2})).region().unwrap());
    assert!(tube.holes.iter().all(|h| !h.is_ccw()), "holes still run clockwise");
}

#[test]
fn anchors_of_an_off_centre_region() {
    // A sketch profile need not be centred: a 10 × 20 box from (5, 5).
    let r = Region2 {
        outer: Loop2::polygon(&[Vec2::new(5.0, 5.0), Vec2::new(15.0, 5.0), Vec2::new(15.0, 25.0), Vec2::new(5.0, 25.0)]),
        holes: Vec::new(),
    };
    let at = |a| anchor_point(std::slice::from_ref(&r), a);
    assert_eq!(at(Anchor::Origin), Vec2::ZERO);
    assert_eq!(at(Anchor::Center), Vec2::new(10.0, 15.0));
    assert_eq!(at(Anchor::BottomLeft), Vec2::new(5.0, 5.0));
    assert_eq!(at(Anchor::TopRight), Vec2::new(15.0, 25.0));
    assert_eq!(at(Anchor::Left), Vec2::new(5.0, 15.0));
    let c = at(Anchor::Centroid);
    close(c.x, 10.0, "centroid x");
    close(c.y, 15.0, "centroid y");
}

/// The section of the region between the conic from (0, 0) to (40, 0) with control (20, 18) and
/// weight `w > 1` and its chord: `(area, centroid y, Ixx, Iyy)` about its centroid, whose x is 20 by
/// symmetry. It is a hyperbola's segment, `sqrt(1 + v²) <= u <= c` with `c = cosh φ = w`,
/// `s = sinh φ`, under `x = 20 + 20 v / s`, `y = k (c - u)`, `k = 18 c / s²` (the hyperbola's ends
/// `(c, ∓s)` go to the chord's, and `(1/c, 0)`, where its tangents meet, to the control point). The
/// segment has area `sc - φ`, `∫u = 2s³/3`, `∫u² = (2sc³ - (sc(2s² + 5) + 3φ)/4)/3` and
/// `∫v² = 2cs³/3 - (sc(2s² + 1) - φ)/4` (`cad_geom::conic_segment`'s tests derive them), so the region
/// has area `(20k/s)(sc - φ)`, centroid y `k (c - ū)`, `Ixx = (20/s) k³ (∫u² - A ū²)` and
/// `Iyy = (20/s)³ k ∫v²`.
fn heavy_conic_segment(w: f64) -> (f64, f64, f64, f64) {
    let (c, s) = (w, (w * w - 1.0).sqrt());
    let phi = cad_geom::det::acosh(c);
    let area = s * c - phi;
    let u_bar = 2.0 * s * s * s / 3.0 / area;
    let u2 = (2.0 * s * c * c * c - (s * c * (2.0 * s * s + 5.0) + 3.0 * phi) / 4.0) / 3.0;
    let v2 = 2.0 * c * s * s * s / 3.0 - (s * c * (2.0 * s * s + 1.0) - phi) / 4.0;
    let k = 18.0 * c / (s * s);
    (20.0 * k / s * area, k * (c - u_bar), 20.0 / s * k * k * k * (u2 - area * u_bar * u_bar), 20.0 * 20.0 * 20.0 / (s * s * s) * k * v2)
}

/// A sketch profile bounded by a heavy conic (#42082), closed by its chord: the section of
/// [`heavy_conic_segment`]. As `w` grows it tends to the triangle under the control points: centroid
/// y 6, `Ixx` 6480 and `Iyy` 24000. With even steps of the parameter, `w = 100` gave Ixx 5268.7 for
/// 6461.9.
#[test]
fn a_profile_bounded_by_a_heavy_conic_has_its_exact_section_and_centroid() {
    for w in [2.0, 30.0, 100.0, 1e6] {
        let r = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(40.0, 0.0) },
                    Seg2::Conic { a: Vec2::new(40.0, 0.0), apex: Vec2::new(20.0, 18.0), b: Vec2::new(0.0, 0.0), w },
                ],
            },
            holes: Vec::new(),
        };
        let (area, y, ixx, iyy) = heavy_conic_segment(w);
        let sec = section(&r);
        close(sec.area, area, &format!("area at {w}"));
        close(sec.centroid[0], 20.0, &format!("centroid x at {w}"));
        close(sec.centroid[1], y, &format!("centroid y at {w}"));
        close(sec.ixx, ixx, &format!("Ixx at {w}"));
        close(sec.iyy, iyy, &format!("Iyy at {w}"));
        close(sec.ixy, 0.0, &format!("Ixy at {w}"));
        let at = anchor_point(std::slice::from_ref(&r), Anchor::Centroid);
        close(at.y, y, &format!("anchor at the centroid at {w}"));
    }
}

/// A thin loop along that conic at weight 100: the conic, then the lines from (40, 0) to (20, 17.5)
/// and back to (0, 0), under it all along. It is [`heavy_conic_segment`] less the triangle (0, 0),
/// (20, 17.5), (40, 0): area 350, centroid y 17.5/3, Ixx `40 · 17.5³ / 36` and Iyy `17.5 · 40³ / 48`
/// about it. So its area is 9.845, its centroid y the difference of the first moments over it, Ixx
/// the difference by the parallel-axis theorem and Iyy the plain difference (both centroids at
/// x 20). Its area with even steps of the conic's parameter has the wrong sign either way round
/// (about 3.1 for -9.8), so the loop was taken the wrong way round: a negative area, and an anchor
/// at the box's middle. In the rectangle from (-10, -10) to (50, 30) (area 2400, centroid (20, 10),
/// Ixx `60 · 40³ / 12`, Iyy `40 · 60³ / 12`) it is a hole, which was added instead of taken away.
#[test]
fn a_thin_loop_along_a_heavy_conic_has_its_section_either_way_round_and_as_a_hole() {
    let (area_s, y_s, ixx_s, iyy_s) = heavy_conic_segment(100.0);
    let (area_t, y_t) = (350.0, 17.5 / 3.0);
    let (ixx_t, iyy_t) = (40.0 * 17.5 * 17.5 * 17.5 / 36.0, 17.5 * 40.0 * 40.0 * 40.0 / 48.0);
    let area = area_s - area_t;
    let y = (area_s * y_s - area_t * y_t) / area;
    let ixx = ixx_s + area_s * (y_s - y) * (y_s - y) - ixx_t - area_t * (y_t - y) * (y_t - y);
    let iyy = iyy_s - iyy_t;
    let (o, apex, b, peak) = (Vec2::new(0.0, 0.0), Vec2::new(20.0, 18.0), Vec2::new(40.0, 0.0), Vec2::new(20.0, 17.5));
    let clockwise = Loop2 { segs: vec![Seg2::Conic { a: o, apex, b, w: 100.0 }, Seg2::Line { a: b, b: peak }, Seg2::Line { a: peak, b: o }] };
    let anticlockwise = clockwise.reversed();
    for (l, way) in [(clockwise, "clockwise"), (anticlockwise, "anticlockwise")] {
        let r = Region2 { outer: l.clone(), holes: Vec::new() };
        let sec = section(&r);
        close(sec.area, area, &format!("area run {way}"));
        close(sec.centroid[0], 20.0, &format!("centroid x run {way}"));
        close(sec.centroid[1], y, &format!("centroid y run {way}"));
        close(sec.ixx, ixx, &format!("Ixx run {way}"));
        close(sec.iyy, iyy, &format!("Iyy run {way}"));
        let at = anchor_point(std::slice::from_ref(&r), Anchor::Centroid);
        close(at.x, 20.0, &format!("anchor x run {way}"));
        close(at.y, y, &format!("anchor y run {way}"));
        let corners = [Vec2::new(-10.0, -10.0), Vec2::new(50.0, -10.0), Vec2::new(50.0, 30.0), Vec2::new(-10.0, 30.0)];
        let plate = Region2 { outer: Loop2::polygon(&corners), holes: vec![l] };
        let sec = section(&plate);
        let left = 2400.0 - area;
        let cy = (2400.0 * 10.0 - area * y) / left;
        close(sec.area, left, &format!("area with the hole run {way}"));
        close(sec.centroid[0], 20.0, &format!("centroid x with the hole run {way}"));
        close(sec.centroid[1], cy, &format!("centroid y with the hole run {way}"));
        let ixx_plate = 60.0 * 40.0 * 40.0 * 40.0 / 12.0 + 2400.0 * (10.0 - cy) * (10.0 - cy);
        close(sec.ixx, ixx_plate - ixx - area * (y - cy) * (y - cy), &format!("Ixx with the hole run {way}"));
        close(sec.iyy, 40.0 * 60.0 * 60.0 * 60.0 / 12.0 - iyy, &format!("Iyy with the hole run {way}"));
    }
}

#[test]
fn default_radii_shrink_to_fit_thick_sections() {
    // Each of these failed with the defaults at their usual size (#4003 review).
    for j in [
        serde_json::json!({"kind": "angle", "width": 20, "height": 20, "thickness": 10}),
        serde_json::json!({"kind": "channel", "height": 50, "width": 10, "web": 6, "flange": 2}),
        serde_json::json!({"kind": "channel", "height": 20, "width": 40, "web": 5, "flange": 8}),
        serde_json::json!({"kind": "i_beam", "height": 100, "width": 10, "web": 6, "flange": 5}),
    ] {
        let p = profile(j.clone());
        let s = sec(&p);
        assert!(s.area > 0.0, "{j}");
    }
    // A 20 × 20 × 10 angle has 10 mm of leg inside: root and toe keep their 2 : 1 ratio.
    let Profile::Angle { root_radius: Some(r1), toe_radius: Some(r2), .. } =
        profile(serde_json::json!({"kind": "angle", "width": 20, "height": 20, "thickness": 10})).filled()
    else {
        panic!("an angle")
    };
    close(r1, 20.0 / 3.0, "root");
    close(r2, 10.0 / 3.0, "toe");
    // One given, the other default takes what is left.
    let Profile::Angle { toe_radius: Some(r2), .. } =
        profile(serde_json::json!({"kind": "angle", "width": 20, "height": 20, "thickness": 10, "root_radius": 8})).filled()
    else {
        panic!("an angle")
    };
    close(r2, 2.0, "toe after an 8 mm root");
    // A channel 20 tall with 8 mm flanges has 4 mm of web inside: two roots of 2.
    let Profile::Channel { root_radius: Some(r1), .. } =
        profile(serde_json::json!({"kind": "channel", "height": 20, "width": 40, "web": 5, "flange": 8})).filled()
    else {
        panic!("a channel")
    };
    close(r1, 2.0, "channel root");
    // Defaults that fit are left as they are.
    assert_eq!(
        profile(serde_json::json!({"kind": "angle", "width": 50, "height": 50, "thickness": 5})).filled(),
        Profile::Angle { width: 50.0, height: 50.0, thickness: 5.0, root_radius: Some(5.0), toe_radius: Some(2.5) }
    );
}

#[test]
fn default_radii_too_small_to_round_leave_sharp_corners() {
    // Each leaves under 0.01 mm of room for a default radius: that radius is a sharp corner, as a
    // rect tube's default inner radius is, not a radius the profile then refuses.
    for (j, sharp) in [
        (serde_json::json!({"kind": "i_beam", "height": 40, "width": 50, "web": 6, "flange": 19.995}), "root"),
        (serde_json::json!({"kind": "channel", "height": 100, "width": 10, "web": 9.995, "flange": 10}), "root"),
        (serde_json::json!({"kind": "angle", "width": 50, "height": 2.505, "thickness": 2.5}), "root and toe"),
        (serde_json::json!({"kind": "angle", "width": 50, "height": 10.005, "thickness": 10, "root_radius": 0}), "toe"),
    ] {
        let p = profile(j.clone());
        let s = p.region().map(|r| section(&r)).unwrap_or_else(|e| panic!("{j}: {e}"));
        assert!(s.area > 0.0, "{j}");
        let radii = match p.filled() {
            Profile::IBeam { root_radius, .. } | Profile::Channel { root_radius, .. } => vec![root_radius],
            Profile::Angle { root_radius, toe_radius, .. } => vec![root_radius, toe_radius],
            other => panic!("{other:?}"),
        };
        assert!(radii.iter().all(|r| *r == Some(0.0)), "{j}: the {sharp} is sharp, {radii:?}");
    }
}

/// The 600 × 400 rectangle `a b c d` (corner points `p0`… from the origin round), a line `e`
/// standing on `a`'s middle (a T, no corner) and a free point `m` on `d`'s middle, as an
/// evaluated design: (its state, the sketch's id).
fn corner_sketch() -> (std::sync::Arc<crate::ModelState>, u64) {
    let mut sk = solidcraft_sketch::Sketch::new();
    let p: Vec<usize> = [(0.0, 0.0), (600.0, 0.0), (600.0, 400.0), (0.0, 400.0), (300.0, 0.0), (300.0, 400.0), (0.0, 200.0)]
        .iter()
        .zip(["p0", "p1", "p2", "p3", "t0", "t1", "m"])
        .map(|(&(x, y), id)| sk.add_point(Vec2::new(x, y), Some(id)).unwrap())
        .collect();
    for (a, b, id) in [(0, 1, "a"), (1, 2, "b"), (2, 3, "c"), (3, 0, "d"), (4, 5, "e")] {
        sk.add_line_pts(p[a], p[b], Some(id)).unwrap();
    }
    let mut doc = crate::Document::default();
    let plane = crate::PlaneRef::Custom { plane: cad_values::Plane::XY };
    let id = doc.add_feature(crate::FeatureKind::Sketch { plane, sketch: sk }, Some("Frame")).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    (model.state(), id)
}

#[test]
fn corner_at_point_finds_the_two_lines() {
    let (st, sketch) = corner_sketch();
    let s = |v: [&str; 2]| v.map(str::to_string);
    let all: &[String] = &[];
    assert_eq!(corner_at_point(&st, sketch, all, "p0", false).unwrap(), s(["a", "d"]));
    assert_eq!(corner_at_point(&st, sketch, all, "p2", false).unwrap(), s(["b", "c"]));
    // A line's end on another's middle (a T) and a point on a line's middle are no corners.
    for point in ["t0", "t1", "m"] {
        let e = corner_at_point(&st, sketch, all, point, false).unwrap_err().to_string();
        assert!(e.contains("corner"), "{point}: {e}");
    }
    // Only the lines that are members count: without `d`, `a` ends alone at p0.
    let ab = ["a".to_string(), "b".to_string()];
    assert!(corner_at_point(&st, sketch, &ab, "p0", false).is_err());
    assert_eq!(corner_at_point(&st, sketch, &ab, "p1", false).unwrap(), s(["a", "b"]));
    assert!(corner_at_point(&st, sketch, all, "nowhere", false).is_err());
    assert!(corner_at_point(&st, sketch + 1000, all, "p0", false).is_err());
    // Auto takes every line ending there, and still no T, no line's middle and no lone end.
    assert_eq!(corner_at_point(&st, sketch, all, "p0", true).unwrap(), s(["a", "d"]));
    for point in ["t0", "t1", "m"] {
        let e = corner_at_point(&st, sketch, all, point, true).unwrap_err().to_string();
        assert!(e.contains("two or more members end"), "{point}: {e}");
    }
    assert!(corner_at_point(&st, sketch, &ab, "p0", true).is_err());
}

#[test]
fn corner_point_finds_their_shared_end() {
    let (st, sketch) = corner_sketch();
    let s = |v: [&str; 2]| v.map(str::to_string);
    assert_eq!(corner_point(&st, sketch, &s(["a", "d"])).as_deref(), Some("p0"));
    assert_eq!(corner_point(&st, sketch, &s(["c", "b"])).as_deref(), Some("p2"));
    // Lines that don't meet, a line twice and an unknown line have no corner.
    for pair in [["a", "c"], ["a", "a"], ["a", "zz"]] {
        assert_eq!(corner_point(&st, sketch, &s(pair)), None, "{pair:?}");
    }
}

#[test]
fn radii_given_too_large_or_too_small_are_refused_by_name() {
    for (j, name) in [
        (serde_json::json!({"kind": "angle", "width": 20, "height": 20, "thickness": 10, "toe_radius": 11}), "toe_radius"),
        (serde_json::json!({"kind": "angle", "width": 20, "height": 20, "thickness": 10, "root_radius": 9, "toe_radius": 2}), "root_radius"),
        (serde_json::json!({"kind": "channel", "height": 20, "width": 40, "web": 5, "flange": 8, "root_radius": 3}), "root_radius"),
        (serde_json::json!({"kind": "i_beam", "height": 100, "width": 10, "web": 6, "flange": 5, "root_radius": 3}), "root_radius"),
        (serde_json::json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 1e-12}), "outer_radius"),
        (serde_json::json!({"kind": "bar", "width": 40, "height": 10, "corner_radius": 0.001}), "corner_radius"),
    ] {
        let err = profile(j.clone()).region().unwrap_err().to_string();
        assert!(err.contains(name), "{j}: {err}");
    }
    // The value named is the one given, not twice it.
    let err = profile(serde_json::json!({"kind": "rect_tube", "width": 10, "height": 10, "wall": 5})).region().unwrap_err().to_string();
    assert!(err.contains("`wall` (5)") && err.contains("half the smaller side (5)"), "{err}");
    let err = profile(serde_json::json!({"kind": "channel", "height": 10, "width": 10, "web": 2, "flange": 5})).region().unwrap_err().to_string();
    assert!(err.contains("`flange` (5)"), "{err}");
}

#[test]
fn a_spec_holds_expressions_and_resolves_them() {
    let spec: ProfileSpec = serde_json::from_value(serde_json::json!({"kind": "rect_tube", "width": 40, "height": "H", "wall": "2 * t"})).unwrap();
    assert_eq!(spec.dims.get("width").map(|e| e.as_str()), Some("40"));
    // Saved as one object of text.
    assert_eq!(serde_json::to_value(&spec).unwrap(), serde_json::json!({"kind": "rect_tube", "width": "40", "height": "H", "wall": "2 * t"}));
    let p = spec
        .resolve(|_, e, _| match e.as_str() {
            "40" => Ok(40.0),
            "H" => Ok(60.0),
            "2 * t" => Ok(3.0),
            other => Err(crate::DocError::Invalid(other.into())),
        })
        .unwrap();
    assert_eq!(p, Profile::RectTube { width: 40.0, height: 60.0, wall: 3.0, outer_radius: None, inner_radius: None });
    // A value that is not a finite length is refused, naming the dimension.
    let err = spec.resolve(|name, _, _| Ok(if name == "wall" { f64::NAN } else { 40.0 })).unwrap_err().to_string();
    assert!(err.contains("wall"), "{err}");
    let mut labels = Vec::new();
    crate::walk::Walk::walk_exprs(&spec, &mut |(label, e, kind, _)| labels.push((label, e.as_str().to_string(), kind)));
    assert_eq!(labels, [("Height", "H".into(), Kind::Length), ("Wall", "2 * t".into(), Kind::Length), ("Width", "40".into(), Kind::Length)]);
    for (j, why) in [
        (serde_json::json!({"width": 40}), "kind"),
        (serde_json::json!({"kind": "hexagon", "width": 40}), "unknown profile kind"),
        (serde_json::json!({"kind": "round_bar"}), "needs `diameter`"),
        (serde_json::json!({"kind": "round_bar", "diameter": 10, "colour": 2}), "no dimension `colour`"),
        (serde_json::json!({"kind": "round_bar", "diameter": true}), "number or an expression"),
        (serde_json::json!({"kind": "round_bar", "diameter": " "}), "number or an expression"),
        (serde_json::json!({"kind": "round_bar", "diameter": "x".repeat(5000)}), "number or an expression"),
    ] {
        let err = serde_json::from_value::<ProfileSpec>(j.clone()).unwrap_err().to_string();
        assert!(err.contains(why), "{j}: {err}");
    }
}

#[test]
fn descriptions_round_to_a_tenth_of_a_micron() {
    let p = Profile::RectTube { width: 25.4, height: 25.4, wall: 0.125 * 25.4, outer_radius: None, inner_radius: None };
    assert_eq!(p.description(), "Rect Tube 25.4x25.4x3.175");
    assert_eq!(Profile::RoundBar { diameter: 1.0 / 3.0 }.description(), "Round Bar 0.3333");
}

#[test]
fn a_line_a_hair_off_vertical_is_vertical() {
    // Rounding noise must not turn a post a quarter turn (#4003 review).
    let (x0, _) = member_axes(Vec3::Z, 0.0, UpAxis::Z).unwrap();
    for lean in [1e-8, -1e-8, 1e-12] {
        let (x, _) = member_axes(Vec3::new(lean, 0.0, 1.0), 0.0, UpAxis::Z).unwrap();
        close(x.dist(x0), 0.0, "near-vertical x");
        let (x, _) = member_axes(Vec3::new(0.0, lean, 1.0), 0.0, UpAxis::Z).unwrap();
        close(x.dist(x0), 0.0, "near-vertical x");
    }
    // A lean you can see is a lean: its y tips toward up.
    let (_, y) = member_axes(Vec3::new(1e-3, 0.0, 1.0), 0.0, UpAxis::Z).unwrap();
    assert!(y.z > 0.0 && y.x < 0.0, "{y:?}");
}

#[test]
fn end_cap_outlines_inset_and_chamfer_exactly() {
    use crate::end_cap::{chamfered, inset};
    // A 40 square with corners of radius 6, in by 3: a 34 square with corners of radius 3.
    let tube = Profile::RectTube { width: 40.0, height: 40.0, wall: 3.0, outer_radius: Some(6.0), inner_radius: None }.region().unwrap();
    let lp = inset(&tube.outer, 3.0).unwrap();
    close(lp.signed_area(), 34.0 * 34.0 - (4.0 - std::f64::consts::PI) * 9.0, "rounded inset");
    // In by 8, past the rounding: a sharp 24 square.
    close(inset(&tube.outer, 8.0).unwrap().signed_area(), 24.0 * 24.0, "sharp inset");
    // Chamfers at least the rounding cut it away; shorter ones are refused.
    close(chamfered(&lp, 3.0).unwrap().signed_area(), 34.0 * 34.0 - 4.0 * 4.5, "chamfer");
    assert!(chamfered(&lp, 2.0).is_err());
    assert!(chamfered(&lp, 17.0).is_err());
    let round = Profile::RoundTube { diameter: 40.0, wall: 3.0 }.region().unwrap();
    close(inset(&round.outer, 2.0).unwrap().signed_area(), std::f64::consts::PI * 324.0, "round inset");
    assert!(inset(&round.outer, 20.0).is_err());
    assert!(chamfered(&inset(&round.outer, 2.0).unwrap(), 1.0).is_err());
    // A 40 x 40 x 4 angle in by 1: an L 38 long each way and 2 thick, 38 * 2 + 36 * 2.
    let angle = Profile::Angle { width: 40.0, height: 40.0, thickness: 4.0, root_radius: Some(0.0), toe_radius: Some(0.0) }.region().unwrap();
    let l = inset(&angle.outer, 1.0).unwrap();
    close(l.signed_area(), 148.0, "angle inset");
    // Five outside corners lose 0.5 * 0.5 / 2 each; the inside corner stays. A chamfer of 1 eats
    // the 2 mm toes whole.
    close(chamfered(&l, 0.5).unwrap().signed_area(), 148.0 - 5.0 * 0.125, "angle chamfer");
    assert!(chamfered(&l, 1.0).is_err());
    // Half the leg thickness or more leaves no plate.
    assert!(inset(&angle.outer, 2.0).is_err());
    assert!(inset(&angle.outer, 2.5).is_err());
    // A root rounding of 3 grows to 4 and keeps its fillet: 16 - 4 pi more than the sharp L.
    let rooted = Profile::Angle { width: 40.0, height: 40.0, thickness: 4.0, root_radius: Some(3.0), toe_radius: Some(0.0) }.region().unwrap();
    close(inset(&rooted.outer, 1.0).unwrap().signed_area(), 148.0 + 16.0 - 4.0 * std::f64::consts::PI, "rooted angle inset");
    // A 100 x 50 I-beam (web 4.5, flanges 7) in by 1: flanges 48 x 5, a web 2.5 x 88.
    let beam = Profile::IBeam { height: 100.0, width: 50.0, web: 4.5, flange: 7.0, root_radius: Some(0.0) }.region().unwrap();
    close(inset(&beam.outer, 1.0).unwrap().signed_area(), 2.0 * 48.0 * 5.0 + 2.5 * 88.0, "beam inset");
    assert!(inset(&beam.outer, 2.3).is_err());
    let channel =
        Profile::Channel { height: 100.0, width: 50.0, web: 6.0, flange: 8.0, root_radius: Some(5.0), toe_radius: Some(2.0), flange_slope: None }
            .region()
            .unwrap();
    let c = inset(&channel.outer, 1.5).unwrap();
    assert!(chamfered(&c, 3.0).is_err(), "3 + 3 is more than the 5 mm flange tip");
    let cut = chamfered(&c, 2.0).unwrap();
    assert!(cut.signed_area() < c.signed_area() && cut.signed_area() > c.signed_area() - 30.0);
    for d in [f64::NAN, f64::INFINITY, -1.0, 1e300] {
        let _ = inset(&tube.outer, d).and_then(|l| chamfered(&l, d));
    }
}

#[test]
fn end_caps_close_open_sections_with_the_outside_of_the_profile() {
    use crate::end_cap::cap_outline;
    // Closed sections keep their own outline: the rounded tube, the round tube.
    let tube = Profile::RectTube { width: 40.0, height: 30.0, wall: 3.0, outer_radius: Some(6.0), inner_radius: None }.region().unwrap();
    close(cap_outline(&tube.outer).signed_area(), tube.outer.signed_area(), "rect tube");
    let round = Profile::RoundTube { diameter: 40.0, wall: 3.0 }.region().unwrap();
    close(cap_outline(&round.outer).signed_area(), round.outer.signed_area(), "round tube");
    // Open sections (an L, a C, an I) get the rectangle round them.
    let open = [
        (Profile::Angle { width: 40.0, height: 30.0, thickness: 4.0, root_radius: Some(3.0), toe_radius: Some(1.0) }, 40.0 * 30.0),
        (
            Profile::Channel { height: 100.0, width: 50.0, web: 6.0, flange: 8.0, root_radius: Some(5.0), toe_radius: Some(2.0), flange_slope: None },
            100.0 * 50.0,
        ),
        (Profile::IBeam { height: 100.0, width: 50.0, web: 4.5, flange: 7.0, root_radius: Some(4.5) }, 100.0 * 50.0),
    ];
    for (p, area) in open {
        close(cap_outline(&p.region().unwrap().outer).signed_area(), area, "open section");
    }
    // The outside of the profile, rounds and chamfers included: a 40 x 40 extrusion with r 3
    // corners but a 2 x 2 chamfer at the bottom left, and a 6 wide, 5 deep slot in each side,
    // gets the rounded, chamfered square with the slots closed: 1600 - 3 r² (1 - π/4) - 2.
    use cad_values::{Loop2, Seg2, Vec2};
    use std::f64::consts::{FRAC_PI_2, PI};
    let (h, r, w, dp) = (20.0, 3.0, 3.0, 5.0);
    let v = Vec2::new;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let round = |center: Vec2, start: f64| Seg2::Arc { center, radius: r, start, sweep: FRAC_PI_2 };
    let segs = vec![
        line(v(-h + 2.0, -h), v(-w, -h)),
        line(v(-w, -h), v(-w, -h + dp)),
        line(v(-w, -h + dp), v(w, -h + dp)),
        line(v(w, -h + dp), v(w, -h)),
        line(v(w, -h), v(h - r, -h)),
        round(v(h - r, -h + r), -FRAC_PI_2),
        line(v(h, -h + r), v(h, -w)),
        line(v(h, -w), v(h - dp, -w)),
        line(v(h - dp, -w), v(h - dp, w)),
        line(v(h - dp, w), v(h, w)),
        line(v(h, w), v(h, h - r)),
        round(v(h - r, h - r), 0.0),
        line(v(h - r, h), v(w, h)),
        line(v(w, h), v(w, h - dp)),
        line(v(w, h - dp), v(-w, h - dp)),
        line(v(-w, h - dp), v(-w, h)),
        line(v(-w, h), v(-h + r, h)),
        round(v(-h + r, h - r), FRAC_PI_2),
        line(v(-h, h - r), v(-h, w)),
        line(v(-h, w), v(-h + dp, w)),
        line(v(-h + dp, w), v(-h + dp, -w)),
        line(v(-h + dp, -w), v(-h, -w)),
        line(v(-h, -w), v(-h, -h + 2.0)),
        line(v(-h, -h + 2.0), v(-h + 2.0, -h)),
    ];
    let cap = cap_outline(&Loop2 { segs });
    close(cap.signed_area(), 1600.0 - 3.0 * r * r * (1.0 - PI / 4.0) - 2.0, "slotted extrusion");
    assert_eq!(cap.segs.iter().filter(|s| matches!(s, Seg2::Arc { .. })).count(), 3, "its three rounds are kept");
}

#[test]
fn a_taper_flange_channel_keeps_its_area_and_moves_material_to_the_web() {
    // Sharp corners: each flange's inside face runs from `tf + c` at the web to `tf − c` at the
    // toe, so its area is still (b − tw) · tf, and its first moment about the heel is
    // ∫ x (tf + (xm − x) s) dx over [tw, b], xm the middle of the inside length and s = tan 5°.
    let (h, b, tw, tf, slope) = (200.0, 90.0, 8.0, 12.0, 5.0_f64);
    let s = sec(&profile(
        serde_json::json!({"kind": "channel", "height": h, "width": b, "web": tw, "flange": tf, "root_radius": 0, "flange_slope": slope}),
    ));
    close(s.area, h * tw + 2.0 * (b - tw) * tf, "area");
    let (t, xm) = (slope.to_radians().det_tan(), (tw + b) / 2.0);
    let flange_moment = tf * (b * b - tw * tw) / 2.0 + t * (xm * (b * b - tw * tw) / 2.0 - (b.det_powi(3) - tw.det_powi(3)) / 3.0);
    let cx = (h * tw * tw / 2.0 + 2.0 * flange_moment) / s.area;
    close(s.centroid[0], cx - b / 2.0, "centroid x, nearer the web than a parallel flange's");
    close(s.centroid[1], 0.0, "centroid y");
    close(s.width, b, "width");
    close(s.height, h, "height");
    // The flange is `tf ∓ c` at the toe and at the web, c = (b − tw) / 2 · tan 5°.
    let c = (b - tw) / 2.0 * t;
    let region =
        profile(serde_json::json!({"kind": "channel", "height": h, "width": b, "web": tw, "flange": tf, "root_radius": 0, "flange_slope": slope}))
            .region()
            .unwrap();
    let corners: Vec<Vec2> = region.outer.segs.iter().map(|g| g.start()).collect();
    for want in [Vec2::new(b / 2.0, -h / 2.0 + tf - c), Vec2::new(-b / 2.0 + tw, -h / 2.0 + tf + c), Vec2::new(b / 2.0, h / 2.0 - tf + c)] {
        assert!(corners.iter().any(|p| p.dist(want) < 1e-9), "a corner at {want:?} in {corners:?}");
    }
    // No slope is the parallel flange channel.
    let parallel = profile(serde_json::json!({"kind": "channel", "height": h, "width": b, "web": tw, "flange": tf, "root_radius": 0}));
    let sloped =
        profile(serde_json::json!({"kind": "channel", "height": h, "width": b, "web": tw, "flange": tf, "root_radius": 0, "flange_slope": 0}));
    assert_eq!(section(&parallel.region().unwrap()), section(&sloped.region().unwrap()));
}

#[test]
fn flange_slopes_that_do_not_fit_are_refused() {
    let channel = |extra: serde_json::Value| {
        let mut j = serde_json::json!({"kind": "channel", "height": 200, "width": 90, "web": 8, "flange": 12});
        for (k, v) in extra.as_object().into_iter().flatten() {
            j[k] = v.clone();
        }
        profile(j)
    };
    for (extra, why) in [
        (serde_json::json!({"flange_slope": 25}), "flange_slope"),
        (serde_json::json!({"flange_slope": -1}), "flange_slope"),
        (serde_json::json!({"flange_slope": f64::MAX}), "flange_slope"),
        // 41 mm of flange each side of the middle at 20° takes 14.9 mm off a 2 mm flange.
        (serde_json::json!({"flange": 2, "flange_slope": 20}), "at its toe"),
        // 12 + 3.6 mm at the web is more than half of 30.
        (serde_json::json!({"height": 30, "flange_slope": 5}), "flanges at the web"),
        (serde_json::json!({"flange_slope": 5, "toe_radius": 11}), "toe_radius"),
    ] {
        let p = channel(extra.clone());
        let err = p.region().unwrap_err().to_string();
        assert!(err.contains(why), "{extra}: {err}");
    }
    // Leaving the root radius out fits it inside the sloped flanges.
    assert!(channel(serde_json::json!({"height": 40, "flange_slope": 8})).region().is_ok());
}

#[test]
fn a_rect_tube_takes_its_inner_radius_apart_from_the_outer() {
    // BS EN 10210-2 corners: 1.5 t outside, 1.0 t inside.
    let (w, t) = (100.0, 5.0);
    let s = sec(&profile(serde_json::json!({"kind": "rect_tube", "width": w, "height": w, "wall": t, "outer_radius": 7.5, "inner_radius": 5})));
    close(s.area, (w * w - 4.0 * SPANDREL * 56.25) - ((w - 2.0 * t).det_powi(2) - 4.0 * SPANDREL * 25.0), "area");
    for (j, why) in [
        (serde_json::json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "inner_radius": 18}), "inner_radius"),
        (serde_json::json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "inner_radius": -2}), "inner_radius"),
        (serde_json::json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "inner_radius": 0.001}), "inner_radius"),
    ] {
        let err = profile(j.clone()).region().unwrap_err().to_string();
        assert!(err.contains(why), "{j}: {err}");
    }
    // A default inner radius under the smallest radius is a sharp corner, and the filled profile
    // (what `frame.profile.properties` hands back) builds the same section as the request.
    let asked = profile(serde_json::json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 3.005}));
    let filled = asked.filled();
    assert_eq!(filled, Profile::RectTube { width: 40.0, height: 40.0, wall: 3.0, outer_radius: Some(3.005), inner_radius: Some(0.0) });
    assert_eq!(filled.region().unwrap(), asked.region().unwrap());
    close(sec(&filled).area, sec(&asked).area, "filled area");
}

#[test]
fn a_rect_tube_hole_stays_inside_its_outline() {
    // A round outline (radius 20 on 40 x 40) round a sharp 34 x 34 hole: the hole's corners at
    // (±17, ±17) are 24.04 from the middle, outside the circle.
    let tube = |w: f64, ro: f64, ri: f64| {
        profile(serde_json::json!({"kind": "rect_tube", "width": w, "height": 40, "wall": 3, "outer_radius": ro, "inner_radius": ri}))
    };
    for (w, ro, ri) in [(40.0, 20.0, 0.0), (60.0, 20.0, 0.0), (40.0, 12.0, 0.0), (40.0, 20.0, 8.0)] {
        let err = tube(w, ro, ri).region().unwrap_err().to_string();
        assert!(err.contains("`inner_radius`") && err.contains("outer corners"), "{w} {ro} {ri}: {err}");
    }
    // Pairs that keep a wall at every corner still build: sharp, the default 2 t and t, the
    // standard 1.5 t and 1.0 t, an inner radius larger than the outer less the wall, a sharp hole
    // in a small outer radius, and one whose corner wall is 0.1 mm on the diagonal
    // (10 - 7√2 = 0.1005).
    for (ro, ri) in [(0.0, 0.0), (6.0, 3.0), (4.5, 3.0), (6.0, 5.0), (20.0, 17.0), (6.0, 0.0), (10.0, 0.0)] {
        assert!(tube(40.0, ro, ri).region().is_ok(), "{ro} {ri}");
    }
}

#[test]
fn a_spec_names_a_standard_size_and_saves_its_dimensions() {
    let spec: ProfileSpec = serde_json::from_value(serde_json::json!({"size": "rsc 203 x 89"})).unwrap();
    assert_eq!(spec.kind, "channel");
    assert_eq!(spec.size.as_deref(), Some("RSC 203x89"));
    let dim = |name: &str| spec.dims.get(name).map(|e| e.as_str().to_string());
    assert_eq!(dim("height").as_deref(), Some("203.2 mm"));
    assert_eq!(dim("flange_slope").as_deref(), Some("5 deg"));
    // Saved with its dimensions, and read back as it was.
    let saved = serde_json::to_value(&spec).unwrap();
    assert_eq!(saved["size"], "RSC 203x89");
    assert_eq!(saved["web"], "8.1 mm");
    assert_eq!(serde_json::from_value::<ProfileSpec>(saved.clone()).unwrap(), spec);
    // Saved dimensions are the design's, whatever the table says.
    let mut edited = saved;
    edited["height"] = serde_json::json!("200");
    let read: ProfileSpec = serde_json::from_value(edited).unwrap();
    assert_eq!((read.dims.get("height").map(|e| e.as_str()), read.size.as_deref()), (Some("200"), Some("RSC 203x89")));
    // The slope is an angle; it resolves to degrees, as typed.
    let mut kinds = Vec::new();
    crate::walk::Walk::walk_exprs(&spec, &mut |(label, _, kind, _)| kinds.push((label, kind)));
    assert!(kinds.contains(&("Flange slope", Kind::Angle)) && kinds.contains(&("Height", Kind::Length)), "{kinds:?}");
    let p = spec.resolve(|_, e, kind| crate::eval::val(&BTreeMap::new(), e, kind)).unwrap();
    let Profile::Channel { height, flange_slope: Some(slope), .. } = p else { panic!("a channel: {p:?}") };
    close(height, 203.2, "height");
    close(slope, 5.0, "slope in degrees");
    for (j, why) in [
        (serde_json::json!({"size": "RSC 999x99"}), "unknown size"),
        (serde_json::json!({"size": "RSC 203x89", "kind": "angle"}), "is a channel profile"),
        (serde_json::json!({"size": 203}), "`size` must be"),
        (serde_json::json!({"size": " "}), "`size` must be"),
        (serde_json::json!({"size": "x".repeat(65)}), "`size` must be"),
        (serde_json::json!({"size": "RSC 203x89", "height": 200}), "needs `kind`"),
    ] {
        let err = serde_json::from_value::<ProfileSpec>(j.clone()).unwrap_err().to_string();
        assert!(err.contains(why), "{j}: {err}");
    }
    assert!(serde_json::from_value::<ProfileSpec>(serde_json::json!({"size": "RSC 203x89", "kind": "channel"})).is_ok());
    // Commands refuse a size given with dimensions; a saved feature has both.
    assert!(size_with_dimensions(&serde_json::json!({"size": "RSC 203x89", "height": 200})));
    assert!(!size_with_dimensions(&serde_json::json!({"size": "RSC 203x89", "kind": "channel"})));
    assert!(!size_with_dimensions(&serde_json::json!({"kind": "bar", "width": 1, "height": 1})));
}

#[test]
fn member_identity_includes_face_splits_that_leave_the_solid_shared() {
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 100.0)).unwrap();
    let member = MemberRecord {
        feature: 1,
        line: "l1".into(),
        body: "Bar".into(),
        ends: [None, None],
        fitted: [None, None],
        joint_stock: None,
        built: Some(body.clone()),
    };
    assert!(member.is_unchanged(&body));
    let split = body.clone().with_split_lines(Some(std::sync::Arc::new(vec![vec![Vec3::ZERO, Vec3::X]])));
    assert!(body.same_shape(&split));
    assert!(!member.is_unchanged(&split));
}

#[test]
fn mounting_plate_regions_have_exact_areas_and_hole_centres() {
    let shape = PlateShape::Rectangle { width: "100".into(), height: "80".into() };
    let holes = PlateHoles::Rectangle { diameter: "10".into(), pitch_x: "70".into(), pitch_y: "50".into() };
    let number = |e: &Expr| Ok(e.parse::<f64>().unwrap());
    let r = plate_region(&shape, &holes, number, 0.).unwrap();
    close(r.area(), 8000. - 4. * PI * 25., "four-hole plate area");
    assert_eq!(r.holes.len(), 4);
    for (hole, (x, y)) in r.holes.iter().zip([(-35., -25.), (35., -25.), (35., 25.), (-35., 25.)]) {
        assert!(matches!(hole.segs[0],Seg2::Arc{center,..} if center.dist(Vec2::new(x,y))<1e-10));
    }
    let r = plate_region(
        &PlateShape::Round { diameter: "120".into() },
        &PlateHoles::Circle { diameter: "10".into(), pitch_diameter: "90".into(), count: 6, angle: "0".into() },
        number,
        0.,
    )
    .unwrap();
    close(r.area(), PI * (3600. - 6. * 25.), "six-hole round plate area");
    assert_eq!(r.holes.len(), 6);
}

#[test]
fn a_tapered_flange_changes_by_half_its_length_times_the_slope_tangent() {
    // No slope: the given thickness at both ends.
    assert_eq!(tapered_flange_ends(80.0, 14.0, 0.0), (14.0, 14.0));
    // 45 degrees over an 80 mm inside length: 40 mm thinner at the toe, 40 mm thicker at the root.
    let (toe, root) = tapered_flange_ends(80.0, 50.0, 45.0);
    assert!((toe - 10.0).abs() < 1e-12 && (root - 90.0).abs() < 1e-12, "{toe} {root}");
    // A 5 degree taper flange channel (203 x 89, web 8.9, flange 14.2): the ends are the mean
    // thickness less and plus 40.05 tan 5°, and they average back to it.
    let (toe, root) = tapered_flange_ends(89.0 - 8.9, 14.2, 5.0);
    let change = 40.05 * 5.0_f64.to_radians().det_tan();
    assert!((toe - (14.2 - change)).abs() < 1e-12 && (root - (14.2 + change)).abs() < 1e-12);
    assert!(((toe + root) / 2.0 - 14.2).abs() < 1e-12);
    // A non-finite input gives a non-finite answer, never a panic.
    assert!(tapered_flange_ends(f64::NAN, 1.0, 5.0).0.is_nan());
}

/// A frame sketch line: its id and ends.
type FrameLine = (&'static str, (f64, f64), (f64, f64));

/// SHS `size` from the library.
fn shs(size: &str) -> serde_json::Value {
    serde_json::json!({"source": "library", "profile": {"size": size}})
}

/// A design of Frame Members with Auto corners, each a profile, a sketch's origin plane and its
/// lines, then a Joint Plate on the top face (facing +z, the highest) of `joint`'s first line's
/// body joining `joint`'s lines in order, reach 260, t 10, straight edges, no holes, changed by
/// `extra`. Evaluated: the design, the model and the joint plate's id.
fn joint_design(
    members: &[(serde_json::Value, &str, Vec<FrameLine>)],
    joint: &[&str],
    extra: serde_json::Value,
) -> (crate::Document, crate::Model, u64) {
    let mut doc = crate::Document::new("joint");
    let mut feature_of = std::collections::BTreeMap::new();
    for (profile, plane, lines) in members {
        let mut sk = solidcraft_sketch::Sketch::new();
        for &(id, a, b) in lines {
            let a = sk.add_point(Vec2::new(a.0, a.1), None).unwrap();
            let b = sk.add_point(Vec2::new(b.0, b.1), None).unwrap();
            sk.add_line_pts(a, b, Some(id)).unwrap();
        }
        let s = doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: (*plane).into() }, sketch: sk }, None).unwrap();
        let member = serde_json::json!({"type": "frame_member", "path_sketch": s, "profile": profile, "corner": "auto"});
        let m = doc.add_feature(serde_json::from_value(member).unwrap(), None).unwrap();
        feature_of.extend(lines.iter().map(|l| (l.0, m)));
    }
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let st = model.state();
    let body = st.bodies.iter().find(|b| b.frame_member_line.as_deref() == Some(joint[0])).unwrap();
    let (index, top) = (0..body.body.face_count())
        .filter_map(|i| Some((i, body.body.face_plane(i)?)))
        .filter(|(_, p)| p.normal().z > 1.0 - 1e-9)
        .max_by(|a, b| a.1.origin.z.total_cmp(&b.1.origin.z))
        .unwrap();
    let anchor = doc.capture_face_anchor(body, index, &top, &[], 0, &[]).unwrap();
    let plane = crate::PlaneRef::Face { plane: top, at: top.origin, name: None, anchor: Some(Box::new(anchor)), centred: false };
    let members: Vec<_> = joint.iter().map(|line| serde_json::json!({"member": {"feature": feature_of[line], "line": line}})).collect();
    let mut p = serde_json::json!({"type": "frame_joint_plate",
        "joints": [{"plane": plane, "members": members}],
        "reach": "260", "edges": "straight", "thickness": "10", "sides": "one", "cutback": "0", "setback": "0",
        "lines": "none", "pattern": "opposite", "hole_diameter": "22", "edge_distance": "30", "pitch": "60", "gauge": "60",
        "end_clearance": "30"});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    let id = doc.add_feature(serde_json::from_value(p).unwrap(), None).unwrap();
    model.evaluate(&doc);
    (doc, model, id)
}

/// The K joint of Joint Plate (#21885), as a design: on XY a chord `chord` (−500,0)→(500,0) and
/// braces `b1` from `b1` to (300,300) and `b2` (0,0)→(−300,300), as one Frame Member in SHS
/// 100×100×5 with Auto corners; or, with `braces` (a profile and an origin plane), the chord alone
/// and the braces drawn on that plane as a Frame Member of that profile. Then a Joint Plate on
/// the chord's top face (z = 50) joining all three, reach 260, t 10, straight edges, no holes,
/// changed by `extra` ([`joint_design`]).
fn k_joint(braces: Option<(serde_json::Value, &str)>, b1: (f64, f64), extra: serde_json::Value) -> (crate::Document, crate::Model, u64) {
    let chord = ("chord", (-500.0, 0.0), (500.0, 0.0));
    let brace_lines = vec![("b1", b1, (300.0, 300.0)), ("b2", (0.0, 0.0), (-300.0, 300.0))];
    let members = match braces {
        None => vec![(shs("SHS 100x100x5"), "XY", [vec![chord], brace_lines].concat())],
        Some((profile, plane)) => vec![(shs("SHS 100x100x5"), "XY", vec![chord]), (profile, plane, brace_lines)],
    };
    joint_design(&members, &["chord", "b1", "b2"], extra)
}

/// The error feature `id`'s evaluation gave, or "".
fn error_of(model: &crate::Model, id: u64) -> String {
    model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone()).unwrap_or_default()
}

/// The joint plate's bodies: (name, volume, exact bounds), in the order it made them.
fn joint_plate_bodies(model: &crate::Model, id: u64) -> Vec<(String, f64, solidcraft_geom::Aabb3)> {
    let error = model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone());
    assert!(error.is_none(), "{error:?}");
    let st = model.state();
    st.bodies
        .iter()
        .filter(|b| b.feature == id)
        .map(|b| (b.name.clone(), solidcraft_kernel::measure_mass(&b.body).unwrap().volume, b.body.exact_bounds().unwrap()))
        .collect()
}

/// The plate stage 2's K joint gets: the area feature-frames' `k_joint_one_plate` works out, 10 thick,
/// on the picked (top) side of the chord.
#[test]
fn joint_plate_k_plate_volume() {
    let (_, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({}));
    let bodies = joint_plate_bodies(&model, id);
    let [(name, volume, bounds)] = bodies.as_slice() else { panic!("one plate: {bodies:?}") };
    assert_eq!(name, "Joint plate");
    let want = 103792.8066 * 10.0;
    assert!((volume - want).abs() <= 1e-3 * want, "{volume} vs {want}");
    assert!((bounds.min.z - 50.0).abs() < 1e-6 && (bounds.max.z - 60.0).abs() < 1e-6, "{bounds:?}");
}

#[test]
fn joint_plate_holes_cut_the_plate() {
    let (_, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one"}));
    let bodies = joint_plate_bodies(&model, id);
    let [(_, volume, _)] = bodies.as_slice() else { panic!("one plate: {bodies:?}") };
    let want = (103792.8066 - 12.0 * PI * 121.0) * 10.0;
    assert!((volume - want).abs() <= 1e-3 * want, "{volume} vs {want}");
}

#[test]
fn joint_plate_packers_for_smaller_braces() {
    let shs80 = serde_json::json!({"source": "library", "profile": {"size": "SHS 80x80x5"}});
    let (doc, model, id) = k_joint(Some((shs80, "XY")), (0.0, 0.0), serde_json::json!({}));
    let bodies = joint_plate_bodies(&model, id);
    let names: Vec<&str> = bodies.iter().map(|b| b.0.as_str()).collect();
    assert_eq!(names, ["Joint plate", "Joint plate packer 1", "Joint plate packer 2"]);
    for (name, _, bounds) in &bodies[1..] {
        assert!((bounds.max.z - bounds.min.z - 10.0).abs() < 1e-6, "{name}: {bounds:?}");
    }
    // The checks name them, and nothing else.
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let texts: Vec<_> = checks.iter().map(|c| (c.level, c.text.as_str())).collect();
    let info = crate::joint_plate::Level::Info;
    assert_eq!(texts, [(info, "Packer 10 mm under b1"), (info, "Packer 10 mm under b2")]);
}

#[test]
fn a_joint_that_no_longer_meets_fails_by_name() {
    // Off the chord, and on its own line through J but stopping short of it.
    for b1 in [(0.0, 5.0), (100.0, 100.0)] {
        let (_, model, id) = k_joint(None, b1, serde_json::json!({}));
        let error = model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(error.contains("joint of chord, b1, b2 doesn't meet at one point: "), "{b1:?}: {error}");
        // Why, in the layout's words: off the chord the lines miss J; on its line, b1 stops short.
        let why = if b1.0 == 0.0 { "members must meet at one point" } else { "a member doesn't reach the joint" };
        assert!(error.ends_with(why), "{b1:?}: {error}");
        assert!(model.results.iter().filter(|r| r.id != id).all(|r| r.error.is_none()), "{:?}", model.results);
    }
}

/// The checks of the K joint with `extra` settings, as (level, text).
fn k_joint_checks(extra: serde_json::Value) -> Vec<(crate::joint_plate::Level, String)> {
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    checks.into_iter().map(|c| (c.level, c.text)).collect()
}

/// Fitted reaches come from the holes alone: the typed reach, even one shorter than the members
/// are wide, changes nothing.
#[test]
fn joint_plate_fitted_reaches_ignore_the_typed_reach() {
    let built: Vec<_> = ["260", "400", "50"]
        .iter()
        .map(|reach| {
            let (_, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one", "fit_holes": 2, "reach": reach}));
            let bodies = joint_plate_bodies(&model, id);
            (bodies.len(), bodies.iter().map(|b| b.1).sum::<f64>())
        })
        .collect();
    assert_eq!(built[0].0, 1, "{built:?}");
    for (count, volume) in &built[1..] {
        assert_eq!(*count, built[0].0);
        assert!((volume - built[0].1).abs() <= 1e-9 * built[0].1, "{built:?}");
    }
    // Sixty holes at a 60 mm pitch don't fit within 1500 mm on any member.
    let checks = k_joint_checks(serde_json::json!({"lines": "one", "fit_holes": 60}));
    let warn = crate::joint_plate::Level::Warn;
    for line in ["chord", "b1", "b2"] {
        let want = (warn, format!("Can't fit 60 holes on {line} within 1500 mm"));
        assert!(checks.contains(&want), "{want:?} in {checks:?}");
    }
}

/// Both sides: the near plate on the picked face, the far one under the lowest bottom, and the
/// 80 mm braces packed on both sides, near first.
#[test]
fn joint_plate_both_sides_plates_and_packs_both() {
    let shs80 = serde_json::json!({"source": "library", "profile": {"size": "SHS 80x80x5"}});
    let (_, model, id) = k_joint(Some((shs80, "XY")), (0.0, 0.0), serde_json::json!({"sides": "both"}));
    let bodies = joint_plate_bodies(&model, id);
    let got: Vec<(&str, f64, f64)> = bodies.iter().map(|(n, _, b)| (n.as_str(), b.min.z, b.max.z)).collect();
    let want = [
        ("Joint plate", 50.0, 60.0),
        ("Joint plate (2)", -60.0, -50.0),
        ("Joint plate packer 1", 40.0, 50.0),
        ("Joint plate packer 2", 40.0, 50.0),
        ("Joint plate packer 3", -50.0, -40.0),
        ("Joint plate packer 4", -50.0, -40.0),
    ];
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(g.0 == w.0 && (g.1 - w.1).abs() < 1e-6 && (g.2 - w.2).abs() < 1e-6, "{got:?}");
    }
}

/// What the outline changed is a warning, in the words solidcore's notes are given.
#[test]
fn joint_plate_checks_warn_of_an_arc_refused_and_a_cutback_limited() {
    let warn = crate::joint_plate::Level::Warn;
    // The K joint's corners all sit on one circle; a longer first brace takes its corners off it.
    let (mut doc, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"edges": "arc"}));
    let Some(crate::FeatureKind::FrameJointPlate { joints, .. }) = doc.feature_mut(id).map(|f| &mut f.kind) else { panic!("a joint plate") };
    joints[0].members[1].reach = Some("400".into());
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let arc = crate::joint_plate::Check { level: warn, text: "Arc refused: the corners don't sit on one circle; straight edges used".into() };
    assert!(checks.contains(&arc), "{checks:?}");
    let limited = (warn, "Corner cut-back limited by a short edge".to_string());
    assert!(k_joint_checks(serde_json::json!({"cutback": "200"})).contains(&limited));
}

#[test]
fn round_and_tilted_members_are_refused() {
    let error = |model: &crate::Model, id: u64| model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone()).unwrap_or_default();
    let chs = serde_json::json!({"source": "library", "profile": {"kind": "round_tube", "diameter": "80", "wall": "5"}});
    let (_, model, id) = k_joint(Some((chs, "XY")), (0.0, 0.0), serde_json::json!({}));
    let e = error(&model, id);
    assert!(e.contains("not supported yet: a joint plate takes rectangular hollow sections"), "{e}");
    let shs = serde_json::json!({"source": "library", "profile": {"size": "SHS 100x100x5"}});
    let (_, model, id) = k_joint(Some((shs, "XZ")), (0.0, 0.0), serde_json::json!({}));
    let e = error(&model, id);
    assert!(e.contains("not supported yet: a member must lie parallel to the plate"), "{e}");
}

/// A tube turned about its axis has bounds wider than the tube: refused, not a wrong plate. A
/// quarter turn of a square tube is square again.
#[test]
fn joint_plate_refuses_a_member_turned_about_its_axis() {
    for (angle, refused) in [("45 deg", true), ("3 deg", true), ("90 deg", false)] {
        let (mut doc, _, id) = k_joint(Some((shs("SHS 100x100x5"), "XY")), (0.0, 0.0), serde_json::json!({}));
        let braces = doc.features.iter().filter(|f| matches!(f.kind, crate::FeatureKind::FrameMember { .. })).nth(1).unwrap().id;
        let Some(crate::FeatureKind::FrameMember { angle: a, .. }) = doc.feature_mut(braces).map(|f| &mut f.kind) else { panic!("a member") };
        *a = Some(angle.into());
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        assert!(error_of(&model, braces).is_empty(), "{angle}: {}", error_of(&model, braces));
        let e = error_of(&model, id);
        assert_eq!(e.contains("not supported yet: a member turned off square to the plate"), refused, "{angle}: {e}");
        assert_eq!(e.is_empty(), !refused, "{angle}: {e}");
    }
}

/// Deleting the member the face was picked on fails the joint plate by its joint, not by the
/// face's body, and a feature after it still builds.
#[test]
fn a_joint_whose_picked_member_is_deleted_fails_by_name() {
    // A spare line first, so the chord's body name goes with it.
    let chords = vec![("spare", (-500.0, 1000.0), (500.0, 1000.0)), ("chord", (-500.0, 0.0), (500.0, 0.0))];
    let braces = vec![("b1", (0.0, 0.0), (300.0, 300.0)), ("b2", (0.0, 0.0), (-300.0, 300.0))];
    let members = [(shs("SHS 100x100x5"), "XY", chords), (shs("SHS 100x100x5"), "XY", braces)];
    let (mut doc, _, id) = joint_design(&members, &["chord", "b1", "b2"], serde_json::json!({}));
    let box_ = serde_json::json!({"type": "box", "corner": [0, 0, 500], "length": "10", "width": "10", "height": "10"});
    let later = doc.add_feature(serde_json::from_value(box_).unwrap(), None).unwrap();
    let sketch = doc.features.iter().find(|f| matches!(f.kind, crate::FeatureKind::Sketch { .. })).unwrap().id;
    let Some(crate::FeatureKind::Sketch { sketch, .. }) = doc.feature_mut(sketch).map(|f| &mut f.kind) else { panic!("a sketch") };
    let chord = sketch.curve_index("chord").unwrap();
    sketch.remove_curves(&[chord]);
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let e = error_of(&model, id);
    assert!(e.contains("joint of chord, b1, b2 doesn't meet at one point"), "{e}");
    assert!(model.results.iter().filter(|r| r.id != id).all(|r| r.error.is_none()), "{:?}", model.results);
    assert!(model.state().bodies.iter().any(|b| b.feature == later));
}

/// A packer renamed (its stored name) keeps the name when a rebuild keeps the body count.
#[test]
fn a_renamed_packer_keeps_its_name_over_a_rebuild() {
    let (mut doc, model, id) = k_joint(Some((shs("SHS 80x80x5"), "XY")), (0.0, 0.0), serde_json::json!({}));
    // The slot of the second body built, the first packer: the far plate's, before it, is empty.
    let left_out = model.state().pattern_left_out.get(&id).cloned().unwrap();
    let slot = (0..).filter(|k| !left_out.contains(k)).nth(1).unwrap();
    assert!(slot > 1, "{left_out:?}");
    let f = doc.feature_mut(id).unwrap();
    f.body_names = vec![String::new(); slot];
    f.body_names.push("Left packer".into());
    let crate::FeatureKind::FrameJointPlate { thickness, .. } = &mut f.kind else { panic!("a joint plate") };
    *thickness = "12".into();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let bodies = joint_plate_bodies(&model, id);
    let names: Vec<&str> = bodies.iter().map(|b| b.0.as_str()).collect();
    assert_eq!(names, ["Joint plate", "Left packer", "Joint plate packer 1"]);
    let (_, _, plate) = &bodies[0];
    assert!((plate.max.z - plate.min.z - 12.0).abs() < 1e-6, "{plate:?}");
    let (_, _, packer) = &bodies[1];
    assert!((packer.min.z - 40.0).abs() < 1e-6 && (packer.max.z - 50.0).abs() < 1e-6, "{packer:?}");
}

/// Braces 0.3 mm shallower than the chord get no packer, on either side: each gap is reported.
#[test]
fn joint_plate_checks_report_gaps_too_thin_for_a_packer() {
    let tube = serde_json::json!({"source": "library", "profile": {"kind": "rect_tube", "width": "100", "height": "99.4", "wall": "5"}});
    let (doc, model, id) = k_joint(Some((tube, "XY")), (0.0, 0.0), serde_json::json!({"sides": "both"}));
    assert_eq!(joint_plate_bodies(&model, id).len(), 2);
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let texts: Vec<_> = checks.iter().map(|c| (c.level, c.text.as_str())).collect();
    let info = crate::joint_plate::Level::Info;
    let want = [
        (info, "Gap 0.3 mm under b1: no packer"),
        (info, "Gap 0.3 mm under b2: no packer"),
        (info, "Gap 0.3 mm over the far plate at b1: no packer"),
        (info, "Gap 0.3 mm over the far plate at b2: no packer"),
    ];
    assert_eq!(texts, want);
}

/// A chord whose packer the through brace cuts in two: one check line a side, though it is two
/// slabs, and the far one says where it sits.
#[test]
fn joint_plate_checks_name_each_packer_once() {
    let braces = vec![("b1", (-300.0, -300.0), (300.0, 300.0)), ("b2", (0.0, 0.0), (-300.0, 300.0))];
    let members = [(shs("SHS 80x80x5"), "XY", vec![("chord", (-500.0, 0.0), (500.0, 0.0))]), (shs("SHS 100x100x5"), "XY", braces)];
    let (doc, model, id) = joint_design(&members, &["chord", "b1", "b2"], serde_json::json!({"sides": "both"}));
    let bodies = joint_plate_bodies(&model, id);
    assert!(bodies.len() >= 2 + 4, "two plates and the chord's packer in two each side: {bodies:?}");
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let texts: Vec<_> = checks.iter().map(|c| (c.level, c.text.as_str())).collect();
    let info = crate::joint_plate::Level::Info;
    assert_eq!(texts, [(info, "Packer 10 mm under chord"), (info, "Packer 10 mm over the far plate at chord")]);
}

/// A T: a chord in SHS 100 and a branch in SHS 80 along y from J. The plate is the triangle
/// (−260, −50), (260, −50), (0, 260) (the chord's corners on the open side, the branch's on its
/// axis); the branch's packer is its 80 mm band above the chord (y = 50) up to the triangle's
/// sides, 10 mm thick: 2 × (210 × 40 − (310 / 260) × 40² / 2) × 10 mm³.
#[test]
fn joint_plate_packer_volume_is_analytic() {
    let members = [
        (shs("SHS 100x100x5"), "XY", vec![("chord", (-500.0, 0.0), (500.0, 0.0))]),
        (shs("SHS 80x80x5"), "XY", vec![("b", (0.0, 0.0), (0.0, 300.0))]),
    ];
    let (_, model, id) = joint_design(&members, &["chord", "b"], serde_json::json!({}));
    let bodies = joint_plate_bodies(&model, id);
    let [(_, plate, _), (_, packer, _)] = bodies.as_slice() else { panic!("a plate and a packer: {bodies:?}") };
    let want = 0.5 * 520.0 * 310.0 * 10.0;
    assert!((plate - want).abs() <= 1e-9 * want, "{plate} vs {want}");
    let want = 2.0 * (210.0 * 40.0 - (310.0 / 260.0) * 40.0 * 40.0 / 2.0) * 10.0;
    assert!((packer - want).abs() <= 1e-9 * want, "{packer} vs {want}");
}

/// The usual truss sketch: the chord drawn as two segments node to node. Two branches along the
/// chord lay out the plate a through chord gets.
#[test]
fn joint_plate_on_a_chord_of_two_segments() {
    let lines = vec![
        ("c1", (-500.0, 0.0), (0.0, 0.0)),
        ("c2", (0.0, 0.0), (500.0, 0.0)),
        ("b1", (0.0, 0.0), (300.0, 300.0)),
        ("b2", (0.0, 0.0), (-300.0, 300.0)),
    ];
    let (_, model, id) = joint_design(&[(shs("SHS 100x100x5"), "XY", lines)], &["c1", "c2", "b1", "b2"], serde_json::json!({}));
    let bodies = joint_plate_bodies(&model, id);
    let [(name, volume, _)] = bodies.as_slice() else { panic!("one plate: {bodies:?}") };
    assert_eq!(name, "Joint plate");
    let want = 103792.8066 * 10.0;
    assert!((volume - want).abs() <= 1e-3 * want, "{volume} vs {want}");
}

/// Hole lines that miss a member's flat face (a 70 mm gauge on an 80 mm flat) give it no hole:
/// the checks say so; with no hole lines asked for, they don't.
#[test]
fn joint_plate_checks_name_a_member_without_holes() {
    let (doc, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "two", "gauge": "70"}));
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let bare: Vec<&str> = checks.iter().filter(|c| c.text.starts_with("No holes fit on ")).map(|c| c.text.as_str()).collect();
    assert_eq!(bare.len(), 3, "{checks:?}");
    assert!(checks.iter().filter(|c| c.text.starts_with("No holes fit on ")).all(|c| c.level == crate::joint_plate::Level::Warn), "{checks:?}");
    assert!(bare[0].starts_with("No holes fit on chord: "), "{bare:?}");
    let (doc, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"gauge": "70"}));
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    assert!(!checks.iter().any(|c| c.text.starts_with("No holes fit")), "{checks:?}");
}

/// Each body's name with the step it came from and, for a plate, its end.
type Origins = Vec<(String, Option<(u64, Option<usize>)>)>;

fn origins(st: &crate::ModelState) -> Origins {
    let mut out: Origins = st.bodies.iter().map(|b| (b.name.clone(), b.origin().map(|o| (o.step, o.end)))).collect();
    out.sort();
    out
}

fn wanted(rows: &[(&str, Option<(u64, Option<usize>)>)]) -> Origins {
    let mut out: Origins = rows.iter().map(|(n, o)| (n.to_string(), *o)).collect();
    out.sort();
    out
}

fn add_step(doc: &mut crate::Document, step: serde_json::Value) -> u64 {
    doc.add_feature(serde_json::from_value(step).unwrap(), None).unwrap()
}

/// A design with one 40 square tube `T`, 600 long along X, and its Frame Member's id.
fn one_tube() -> (crate::Document, u64) {
    let mut doc = crate::Document::new("origins");
    let id = tube_along(&mut doc, "T", [[0.0, 0.0], [600.0, 0.0]], serde_json::json!({}));
    (doc, id)
}

fn tube_along(doc: &mut crate::Document, name: &str, line: [[f64; 2]; 2], extra: serde_json::Value) -> u64 {
    crate::end_plate::tests::add_member(doc, line, crate::end_plate::tests::tube(), name, extra)
}

/// An Endplate Connector with face plates on both ends of `T`.
fn add_plates(doc: &mut crate::Document, direction: crate::end_cap::Direction) -> u64 {
    use crate::end_plate::tests::{connector, e, end_at, rect};
    let st = evaluated(doc).state();
    let ends = vec![end_at(doc, &st, "T", cad_values::Vec3::X, 0.0, 1), end_at(doc, &st, "T", cad_values::Vec3::X, 600.0, 2)];
    let face = crate::end_plate::FacePlate { plate: rect(-50.0, 50.0, -50.0, 50.0, 12.0), slot: e("0") };
    let kind = connector(doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], Some(face), direction);
    doc.add_feature(kind, None).unwrap()
}

fn evaluated(doc: &crate::Document) -> crate::Model {
    let mut model = crate::Model::new();
    model.evaluate(doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
    model
}

/// `doc`'s bodies come from `want`, evaluated and read back from its saved model, whole and with
/// only its final state.
fn check_origins(what: &str, doc: &crate::Document, want: &[(&str, Option<(u64, Option<usize>)>)]) {
    let model = evaluated(doc);
    let want = wanted(want);
    assert_eq!(origins(&model.state()), want, "{what}");
    let saved = model.saved(doc).unwrap_or_else(|| panic!("{what}: not saved"));
    assert_eq!(origins(&crate::Model::adopt(doc, &saved).unwrap().state()), want, "{what}, reopened");
    assert_eq!(origins(&crate::Model::adopt_final_only(doc, &saved).unwrap().state()), want, "{what}, final state only");
}

/// A box that cuts through everything from `x` to `x + 20`.
fn cut_across(x: f64) -> serde_json::Value {
    serde_json::json!({"type": "box", "corner": [x, -80, -80], "length": "20", "width": "160", "height": "160", "operation": "cut"})
}

fn copies_along_y(count: u32, spacing: u32) -> serde_json::Value {
    serde_json::json!({"type": "rectangular", "dir1": [0, 1, 0], "count1": count.to_string(), "spacing1": spacing.to_string()})
}

#[test]
fn each_body_knows_the_step_it_came_from() {
    use crate::end_cap::Direction::{Inward, Outward};
    use serde_json::json;
    let plane = |name: &str, d: u32| json!({"type": "offset", "base": {"type": "origin", "name": name}, "distance": d.to_string()});
    let (doc, id) = one_tube();
    let own = Some((id, None));
    check_origins("a tube", &doc, &[("T", own)]);

    for direction in [Inward, Outward] {
        let (mut doc, _) = one_tube();
        let ep = add_plates(&mut doc, direction);
        let (first, second) = (Some((ep, Some(0))), Some((ep, Some(1))));
        let rows = [("T", own), ("EP-1.1", first), ("EP-1.1 FP", first), ("EP-1.2", second), ("EP-1.2 FP", second)];
        check_origins("plates", &doc, &rows);
        // A slot along X at the tube's middle height cuts the first end's two plates in two.
        add_step(&mut doc, json!({"type": "box", "corner": [-40, -60, -5], "length": "65", "width": "120", "height": "10", "operation": "cut"}));
        check_origins("plates cut in two", &doc, &[&rows[..], &[("EP-1.1 (1)", first), ("EP-1.1 FP (1)", first)]].concat());
    }

    let (mut doc, _) = one_tube();
    add_step(&mut doc, cut_across(300.0));
    check_origins("a cut tube", &doc, &[("T", own), ("T (1)", own)]);
    add_step(&mut doc, cut_across(100.0));
    let three = origins(&evaluated(&doc).state());
    assert!(three.len() == 3 && three.iter().all(|(_, o)| *o == own), "a tube cut twice: {three:?}");

    let (mut doc, _) = one_tube();
    add_step(&mut doc, json!({"type": "split", "body": "T", "plane": plane("YZ", 200)}));
    check_origins("Split Body", &doc, &[("T", own), ("T (1)", own)]);
    add_step(&mut doc, cut_across(400.0));
    check_origins("Split Body, then a cut", &doc, &[("T", own), ("T (1)", own), ("T (2)", own)]);

    let tubes: [(&str, _); 3] = [("T", own), ("T (2)", own), ("T (3)", own)];
    for join in [false, true] {
        for of_step in [false, true] {
            let what = format!("join {join}, of the step {of_step}");
            let picked = |id: u64| if of_step { (json!([id]), json!([])) } else { (json!([]), json!(["T"])) };
            let (mut doc, id) = one_tube();
            let (features, bodies) = picked(id);
            add_step(&mut doc, json!({"type": "pattern", "features": features, "bodies": bodies, "pattern": copies_along_y(3, 100), "join": join}));
            check_origins(&format!("a pattern, {what}"), &doc, &tubes);
            let (mut doc, id) = one_tube();
            let (features, bodies) = picked(id);
            add_step(&mut doc, json!({"type": "mirror", "features": features, "bodies": bodies, "plane": plane("XZ", 100), "combine": join}));
            check_origins(&format!("a mirror, {what}"), &doc, &tubes[..2]);
        }
    }
    for (copy, want) in [(false, &tubes[..1]), (true, &tubes[..2])] {
        let (mut doc, _) = one_tube();
        add_step(&mut doc, json!({"type": "move", "bodies": ["T"], "translate": ["0", "100", "0"], "copy": copy}));
        check_origins("a move", &doc, want);
    }

    // A second frame's tube, coped onto the first's.
    let (mut doc, _) = one_tube();
    let second = tube_along(&mut doc, "B", [[300.0, 0.0], [300.0, 400.0]], json!({"fit_ends": true, "coped": true}));
    let of_second = Some((second, None));
    check_origins("coped", &doc, &[("T", own), ("B", of_second)]);
    let row = json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "100"});
    add_step(&mut doc, json!({"type": "pattern", "features": [second], "pattern": row}));
    check_origins("the coped frame patterned", &doc, &[("T", own), ("B", of_second), ("B (2)", of_second)]);
    let crate::FeatureKind::Pattern { join, .. } = &mut doc.features.last_mut().unwrap().kind else { panic!() };
    *join = true;
    check_origins("the coped frame patterned and joined", &doc, &[("T", own), ("B", of_second), ("B (2)", of_second)]);
}

/// A joined Pattern over tubes of two frames: the first piece keeps the first's name and step, a
/// piece made of one frame's tubes alone is that frame's, and one made of both can't say which.
#[test]
fn a_body_made_from_two_frames_has_no_origin() {
    let (mut doc, id) = one_tube();
    let second = tube_along(&mut doc, "B", [[700.0, 0.0], [900.0, 0.0]], serde_json::json!({}));
    let row = serde_json::json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "350"});
    add_step(&mut doc, serde_json::json!({"type": "pattern", "features": [], "bodies": ["T", "B"], "pattern": row, "join": true}));
    let st = evaluated(&doc).state();
    for (name, origin) in origins(&st) {
        // The tube's copy reaches over the second; that one's copy stands past both.
        let want = if name == "T" { id } else { second };
        assert_eq!(origin, Some((want, None)), "{name}: {:?}", origins(&st));
    }
    let (mut doc, id) = one_tube();
    tube_along(&mut doc, "B", [[500.0, 0.0], [900.0, 0.0]], serde_json::json!({"corner": "none"}));
    add_step(&mut doc, serde_json::json!({"type": "pattern", "features": [], "bodies": ["T", "B"], "pattern": copies_along_y(2, 300), "join": true}));
    check_origins("copies made of both", &doc, &[("T", Some((id, None))), ("T (2)", None)]);
    // A cut takes the two in one: the piece comes off one body, but that body was made of both.
    let joined = serde_json::json!({"type": "combine", "target": "T", "tools": ["B"], "operation": "join"});
    let (mut doc, id) = one_tube();
    tube_along(&mut doc, "B", [[500.0, 0.0], [900.0, 0.0]], serde_json::json!({"corner": "none"}));
    add_step(&mut doc, joined);
    check_origins("joined into the first", &doc, &[("T", Some((id, None)))]);
}

#[test]
fn an_unrelated_body_has_no_origin() {
    use serde_json::json;
    for operation in ["join", "cut", "intersect"] {
        let (mut doc, id) = one_tube();
        let block = json!({"type": "box", "corner": [250, -50, -50], "length": "100", "width": "100", "height": "100", "operation": "new_body"});
        let block = add_step(&mut doc, block);
        doc.feature_mut(block).unwrap().body_names = vec!["Block".into()];
        check_origins("a box", &doc, &[("T", Some((id, None))), ("Block", None)]);
        add_step(&mut doc, json!({"type": "combine", "target": "Block", "tools": ["T"], "operation": operation}));
        let got = origins(&evaluated(&doc).state());
        assert!(got.iter().all(|(_, origin)| origin.is_none()), "{operation} with a tube as the tool: {got:?}");
    }
    // The material a cut keeps is a new body, as for its material today.
    let (mut doc, id) = one_tube();
    let cut = add_step(&mut doc, cut_across(300.0));
    doc.feature_mut(cut).unwrap().keep_removed = true;
    check_origins("kept material", &doc, &[("T", Some((id, None))), ("T (1)", Some((id, None))), ("Body1", None)]);
}

/// `saved` as a release before origins were saved wrote it.
fn without_origins(mut saved: crate::SavedModel) -> crate::SavedModel {
    saved.records.as_object_mut().unwrap().remove("body_origin_records");
    for body in saved.records["model_bodies"].as_array_mut().unwrap() {
        body.as_object_mut().unwrap().remove("origin");
    }
    saved
}

#[test]
fn an_older_saved_model_says_its_origins_are_unknown() {
    let (mut doc, id) = one_tube();
    let ep = add_plates(&mut doc, crate::end_cap::Direction::Outward);
    let made =
        |doc: &crate::Document| -> Vec<String> { evaluated(doc).state().bodies.iter().filter(|b| b.feature == ep).map(|b| b.name.clone()).collect() };
    let names = made(&doc);
    doc.feature_mut(ep).unwrap().body_names = names;
    add_step(&mut doc, cut_across(300.0));
    let model = evaluated(&doc);
    assert!(model.state().origins_known());
    let saved = model.saved(&doc).unwrap();
    assert!(crate::Model::adopt(&doc, &saved).unwrap().state().origins_known());

    let old = crate::Model::adopt(&doc, &without_origins(saved)).unwrap();
    assert_eq!(old.last_recomputed, 0, "an older model is taken as it is");
    let st = old.state();
    assert!(!st.origins_known());
    // What a step made itself is told from the step; the piece the cut split off is not.
    let got: Vec<(String, u64, Option<usize>)> = st.body_origins(&doc).into_iter().map(|(n, o)| (n, o.step, o.end)).collect();
    let row = |n: &str, step, end| (n.to_string(), step, end);
    assert_eq!(
        got,
        [row("EP-1.1", ep, Some(0)), row("EP-1.1 FP", ep, Some(0)), row("EP-1.2", ep, Some(1)), row("EP-1.2 FP", ep, Some(1)), row("T", id, None)]
    );
    // Saved again without an evaluation it still says so.
    let again = old.saved(&doc).unwrap();
    assert!(!crate::Model::adopt(&doc, &again).unwrap().state().origins_known());
}

/// A design without a frame, saved by an older release, knows the origins of a frame made in it now.
#[test]
fn a_first_frame_in_an_older_design_has_known_origins() {
    let mut doc = crate::Document::new("older");
    add_step(&mut doc, serde_json::json!({"type": "box", "corner": [0, 500, 0], "length": "10", "width": "10", "height": "10"}));
    let saved = without_origins(evaluated(&doc).saved(&doc).unwrap());
    let mut model = crate::Model::adopt(&doc, &saved).unwrap();
    tube_along(&mut doc, "T", [[0.0, 0.0], [600.0, 0.0]], serde_json::json!({}));
    model.evaluate(&doc);
    assert!(model.state().origins_known());
}
