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
        // A profile may carry its member's turn about the line (`angle`).
        let mut profile = profile.clone();
        let angle = profile.as_object_mut().and_then(|o| o.remove("angle"));
        let mut member = serde_json::json!({"type": "frame_member", "path_sketch": s, "profile": profile, "corner": "auto"});
        if let Some(angle) = angle {
            member["angle"] = angle;
        }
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

/// A bolted plate whose 30 mm hole is wider than an SHS 40x40x4 brace's flat face builds as it
/// did before members were drilled: the brace gets no holes and the warning names it, the chord
/// gets its holes (#31920's review: 478,794 mm³ in 0.69.0).
#[test]
fn joint_plate_a_bolt_wider_than_a_flat_leaves_that_member_bare() {
    let members = [
        (shs("SHS 100x100x5"), "XY", vec![("chord", (-500.0, 0.0), (500.0, 0.0))]),
        (shs("SHS 40x40x4"), "XY", vec![("brace", (0.0, 0.0), (0.0, 400.0))]),
    ];
    let holes =
        serde_json::json!({"reach": "200", "lines": "one", "hole_diameter": "30", "edge_distance": "40", "pitch": "90", "end_clearance": "40"});
    let (doc, model, id) = joint_design(&members, &["chord", "brace"], holes);
    let bodies = joint_plate_bodies(&model, id);
    let plate = bodies.iter().find(|b| b.0 == "Joint plate").unwrap_or_else(|| panic!("{bodies:?}"));
    assert!((plate.1 - 478_794.0).abs() <= 1.0, "{bodies:?}");
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let bare: Vec<_> = checks.iter().filter(|c| c.text.starts_with("No holes fit on ")).map(|c| c.text.as_str()).collect();
    assert!(bare.len() == 1 && bare[0].starts_with("No holes fit on brace:"), "{checks:?}");
}

#[test]
fn joint_plate_holes_cut_the_plate() {
    let (_, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one"}));
    let bodies = joint_plate_bodies(&model, id);
    let [(_, volume, _)] = bodies.as_slice() else { panic!("one plate: {bodies:?}") };
    let want = (103792.8066 - 12.0 * PI * 121.0) * 10.0;
    assert!((volume - want).abs() <= 1e-3 * want, "{volume} vs {want}");
}

/// Whether check `text` is of the welds every steel plate has: their runs, and the fillet's toe on
/// the tube's corner radius without a set-back.
fn is_weld_check(text: &str) -> bool {
    text.starts_with("Weld runs: ") || text.starts_with("the fillet's toe reaches ")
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
    let texts: Vec<_> = checks.iter().map(|c| (c.level, c.text.as_str())).filter(|(_, t)| !is_weld_check(t)).collect();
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

/// The K joint with a top member closing the triangle: its three joints, the K joint first for a
/// pick near it, the corners at equal distance by their line indices.
#[test]
fn joints_in_plane_lists_the_k_joint_and_corners() {
    let lines = vec![
        ("chord", (-500.0, 0.0), (500.0, 0.0)),
        ("b1", (0.0, 0.0), (300.0, 300.0)),
        ("b2", (0.0, 0.0), (-300.0, 300.0)),
        ("top", (-300.0, 300.0), (300.0, 300.0)),
    ];
    let (doc, model, id) = joint_design(&[(shs("SHS 100x100x5"), "XY", lines)], &["chord", "b1", "b2"], serde_json::json!({}));
    let f = doc.feature(id).unwrap();
    let crate::FeatureKind::FrameJointPlate { joints, .. } = &f.kind else { panic!("a joint plate") };
    let crate::PlaneRef::Face { plane, name, anchor, .. } = joints[0].plane.clone() else { panic!("a face") };
    let picked = crate::PlaneRef::Face { plane, at: Vec3::new(10.0, 0.0, 50.0), name, anchor, centred: false };
    let found = crate::joint_plate::joints_in_plane(&doc, &doc.evaluation_values(), &model.state_before(id), f.component, &picked).unwrap();
    let member = joints[0].members[0].member.feature;
    let names: Vec<Vec<&str>> = found
        .iter()
        .map(|joint| {
            assert!(joint.iter().all(|m| m.feature == member), "{found:?}");
            joint.iter().map(|m| m.line.as_str()).collect()
        })
        .collect();
    assert_eq!(names, [vec!["chord", "b1", "b2"], vec!["b1", "top"], vec!["b2", "top"]]);
}

/// A round brace at the K joint is no member the plate takes: no joint offered holds it, and the
/// chord and the square brace are still a joint.
#[test]
fn joints_in_plane_leaves_out_members_the_plate_cant_take() {
    let chs = serde_json::json!({"source": "library", "profile": {"size": "CHS 48.3x3.2"}});
    let square = vec![("chord", (-500.0, 0.0), (500.0, 0.0)), ("b2", (0.0, 0.0), (-300.0, 300.0))];
    let members = [(shs("SHS 100x100x5"), "XY", square), (chs, "XY", vec![("b1", (0.0, 0.0), (300.0, 300.0))])];
    let (doc, model, id) = joint_design(&members, &["chord", "b2"], serde_json::json!({}));
    let f = doc.feature(id).unwrap();
    let crate::FeatureKind::FrameJointPlate { joints, .. } = &f.kind else { panic!("a joint plate") };
    let crate::PlaneRef::Face { plane, name, anchor, .. } = joints[0].plane.clone() else { panic!("a face") };
    let picked = crate::PlaneRef::Face { plane, at: Vec3::new(10.0, 0.0, 50.0), name, anchor, centred: false };
    let found = crate::joint_plate::joints_in_plane(&doc, &doc.evaluation_values(), &model.state_before(id), f.component, &picked).unwrap();
    let names: Vec<Vec<&str>> = found.iter().map(|j| j.iter().map(|m| m.line.as_str()).collect()).collect();
    assert_eq!(names, [vec!["chord", "b2"]]);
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
    let arc = crate::joint_plate::Check::new(warn, "Arc refused: the corners don't sit on one circle; straight edges used");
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
    let texts: Vec<_> = checks.iter().map(|c| (c.level, c.text.as_str())).filter(|(_, t)| !is_weld_check(t)).collect();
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
    let texts: Vec<_> = checks.iter().map(|c| (c.level, c.text.as_str())).filter(|(_, t)| !is_weld_check(t)).collect();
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

/// Under a rule set's Enforce a member with no hole is an Error, and the plate is refused like a
/// broken limit; under Warn only it stays a Warn and the plate builds. Fitting the reach to the
/// holes changes neither: no reach gives lines off the flat face a hole.
#[test]
fn enforce_refuses_a_member_without_holes() {
    use crate::joint_plate::Level;
    for (mode, level, fit) in
        [("enforce", Level::Error, None), ("warn", Level::Warn, None), ("enforce", Level::Error, Some(2)), ("warn", Level::Warn, Some(2))]
    {
        let mut extra = eurocode_k_joint(mode, "65");
        extra["lines"] = "two".into();
        extra["gauge"] = "70".into();
        extra["fit_holes"] = fit.into();
        let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
        let f = doc.feature(id).unwrap();
        let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
        let bare: Vec<_> = checks.iter().filter(|c| c.text.starts_with("No holes fit on ")).collect();
        assert!(!bare.is_empty() && bare.iter().all(|c| c.level == level), "{mode}: {checks:?}");
        assert!(checks.iter().all(|c| !c.text.starts_with("Can't fit ")), "{mode}: {checks:?}");
        let error = error_of(&model, id);
        if mode == "enforce" {
            assert!(error.contains("No holes fit on chord: "), "{error}");
        } else {
            assert!(!joint_plate_bodies(&model, id).is_empty());
        }
    }
}

/// The Eurocode rule set as a joint plate stores it: M20, Typical, 8.8, EXC2, P1, drilled, exposed,
/// in `mode`.
fn eurocode_rules(mode: &str) -> serde_json::Value {
    let snapshot = crate::joint_rules::snapshot(crate::joint_rules::Set::Eurocode).unwrap();
    serde_json::json!({"snapshot": snapshot, "mode": mode, "preset": "typical", "bolt": "M20", "bolt_grade": "8.8",
        "exc": "exc2", "edge_grade": "p1", "holes": "drilled", "exposed": true})
}

/// The K joint's plate (t 10 on SHS walls 5) with one hole line at M20's d₀ 22, e 35, p `pitch`,
/// end clearance 35, under the Eurocode set in `mode`.
fn eurocode_k_joint(mode: &str, pitch: &str) -> serde_json::Value {
    serde_json::json!({"lines": "one", "hole_diameter": "22", "edge_distance": "35", "pitch": pitch, "end_clearance": "35",
        "rules": eurocode_rules(mode)})
}

/// The checks of the K joint with `extra` that a rule applies to: (level, text, clause).
fn k_joint_rule_checks(extra: serde_json::Value) -> Vec<(crate::joint_plate::Level, String, String)> {
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    checks.into_iter().filter(|c| !weld_rule(c)).filter_map(|c| Some((c.level, c.text, c.clause?))).collect()
}

/// A plate with Eurocode rules saved by stages 4 to 6 of #21885, its snapshot in their shape (the
/// hole clearances by bolt size, no bolt table), opens and builds as the same plate made now, with
/// the same checks.
#[test]
fn a_plate_with_rules_saved_by_stages_4_to_6_opens() {
    let (doc, model, id) = k_joint(None, (0.0, 0.0), eurocode_k_joint("enforce", "65"));
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    let f = json["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
    let snapshot = f["rules"]["snapshot"].as_object_mut().unwrap();
    for key in ["basis", "bolts", "edge_min_cut", "pitch_max_weathering", "edge_max_cap", "edge_max_exposed_only", "p3_radius"] {
        snapshot.remove(key);
    }
    let table_11 =
        |v: f64| serde_json::json!({"value": v, "clause": "EN 1090-2 6.6.1 Table 11", "edition": "EN 1090-2:2018", "confidence": "checked"});
    for (key, v) in [("clearance_small", 1.0), ("clearance_medium", 2.0), ("clearance_large", 3.0)] {
        snapshot.insert(key.into(), table_11(v));
    }
    let old = crate::Document::from_json(&json.to_string()).unwrap();
    let mut opened = crate::Model::new();
    opened.evaluate(&old);
    assert_eq!(error_of(&opened, id), "");
    assert_eq!(member_bodies(&opened), member_bodies(&model));
    let texts = |doc: &crate::Document, model: &crate::Model| {
        let f = doc.feature(id).unwrap();
        crate::joint_plate::checks(doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap().into_iter().map(|c| c.text).collect::<Vec<_>>()
    };
    assert_eq!(texts(&old, &opened), texts(&doc, &model));
}

/// Whether check `c` is one of the weld rules (stage 6), which the bolt tests leave out.
fn weld_rule(c: &crate::joint_plate::Check) -> bool {
    let weld = ["EN 1993-1-8 4.", "EN 10219-2", "ISO 9692-1", "ISO 12944-3", "GAA "];
    c.clause.as_deref().is_some_and(|clause| weld.iter().any(|w| clause.starts_with(w)))
}

/// The warning feature `id`'s evaluation gave, or "".
fn warning_of(model: &crate::Model, id: u64) -> String {
    model.results.iter().find(|r| r.id == id).and_then(|r| r.warning.clone()).unwrap_or_default()
}

/// The K joint under Eurocode at the Typical spacings for M20 (e 35, p 65, gauge 55, end 35):
/// the set named first, then every limit met with its clause; a pitch under 2.2 d₀ is a Warn
/// under Warn only, and the plate still builds with a warning.
#[test]
fn eurocode_checks_on_the_k_joint() {
    use crate::joint_plate::Level;
    let mut extra = eurocode_k_joint("warn", "65");
    extra["lines"] = "two".into();
    extra["gauge"] = "55".into();
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra.clone());
    assert!(!joint_plate_bodies(&model, id).is_empty());
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let head = &checks[0];
    assert_eq!(head.level, Level::Info);
    assert_eq!(head.text, "Eurocode rules, EN 1993-1-8:2005 + EN 1090-2:2018 (draft: not yet signed off against the standards)");
    assert_eq!(head.edition.as_deref(), Some("EN 1993-1-8:2005 + EN 1090-2:2018"));
    let limits: Vec<_> = checks.iter().filter(|c| c.clause.is_some() && !weld_rule(c)).collect();
    let t11 = "EN 1090-2 6.6.1 Table 11";
    for c in &limits {
        assert_eq!(c.level, Level::Ok, "{c:?}");
        assert_eq!(c.confidence, Some(crate::joint_rules::Confidence::Checked), "{c:?}");
        let edition = if c.clause.as_deref() == Some(t11) { "EN 1090-2:2018" } else { "EN 1993-1-8:2005" };
        assert_eq!(c.edition.as_deref(), Some(edition), "{c:?}");
    }
    let got: Vec<(&str, &str)> = limits.iter().map(|c| (c.text.as_str(), c.clause.as_deref().unwrap_or(""))).collect();
    let t33 = "EN 1993-1-8 Table 3.3";
    assert_eq!(
        got,
        [
            ("hole 22 mm = M20 + 2 mm", t11),
            ("edge distance 35 mm ≥ 1.2 d₀ = 26.4 mm", t33),
            ("edge distance 35 mm ≤ 4t + 40 = 60 mm for t = 5 mm", t33),
            ("pitch 65 mm ≥ 2.2 d₀ = 48.4 mm", t33),
            ("pitch 65 mm ≤ min(14t, 200) = 70 mm for t = 5 mm", t33),
            ("gauge 55 mm ≥ 2.4 d₀ = 52.8 mm", t33),
            ("end clearance 35 mm ≥ 1.2 d₀ = 26.4 mm", "EN 1993-1-8 1.5"),
        ]
    );
    assert_eq!(warning_of(&model, id), "1 rule break (Eurocode, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)
    // A pitch of 40 breaks 2.2 d₀ = 48.4: kept and marked under Warn only.
    extra["pitch"] = "40".into();
    let (_, model, id) = k_joint(None, (0.0, 0.0), extra.clone());
    assert!(!joint_plate_bodies(&model, id).is_empty());
    assert_eq!(warning_of(&model, id), "2 rule breaks (Eurocode, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)
    let broken =
        (Level::Warn, "pitch 40 mm is under 2.2 d₀ = 48.4 mm (EN 1993-1-8 Table 3.3); make it at least 48.4 mm".to_string(), t33.to_string());
    let checks = k_joint_rule_checks(extra.clone());
    assert!(checks.contains(&broken), "{checks:?}");
    assert_eq!(checks.iter().filter(|c| c.0 == Level::Warn).count(), 1, "{checks:?}");
    // An edge of 20 breaks 1.2 d₀ too: two breaks.
    extra["edge_distance"] = "20".into();
    let (_, model, id) = k_joint(None, (0.0, 0.0), extra.clone());
    assert_eq!(warning_of(&model, id), "3 rule breaks (Eurocode, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)
    // Not exposed: no greatest edge distance.
    extra["rules"]["exposed"] = false.into();
    let checks = k_joint_rule_checks(extra);
    assert!(checks.iter().any(|c| c.1.starts_with("edge distance 20 mm is under")), "{checks:?}");
    assert!(!checks.iter().any(|c| c.1.contains("4t + 40")), "{checks:?}");
}

/// The hole is held to the bolt's: an M20 plate whose stored hole is edited to 18 mm (as
/// `timeline.edit` or a parameter can) breaks EN 1090-2 Table 11 rather than passing the d₀ limits
/// at 18; a Warn under Warn only, and the feature fails under Enforce.
#[test]
fn joint_plate_hole_must_be_the_bolts_normal_hole() {
    use crate::joint_plate::Level;
    let text = "hole 18 mm isn't M20's normal round hole 22 mm (EN 1090-2 6.6.1 Table 11); make it 22 mm";
    let mut extra = eurocode_k_joint("warn", "65");
    extra["hole_diameter"] = "18".into();
    let checks = k_joint_rule_checks(extra.clone());
    assert!(checks.contains(&(Level::Warn, text.to_string(), "EN 1090-2 6.6.1 Table 11".to_string())), "{checks:?}");
    extra["rules"]["mode"] = "enforce".into();
    let (_, model, id) = k_joint(None, (0.0, 0.0), extra);
    assert!(error_of(&model, id).contains(text), "{}", error_of(&model, id));
    assert!(!model.state().bodies.iter().any(|b| b.feature == id));
}

/// t in Table 3.3 is the thinner of the plate and the tube walls: a 10 mm plate on 5 mm walls
/// takes 14 × 5 = 70 as the greatest pitch, not 14 × 10 = 140; a 4 mm plate takes 56.
#[test]
fn t_is_the_thinner_of_plate_and_wall() {
    use crate::joint_plate::Level;
    let t33 = "EN 1993-1-8 Table 3.3".to_string();
    let wall = (Level::Ok, "pitch 65 mm ≤ min(14t, 200) = 70 mm for t = 5 mm".to_string(), t33.clone());
    let checks = k_joint_rule_checks(eurocode_k_joint("warn", "65"));
    assert!(checks.contains(&wall), "{checks:?}");
    let mut thin = eurocode_k_joint("warn", "65");
    thin["thickness"] = "4".into();
    let plate =
        (Level::Warn, "pitch 65 mm is over min(14t, 200) = 56 mm for t = 4 mm (EN 1993-1-8 Table 3.3); make it at most 56 mm".to_string(), t33);
    let checks = k_joint_rule_checks(thin);
    assert!(checks.contains(&plate), "{checks:?}");
}

/// The rest of the Eurocode checks on the K joint (M20, d₀ 22, plate 10 on walls 5, Warn only):
/// - two staggered lines at gauge 36 and pitch 54: the gauge meets 1.2 d₀ = 26.4, but the holes of
///   the two lines are √(36² + 27²) = 45 apart, under 2.4 d₀ = 52.8 (note 5);
/// - punched holes with 8.8 bolts and P3 edges: 10 ≤ d₀ = 22 passes, with the 8.8 note (EXC2) and
///   the P3 note;
/// - M12 (d₀ 13) punched through braces of 20 mm wall: the thickest part, 20, breaks d₀ = 13,
///   though the plate (10) and t (5) are under it; with 4.6 bolts and P1 edges, no notes;
/// - under EXC3, punched holes get an unconfirmed note on what the class asks of them.
#[test]
fn rule_checks_cover_staggered_lines_punching_and_notes() {
    use crate::joint_plate::Level;
    let (note5, punch) = ("EN 1993-1-8 Table 3.3 note 5".to_string(), "EN 1090-2 6.6.3".to_string());
    let mut extra = eurocode_k_joint("warn", "54");
    extra["lines"] = "two".into();
    extra["pattern"] = "staggered".into();
    extra["gauge"] = "36".into();
    extra["rules"]["holes"] = "punched".into();
    extra["rules"]["edge_grade"] = "p3".into();
    let checks = k_joint_rule_checks(extra);
    let want = [
        (Level::Ok, "gauge 36 mm ≥ 1.2 d₀ = 26.4 mm".to_string(), note5.clone()),
        (
            Level::Warn,
            "staggered hole spacing 45 mm is under 2.4 d₀ = 52.8 mm (EN 1993-1-8 Table 3.3 note 5); make the gauge or the pitch larger, for at least 52.8 mm"
                .to_string(),
            note5,
        ),
        (Level::Ok, "punched holes: thickness 10 mm ≤ 1 d₀ = 22 mm".to_string(), punch.clone()),
        (
            Level::Info,
            "Punched holes not reamed don't suit fatigue loading, slip-resistant joints or lap joints with 8.8 bolts (EXC2)".to_string(),
            punch.clone(),
        ),
        (
            Level::Warn,
            "top edge chamfer 0 mm is under 2 mm for edge grade P3, edges rounded to a radius of at least 2 mm (ISO 8501-3 Table 1); make it at least 2 mm"
                .to_string(),
            "ISO 8501-3 Table 1".to_string(),
        ),
    ];
    for w in &want {
        assert!(checks.contains(w), "{w:?} in {checks:?}");
    }
    assert_eq!(checks.iter().filter(|c| c.0 != Level::Ok).count(), 3, "{checks:?}");

    // M12 punched through 20 mm brace walls, 4.6 bolts, P1 edges.
    let mut extra = eurocode_k_joint("warn", "65");
    extra["hole_diameter"] = "13".into();
    extra["rules"]["bolt"] = "M12".into();
    extra["rules"]["holes"] = "punched".into();
    extra["rules"]["bolt_grade"] = "4.6".into();
    let thick = serde_json::json!({"source": "library", "profile": {"kind": "rect_tube", "width": "100", "height": "100", "wall": "20", "outer_radius": "10"}});
    let (doc, model, id) = k_joint(Some((thick, "XY")), (0.0, 0.0), extra);
    let f = doc.feature(id).unwrap();
    let checks: Vec<_> = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id))
        .unwrap()
        .into_iter()
        .filter(|c| !weld_rule(c))
        .filter_map(|c| Some((c.level, c.text, c.clause?)))
        .collect();
    let broken = (Level::Warn, "punched holes: thickness 20 mm is over 1 d₀ = 13 mm (EN 1090-2 6.6.3); drill the holes".to_string(), punch.clone());
    assert!(checks.contains(&broken), "{checks:?}");
    let (warns, infos): (Vec<_>, Vec<_>) = checks.iter().filter(|c| c.0 != Level::Ok).partition(|c| c.0 == Level::Warn);
    assert_eq!(warns, [&broken], "{checks:?}");
    assert!(infos.is_empty(), "no 4.6 punching note, no P1 note: {checks:?}");
    assert_eq!(warning_of(&model, id), "2 rule breaks (Eurocode, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)

    // Punched under EXC3.
    let mut extra = eurocode_k_joint("warn", "65");
    extra["rules"]["holes"] = "punched".into();
    extra["rules"]["exc"] = "exc3".into();
    let checks = k_joint_rule_checks(extra);
    let exc3 = "EXC3: what EN 1090-2 6.6.3 asks of punched holes in this class (reaming) isn't confirmed here; check it by hand";
    assert!(checks.contains(&(Level::Info, exc3.to_string(), punch)), "{checks:?}");
}

/// Note 5 holds every pair of staggered holes, two of one line too: at pitch 50 and gauge 48 the
/// diagonal pairs are √(48² + 25²) = 54.12 apart, over 2.4 d₀ = 52.8, but the holes of one line are
/// 50 apart, under it.
#[test]
fn staggered_lines_hold_the_holes_of_one_line_to_note_5() {
    use crate::joint_plate::Level;
    let mut extra = eurocode_k_joint("warn", "50");
    extra["lines"] = "two".into();
    extra["pattern"] = "staggered".into();
    extra["gauge"] = "48".into();
    let checks = k_joint_rule_checks(extra);
    let broken = (
        Level::Warn,
        "staggered hole spacing 50 mm is under 2.4 d₀ = 52.8 mm (EN 1993-1-8 Table 3.3 note 5); make the gauge or the pitch larger, for at least 52.8 mm"
            .to_string(),
        "EN 1993-1-8 Table 3.3 note 5".to_string(),
    );
    assert!(checks.contains(&broken), "{checks:?}");
}

/// A hole edited under the bolt's normal one doesn't lower the limits on d₀ (Warn only): M20 with
/// an 18 mm hole still holds the pitch to 2.2 × 22 = 48.4, so 42 is a break, not a pass of
/// 2.2 × 18 = 39.6.
#[test]
fn an_edited_smaller_hole_keeps_the_bolts_limits() {
    use crate::joint_plate::Level;
    let mut extra = eurocode_k_joint("warn", "42");
    extra["hole_diameter"] = "18".into();
    let checks = k_joint_rule_checks(extra);
    let broken = (
        Level::Warn,
        "pitch 42 mm is under 2.2 d₀ = 48.4 mm (EN 1993-1-8 Table 3.3); make it at least 48.4 mm".to_string(),
        "EN 1993-1-8 Table 3.3".to_string(),
    );
    assert!(checks.contains(&broken), "{checks:?}");
}

/// Review Focus 1: an Enforce plate that builds on SHS walls of 5 fails on rebuild when the
/// members thin to 4 mm walls (greatest pitch 14 × 4 = 56 under the plate's 65), with the break and
/// its fix; the members still build; Warn only builds it again, with a warning.
#[test]
fn enforce_plate_fails_on_rebuild_when_a_wall_thins() {
    let (mut doc, model, id) = k_joint(None, (0.0, 0.0), eurocode_k_joint("enforce", "65"));
    assert_eq!(joint_plate_bodies(&model, id).len(), 1);
    assert_eq!(warning_of(&model, id), "1 rule break (Eurocode, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)
    // The wall edited on the standard size, as the member's dialog edits a dimension: the body
    // keeps its name, so the plate's face is still found.
    let member = doc.features.iter().find(|f| matches!(f.kind, crate::FeatureKind::FrameMember { .. })).unwrap().id;
    let Some(crate::FeatureKind::FrameMember { profile: crate::frame::MemberProfile::Library { profile }, .. }) =
        doc.feature_mut(member).map(|f| &mut f.kind)
    else {
        panic!("a library member")
    };
    profile.dims.insert("wall".into(), "4".into());
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let error = error_of(&model, id);
    let want = "pitch 65 mm is over min(14t, 200) = 56 mm for t = 4 mm (EN 1993-1-8 Table 3.3); make it at most 56 mm: edit the plate, or switch to Warn only";
    assert!(error.contains(want), "{error}");
    assert!(model.results.iter().filter(|r| r.id != id).all(|r| r.error.is_none()), "{:?}", model.results);
    assert!(model.state().bodies.iter().any(|b| b.feature == member));
    assert!(!model.state().bodies.iter().any(|b| b.feature == id));
    let Some(crate::FeatureKind::FrameJointPlate { rules: Some(rules), .. }) = doc.feature_mut(id).map(|f| &mut f.kind) else { panic!("rules") };
    rules.mode = crate::joint_rules::Mode::Warn;
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    assert_eq!(joint_plate_bodies(&model, id).len(), 1);
    assert_eq!(warning_of(&model, id), "2 rule breaks (Eurocode, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)
}

/// The saved joint plate feature's JSON in `json`, a saved design.
fn saved_joint_plate(json: &mut serde_json::Value) -> &mut serde_json::Value {
    fn path(v: &serde_json::Value, at: String) -> Option<String> {
        match v {
            serde_json::Value::Object(o) if o.get("type").and_then(|t| t.as_str()) == Some("frame_joint_plate") => Some(at),
            serde_json::Value::Object(o) => o.iter().find_map(|(k, v)| path(v, format!("{at}/{}", k.replace('~', "~0").replace('/', "~1")))),
            serde_json::Value::Array(a) => a.iter().enumerate().find_map(|(i, v)| path(v, format!("{at}/{i}"))),
            _ => None,
        }
    }
    let at = path(json, String::new()).expect("a saved joint plate");
    json.pointer_mut(&at).unwrap()
}

/// Review Focus 2: a plate saved before rule sets (no `rules`) saves no `rules` key, and reloads
/// to the same feature and bodies.
#[test]
fn a_plate_without_rules_round_trips_unchanged() {
    let (doc, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one"}));
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    let saved = saved_joint_plate(&mut json);
    assert!(saved.as_object().is_some_and(|o| !o.contains_key("rules")), "{saved}");
    let back = crate::Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(back.feature(id).map(|f| &f.kind), doc.feature(id).map(|f| &f.kind));
    let mut reloaded = crate::Model::new();
    reloaded.evaluate(&back);
    let volumes = |m: &crate::Model| joint_plate_bodies(m, id).into_iter().map(|b| (b.0, b.1)).collect::<Vec<_>>();
    assert_eq!(volumes(&reloaded), volumes(&model));
}

/// A plate with the Eurocode set saves it and reloads to the same feature.
#[test]
fn a_plate_with_rules_round_trips() {
    let (doc, _, id) = k_joint(None, (0.0, 0.0), eurocode_k_joint("enforce", "65"));
    let Some(crate::FeatureKind::FrameJointPlate { rules: Some(rules), .. }) = doc.feature(id).map(|f| &f.kind) else { panic!("rules") };
    assert_eq!(rules.bolt, "M20");
    let back = crate::Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(back.feature(id), doc.feature(id));
}

/// Review Focus 3: a rebuild reads the plate's stored snapshot, not the built-in table: an edge
/// factor of 2.0 in the saved design makes e 35 break 2 d₀ = 44 mm.
#[test]
fn rebuild_uses_the_stored_snapshot() {
    use crate::joint_plate::Level;
    let (doc, _, id) = k_joint(None, (0.0, 0.0), eurocode_k_joint("warn", "65"));
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    let saved = saved_joint_plate(&mut json);
    saved["rules"]["snapshot"]["edge_min"]["value"] = 2.0.into();
    let back = crate::Document::from_json(&json.to_string()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&back);
    let f = back.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&back, &back.evaluation_values(), f, &model.state_before(id)).unwrap();
    let edge = checks.iter().find(|c| c.text.starts_with("edge distance 35 mm is under")).unwrap_or_else(|| panic!("{checks:?}"));
    assert_eq!(edge.level, Level::Warn);
    assert_eq!(edge.text, "edge distance 35 mm is under 2 d₀ = 44 mm (EN 1993-1-8 Table 3.3); make it at least 44 mm");
    assert_eq!(warning_of(&model, id), "2 rule breaks (Eurocode, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)
}

/// Company set "Acme" on the Eurocode set, changed by `change`.
fn acme(change: impl FnOnce(&mut crate::joint_rules::Company)) -> crate::joint_rules::Company {
    let mut c = crate::joint_rules::Company {
        name: "Acme".into(),
        base: crate::joint_rules::Set::Eurocode,
        edge_factor: 1.0,
        pitch_factor: 1.0,
        bolts: Vec::new(),
        thicknesses: Vec::new(),
        punching: true,
    };
    change(&mut c);
    c
}

/// [`eurocode_k_joint`] with the snapshot `company` resolves to.
fn company_k_joint(mode: &str, pitch: &str, company: &crate::joint_rules::Company) -> serde_json::Value {
    let mut extra = eurocode_k_joint(mode, pitch);
    extra["rules"]["snapshot"] = serde_json::to_value(crate::joint_rules::resolve(company).unwrap()).unwrap();
    extra
}

/// A company set's restrictions on the K joint (M20, plate 10, drilled): a bolt outside its list, a
/// plate thickness outside its list and punching it forbids are each the one break, citing the set
/// by name with no edition: an error that fails the plate under Enforce, a warning under Warn only.
#[test]
fn company_restrictions_are_checked() {
    use crate::joint_plate::{Check, Level};
    let cases: [(_, fn(&mut serde_json::Value), _); 3] = [
        (acme(|c| c.bolts = vec!["M16".into(), "M24".into()]), |_| (), "bolt M20 isn't one of Acme's bolt sizes (M16, M24); pick one of them"),
        (
            acme(|c| c.thicknesses = vec![8.0, 10.0, 12.0]),
            |e| e["thickness"] = "9".into(),
            "plate thickness 9 mm isn't one of Acme's thicknesses (8, 10, 12 mm); pick one of them",
        ),
        (acme(|c| c.punching = false), |e| e["rules"]["holes"] = "punched".into(), "punched holes: Acme doesn't allow punching; drill the holes"),
    ];
    for (company, change, text) in cases {
        for (mode, level) in [("warn", Level::Warn), ("enforce", Level::Error)] {
            let mut extra = company_k_joint(mode, "65", &company);
            change(&mut extra);
            let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
            let f = doc.feature(id).unwrap();
            let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
            let want = Check {
                level,
                text: text.into(),
                clause: Some("Acme".into()),
                edition: None,
                confidence: Some(crate::joint_rules::Confidence::Checked),
            };
            assert!(checks.contains(&want), "{want:?} in {checks:?}");
            let breaks = checks.iter().filter(|c| c.clause.is_some() && !weld_rule(c) && matches!(c.level, Level::Warn | Level::Error)).count();
            assert_eq!(breaks, 1, "{checks:?}");
            if level == Level::Warn {
                assert!(!joint_plate_bodies(&model, id).is_empty());
                assert_eq!(warning_of(&model, id), "2 rule breaks (Acme, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)
            } else {
                assert!(error_of(&model, id).contains(&format!("{text}: edit the plate, or switch to Warn only")), "{}", error_of(&model, id));
                assert!(!model.state().bodies.iter().any(|b| b.feature == id));
            }
        }
    }
    // Within the lists: met.
    let company = acme(|c| {
        c.bolts = vec!["M16".into(), "M20".into()];
        c.thicknesses = vec![10.0];
        c.punching = false;
    });
    let checks = k_joint_rule_checks(company_k_joint("enforce", "65", &company));
    for ok in ["plate thickness 10 mm is one of Acme's thicknesses", "bolt M20 is one of Acme's bolt sizes"] {
        assert!(checks.contains(&(Level::Ok, ok.into(), "Acme".into())), "{ok} in {checks:?}");
    }
    assert!(checks.iter().all(|c| c.0 == Level::Ok), "{checks:?}");
    // Factors of 1 leave stage 4a's texts and clauses as they were.
    let t33 = "EN 1993-1-8 Table 3.3".to_string();
    for want in [
        (Level::Ok, "edge distance 35 mm ≥ 1.2 d₀ = 26.4 mm".to_string(), t33.clone()),
        (Level::Ok, "pitch 65 mm ≥ 2.2 d₀ = 48.4 mm".to_string(), t33),
        (Level::Ok, "end clearance 35 mm ≥ 1.2 d₀ = 26.4 mm".to_string(), "EN 1993-1-8 1.5".to_string()),
    ] {
        assert!(checks.contains(&want), "{want:?} in {checks:?}");
    }
}

/// Review Focus 2: a plate made with a company set (edge × 1.1, pitch × 1.25) rebuilds from the
/// snapshot it stored after the set it was made with changes and is gone: the same checks, citing
/// the tightened limits, and the same plate. A hand-edited design can't loosen its base through
/// the stored set: an edge factor of 0.5, or a base that isn't the snapshot's set, fails the plate.
#[test]
fn company_snapshot_wins_on_rebuild() {
    use crate::joint_plate::Level;
    let mut company = acme(|c| {
        c.edge_factor = 1.1;
        c.pitch_factor = 1.25;
        c.bolts = vec!["M20".into()];
    });
    let (doc, model, id) = k_joint(None, (0.0, 0.0), company_k_joint("warn", "58", &company));
    let checks_of = |doc: &crate::Document, model: &crate::Model| {
        crate::joint_plate::checks(doc, &doc.evaluation_values(), doc.feature(id).unwrap(), &model.state_before(id)).unwrap()
    };
    let before = checks_of(&doc, &model);
    assert_eq!(before[0].text, "Acme rules, EN 1993-1-8:2005 + EN 1090-2:2018 (draft: not yet signed off against the standards)");
    // A tightened limit cites its clause "× factor, Acme", met or broken; an untightened one, its own.
    let t33 = "EN 1993-1-8 Table 3.3".to_string();
    let ruled: Vec<_> = before.iter().filter_map(|c| Some((c.level, c.text.clone(), c.clause.clone()?))).collect();
    for want in [
        (Level::Ok, "edge distance 35 mm ≥ 1.2 d₀ × 1.1 = 29.04 mm".to_string(), format!("{t33} × 1.1, Acme")),
        (
            Level::Warn,
            "pitch 58 mm is under 2.2 d₀ × 1.25 = 60.5 mm (EN 1993-1-8 Table 3.3 × 1.25, Acme); make it at least 60.5 mm".to_string(),
            format!("{t33} × 1.25, Acme"),
        ),
        (Level::Ok, "pitch 58 mm ≤ min(14t, 200) = 70 mm for t = 5 mm".to_string(), t33),
        (Level::Ok, "end clearance 35 mm ≥ 1.2 d₀ × 1.1 = 29.04 mm".to_string(), "EN 1993-1-8 1.5 × 1.1, Acme".to_string()),
        (Level::Ok, "bolt M20 is one of Acme's bolt sizes".to_string(), "Acme".to_string()),
    ] {
        assert!(ruled.contains(&want), "{want:?} in {ruled:?}");
    }
    // The tightened limit keeps its base edition and confidence.
    let edge = before.iter().find(|c| c.text.starts_with("edge distance 35 mm ≥ 1.2 d₀ × 1.1")).unwrap();
    assert_eq!((edge.edition.as_deref(), edge.confidence), (Some("EN 1993-1-8:2005"), Some(crate::joint_rules::Confidence::Checked)));
    assert_eq!(warning_of(&model, id), "2 rule breaks (Acme, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)
    // The set is changed in preferences, then the design is opened where it doesn't exist.
    company.edge_factor = 2.0;
    company.bolts = vec!["M16".into()];
    let Some(crate::FeatureKind::FrameJointPlate { rules: Some(stored), .. }) = doc.feature(id).map(|f| &f.kind) else { panic!("rules") };
    assert_ne!(crate::joint_rules::resolve(&company).as_ref(), Ok(&stored.snapshot));
    let back = crate::Document::from_json(&doc.to_json()).unwrap();
    let mut rebuilt = crate::Model::new();
    rebuilt.evaluate(&back);
    assert_eq!(checks_of(&back, &rebuilt), before);
    assert_eq!(warning_of(&rebuilt, id), warning_of(&model, id));
    let volumes = |m: &crate::Model| joint_plate_bodies(m, id).into_iter().map(|b| (b.0, b.1)).collect::<Vec<_>>();
    assert_eq!(volumes(&rebuilt), volumes(&model));
    // Loosened by hand in the saved file.
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    saved_joint_plate(&mut json)["rules"]["snapshot"]["company"]["edge_factor"] = 0.5.into();
    let loosened = crate::Document::from_json(&json.to_string()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&loosened);
    assert!(error_of(&model, id).contains("company set \"Acme\": edge_factor must be 1 to 5"), "{}", error_of(&model, id));
    // A stored set whose base isn't the snapshot's set is refused too.
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    saved_joint_plate(&mut json)["rules"]["snapshot"]["set"] = "none".into();
    let mismatched = crate::Document::from_json(&json.to_string()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&mismatched);
    assert!(error_of(&model, id).contains("company set \"Acme\": base Eurocode isn't the stored rule set None"), "{}", error_of(&model, id));
}

/// The frame members' bodies as (line, name, volume), by line.
fn member_bodies(model: &crate::Model) -> Vec<(String, String, f64)> {
    let st = model.state();
    let mut out: Vec<_> = st
        .bodies
        .iter()
        .filter_map(|b| Some((b.frame_member_line.as_deref()?.to_string(), b.name.clone(), solidcraft_kernel::measure_mass(&b.body).unwrap().volume)))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// What the members lost to joint plate cuts: their volume in `base` less in `cut`, the same
/// members by line and name.
fn member_loss(base: &crate::Model, cut: &crate::Model) -> f64 {
    let (a, b) = (member_bodies(base), member_bodies(cut));
    let names = |v: &[(String, String, f64)]| v.iter().map(|m| (m.0.clone(), m.1.clone())).collect::<Vec<_>>();
    assert_eq!(names(&a), names(&b), "the members keep their names");
    a.iter().map(|m| m.2).sum::<f64>() - b.iter().map(|m| m.2).sum::<f64>()
}

/// The near plate's (the first body's) holes of `d0`, t 10: its volume in `none` (no holes) less
/// in `holed`, over one hole's.
fn plate_holes(none: &crate::Model, none_id: u64, holed: &crate::Model, holed_id: u64, d0: f64) -> f64 {
    let v = |m: &crate::Model, id| joint_plate_bodies(m, id)[0].1;
    let n = (v(none, none_id) - v(holed, holed_id)) / (PI * d0 * d0 / 4.0 * 10.0);
    assert!(n > 0.5 && (n - n.round()).abs() < 1e-3, "{n} holes");
    n.round()
}

/// A plate saved before fixings (no `fixing`) holds bolts: it saves no `fixing` or `thread` key,
/// and its 12 holes of d₀ 22 go through both 5 mm walls of the K joint's members: they lose
/// 12 × π × 11² × 5 × 2.
#[test]
fn a_plate_without_fixing_is_a_bolt() {
    let (_, base, _) = k_joint(None, (0.0, 0.0), serde_json::json!({}));
    let (doc, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one"}));
    let Some(crate::FeatureKind::FrameJointPlate { fixing, thread, .. }) = doc.feature(id).map(|f| &f.kind) else { panic!("a joint plate") };
    assert_eq!((*fixing, thread), (crate::joint_plate::Fixing::Bolt, &None));
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    let saved = saved_joint_plate(&mut json);
    assert!(saved.as_object().is_some_and(|o| !o.contains_key("fixing") && !o.contains_key("thread")), "{saved}");
    let want = 12.0 * PI * 121.0 * 5.0 * 2.0;
    let lost = member_loss(&base, &model);
    assert!((lost - want).abs() <= 1e-6 * want, "{lost} vs {want}");
    // The plate is as it was.
    let [(_, volume, _)] = joint_plate_bodies(&model, id)[..] else { panic!("one plate") };
    let plate = (103792.8066 - 12.0 * PI * 121.0) * 10.0;
    assert!((volume - plate).abs() <= 1e-3 * plate, "{volume} vs {plate}");
    // The fixings' stored names.
    let names = serde_json::to_value([
        crate::joint_plate::Fixing::Bolt,
        crate::joint_plate::Fixing::Rivet,
        crate::joint_plate::Fixing::Setscrew,
        crate::joint_plate::Fixing::PlugWeld,
    ])
    .unwrap();
    assert_eq!(names, serde_json::json!(["bolt", "rivet", "setscrew", "plug_weld"]));
}

/// A rivet's typed hole goes through the plate and the near wall only: 12 × π × 11² × 5. Under a
/// rule set the typed hole is d₀ for the spacing limits, isn't held to a bolt's hole, and says so.
#[test]
fn rivet_holes_go_through_the_near_wall_only() {
    use crate::joint_plate::Level;
    let (_, base, _) = k_joint(None, (0.0, 0.0), serde_json::json!({}));
    let (_, model, _) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one", "fixing": "rivet"}));
    let want = 12.0 * PI * 121.0 * 5.0;
    let lost = member_loss(&base, &model);
    assert!((lost - want).abs() <= 1e-6 * want, "{lost} vs {want}");
    let mut extra = eurocode_k_joint("enforce", "65");
    extra["fixing"] = "rivet".into();
    extra["hole_diameter"] = "11".into();
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
    assert_eq!(error_of(&model, id), "");
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let texts: Vec<(Level, &str)> = checks.iter().map(|c| (c.level, c.text.as_str())).collect();
    assert!(texts.contains(&(Level::Info, "rivet hole 11 mm: from the rivet maker's data, not checked")), "{texts:?}");
    assert!(texts.contains(&(Level::Ok, "edge distance 35 mm ≥ 1.2 d₀ = 13.2 mm")), "{texts:?}");
    assert!(!texts.iter().any(|t| t.1.starts_with("hole ")), "no bolt hole check: {texts:?}");
    // Punched: the punching limit holds (10 ≤ d₀ = 11), but the note of 8.8 bolts in lap
    // joints is a bolt's.
    let mut extra = eurocode_k_joint("enforce", "65");
    extra["fixing"] = "rivet".into();
    extra["hole_diameter"] = "11".into();
    extra["rules"]["holes"] = "punched".into();
    let checks = k_joint_rule_checks(extra);
    assert!(checks.iter().any(|c| c.0 == Level::Ok && c.1 == "punched holes: thickness 10 mm ≤ 1 d₀ = 11 mm"), "{checks:?}");
    assert!(!checks.iter().any(|c| c.1.contains("lap joints")), "{checks:?}");
}

/// A plug weld's holes stay in the plate: the members aren't cut. Under a rule set no bolt limit
/// applies, and one note says so.
#[test]
fn plug_weld_holes_stay_in_the_plate() {
    use crate::joint_plate::Level;
    let (_, base, _) = k_joint(None, (0.0, 0.0), serde_json::json!({}));
    let (_, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one", "fixing": "plug_weld"}));
    assert_eq!(member_bodies(&model), member_bodies(&base));
    let [(_, volume, _)] = joint_plate_bodies(&model, id)[..] else { panic!("one plate") };
    let plate = (103792.8066 - 12.0 * PI * 121.0) * 10.0;
    assert!((volume - plate).abs() <= 1e-3 * plate, "{volume} vs {plate}");
    // A pitch of 40 would break 2.2 d₀ for a bolt: no limit applies to a plug weld.
    let mut extra = eurocode_k_joint("enforce", "40");
    extra["fixing"] = "plug_weld".into();
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
    assert_eq!(error_of(&model, id), "");
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let texts: Vec<(Level, &str)> = checks.iter().map(|c| (c.level, c.text.as_str())).collect();
    assert!(texts.contains(&(Level::Info, "no rule-set limits for plug welds")), "{texts:?}");
    assert!(checks.iter().all(|c| c.level == Level::Info || weld_rule(c)), "{texts:?}");
    // Punching holds for any hole in the plate: the limit (10 ≤ d₀ = 22) and a company set
    // that forbids it.
    let company = acme(|c| c.punching = false);
    let mut extra = company_k_joint("warn", "40", &company);
    extra["fixing"] = "plug_weld".into();
    extra["rules"]["holes"] = "punched".into();
    let checks = k_joint_rule_checks(extra);
    assert!(checks.iter().any(|c| c.0 == Level::Ok && c.1 == "punched holes: thickness 10 mm ≤ 1 d₀ = 22 mm"), "{checks:?}");
    assert!(checks.iter().any(|c| c.0 == Level::Warn && c.1 == "punched holes: Acme doesn't allow punching; drill the holes"), "{checks:?}");
    assert!(!checks.iter().any(|c| c.1.contains("lap joints") || c.1.starts_with("pitch")), "{checks:?}");
}

/// The ruling on plates on both sides: each plate is fastened into the wall under it. A rivet's
/// hole goes through both walls once each (n × π × 11² × 5 × 2); a setscrew taps both walls at
/// M12's tap drill, with a thread on each (2n threads).
#[test]
fn a_two_sided_rivet_or_setscrew_fastens_each_plate_into_its_wall() {
    let both = |extra: serde_json::Value| {
        let mut both = serde_json::json!({"sides": "both"});
        for (key, v) in extra.as_object().unwrap() {
            both[key] = v.clone();
        }
        k_joint(None, (0.0, 0.0), both)
    };
    let (_, base, base_id) = both(serde_json::json!({}));
    let (_, riveted, id) = both(serde_json::json!({"lines": "one", "fixing": "rivet"}));
    let n = plate_holes(&base, base_id, &riveted, id, 22.0);
    let want = n * PI * 121.0 * 5.0 * 2.0;
    let lost = member_loss(&base, &riveted);
    assert!((lost - want).abs() <= 1e-6 * want, "{lost} vs {want}");
    let (_, none, none_id) = both(serde_json::json!({"hole_diameter": "13"}));
    let (_, tapped, id) = both(serde_json::json!({"lines": "one", "fixing": "setscrew", "thread": "M12", "hole_diameter": "13"}));
    assert_eq!(error_of(&tapped, id), "");
    let n = plate_holes(&none, none_id, &tapped, id, 13.0);
    let threads: Vec<_> = tapped.state().threads.iter().filter(|t| t.feature == id).cloned().collect();
    assert_eq!(threads.len() as f64, 2.0 * n);
    // Half the threads at each wall: their axis points lie at the plate's outer face (z 60), each
    // thread's span along the axis is the wall it taps (5 mm).
    for t in &threads {
        assert_eq!(t.designation, "M12");
        assert!((t.end - t.start - 5.0).abs() < 1e-6, "{t:?}");
    }
    // n at each wall, each in its own hole: the top walls (z 45 to 50) and the bottom (z −50 to −45).
    let walls = thread_walls(&threads);
    assert_eq!((taps(&walls, 45.0, 50.0) as f64, taps(&walls, -50.0, -45.0) as f64), (n, n), "{walls:?}");
    let tap = crate::tapped_thread("M12").unwrap().tap_drill().unwrap();
    let want = n * PI * tap * tap / 4.0 * 5.0 * 2.0;
    let lost = member_loss(&base, &tapped);
    assert!((lost - want).abs() <= 1e-6 * want, "{lost} vs {want}");
}

/// A setscrew passes the plate's clearance hole: a hole narrower than its thread is refused,
/// with or without a rule set's checks.
#[test]
fn a_setscrews_clearance_hole_is_at_least_its_thread() {
    let extra = |hole: &str| serde_json::json!({"lines": "one", "fixing": "setscrew", "thread": "M12", "hole_diameter": hole});
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra("10"));
    let error = error_of(&model, id);
    assert!(error.contains("the plate's clearance hole 10 mm is narrower than the M12 setscrew: make it at least the thread's 12 mm"), "{error}");
    let f = doc.feature(id).unwrap();
    assert!(crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).is_err());
    let (_, model, id) = k_joint(None, (0.0, 0.0), extra("13"));
    assert_eq!(error_of(&model, id), "");
}

/// A plug weld punches the plate only: 20 mm brace walls don't count, so 10 mm plug holes in a
/// 10 mm plate meet d₀ = 10.
#[test]
fn a_plug_welds_punching_holds_the_plate_only() {
    use crate::joint_plate::Level;
    let mut extra = eurocode_k_joint("warn", "65");
    extra["fixing"] = "plug_weld".into();
    extra["hole_diameter"] = "10".into();
    extra["rules"]["holes"] = "punched".into();
    let thick = serde_json::json!({"source": "library", "profile": {"kind": "rect_tube", "width": "100", "height": "100", "wall": "20", "outer_radius": "10"}});
    let (doc, model, id) = k_joint(Some((thick, "XY")), (0.0, 0.0), extra);
    assert_eq!(error_of(&model, id), "");
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let punch: Vec<_> = checks.iter().filter(|c| c.text.starts_with("punched holes: thickness")).collect();
    assert!(punch.len() == 1 && punch[0].level == Level::Ok && punch[0].text == "punched holes: thickness 10 mm ≤ 1 d₀ = 10 mm", "{checks:?}");
}

/// Each thread's span in world z, low then high, and its axis's (x, y) there in µm: the wall it
/// taps and the hole it is in.
fn thread_walls<'a>(threads: impl IntoIterator<Item = &'a crate::eval::ThreadInfo>) -> Vec<((f64, f64), (i64, i64))> {
    threads
        .into_iter()
        .map(|t| {
            let (a, b) = (t.axis_point + t.axis.vec() * t.start, t.axis_point + t.axis.vec() * t.end);
            ((a.z.min(b.z), a.z.max(b.z)), ((a.x * 1000.0).round() as i64, (a.y * 1000.0).round() as i64))
        })
        .collect()
}

/// How many of `walls` tap the wall from z `lo` to `hi`, each in a hole of its own.
fn taps(walls: &[((f64, f64), (i64, i64))], lo: f64, hi: f64) -> usize {
    let mut at: Vec<(i64, i64)> = walls.iter().filter(|(z, _)| (z.0 - lo).abs() < 1e-6 && (z.1 - hi).abs() < 1e-6).map(|w| w.1).collect();
    let n = at.len();
    at.sort_unstable();
    at.dedup();
    assert_eq!(at.len(), n, "two threads in one hole: {walls:?}");
    n
}

/// A kernel error in a member's cut names the member and keeps its kind: a caught panic stays
/// internal (so it isn't cached as an ordinary failure), a wrapper's call keeps its status, anything
/// else is a kernel failure.
/// (Provoking a real kernel fault in a cut has no cheap fixture: the mapping is tested alone.)
#[test]
fn member_cut_errors_keep_their_kind() {
    use solidcraft_kernel::KernelError;
    let what = "a hole through `chord`";
    match crate::joint_plate::member_cut_error(what, KernelError::Internal("boom".into())) {
        crate::DocError::Kernel(KernelError::Internal(m)) => assert_eq!(m, "a hole through `chord`: boom"),
        e => panic!("{e:?}"),
    }
    for e in [KernelError::Failed("no".into()), KernelError::Invalid("bad".into())] {
        let shown = e.to_string();
        match crate::joint_plate::member_cut_error(what, e) {
            crate::DocError::Kernel(KernelError::Failed(m)) => assert_eq!(m, format!("{what}: {shown}")),
            e => panic!("{e:?}"),
        }
    }
    let error = solidcraft_kernel::api::CallError { words: "no".into(), operation_failed: true, offset: None, face: None };
    match crate::joint_plate::member_cut_error(what, KernelError::Wrapper { call: "cut".into(), error: error.clone(), note: String::new() }) {
        crate::DocError::Kernel(KernelError::Wrapper { call, error: kept, .. }) => assert_eq!((call, kept), (format!("{what}: cut"), error)),
        e => panic!("{e:?}"),
    }
}

/// A setscrew without a rule set: an M12 clearance hole in the plate and the near walls drilled at
/// M12's tap drill, each bore listed with an M12 cosmetic thread on its member. Its thread must be
/// an ISO metric coarse size M3–M36, and only a setscrew takes one.
#[test]
fn setscrew_taps_the_near_wall_with_a_cosmetic_thread() {
    let (_, base, _) = k_joint(None, (0.0, 0.0), serde_json::json!({}));
    let extra = serde_json::json!({"lines": "one", "fixing": "setscrew", "thread": "M12", "hole_diameter": "13"});
    let (_, model, id) = k_joint(None, (0.0, 0.0), extra.clone());
    assert_eq!(error_of(&model, id), "");
    let tap = crate::tapped_thread("M12").unwrap().tap_drill().unwrap();
    let st = model.state();
    let threads: Vec<_> = st.threads.iter().filter(|t| t.feature == id).collect();
    let members: Vec<String> = member_bodies(&model).into_iter().map(|m| m.1).collect();
    assert!(!threads.is_empty());
    for t in &threads {
        assert_eq!((t.designation.as_str(), t.internal), ("M12", true), "{t:?}");
        assert!(members.contains(&t.body), "{t:?} on a member");
        assert!((t.radius - tap / 2.0).abs() < 1e-6, "{t:?}");
    }
    // One thread a hole, each through a 5 mm wall at the tap drill: the near (top) wall, z 45 to 50.
    let n = threads.len() as f64;
    let walls = thread_walls(threads.iter().copied());
    assert_eq!(taps(&walls, 45.0, 50.0) as f64, n, "{walls:?}");
    let (_, none, none_id) = k_joint(None, (0.0, 0.0), serde_json::json!({"hole_diameter": "13"}));
    assert_eq!(n, plate_holes(&none, none_id, &model, id, 13.0));
    let want = n * PI * tap * tap / 4.0 * 5.0;
    let lost = member_loss(&base, &model);
    assert!((lost - want).abs() <= 1e-6 * want, "{lost} vs {want}");
    // Stored plates whose fixing and thread don't agree fail, saying why.
    let coarse = "a setscrew takes an ISO metric coarse thread from M3 to M36";
    for (change, why) in [
        (serde_json::json!({"thread": null}), "a setscrew joint plate needs a thread"),
        (serde_json::json!({"thread": "M2"}), coarse),
        (serde_json::json!({"thread": "M12x1.25"}), coarse),
        (serde_json::json!({"thread": "1/2-13 UNC"}), coarse),
        (serde_json::json!({"thread": "M".repeat(10_000)}), coarse),
        (serde_json::json!({"fixing": "bolt"}), "a joint plate's thread is for setscrews only"),
        (serde_json::json!({"rules": eurocode_rules("warn")}), "a setscrew under a rule set takes the rule set's bolt as its thread"),
    ] {
        let mut extra = extra.clone();
        for (k, v) in change.as_object().unwrap() {
            extra[k] = v.clone();
        }
        let (_, model, id) = k_joint(None, (0.0, 0.0), extra);
        let error = error_of(&model, id);
        assert!(error.contains(why) && error.len() < 300, "{change}: {error}");
        assert!(member_bodies(&model) == member_bodies(&base), "{change}: the members stay whole");
    }
}

/// Review Focus 5: a setscrew (M20) into 5 mm walls under Enforce fails on 1.11 d = 22.2 mm for
/// 8.8 in S355 (EN 1993-1-8:2024 Table 5.10); Warn only builds it, tapped, with the break; 24 mm
/// walls meet it; 10.9 or S235 builds with the "check by hand" note, neither passed nor failed.
#[test]
fn setscrew_engagement_is_checked_for_8_8_in_s355_only() {
    use crate::joint_plate::Level;
    let clause = "EN 1993-1-8:2024 5.9.3 Table 5.10";
    let text = format!("near wall 5 mm is under 1.11 d = 22.2 mm for 8.8 in S355 ({clause}); use members with a thicker wall, or bolts through them");
    let mut extra = eurocode_k_joint("enforce", "65");
    extra["fixing"] = "setscrew".into();
    let (_, model, id) = k_joint(None, (0.0, 0.0), extra.clone());
    let error = error_of(&model, id);
    assert!(error.contains(&format!("{text}: edit the plate, or switch to Warn only")), "{error}");
    // Warn only: built and tapped (M20), the break listed with its clause, edition and confidence.
    extra["rules"]["mode"] = "warn".into();
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra.clone());
    assert_eq!(warning_of(&model, id), "2 rule breaks (Eurocode, draft): see the plate's checks"); // and the fillet's toe on the corner radius (set-back 0)
    assert!(model.state().threads.iter().any(|t| t.feature == id && t.designation == "M20"));
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    let broken = checks.iter().find(|c| c.text == text).unwrap_or_else(|| panic!("{checks:?}"));
    assert_eq!(broken.level, Level::Warn);
    assert_eq!(broken.clause.as_deref(), Some(clause));
    assert_eq!(broken.edition.as_deref(), Some("EN 1993-1-8:2024"));
    assert_eq!(broken.confidence, Some(crate::joint_rules::Confidence::Checked));
    // 24 mm walls meet it.
    let thick = serde_json::json!({"source": "library", "profile": {"kind": "rect_tube", "width": "100", "height": "100", "wall": "24", "outer_radius": "10"}});
    let lines = vec![("chord", (-500.0, 0.0), (500.0, 0.0)), ("b1", (0.0, 0.0), (300.0, 300.0)), ("b2", (0.0, 0.0), (-300.0, 300.0))];
    let mut enforce = extra.clone();
    enforce["rules"]["mode"] = "enforce".into();
    let (doc, model, id) = joint_design(&[(thick, "XY", lines)], &["chord", "b1", "b2"], enforce);
    assert_eq!(error_of(&model, id), "");
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
    assert!(checks.iter().any(|c| c.level == Level::Ok && c.text == "near wall 24 mm ≥ 1.11 d = 22.2 mm for 8.8 in S355"), "{checks:?}");
    // Any other bolt grade or steel: built under Enforce, with the note and nothing else of it.
    for (key, value, pair) in [("bolt_grade", "10.9", "10.9 in S355"), ("steel", "s235", "8.8 in S235")] {
        let mut other = extra.clone();
        other["rules"]["mode"] = "enforce".into();
        other["rules"][key] = value.into();
        let (doc, model, id) = k_joint(None, (0.0, 0.0), other);
        assert_eq!(error_of(&model, id), "", "{pair}");
        let f = doc.feature(id).unwrap();
        let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap();
        let note = format!("no confirmed Table 5.10 value for {pair}: check by hand");
        assert!(checks.iter().any(|c| c.level == Level::Info && c.text == note), "{checks:?}");
        assert!(!checks.iter().any(|c| c.text.starts_with("near wall")), "{checks:?}");
    }
}

/// Review Focus 3: plates on both sides with bolts: each hole passes the near plate, both walls
/// and the far plate at d₀ 22. The braces (SHS 80) are packed on both sides; the plates and
/// packers are exactly what they are with nothing cut through the members (a plug weld's), and
/// only the members lose n × π × 11² × 5 × 2.
#[test]
fn a_bolt_goes_through_both_plates_and_both_walls() {
    let k = |extra: serde_json::Value| {
        let mut both = serde_json::json!({"sides": "both"});
        for (key, v) in extra.as_object().unwrap() {
            both[key] = v.clone();
        }
        let shs80 = serde_json::json!({"source": "library", "profile": {"size": "SHS 80x80x5"}});
        k_joint(Some((shs80, "XY")), (0.0, 0.0), both)
    };
    let (_, base, base_id) = k(serde_json::json!({}));
    let (_, bolted, id) = k(serde_json::json!({"lines": "one"}));
    let (_, welded, welded_id) = k(serde_json::json!({"lines": "one", "fixing": "plug_weld"}));
    let n = plate_holes(&base, base_id, &bolted, id, 22.0);
    let plates = |m: &crate::Model, id| joint_plate_bodies(m, id).into_iter().map(|b| (b.0, b.1)).collect::<Vec<_>>();
    let got = plates(&bolted, id);
    assert_eq!(got.len(), 6, "two plates and four packers: {got:?}");
    assert_eq!(got, plates(&welded, welded_id));
    // The far plate has the same holes as the near one.
    assert!((got[0].1 - got[1].1).abs() <= 1e-6 * got[0].1, "{got:?}");
    let want = n * PI * 121.0 * 5.0 * 2.0;
    let lost = member_loss(&base, &bolted);
    assert!((lost - want).abs() <= 1e-6 * want, "{lost} vs {want}");
    assert_eq!(member_bodies(&welded), member_bodies(&base));
}

/// Review Focus 1: the members' walls edited from 5 to 4 mm: the holes are cut again through
/// the 4 mm walls on rebuild (n × π × 11² × 4 × 2), with no hole left of the 5 mm cut.
#[test]
fn member_holes_follow_a_resized_member() {
    let thin = |doc: &mut crate::Document| {
        let member = doc.features.iter().find(|f| matches!(f.kind, crate::FeatureKind::FrameMember { .. })).unwrap().id;
        let Some(crate::FeatureKind::FrameMember { profile: crate::frame::MemberProfile::Library { profile }, .. }) =
            doc.feature_mut(member).map(|f| &mut f.kind)
        else {
            panic!("a library member")
        };
        profile.dims.insert("wall".into(), "4".into());
        let mut model = crate::Model::new();
        model.evaluate(doc);
        model
    };
    let (mut base_doc, _, base_id) = k_joint(None, (0.0, 0.0), serde_json::json!({}));
    let (mut doc, _, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one"}));
    let (base, model) = (thin(&mut base_doc), thin(&mut doc));
    assert_eq!(error_of(&model, id), "");
    let n = plate_holes(&base, base_id, &model, id, 22.0);
    let want = n * PI * 121.0 * 4.0 * 2.0;
    let lost = member_loss(&base, &model);
    assert!((lost - want).abs() <= 1e-6 * want, "{lost} vs {want}");
}

/// Review Focus 2: suppressing or deleting the plate leaves the members whole; turning it back on
/// (or undoing the delete: the design before it) cuts them again.
#[test]
fn removing_the_plate_restores_the_members() {
    let (_, base, _) = k_joint(None, (0.0, 0.0), serde_json::json!({}));
    let extra = serde_json::json!({"lines": "one", "fixing": "setscrew", "thread": "M12"});
    let (mut doc, model, id) = k_joint(None, (0.0, 0.0), extra);
    let cut = member_bodies(&model);
    assert_ne!(cut, member_bodies(&base));
    let evaluated = |doc: &crate::Document| {
        let mut m = crate::Model::new();
        m.evaluate(doc);
        m
    };
    doc.feature_mut(id).unwrap().suppressed = true;
    let off = evaluated(&doc);
    assert_eq!(member_bodies(&off), member_bodies(&base));
    assert!(!off.state().threads.iter().any(|t| t.feature == id));
    doc.feature_mut(id).unwrap().suppressed = false;
    assert_eq!(member_bodies(&evaluated(&doc)), cut);
    let mut deleted = doc.clone();
    deleted.delete_feature(id).unwrap();
    assert_eq!(member_bodies(&evaluated(&deleted)), member_bodies(&base));
    let undone = evaluated(&doc);
    assert_eq!(member_bodies(&undone), cut);
    assert!(undone.state().threads.iter().any(|t| t.feature == id));
}

/// A 100 × 100 bar.
fn bar100() -> serde_json::Value {
    serde_json::json!({"source": "library", "profile": {"kind": "bar", "width": "100", "height": "100"}})
}

/// The K joint of [`k_joint`] in 100 × 100 bars, or with `braces` (a profile) the chord a bar and
/// the braces of that profile; the bodies on the lines `oak` made of Oak, then the plate changed
/// by `extra` evaluated again.
fn timber_k_joint(braces: Option<serde_json::Value>, oak: &[&str], extra: serde_json::Value) -> (crate::Document, crate::Model, u64) {
    let [chord, b1, b2] = k_lines();
    let members = match braces {
        None => vec![(bar100(), "XY", vec![chord, b1, b2])],
        Some(profile) => vec![(bar100(), "XY", vec![chord]), (profile, "XY", vec![b1, b2])],
    };
    oak_design(members, oak, extra)
}

/// The K joint's lines: the chord (−500,0)→(500,0), braces b1 (0,0)→(300,300) and b2
/// (0,0)→(−300,300).
fn k_lines() -> [FrameLine; 3] {
    [("chord", (-500.0, 0.0), (500.0, 0.0)), ("b1", (0.0, 0.0), (300.0, 300.0)), ("b2", (0.0, 0.0), (-300.0, 300.0))]
}

/// The joint plate design of `members` ([`joint_design`] on the chord, b1 and b2), the bodies on
/// the lines `oak` made of Oak, then the plate changed by `extra` evaluated again.
fn oak_design(
    members: Vec<(serde_json::Value, &str, Vec<FrameLine>)>,
    oak: &[&str],
    extra: serde_json::Value,
) -> (crate::Document, crate::Model, u64) {
    let (mut doc, model, id) = joint_design(&members, &["chord", "b1", "b2"], extra);
    for b in &model.state().bodies {
        if b.frame_member_line.as_deref().is_some_and(|l| oak.contains(&l)) {
            doc.materials.insert(b.name.clone(), "Oak".into());
        }
    }
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    (doc, model, id)
}

/// Every member of the timber K joint.
const TIMBER: [&str; 3] = ["chord", "b1", "b2"];

/// `extra` with `change`'s keys set.
fn with(extra: &serde_json::Value, change: serde_json::Value) -> serde_json::Value {
    let mut extra = extra.clone();
    for (k, v) in change.as_object().unwrap() {
        extra[k] = v.clone();
    }
    extra
}

/// Review Focus 1: a steel plate on the timber K joint (100 deep), 6 mm wood screws on both sides
/// under no rule set: each plate's holes are 6.6 mm and each hole's pilots, 4.2 mm, go 30 mm into
/// the timber from each face (2 × 30 < 100, so they don't meet), so the members, keeping their
/// names and lines, lose n × 2 × π × 2.1² × 30. Stored plates that don't fit timber fail, saying
/// why.
#[test]
fn wood_screws_cut_pilots_from_both_sides() {
    let (_, base, base_id) = timber_k_joint(None, &TIMBER, serde_json::json!({"sides": "both", "hole_diameter": "6.6"}));
    assert_eq!(error_of(&base, base_id), "");
    let screws = serde_json::json!({"sides": "both", "lines": "one", "fixing": "wood_screw", "hole_diameter": "6.6",
        "pilot_diameter": "4.2", "pilot_depth": "30"});
    let (doc, model, id) = timber_k_joint(None, &TIMBER, screws.clone());
    assert_eq!(error_of(&model, id), "");
    let n = plate_holes(&base, base_id, &model, id, 6.6);
    let plates = joint_plate_bodies(&model, id);
    assert_eq!(plates.len(), 2, "two plates, no packers: {plates:?}");
    assert!((plates[0].1 - plates[1].1).abs() <= 1e-6 * plates[0].1, "the far plate has the same holes: {plates:?}");
    let want = n * 2.0 * PI * 2.1 * 2.1 * 30.0;
    let lost = member_loss(&base, &model);
    assert!((lost - want).abs() <= 1e-6 * want, "{lost} vs {want}");
    // Plated on one side, only the near pilot is cut (Task 2 review, Minor 5).
    let (_, one, one_id) = timber_k_joint(None, &TIMBER, serde_json::json!({"hole_diameter": "6.6"}));
    let (_, model_one, id_one) = timber_k_joint(None, &TIMBER, with(&screws, serde_json::json!({"sides": "one"})));
    assert_eq!(error_of(&model_one, id_one), "");
    let n = plate_holes(&one, one_id, &model_one, id_one, 6.6);
    let want = n * PI * 2.1 * 2.1 * 30.0;
    let lost = member_loss(&one, &model_one);
    assert!((lost - want).abs() <= 1e-6 * want, "one side: {lost} vs {want}");
    // The fixing and its pilot are stored by their JSON names.
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    let saved = saved_joint_plate(&mut json);
    assert_eq!((&saved["fixing"], &saved["pilot_depth"], &saved["pilot_diameter"]), (&"wood_screw".into(), &"30".into(), &"4.2".into()));
    for (change, why) in [
        (serde_json::json!({"pilot_depth": "50"}), "pilots from both sides that would meet"),
        (serde_json::json!({"pilot_depth": "100", "sides": "one"}), "a pilot depth not finite, not positive or not less than a member's depth"),
        (serde_json::json!({"pilot_depth": null}), "a wood screw joint plate needs a pilot depth"),
        (serde_json::json!({"pilot_diameter": null}), "a wood screw joint plate needs a pilot diameter"),
        (serde_json::json!({"pilot_diameter": "6.6"}), "a wood screw's pilot diameter must be less than the plate's hole diameter"),
        (serde_json::json!({"pilot_depth": "-1"}), "joint plate sizes must be"),
        (serde_json::json!({"fixing": "bolt"}), "a joint plate's pilot depth and pilot diameter are for wood screws only"),
        (serde_json::json!({"fixing": "rivet", "pilot_depth": null, "pilot_diameter": null}), "a joint plate on timber takes wood screws or bolts"),
        (serde_json::json!({"rules": eurocode_rules("warn")}), "the Eurocode rule set is for steel members, not timber"),
        (serde_json::json!({"weld": {"prep": "bevel_top"}}), "a joint plate on timber isn't welded: its edge preparation must be square"),
    ] {
        let (_, model, id) = timber_k_joint(None, &TIMBER, with(&screws, change.clone()));
        let error = error_of(&model, id);
        assert!(error.contains(why) && error.len() < 300, "{change}: {error}");
        assert!(member_bodies(&model) == member_bodies(&base), "{change}: the members stay whole");
    }
}

/// An M12 bolt at 13 mm through the timber K joint under no rule set: each hole passes the near
/// plate, the whole 100 mm of timber and, plated on both sides, the far plate; with one plate it
/// ends at the timber's far face (Task 2 review, Minor 5). Either way the members lose
/// n × π × 6.5² × 100.
#[test]
fn a_bolt_goes_through_the_timber() {
    for sides in ["both", "one"] {
        let (_, base, base_id) = timber_k_joint(None, &TIMBER, serde_json::json!({"sides": sides, "hole_diameter": "13"}));
        let (_, model, id) = timber_k_joint(None, &TIMBER, serde_json::json!({"sides": sides, "lines": "one", "hole_diameter": "13"}));
        assert_eq!(error_of(&model, id), "", "{sides}");
        let n = plate_holes(&base, base_id, &model, id, 13.0);
        let plates = joint_plate_bodies(&model, id);
        assert_eq!(plates.len(), if sides == "both" { 2 } else { 1 }, "{sides}: {plates:?}");
        assert!((plates[0].1 - plates[plates.len() - 1].1).abs() <= 1e-6 * plates[0].1, "the far plate has the same holes: {plates:?}");
        let want = n * PI * 6.5 * 6.5 * 100.0;
        let lost = member_loss(&base, &model);
        assert!((lost - want).abs() <= 1e-6 * want, "{sides}: {lost} vs {want}");
    }
}

/// A 60 × 100 oak bar lies either way up (Task 2 review, Important 1): turned or not, it's plated
/// on its 60 face (100 deep) or its 100 face (60 deep). An M12 bolt at 13 through both plates
/// passes the whole depth under each, so the members lose n × π × 6.5² × the depth; under the
/// Timber set (Warn only) a 6 mm screw's side distance on one line is half the face's width: 3 d
/// on a brace, 7 d across the chord's grain, which only the 100 face meets.
#[test]
fn timber_bars_either_way_up() {
    let mut depths = Vec::new();
    for angle in ["0 deg", "90 deg"] {
        let bar = serde_json::json!({"source": "library", "profile": {"kind": "bar", "width": "60", "height": "100"}, "angle": angle});
        let joint = |extra: serde_json::Value| oak_design(vec![(bar.clone(), "XY", k_lines().to_vec())], &TIMBER, extra);
        let (_, base, base_id) = joint(serde_json::json!({"sides": "both", "hole_diameter": "13"}));
        let st = base.state();
        let chord = st.bodies.iter().find(|b| b.frame_member_line.as_deref() == Some("chord")).unwrap();
        let bounds = chord.body.exact_bounds().unwrap();
        let (face, depth) = (bounds.max.y - bounds.min.y, bounds.max.z - bounds.min.z);
        depths.push(depth.round());
        let bolts = serde_json::json!({"sides": "both", "lines": "one", "hole_diameter": "13", "edge_distance": "25", "pitch": "40",
            "end_clearance": "40"});
        let (_, model, id) = joint(bolts);
        assert_eq!(error_of(&model, id), "", "{angle}");
        let n = plate_holes(&base, base_id, &model, id, 13.0);
        let want = n * PI * 6.5 * 6.5 * depth;
        let lost = member_loss(&base, &model);
        assert!((lost - want).abs() <= 1e-6 * want, "{angle}: {lost} vs {want}");
        let mut warn = timber_set("6 mm", "steel", [25.0, 21.0, 60.0, 72.0], serde_json::json!({}));
        warn["rules"]["mode"] = "warn".into();
        let (doc, model, id) = joint(warn);
        assert_eq!(error_of(&model, id), "", "{angle}");
        let half = crate::frame::short(face / 2.0);
        let checks = plate_checks(&doc, &model, id);
        let brace = format!("member b1 (nail rules, d ≤ 6): side distance {half} mm ≥ 3 d = 18 mm");
        assert!(checks.iter().any(|c| c.level == crate::joint_plate::Level::Ok && c.text == brace), "{angle}: {checks:?}");
        let (level, chord) = if face / 2.0 >= 42.0 {
            (crate::joint_plate::Level::Ok, format!("member chord (nail rules, d ≤ 6): side distance across the grain {half} mm ≥ 7 d = 42 mm"))
        } else {
            let fix = "no holes fit on it: use a wider member or a smaller fastener";
            (
                crate::joint_plate::Level::Warn,
                format!(
                    "member chord (nail rules, d ≤ 6): side distance across the grain {half} mm is under 7 d = 42 mm (EN 1995-1-1 Table 8.2); {fix}"
                ),
            )
        };
        assert!(checks.iter().any(|c| c.level == level && c.text == chord), "{angle}: {checks:?}");
    }
    depths.sort_by(f64::total_cmp);
    assert_eq!(depths, [60.0, 100.0]);
}

/// Review Focus 2: a wood screwed plate whose chord stops being wood (its material removed, made
/// Steel, or a design material that isn't wood) fails on rebuild naming it, the members left
/// whole; Oak, or a design material whose card is wood, builds it again as it was. A model kept
/// from one edit to the next says the same as a new one, though only a material changed.
#[test]
fn a_member_that_stops_being_timber_fails_the_plate() {
    let screws = serde_json::json!({"lines": "one", "fixing": "wood_screw", "hole_diameter": "6.6", "pilot_diameter": "4.2", "pilot_depth": "30"});
    let (_, base, _) = timber_k_joint(None, &TIMBER, serde_json::json!({}));
    let (mut doc, model, id) = timber_k_joint(None, &TIMBER, screws);
    assert_eq!(error_of(&model, id), "");
    let cut = member_bodies(&model);
    assert_ne!(cut, member_bodies(&base));
    let chord = cut.iter().find(|m| m.0 == "chord").unwrap().1.clone();
    let card = |family: &str| {
        let card = serde_json::json!({"schema_version": 1, "designation": "Original synthetic fixture", "family": family,
            "sources": [{"id": "test", "title": "Analytic synthetic data, not a material specification", "kind": "illustrative", "license": "MIT OR Apache-2.0"}],
            "properties": [{"data": {"kind": "density", "kg_m3": 500.0}, "source_id": "test"}]});
        Some(crate::physical_material::ValidatedCard::from_value(&card).unwrap())
    };
    doc.user_materials.push(crate::UserMaterial { name: "Pine".into(), density: 0.5, appearance: None, physical_card: card("wood"), origin: None });
    doc.user_materials.push(crate::UserMaterial {
        name: "Resin".into(),
        density: 1.2,
        appearance: None,
        physical_card: card("polymer"),
        origin: None,
    });
    let rebuilt = |doc: &crate::Document| {
        let mut m = crate::Model::new();
        m.evaluate(doc);
        m
    };
    let mut kept = model;
    for material in [None, Some("Steel"), Some("Resin")] {
        match material {
            None => doc.materials.remove(&chord),
            Some(m) => doc.materials.insert(chord.clone(), m.into()),
        };
        kept.evaluate(&doc);
        for model in [&rebuilt(&doc), &kept] {
            let error = error_of(model, id);
            assert!(error.contains("member chord isn't timber: a wood screw goes into timber"), "{material:?}: {error}");
            assert_eq!(member_bodies(model), member_bodies(&base), "{material:?}: the members stay whole");
        }
    }
    for wood in ["Pine", "Oak"] {
        doc.materials.insert(chord.clone(), wood.into());
        kept.evaluate(&doc);
        for model in [&rebuilt(&doc), &kept] {
            assert_eq!(error_of(model, id), "", "{wood}");
            assert_eq!(member_bodies(model), cut, "{wood}");
        }
    }
}

/// A joint's members are all steel or all timber: an oak chord with steel tube braces is refused,
/// and so is a bar that isn't wood.
#[test]
fn a_mixed_joint_is_refused() {
    let (_, model, id) = timber_k_joint(Some(shs("SHS 100x100x5")), &["chord"], serde_json::json!({"lines": "one", "hole_diameter": "13"}));
    let error = error_of(&model, id);
    assert!(error.contains("joint of chord, b1, b2: not supported yet: a joint plate's members must be all steel or all timber"), "{error}");
    let (_, model, id) = timber_k_joint(None, &["chord", "b1"], serde_json::json!({"lines": "one", "hole_diameter": "13"}));
    let error = error_of(&model, id);
    assert!(error.contains("not supported yet: a joint plate takes rectangular hollow sections, or bars of wood"), "{error}");
}

/// Ruling 3: a plate on timber has no weld runs, no weld checks and no "no weld" warning. With no
/// holes it is held by nothing: its warning and checks say it needs hole lines (Task 2 review,
/// Minor 4).
#[test]
fn timber_joints_draw_no_weld_runs() {
    use crate::joint_plate::TIMBER_NEEDS_HOLES;
    for (extra, warning) in
        [(serde_json::json!({"sides": "both", "lines": "one", "hole_diameter": "13"}), ""), (serde_json::json!({}), TIMBER_NEEDS_HOLES)]
    {
        let (doc, model, id) = timber_k_joint(None, &TIMBER, extra.clone());
        assert_eq!(error_of(&model, id), "", "{extra}");
        assert_eq!(warning_of(&model, id), warning, "{extra}");
        assert!(joint_welds(&model, id).is_empty(), "{extra}");
        let checks = plate_checks(&doc, &model, id);
        let (needs, rest): (Vec<_>, Vec<_>) = checks.iter().partition(|c| c.text == TIMBER_NEEDS_HOLES);
        assert_eq!(
            needs.iter().map(|c| c.level).collect::<Vec<_>>(),
            if warning.is_empty() { vec![] } else { vec![crate::joint_plate::Level::Warn] }
        );
        assert!(rest.iter().all(|c| !c.text.contains("weld") && !c.text.contains("fillet")), "{extra}: {checks:?}");
    }
}

/// The timber K joint's plate settings under the Timber set (Enforce) with fastener `bolt` (a wood
/// screw, pilot 30 deep, for a screw size; else a bolt) on a `plate` plate: one line, the set's
/// plate hole, `spacing`'s edge distance, pitch, gauge and end clearance, then `extra`'s keys.
fn timber_set(bolt: &str, plate: &str, spacing: [f64; 4], extra: serde_json::Value) -> serde_json::Value {
    use crate::joint_rules::{Set, snapshot};
    let mm = crate::frame::short;
    let screw = !bolt.starts_with('M');
    let mut rules = set_rules(Set::Timber, "enforce", bolt);
    rules["plate"] = plate.into();
    let [edge, pitch, gauge, end] = spacing.map(mm);
    let mut p = serde_json::json!({"lines": "one", "fixing": if screw { "wood_screw" } else { "bolt" },
        "hole_diameter": mm(snapshot(Set::Timber).unwrap().hole(bolt).unwrap()), "edge_distance": edge, "pitch": pitch, "gauge": gauge,
        "end_clearance": end, "rules": rules});
    if screw {
        p["pilot_depth"] = "30".into();
    }
    with(&p, extra)
}

/// The rule checks of the timber K joint with `extra`, its members `unloaded` (by index) given
/// unloaded ends: (level, text). A broken limit under Enforce fails the rebuild; the checks are
/// still read.
fn timber_checks(extra: serde_json::Value, unloaded: &[usize]) -> Vec<(crate::joint_plate::Level, String)> {
    let (mut doc, model, id) = timber_k_joint(None, &TIMBER, extra);
    let Some(crate::FeatureKind::FrameJointPlate { joints, .. }) = doc.feature_mut(id).map(|f| &mut f.kind) else { panic!("a joint plate") };
    for &i in unloaded {
        joints[0].members[i].loaded = false;
    }
    plate_checks(&doc, &model, id).into_iter().filter(|c| c.clause.is_some() || c.confidence.is_some()).map(|c| (c.level, c.text)).collect()
}

/// Whether `checks` hold one of `level` reading `text`.
fn has(checks: &[(crate::joint_plate::Level, String)], level: crate::joint_plate::Level, text: &str) -> bool {
    checks.iter().any(|(l, t)| *l == level && t == text)
}

/// A 6 mm screw takes the nail rules: under a steel plate the pitch is 0.7 × 5 × 6 = 21 mm. An
/// 8 mm screw takes the bolt rules: pitch 5 d = 40, the loaded end max(7 d, 80) = 80.
#[test]
fn screws_switch_rules_at_6_mm() {
    use crate::joint_plate::Level::{Error, Ok};
    let six = timber_checks(timber_set("6 mm", "steel", [25.0, 21.0, 60.0, 72.0], serde_json::json!({})), &[]);
    for m in TIMBER {
        assert!(has(&six, Ok, &format!("member {m} (nail rules, d ≤ 6): pitch 21 mm ≥ 0.7 × 5 d = 21 mm")), "{six:?}");
    }
    let under = timber_checks(timber_set("6 mm", "steel", [25.0, 20.9, 60.0, 72.0], serde_json::json!({})), &[]);
    let text = "member b1 (nail rules, d ≤ 6): pitch 20.9 mm is under 0.7 × 5 d = 21 mm (EN 1995-1-1 Table 8.2); make it at least 21 mm";
    assert!(has(&under, Error, text), "{under:?}");
    let eight = timber_checks(timber_set("8 mm", "steel", [25.0, 40.0, 60.0, 80.0], serde_json::json!({})), &[]);
    assert!(has(&eight, Ok, "member chord (bolt rules): pitch 40 mm ≥ 5 d = 40 mm"), "{eight:?}");
    assert!(has(&eight, Ok, "member b1 (bolt rules, loaded end): end clearance 80 mm ≥ max(7 d, 80 mm) = 80 mm"), "{eight:?}");
    let short = timber_checks(timber_set("8 mm", "steel", [25.0, 40.0, 60.0, 79.0], serde_json::json!({})), &[]);
    assert!(short.iter().any(|(l, t)| *l == Error && t.starts_with("member b2 (bolt rules, loaded end): end clearance 79 mm is under")), "{short:?}");
}

/// A plywood plate: a 5 mm screw's pitch is 0.85 × 5 d = 21.25, which the Minimum preset gives as
/// 21.3 (7a ruling 4) and the check holds at 21.25 (a whole 0.01 mm, as the steel sets'); its
/// plate edge is 7 d = 35 at a loaded member and 3 d = 15 at an unloaded one. Under the bolt rules
/// (8.3.1.3 is for nails) a plywood plate's edge is an Info to check by hand, never checked.
#[test]
fn plywood_factor_and_edges() {
    use crate::joint_plate::Level::{Error, Ok};
    use crate::joint_rules::{PlateMaterial, Preset, Set, snapshot, timber_preset};
    let s = snapshot(Set::Timber).unwrap();
    let min = timber_preset(&s, s.bolt("5 mm").unwrap(), Preset::Minimum, PlateMaterial::Plywood).unwrap();
    assert_eq!((min.pitch, min.edge), (21.3, 35.0));
    let five = timber_checks(timber_set("5 mm", "plywood", [35.0, 21.3, 60.0, 60.0], serde_json::json!({})), &[1]);
    assert!(has(&five, Ok, "member chord (nail rules, d ≤ 6): pitch 21.3 mm ≥ 0.85 × 5 d = 21.25 mm"), "{five:?}");
    assert!(has(&five, Ok, "member chord (nail rules, d ≤ 6, loaded end): plywood plate edge distance 35 mm ≥ 7 d = 35 mm"), "{five:?}");
    assert!(has(&five, Ok, "member b1 (nail rules, d ≤ 6, unloaded end): plywood plate edge distance 35 mm ≥ 3 d = 15 mm"), "{five:?}");
    // No steel plate note under plywood.
    let (doc, model, id) = timber_k_joint(None, &TIMBER, timber_set("5 mm", "plywood", [35.0, 21.3, 60.0, 60.0], serde_json::json!({})));
    assert!(!plate_checks(&doc, &model, id).iter().any(|c| c.text.contains("steel plate")));
    // M16 on the 100 mm chord breaks its side distance across the grain (4 d = 64): Warn only.
    let mut m16 = timber_set("M16", "plywood", [48.0, 80.0, 64.0, 112.0], serde_json::json!({"reach": "400"}));
    m16["rules"]["mode"] = "warn".into();
    let (doc, model, id) = timber_k_joint(None, &TIMBER, m16);
    assert_eq!(error_of(&model, id), "");
    let bolts = plate_checks(&doc, &model, id);
    let note = "plywood plate edge distances: EN 1995-1-1 gives no rule for them under the bolt rules; check them by hand";
    assert!(bolts.iter().any(|c| c.level == crate::joint_plate::Level::Info && c.text == note), "{bolts:?}");
    assert!(!bolts.iter().any(|c| c.text.contains(": plywood plate edge distance")), "{bolts:?}");
    let low = timber_checks(timber_set("5 mm", "plywood", [15.0, 21.2, 60.0, 60.0], serde_json::json!({})), &[1]);
    let text = "member b2 (nail rules, d ≤ 6): pitch 21.2 mm is under 0.85 × 5 d = 21.25 mm (EN 1995-1-1 Table 8.2); make it at least 21.25 mm";
    assert!(has(&low, Error, text), "{low:?}");
    assert!(has(&low, Ok, "member b1 (nail rules, d ≤ 6, unloaded end): plywood plate edge distance 15 mm ≥ 3 d = 15 mm"), "{low:?}");
    let edge = "member chord (nail rules, d ≤ 6, loaded end): plywood plate edge distance 15 mm is under 7 d = 35 mm (EN 1995-1-1 8.3.1.3); make it at least 35 mm";
    assert!(has(&low, Error, edge), "{low:?}");
}

/// Review Focus 3: an unticked member's end takes 7 d (nail rules) or 4 d (bolt rules), the
/// others 12 d or max(7 d, 80); each check names its member and whether its end is loaded. The
/// chord runs through the joint, its ends elsewhere: it has no end check, ticked or not.
#[test]
fn loaded_end_tick_per_member() {
    use crate::joint_plate::Level::{Error, Ok};
    let six = timber_checks(timber_set("6 mm", "steel", [25.0, 21.0, 60.0, 42.0], serde_json::json!({})), &[1]);
    assert!(has(&six, Ok, "member b1 (nail rules, d ≤ 6, unloaded end): end clearance 42 mm ≥ 7 d = 42 mm"), "{six:?}");
    let text = "member b2 (nail rules, d ≤ 6, loaded end): end clearance 42 mm is under 12 d = 72 mm (EN 1995-1-1 Table 8.2); make it at least 72 mm";
    assert!(has(&six, Error, text), "{six:?}");
    let m16 = timber_checks(timber_set("M16", "steel", [50.0, 80.0, 64.0, 64.0], serde_json::json!({})), &[2]);
    assert!(has(&m16, Ok, "member b2 (bolt rules, unloaded end): end clearance 64 mm ≥ 4 d = 64 mm"), "{m16:?}");
    let text =
        "member b1 (bolt rules, loaded end): end clearance 64 mm is under max(7 d, 80 mm) = 112 mm (EN 1995-1-1 Table 8.4); make it at least 112 mm";
    assert!(has(&m16, Error, text), "{m16:?}");
    // Braces unloaded (compression, a₃,c) and the chord left ticked: nothing fails on the chord.
    let braces = timber_checks(timber_set("6 mm", "steel", [25.0, 21.0, 60.0, 42.0], serde_json::json!({})), &[1, 2]);
    assert!(!braces.iter().any(|(l, _)| *l == Error), "{braces:?}");
    for checks in [&six, &m16, &braces] {
        assert!(!checks.iter().any(|(_, t)| t.starts_with("member chord") && t.contains("end clearance")), "{checks:?}");
    }
}

/// The chord runs through the joint, so its fasteners carry the braces' force across its grain:
/// its a₂ and a₄ take α = 90° (Paul, 2026-12-21), the braces' stay along the grain. Nail rules
/// under a steel plate: gauge 0.7 × 4 d, side 7 d from d 5 and 5 d under it; bolt rules: side 4 d.
#[test]
fn a_member_running_through_takes_the_across_grain_spacings() {
    use crate::joint_plate::Level::{Error, Ok};
    let six = timber_checks(timber_set("6 mm", "steel", [25.0, 21.0, 16.8, 72.0], serde_json::json!({"lines": "two"})), &[]);
    assert!(has(&six, Ok, "member chord (nail rules, d ≤ 6): gauge across the grain 16.8 mm ≥ 0.7 × 4 d = 16.8 mm"), "{six:?}");
    assert!(has(&six, Ok, "member b1 (nail rules, d ≤ 6): gauge 16.8 mm ≥ 0.7 × 3 d = 12.6 mm"), "{six:?}");
    let under = timber_checks(timber_set("6 mm", "steel", [25.0, 21.0, 16.7, 72.0], serde_json::json!({"lines": "two"})), &[]);
    let text = "member chord (nail rules, d ≤ 6): gauge across the grain 16.7 mm is under 0.7 × 4 d = 16.8 mm (EN 1995-1-1 Table 8.2); make it at least 16.8 mm";
    assert!(has(&under, Error, text), "{under:?}");
    let one = timber_checks(timber_set("6 mm", "steel", [25.0, 21.0, 60.0, 72.0], serde_json::json!({})), &[]);
    assert!(has(&one, Ok, "member chord (nail rules, d ≤ 6): side distance across the grain 50 mm ≥ 7 d = 42 mm"), "{one:?}");
    assert!(has(&one, Ok, "member b1 (nail rules, d ≤ 6): side distance 50 mm ≥ 3 d = 18 mm"), "{one:?}");
    let four = timber_checks(timber_set("4 mm", "steel", [25.0, 21.0, 60.0, 72.0], serde_json::json!({})), &[]);
    assert!(has(&four, Ok, "member chord (nail rules, d ≤ 6): side distance across the grain 50 mm ≥ 5 d = 20 mm"), "{four:?}");
    let m16 = timber_checks(timber_set("M16", "steel", [48.0, 80.0, 64.0, 112.0], serde_json::json!({"reach": "400"})), &[]);
    let text = "member chord (bolt rules): side distance across the grain 50 mm is under 4 d = 64 mm (EN 1995-1-1 Table 8.4); no holes fit on it: use a wider member or a smaller fastener";
    assert!(has(&m16, Error, text), "{m16:?}");
    assert!(has(&m16, Ok, "member b1 (bolt rules): side distance 50 mm ≥ 3 d = 48 mm"), "{m16:?}");
}

/// A bolt's hole through timber, d + 1 (10.4.3, ?), is an Info when wider than the bolt: never
/// passed or failed. One no wider than the bolt makes a bore it can't pass: a rule break, which
/// Enforce refuses (Paul, 2026-12-21). Reach 400 leaves the braces room for a hole past the 112 mm
/// end clearance; Warn only, as M16 breaks the 100 mm chord's side distance across the grain.
#[test]
fn timber_bolt_hole_is_info_only() {
    use crate::joint_plate::Level;
    for (hole, text) in [
        ("17", "hole 17 mm, M16: d + 1 mm = 17 mm (EN 1995-1-1 10.4.3, unconfirmed: check by hand)"),
        ("18", "hole 18 mm, M16: d + 1 mm = 17 mm (EN 1995-1-1 10.4.3, unconfirmed: check by hand)"),
    ] {
        let mut extra = timber_set("M16", "steel", [50.0, 80.0, 64.0, 112.0], serde_json::json!({"hole_diameter": hole, "reach": "400"}));
        extra["rules"]["mode"] = "warn".into();
        let (doc, model, id) = timber_k_joint(None, &TIMBER, extra);
        assert_eq!(error_of(&model, id), "");
        let checks = plate_checks(&doc, &model, id);
        let holes: Vec<_> = checks.iter().filter(|c| c.text.starts_with("hole")).collect();
        let [c] = holes.as_slice() else { panic!("one hole line: {checks:?}") };
        assert_eq!((c.level, c.text.as_str(), c.confidence), (Level::Info, text, Some(crate::joint_rules::Confidence::Unconfirmed)));
        assert!(!checks.iter().any(|c| c.text.starts_with("pilot")), "{checks:?}");
    }
    for hole in ["16", "10"] {
        let extra = timber_set("M16", "steel", [50.0, 80.0, 64.0, 112.0], serde_json::json!({"hole_diameter": hole, "reach": "400"}));
        let (doc, model, id) = timber_k_joint(None, &TIMBER, extra);
        assert!(!error_of(&model, id).is_empty(), "{hole}: refused under Enforce");
        let text = format!("hole {hole} mm is no wider than M16 (d 16 mm): the bolt can't pass; make it 17 mm");
        let checks = plate_checks(&doc, &model, id);
        assert!(checks.iter().any(|c| c.level == crate::joint_plate::Level::Error && c.text == text), "{hole}: {checks:?}");
    }
}

/// Minimum and Typical for a 6 mm screw (two lines) and an M16 bolt (one line) pass their own
/// checks under a steel plate, and the 6 mm screw's under plywood: every check met or an Info,
/// with the screw's ISO 273 hole and 0.7 d pilot, the steel plate's edge note and, for staggered
/// lines, one more. The presets are laid out on 160 × 160 bars at reach 400: on a 100 mm face a
/// plywood plate's Typical edge (55 mm) leaves no room for a hole at any reach, and the braces need
/// the reach to clear the end distance. Two M16 lines 64 apart on a 100 mm
/// bar sit 18 mm from its sides, under a₄ = 48 mm: the band gives them no holes, and the check
/// says so.
#[test]
fn timber_presets_pass_their_own_checks() {
    use crate::joint_plate::Level;
    use crate::joint_rules::{PlateMaterial, Preset, Set, snapshot, timber_preset};
    let s = snapshot(Set::Timber).unwrap();
    let bar = serde_json::json!({"source": "library", "profile": {"kind": "bar", "width": "160", "height": "160"}});
    for (bolt, lines, plate) in [("6 mm", "two", PlateMaterial::Steel), ("6 mm", "two", PlateMaterial::Plywood), ("M16", "one", PlateMaterial::Steel)]
    {
        let name = if plate == PlateMaterial::Steel { "steel" } else { "plywood" };
        for p in [Preset::Minimum, Preset::Typical] {
            let sp = timber_preset(&s, s.bolt(bolt).unwrap(), p, plate).unwrap();
            let extra = timber_set(bolt, name, [sp.edge, sp.pitch, sp.gauge, sp.end], serde_json::json!({"lines": lines, "reach": "400"}));
            let (doc, model, id) = oak_design(vec![(bar.clone(), "XY", k_lines().to_vec())], &TIMBER, extra.clone());
            assert_eq!(error_of(&model, id), "", "{extra}");
            assert!(!joint_plate_bodies(&model, id).is_empty());
            let checks = plate_checks(&doc, &model, id);
            assert_eq!(checks[0].text, "Timber rules, EN 1995-1-1:2004 + A1 + A2 (draft: not yet signed off against the standards)");
            assert!(checks.iter().all(|c| matches!(c.level, Level::Ok | Level::Info)), "{bolt} {name} {p:?}: {checks:?}");
            let oks = checks.iter().filter(|c| c.level == Level::Ok).count();
            // Per member pitch, end and side, the gauge with two lines, plywood's edge; the chord,
            // running through, has no end.
            let per = 3 + usize::from(lines == "two") + usize::from(plate == PlateMaterial::Plywood);
            let extra_oks = if bolt == "6 mm" { 2 } else { 0 };
            assert_eq!(oks, 3 * per - 1 + extra_oks, "{bolt} {name} {p:?}: {checks:?}");
            let note = checks.iter().any(|c| c.text.starts_with("steel plate edge distances"));
            assert_eq!(note, plate == PlateMaterial::Steel, "{checks:?}");
        }
    }
    let six = timber_checks(timber_set("6 mm", "steel", [18.0, 21.0, 12.6, 72.0], serde_json::json!({"lines": "two"})), &[]);
    assert!(has(&six, Level::Ok, "hole 6.6 mm = 6 mm's ISO 273 medium clearance"), "{six:?}");
    assert!(has(&six, Level::Ok, "pilot 4.2 mm = 0.7 d for 6 mm"), "{six:?}");
    assert!(has(&six, Level::Ok, "member b1 (nail rules, d ≤ 6): gauge 12.6 mm ≥ 0.7 × 3 d = 12.6 mm"), "{six:?}");
    assert!(has(&six, Level::Ok, "member b1 (nail rules, d ≤ 6): side distance 43.7 mm ≥ 3 d = 18 mm"), "{six:?}");
    let (doc, model, id) = timber_k_joint(
        None,
        &TIMBER,
        timber_set("6 mm", "steel", [18.0, 21.0, 30.0, 72.0], serde_json::json!({"lines": "two", "pattern": "staggered"})),
    );
    let staggered = plate_checks(&doc, &model, id);
    assert!(staggered.iter().any(|c| c.level == Level::Info && c.text.starts_with("staggered lines: EN 1995-1-1")), "{staggered:?}");
    assert!(!staggered.iter().any(|c| c.text.contains("gauge 30 mm")), "no a₂ check for staggered lines: {staggered:?}");
    let wide = timber_checks(timber_set("M16", "steel", [48.0, 80.0, 64.0, 112.0], serde_json::json!({"lines": "two"})), &[]);
    let text = "member chord (bolt rules): side distance across the grain 18 mm is under 4 d = 64 mm (EN 1995-1-1 Table 8.4); no holes fit on it: make the gauge at most 0 mm, or use one line";
    assert!(has(&wide, Level::Error, text), "{wide:?}");
}

/// The Timber set takes timber members, and with holes its own screw for a wood screw and its own
/// bolt for a bolt, the pilot coming from the screw; a steel set stays refused on timber.
#[test]
fn the_timber_set_takes_its_own_fasteners_on_timber() {
    let six = timber_set("6 mm", "steel", [25.0, 21.0, 60.0, 72.0], serde_json::json!({}));
    let mut seven = six.clone();
    seven["rules"]["bolt"] = "7 mm".into();
    for (extra, why) in [
        (
            with(&six, serde_json::json!({"pilot_diameter": "4.2"})),
            "under the Timber rule set a wood screw's pilot is 0.7 d: leave out the pilot diameter",
        ),
        (seven, "unknown wood screw `7 mm`: the Timber rule set takes 4 mm, 5 mm, 6 mm, 8 mm, 10 mm, 12 mm"),
        (with(&six, serde_json::json!({"fixing": "bolt", "pilot_depth": null})), "unknown bolt `6 mm`: the Timber rule set takes M12, M14"),
        (
            with(&six, serde_json::json!({"rules": eurocode_rules("warn"), "pilot_diameter": "4.2"})),
            "the Eurocode rule set is for steel members, not timber",
        ),
    ] {
        let (_, model, id) = timber_k_joint(None, &TIMBER, extra.clone());
        let error = error_of(&model, id);
        assert!(error.contains(why) && error.len() < 300, "{extra}: {error}");
    }
    // On steel tubes the Timber set is refused, whatever the fastener.
    let (_, model, id) = k_joint(None, (0.0, 0.0), timber_set("M16", "steel", [50.0, 80.0, 64.0, 112.0], serde_json::json!({})));
    assert!(error_of(&model, id).contains("the Timber rule set is for timber members, not steel"), "{}", error_of(&model, id));
    // The pilot is 0.7 d: the members lose n × π × 2.1² × 30, as with a typed 4.2 mm pilot.
    let typed = serde_json::json!({"lines": "one", "fixing": "wood_screw", "hole_diameter": "6.6", "pilot_diameter": "4.2", "pilot_depth": "30",
        "edge_distance": "25", "pitch": "21", "end_clearance": "72"});
    let (_, by_hand, _) = timber_k_joint(None, &TIMBER, typed);
    let (_, by_set, _) = timber_k_joint(None, &TIMBER, six);
    assert_eq!(member_bodies(&by_set), member_bodies(&by_hand));
}

/// Review Focus 5: a plate saved by stages 2–7a (rules, welds, a hole chamfer) saves none of the
/// timber keys (`pilot_depth`, `pilot_diameter`, `members[].loaded`), its members' ends are loaded,
/// and it reloads to the same feature and bodies.
#[test]
fn a_stage_7a_plate_round_trips_unchanged() {
    let mut extra = eurocode_k_joint("warn", "65");
    extra["setback"] = "10".into();
    extra["weld"] = serde_json::json!({"prep": "bevel_top", "top_chamfer": "1"});
    extra["hole_chamfer"] = "1".into();
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
    assert_eq!(error_of(&model, id), "");
    let Some(crate::FeatureKind::FrameJointPlate { joints, .. }) = doc.feature(id).map(|f| &f.kind) else { panic!("a joint plate") };
    assert!(joints[0].members.iter().all(|m| m.loaded));
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    let saved = saved_joint_plate(&mut json);
    let keys = saved.as_object().unwrap();
    assert!(!keys.contains_key("pilot_depth") && !keys.contains_key("pilot_diameter"), "{saved}");
    let members = saved["joints"][0]["members"].as_array().unwrap();
    assert!(members.iter().all(|m| m.as_object().is_some_and(|m| m.keys().map(String::as_str).eq(["member"]))), "{saved}");
    let back = crate::Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(back.feature(id), doc.feature(id));
    let mut reloaded = crate::Model::new();
    reloaded.evaluate(&back);
    let volumes = |m: &crate::Model| joint_plate_bodies(m, id).into_iter().map(|b| (b.0, b.1)).collect::<Vec<_>>();
    assert_eq!(volumes(&reloaded), volumes(&model));
    assert_eq!(member_bodies(&reloaded), member_bodies(&model));
}

/// The K joint with its edges 10 mm in from the members' sides (so each plate edge on a member
/// lies inside its face), and `extra`.
fn weld_k_joint(braces: Option<(serde_json::Value, &str)>, extra: serde_json::Value) -> (crate::Document, crate::Model, u64) {
    let mut settings = serde_json::json!({"setback": "10"});
    for (k, v) in extra.as_object().into_iter().flatten() {
        settings[k] = v.clone();
    }
    k_joint(braces, (0.0, 0.0), settings)
}

/// Feature `id`'s weld runs in `model`.
fn joint_welds(model: &crate::Model, id: u64) -> Vec<crate::joint_plate::JointWeld> {
    model.state().joint_welds.iter().filter(|w| w.feature == id).cloned().collect()
}

/// The face of `body` lying at height `z` (all its edges there): its edges' polylines.
fn level_face(body: &solidcraft_kernel::Body, z: f64) -> Vec<Vec<Vec3>> {
    let mut faces: Vec<Vec<Vec<Vec3>>> = (0..body.face_count())
        .map(|i| body.face_edge_polylines(i))
        .filter(|lines| !lines.is_empty() && lines.iter().flatten().all(|p| (p.z - z).abs() < 1e-6))
        .collect();
    assert_eq!(faces.len(), 1, "one face at z = {z}");
    faces.remove(0)
}

/// The length of the polylines `lines`.
fn polyline_length(lines: &[Vec<Vec3>]) -> f64 {
    lines.iter().flat_map(|l| l.windows(2)).map(|w| (w[1] - w[0]).len()).sum()
}

/// The length of the line through the centroids of a triangle of width `w` in from a closed
/// polygon's edge or an open run of straight pieces (`points` in order, counter-clockwise round
/// the plate seen from +z): each piece's length, less (w / 3) tan(θ / 2) at each end mitred at a
/// turn θ (left turns positive), so that the triangle's area times it is the volume of the
/// mitred prism.
fn centroid_length(points: &[Vec3], closed: bool, w: f64) -> f64 {
    let mut pts: Vec<Vec2> = points.iter().map(|p| Vec2::new(p.x, p.y)).collect();
    if closed {
        pts.push(pts[0]);
        pts.push(pts[1]);
    }
    let length: f64 = pts.windows(2).take(points.len() - usize::from(!closed)).map(|w| (w[1] - w[0]).len()).sum();
    let turns: f64 = pts
        .windows(3)
        .map(|v| {
            let (a, b) = (v[1] - v[0], v[2] - v[1]);
            (a.x * b.y - a.y * b.x).det_atan2(a.x * b.x + a.y * b.y)
        })
        .map(|t| (t / 2.0).det_tan())
        .sum();
    length - 2.0 * w / 3.0 * turns
}

/// The outline of the planar face `edges` (one closed loop of straight edges) as its corners in
/// order, counter-clockwise from +z.
fn outline_corners(edges: &[Vec<Vec3>]) -> Vec<Vec3> {
    let mut left: Vec<(Vec3, Vec3)> = edges.iter().map(|l| (l[0], *l.last().unwrap())).collect();
    let (start, mut at) = left.remove(0);
    let mut corners = vec![start];
    while !left.is_empty() {
        let next = left.iter().position(|(a, b)| (*a - at).len() < 1e-6 || (*b - at).len() < 1e-6).expect("a closed loop");
        let (a, b) = left.remove(next);
        corners.push(at);
        at = if (a - at).len() < 1e-6 { b } else { a };
    }
    let area: f64 =
        (0..corners.len()).map(|i| corners[i].x * corners[(i + 1) % corners.len()].y - corners[(i + 1) % corners.len()].x * corners[i].y).sum();
    if area < 0.0 {
        corners.reverse();
    }
    corners
}

/// Review Focus 3 base: with the default settings (square edges, no chamfers) the K joint's
/// plate keeps stage 2's volume, and its edge runs are recorded.
#[test]
fn a_square_plate_keeps_its_stage_5_volume() {
    let (doc, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({}));
    let Some(crate::FeatureKind::FrameJointPlate { weld, hole_chamfer, .. }) = doc.feature(id).map(|f| &f.kind) else { panic!("a joint plate") };
    assert_eq!((weld, hole_chamfer.as_str()), (&crate::joint_plate::Weld::default(), "0 mm"));
    let [(_, volume, _)] = joint_plate_bodies(&model, id)[..] else { panic!("one plate") };
    let want = 103792.8066 * 10.0;
    assert!((volume - want).abs() <= 1e-3 * want, "{volume} vs {want}");
    assert!(!joint_welds(&model, id).is_empty());
}

/// A plate's weld runs go with its body, whichever later feature removes it: a midsurface that
/// replaces it, a combine that takes it as a tool.
#[test]
fn a_removed_plate_takes_its_weld_runs() {
    let (doc, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({}));
    let [(plate, _, bounds)] = &joint_plate_bodies(&model, id)[..] else { panic!("one plate") };
    let chord = model.state().bodies.iter().find(|b| b.frame_member_line.as_deref() == Some("chord")).unwrap().name.clone();
    assert!(!joint_welds(&model, id).is_empty());
    for later in [
        serde_json::json!({"type": "surface_midsurface", "body": plate, "faces": [[0.0, 0.0, bounds.max.z], [0.0, 0.0, bounds.min.z]],
            "max_thickness": "20", "remove_original": true}),
        serde_json::json!({"type": "combine", "target": chord, "tools": [plate], "operation": "join"}),
    ] {
        let mut doc = doc.clone();
        let removed = doc.add_feature(serde_json::from_value(later.clone()).unwrap(), None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        assert_eq!(error_of(&model, removed), "", "{later}");
        assert!(model.state().body(plate).is_none(), "{later}");
        assert!(joint_welds(&model, id).is_empty(), "{later}");
    }
}

/// Ruling 5: a plate saved without `weld` takes min(6 mm, t) as its fillet leg, so a 5 mm plate's
/// runs are 5 mm fillets and a 10 mm plate's 6 mm; a leg stored is kept.
#[test]
fn a_plate_without_a_leg_takes_min_6_mm_and_its_thickness() {
    use crate::joint_plate::JointWeldKind as K;
    for (extra, leg) in [
        (serde_json::json!({"thickness": "5"}), 5.0),
        (serde_json::json!({}), 6.0),
        (serde_json::json!({"thickness": "5", "weld": {"leg": "4"}}), 4.0),
    ] {
        let (_, model, id) = weld_k_joint(None, extra.clone());
        let welds = joint_welds(&model, id);
        let fillets: Vec<_> = welds.iter().filter(|w| w.kind == K::Fillet).collect();
        assert!(!fillets.is_empty() && fillets.iter().all(|w| w.size == Some(leg)), "{extra}: {welds:?}");
    }
}

/// Review Focus 1: a 45° top bevel with a 2 mm land on the K joint (t 10: W = 8, the triangle
/// 8 × 8 / 2) cuts along the edge runs only, mitred at their corners: the plate loses exactly the
/// mitred prisms' volume, and an edge over open air keeps its square edge.
#[test]
fn a_bevel_cuts_only_the_welded_stretches() {
    let (_, square, square_id) = weld_k_joint(None, serde_json::json!({}));
    let (_, model, id) = weld_k_joint(None, serde_json::json!({"weld": {"prep": "bevel_top", "angle": "45 deg", "land": "2"}}));
    let welds = joint_welds(&model, id);
    let runs: Vec<_> = welds.iter().filter(|w| w.kind == crate::joint_plate::JointWeldKind::Bevel).collect();
    assert!(runs.len() >= 3, "{welds:?}");
    let w = 8.0;
    let want: f64 = runs.iter().map(|r| w * w / 2.0 * centroid_length(&r.points, false, w)).sum();
    let ([(_, before, _)], [(_, after, _)]) = (&joint_plate_bodies(&square, square_id)[..], &joint_plate_bodies(&model, id)[..]) else {
        panic!("one plate")
    };
    let lost = before - after;
    assert!((lost - want).abs() <= 1e-9 * want, "{lost} vs {want}");
    // Every edge of the square plate's top face over open air is still there; every one on a
    // run has moved W in.
    let st = model.state();
    let plate = &st.bodies.iter().find(|b| b.feature == id).unwrap().body;
    let square_plate = square.state().bodies.iter().find(|b| b.feature == square_id).unwrap().body.clone();
    let on_run = |p: Vec3| {
        runs.iter().flat_map(|r| r.points.windows(2)).any(|s| {
            let (a, b) = (Vec2::new(s[0].x, s[0].y), Vec2::new(s[1].x, s[1].y));
            let (d, q) = (b - a, Vec2::new(p.x, p.y) - a);
            let t = (q.x * d.x + q.y * d.y) / (d.x * d.x + d.y * d.y);
            (0.0..=1.0).contains(&t) && (q - d * t).len() < 1e-6
        })
    };
    let (mut open, mut welded) = (0, 0);
    for edge in level_face(&square_plate, 60.0) {
        let mid = (edge[0] + *edge.last().unwrap()) * 0.5;
        let kept = plate.nearest_edge(mid, 1e-3).unwrap().is_some_and(|(_, d)| d < 1e-6);
        if on_run(mid) {
            welded += 1;
            assert!(!kept, "a welded edge at {mid:?} kept its square top edge");
        } else {
            open += 1;
            assert!(kept, "an edge over open air at {mid:?} lost its square top edge");
        }
    }
    assert!(open > 0 && welded > 0, "{open} open, {welded} welded");
}

/// Under the members: `bevel_under` bevels the face against the members, on both plates (the
/// far plate's top), and leaves their outer faces whole; it removes what `bevel_top` does.
#[test]
fn bevel_under_cuts_the_face_against_the_members() {
    let both = |prep: &str| serde_json::json!({"sides": "both", "weld": {"prep": prep}});
    let (_, square, square_id) = weld_k_joint(None, both("square"));
    let (_, top, top_id) = weld_k_joint(None, both("bevel_top"));
    let (_, under, under_id) = weld_k_joint(None, both("bevel_under"));
    let plates = |m: &crate::Model, id: u64| m.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.body.clone()).collect::<Vec<_>>();
    let (square, top, under) = (plates(&square, square_id), plates(&top, top_id), plates(&under, under_id));
    assert_eq!((square.len(), top.len(), under.len()), (2, 2, 2));
    let volume = |b: &solidcraft_kernel::Body| solidcraft_kernel::measure_mass(b).unwrap().volume;
    let perimeter = |b: &solidcraft_kernel::Body, z: f64| polyline_length(&level_face(b, z));
    // (outer face, face against the members) of the near plate and the far one.
    for (p, (outer, inner)) in [(60.0, 50.0), (-60.0, -50.0)].into_iter().enumerate() {
        let lost = volume(&square[p]) - volume(&under[p]);
        let lost_top = volume(&square[p]) - volume(&top[p]);
        assert!(lost > 1000.0 && (lost - lost_top).abs() <= 1e-9 * lost, "plate {p}: {lost} vs {lost_top}");
        let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(same(perimeter(&under[p], outer), perimeter(&square[p], outer)), "plate {p}: its outer face whole");
        assert!(perimeter(&under[p], inner) < perimeter(&square[p], inner) - 1.0, "plate {p}: its inner face bevelled");
        assert!(same(perimeter(&top[p], inner), perimeter(&square[p], inner)), "plate {p}: bevel_top keeps the inner face whole");
        assert!(perimeter(&top[p], outer) < perimeter(&square[p], outer) - 1.0, "plate {p}: bevel_top bevels the outer face");
    }
}

/// A 2 mm top chamfer round the K joint's outline removes the triangle 2 × 2 / 2 along it,
/// mitred at each corner; a 2 mm hole chamfer on its 12 holes of d₀ 22 removes π c² (r + c/3)
/// each; both together remove the sum.
#[test]
fn top_and_hole_chamfers_cut_the_outer_edges() {
    let c: f64 = 2.0;
    let volume = |extra: serde_json::Value| {
        let (_, model, id) = weld_k_joint(None, extra);
        let [(_, v, _)] = joint_plate_bodies(&model, id)[..] else { panic!("one plate") };
        (model, id, v)
    };
    let (square, square_id, plain) = volume(serde_json::json!({"lines": "one"}));
    let top_face = level_face(&square.state().bodies.iter().find(|b| b.feature == square_id).unwrap().body, 60.0);
    let outline: Vec<Vec<Vec3>> = top_face.into_iter().filter(|l| l.len() == 2).collect();
    let top_want = c * c / 2.0 * centroid_length(&outline_corners(&outline), true, c);
    let hole_want = 12.0 * PI * c * c * (11.0 + c / 3.0);
    let (_, _, topped) = volume(serde_json::json!({"lines": "one", "weld": {"top_chamfer": c.to_string()}}));
    let (_, _, holed) = volume(serde_json::json!({"lines": "one", "hole_chamfer": c.to_string()}));
    let (_, _, both) = volume(serde_json::json!({"lines": "one", "weld": {"top_chamfer": c.to_string()}, "hole_chamfer": c.to_string()}));
    for (what, got, want) in [("top", plain - topped, top_want), ("holes", plain - holed, hole_want), ("both", plain - both, top_want + hole_want)] {
        assert!((got - want).abs() <= 1e-9 * want, "{what}: {got} vs {want}");
    }
    // Plug welds' holes aren't chamfered.
    let (_, _, plug) = volume(serde_json::json!({"lines": "one", "fixing": "plug_weld", "hole_chamfer": c.to_string()}));
    let (_, _, plug_plain) = volume(serde_json::json!({"lines": "one", "fixing": "plug_weld"}));
    assert!((plug - plug_plain).abs() <= 1e-9 * plug, "{plug} vs {plug_plain}");
}

/// Ruling 6 on both plates: the top and hole chamfers cut each plate's outer face (the far
/// plate's bottom), each losing its own outline's mitred chamfer and its 12 holes'.
#[test]
fn both_plates_chamfer_their_outer_faces() {
    let c: f64 = 2.0;
    let plates = |extra: serde_json::Value| {
        let (_, model, id) = weld_k_joint(None, extra);
        model.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.body.clone()).collect::<Vec<_>>()
    };
    let square = plates(serde_json::json!({"lines": "one", "sides": "both"}));
    let chamfered =
        plates(serde_json::json!({"lines": "one", "sides": "both", "weld": {"top_chamfer": c.to_string()}, "hole_chamfer": c.to_string()}));
    assert_eq!((square.len(), chamfered.len()), (2, 2));
    let volume = |b: &solidcraft_kernel::Body| solidcraft_kernel::measure_mass(b).unwrap().volume;
    let perimeter = |b: &solidcraft_kernel::Body, z: f64| polyline_length(&level_face(b, z));
    for (p, (outer, inner)) in [(60.0, 50.0), (-60.0, -50.0)].into_iter().enumerate() {
        let outline: Vec<Vec<Vec3>> = level_face(&square[p], outer).into_iter().filter(|l| l.len() == 2).collect();
        let want = c * c / 2.0 * centroid_length(&outline_corners(&outline), true, c) + 12.0 * PI * c * c * (11.0 + c / 3.0);
        let lost = volume(&square[p]) - volume(&chamfered[p]);
        assert!((lost - want).abs() <= 1e-9 * want, "plate {p}: {lost} vs {want}");
        assert!((perimeter(&chamfered[p], inner) - perimeter(&square[p], inner)).abs() < 1e-6, "plate {p}: its inner face whole");
        // Its edges move: the outline's in, the holes' out.
        assert!((perimeter(&chamfered[p], outer) - perimeter(&square[p], outer)).abs() > 1.0, "plate {p}: its outer face chamfered");
    }
}

/// Ruling 7: a top bevel cut after a top chamfer builds, and replaces the chamfer along the
/// welded stretches. Asserted as bounds, not an analytic value (where a run ends at an outline
/// corner the square-ended bevel and the mitred chamfer overlap in a shape of their own): the
/// plate loses more than either alone, and less than both, by at least the chamfer's mitred
/// prism along the runs ([`centroid_length`]) less a corner allowance of c² × W per run end.
#[test]
fn a_bevel_and_a_top_chamfer_build_together() {
    let c: f64 = 2.0;
    let (_, square, square_id) = weld_k_joint(None, serde_json::json!({}));
    let lost = |extra: serde_json::Value| {
        let (_, model, id) = weld_k_joint(None, extra);
        let ([(_, before, _)], [(_, after, _)]) = (&joint_plate_bodies(&square, square_id)[..], &joint_plate_bodies(&model, id)[..]) else {
            panic!("one plate")
        };
        (before - after, joint_welds(&model, id))
    };
    let (bevel, runs) = lost(serde_json::json!({"weld": {"prep": "bevel_top"}}));
    let (chamfer, _) = lost(serde_json::json!({"weld": {"top_chamfer": c.to_string()}}));
    let (both, _) = lost(serde_json::json!({"weld": {"prep": "bevel_top", "top_chamfer": c.to_string()}}));
    assert!(both > bevel.max(chamfer), "{both} vs {bevel}, {chamfer}");
    let runs: Vec<_> = runs.iter().filter(|r| r.kind == crate::joint_plate::JointWeldKind::Bevel).collect();
    let overlap: f64 = runs.iter().map(|r| c * c / 2.0 * centroid_length(&r.points, false, c)).sum();
    let allowance = 2.0 * runs.len() as f64 * c * c * 8.0;
    assert!(both < bevel + chamfer - (overlap - allowance), "{both} vs {bevel} + {chamfer} - {overlap}");
}

/// Important 1 of the review: a top bevel lying inside the top chamfer (t 9, chamfer 3, land 7,
/// 45°: the bevel 2 deep and 2 wide, the chamfer 3 by 3) finds its material gone. It isn't an
/// error: the plate builds with the chamfer-only plate's volume.
#[test]
fn a_top_bevel_inside_the_top_chamfer_builds() {
    let plate = |weld: serde_json::Value| {
        let (_, model, id) = weld_k_joint(None, serde_json::json!({"thickness": "9", "weld": weld}));
        let [(_, v, _)] = joint_plate_bodies(&model, id)[..] else { panic!("one plate") };
        v
    };
    let chamfer = plate(serde_json::json!({"top_chamfer": "3"}));
    let both = plate(serde_json::json!({"prep": "bevel_top", "top_chamfer": "3", "land": "7", "angle": "45 deg"}));
    assert!((both - chamfer).abs() <= 1e-9 * chamfer, "{both} vs {chamfer}");
}

/// Review Focus 1 on arc edges: the K joint's covered gaps are arcs from member to member, so a
/// top bevel (45°, land 2, t 10: W 8) cuts some of its runs with revolved tools. It builds, and
/// the plate loses the triangle 8 × 8 / 2 swept along each run's centroid line: Pappus on the
/// arcs, mitred lengths on the straight pieces ([`centroid_length`] over the run's drawn points,
/// whose arcs are fine polylines). Bounded, not exact, at 0.1% (it lands within 0.05%): the arcs'
/// polylines, and the square ends where an arc meets a line, which [`centroid_length`] mitres. A
/// revolve turned the wrong way would leave its arc uncut and cut beside it, missing by far more.
#[test]
fn an_arc_bevel_cuts_with_revolved_tools() {
    let arc = |prep: &str| serde_json::json!({"edges": "arc", "weld": {"prep": prep, "angle": "45 deg", "land": "2"}});
    let (_, square, square_id) = weld_k_joint(None, arc("square"));
    let (doc, model, id) = weld_k_joint(None, arc("bevel_top"));
    let tools = crate::joint_plate::bevel_tools(&doc, doc.feature(id).unwrap(), &model.state_before(id)).unwrap();
    let revolves = tools.iter().filter(|t| matches!(t, solidcraft_feature_frames::joint_plate_data::BevelTool::Revolve { .. })).count();
    assert!(revolves >= 1, "{} tools, none revolved", tools.len());
    let runs: Vec<_> = joint_welds(&model, id).into_iter().filter(|w| w.kind == crate::joint_plate::JointWeldKind::Bevel).collect();
    let w = 8.0;
    let want: f64 = runs.iter().map(|r| w * w / 2.0 * centroid_length(&r.points, false, w)).sum();
    let ([(_, before, _)], [(_, after, _)]) = (&joint_plate_bodies(&square, square_id)[..], &joint_plate_bodies(&model, id)[..]) else {
        panic!("one plate")
    };
    let lost = before - after;
    assert!((lost - want).abs() <= 1e-3 * want, "{lost} vs {want}");
}

/// Ruling 11: a member with no weld reaches the plate's warning under no set and under Warn only,
/// after the rule breaks counted, as the warning's other notes do. (The K joint welds every
/// member, so the checks are made up here.)
#[test]
fn a_member_with_no_weld_reaches_the_warning() {
    use crate::joint_plate::{Check, Level, no_weld_checks, warnings};
    use crate::joint_rules::Mode;
    let members = [("chord", 702.8), ("b1", 0.5)];
    let text = "b1 has no weld: the plate doesn't reach its face";
    let (doc, _, id) = weld_k_joint(None, serde_json::json!({}));
    assert_eq!(warnings(&doc.feature(id).unwrap().kind, &[], &no_weld_checks(members, None)), [text]);
    let (doc, _, id) = weld_k_joint(None, eurocode_welds("warn", serde_json::json!({})));
    let broken = [Check::new(Level::Warn, "a limit broken")];
    let notes = warnings(&doc.feature(id).unwrap().kind, &broken, &no_weld_checks(members, Some(Mode::Warn)));
    let [count, no_weld] = &notes[..] else { panic!("{notes:?}") };
    assert!(count.starts_with("1 rule break (Eurocode"), "{count}");
    assert_eq!(no_weld, text);
}

/// The K joint's runs: a fillet along each edge run on the members' faces, drawn solid; a flare
/// along the members' side edges under the overhang, drawn dashed; a packed member's a fillet to
/// the packer, kept with `overhang: none`, which drops the flares.
#[test]
fn weld_runs_are_recorded_for_display() {
    use crate::joint_plate::JointWeldKind as K;
    let (_, model, id) = weld_k_joint(None, serde_json::json!({}));
    let welds = joint_welds(&model, id);
    let fillets: Vec<_> = welds.iter().filter(|w| w.kind == K::Fillet).collect();
    assert!(!fillets.is_empty(), "{welds:?}");
    for w in &fillets {
        assert_eq!((w.plate.as_str(), w.size, w.member, w.hidden), ("Joint plate", Some(6.0), None, false), "{w:?}");
        let drawn: f64 = w.points.windows(2).map(|s| (s[1] - s[0]).len()).sum();
        assert!((drawn - w.length).abs() < 1e-6 && w.points.iter().all(|p| (p.z - 50.0).abs() < 1e-6), "{w:?}");
    }
    let flares: Vec<_> = welds.iter().filter(|w| w.kind == K::Flare).collect();
    assert!(!flares.is_empty(), "{welds:?}");
    assert!(flares.iter().all(|w| w.hidden && w.member.is_some() && w.size.is_none()), "{flares:?}");
    assert_eq!(fillets.len() + flares.len(), welds.len(), "{welds:?}");
    // 80 mm braces sit under packers: their runs are fillets to the packer.
    let shs80 = || Some((shs("SHS 80x80x5"), "XY"));
    for (overhang, flare) in [("flare", true), ("none", false)] {
        let (_, model, id) = weld_k_joint(shs80(), serde_json::json!({"weld": {"overhang": overhang}}));
        let welds = joint_welds(&model, id);
        let under: Vec<_> = welds.iter().filter(|w| w.hidden).collect();
        let packed: Vec<_> = under.iter().filter(|w| w.kind == K::PackerFillet).collect();
        assert!(!packed.is_empty() && packed.iter().all(|w| matches!(w.member, Some(1 | 2)) && w.size == Some(6.0)), "{welds:?}");
        let chord = under.iter().filter(|w| w.member == Some(0));
        assert!(chord.clone().all(|w| w.kind == K::Flare), "{welds:?}");
        assert_eq!(chord.count() > 0, flare, "{overhang}: {welds:?}");
    }
}

/// Review Focus 3: resizing the braces moves their runs on the rebuild, as a fresh build of the
/// resized joint draws them.
#[test]
fn weld_runs_follow_a_resized_member() {
    let braces = |size: &str| Some((shs(size), "XY"));
    let (mut doc, mut model, id) = weld_k_joint(braces("SHS 100x100x5"), serde_json::json!({}));
    let before = joint_welds(&model, id);
    let (_, fresh, fresh_id) = weld_k_joint(braces("SHS 80x80x5"), serde_json::json!({}));
    let want = joint_welds(&fresh, fresh_id);
    assert_ne!(before, want);
    let braces = doc.features.iter().filter(|f| matches!(f.kind, crate::FeatureKind::FrameMember { .. })).nth(1).unwrap().id;
    let mut kind = serde_json::to_value(&doc.feature(braces).unwrap().kind).unwrap();
    kind["profile"] = shs("SHS 80x80x5");
    doc.feature_mut(braces).unwrap().kind = serde_json::from_value(kind).unwrap();
    model.evaluate(&doc);
    assert_eq!(error_of(&model, id), "");
    let got: Vec<_> = joint_welds(&model, id).into_iter().map(|w| (w.kind, w.member, w.hidden, w.length, w.points)).collect();
    let want: Vec<_> = want.into_iter().map(|w| (w.kind, w.member, w.hidden, w.length, w.points)).collect();
    assert_eq!(got, want);
}

/// Review Focus 3: deleting the plate leaves no runs; the design before the delete (undo) has
/// them again.
#[test]
fn deleting_the_plate_clears_its_runs() {
    let (doc, model, id) = weld_k_joint(None, serde_json::json!({}));
    let runs = joint_welds(&model, id);
    assert!(!runs.is_empty());
    let mut deleted = doc.clone();
    deleted.delete_feature(id).unwrap();
    let mut m = model.clone();
    m.evaluate(&deleted);
    assert!(m.state().joint_welds.is_empty(), "{:?}", m.state().joint_welds);
    m.evaluate(&doc);
    assert_eq!(joint_welds(&m, id), runs);
}

/// The runs follow the plate's body as threads do: renamed with it (also when the rename is
/// followed without evaluating), dropped when a later step cuts the plate away or removes it.
#[test]
fn weld_runs_follow_their_plates_body() {
    let (doc, model, id) = weld_k_joint(None, serde_json::json!({}));
    assert!(joint_welds(&model, id).iter().all(|w| w.plate == "Joint plate"));
    // Renamed as `body.rename` does: the feature stores the name, the model follows it.
    let mut renamed = doc.clone();
    renamed.feature_mut(id).unwrap().body_names = vec!["Gusset A".into()];
    renamed.rename_body_keys("Joint plate", "Gusset A");
    let mut m = model.clone();
    if !m.rename_body(&renamed, "Joint plate", "Gusset A") {
        m.evaluate(&renamed);
    }
    let welds = joint_welds(&m, id);
    assert!(!welds.is_empty() && welds.iter().all(|w| w.plate == "Gusset A"), "{welds:?}");
    // Removed by a later step.
    let mut removed = doc.clone();
    removed.add_feature(crate::FeatureKind::Remove { bodies: vec!["Joint plate".into()], body_features: Vec::new() }, None).unwrap();
    let mut m = model.clone();
    m.evaluate(&removed);
    assert!(model_ok(&m) && joint_welds(&m, id).is_empty(), "{:?}", m.state().joint_welds);
    // Cut away whole by a box round it.
    let mut cut = doc.clone();
    let tool =
        serde_json::json!({"type": "box", "corner": [-700, -700, 45], "length": "1400", "width": "1400", "height": "30", "operation": "new_body"});
    let tool = cut.add_feature(serde_json::from_value(tool).unwrap(), None).unwrap();
    let mut m = model.clone();
    m.evaluate(&cut);
    let name = m.state().bodies.iter().find(|b| b.feature == tool).unwrap().name.clone();
    let combine = serde_json::json!({"type": "combine", "target": "Joint plate", "tools": [name], "operation": "cut"});
    cut.add_feature(serde_json::from_value(combine).unwrap(), None).unwrap();
    m.evaluate(&cut);
    assert!(model_ok(&m) && m.state().body("Joint plate").is_none(), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    assert!(joint_welds(&m, id).is_empty(), "{:?}", m.state().joint_welds);
}

/// Whether every feature of `model` evaluated.
fn model_ok(model: &crate::Model) -> bool {
    model.results.iter().all(|r| r.error.is_none())
}

/// A plate saved before welds (or left at their defaults) saves no `weld` or `hole_chamfer` key
/// and reloads to the same feature and bodies; a bevelled, chamfered one saves and reloads its
/// settings.
#[test]
fn a_plate_without_weld_round_trips_unchanged() {
    let (doc, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one"}));
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    let saved = saved_joint_plate(&mut json);
    assert!(saved.as_object().is_some_and(|o| !o.contains_key("weld") && !o.contains_key("hole_chamfer")), "{saved}");
    let back = crate::Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(back.feature(id).map(|f| &f.kind), doc.feature(id).map(|f| &f.kind));
    let mut reloaded = crate::Model::new();
    reloaded.evaluate(&back);
    let volumes = |m: &crate::Model| joint_plate_bodies(m, id).into_iter().map(|b| (b.0, b.1)).collect::<Vec<_>>();
    assert_eq!(volumes(&reloaded), volumes(&model));
    let extra = serde_json::json!({"lines": "one", "weld": {"prep": "bevel_under", "land": "1", "finish": "galvanized"}, "hole_chamfer": "1.5"});
    let (doc, _, id) = weld_k_joint(None, extra);
    let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    let saved = saved_joint_plate(&mut json);
    assert_eq!(saved["weld"]["prep"], "bevel_under");
    assert_eq!(saved["hole_chamfer"], "1.5");
    let back = crate::Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(back.feature(id), doc.feature(id));
}

/// Review N1: a reach of 520 on the stock K joint runs past the end of each brace (424 mm long).
/// The holes stop on the braces, so the plate builds (each hole finds its far wall), where a pair
/// past the end was once refused.
#[test]
fn a_reach_past_a_braces_end_keeps_its_holes_on_the_brace() {
    let (_, model, id) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "two", "reach": "520"}));
    assert_eq!(error_of(&model, id), "");
    assert_eq!(joint_plate_bodies(&model, id).len(), 1);
}

/// Review I1: a K joint with members long enough for the longest reach (1500 mm), asking for the
/// hole cap (fit 60 holes a line at the 60 mm pitch, two lines, plates on both sides, bolts
/// through everything), timed against the same plate with nothing cut through the members (plug
/// welds). The 1500 mm reach stops the fit before the cap, so this times the most holes the
/// longest reach takes: checks that it is the reach, not the cap, that limits every member and
/// that every member has holes, then prints the member holes and the wall-clock of both.
#[test]
#[ignore = "manual timing of the member cuts at the longest reach; no timing assertion"]
fn member_cuts_at_the_longest_reach_timing() {
    let k = |extra: serde_json::Value| {
        let lines = vec![("chord", (-2000.0, 0.0), (2000.0, 0.0)), ("b1", (0.0, 0.0), (1500.0, 1500.0)), ("b2", (0.0, 0.0), (-1500.0, 1500.0))];
        let mut all = serde_json::json!({"lines": "two", "sides": "both", "fit_holes": 60});
        for (key, v) in extra.as_object().unwrap() {
            all[key] = v.clone();
        }
        let start = std::time::Instant::now();
        let (doc, model, id) = joint_design(&[(shs("SHS 100x100x5"), "XY", lines)], &["chord", "b1", "b2"], all);
        (start.elapsed(), doc, model, id)
    };
    let (_, _, base, _) = k(serde_json::json!({"lines": "none", "fit_holes": null}));
    let (welded_time, _, welded, welded_id) = k(serde_json::json!({"fixing": "plug_weld"}));
    let (bolted_time, doc, bolted, id) = k(serde_json::json!({}));
    assert_eq!(error_of(&bolted, id), "");
    // The longest reach limits every member (each falls short of 60 a line), and each has holes.
    let f = doc.feature(id).unwrap();
    let checks = crate::joint_plate::checks(&doc, &doc.evaluation_values(), f, &bolted.state_before(id)).unwrap();
    let short = checks.iter().filter(|c| c.text.starts_with("Can't fit 60 holes on ")).count();
    assert_eq!(short, 3, "{checks:?}");
    assert!(!checks.iter().any(|c| c.text.starts_with("No holes fit")), "{checks:?}");
    let plates = |m: &crate::Model, id| joint_plate_bodies(m, id).into_iter().map(|b| (b.0, b.1)).collect::<Vec<_>>();
    assert_eq!(plates(&bolted, id), plates(&welded, welded_id));
    // Each hole through both 5 mm walls at d₀ 22.
    let n = member_loss(&base, &bolted) / (PI * 121.0 * 5.0 * 2.0);
    assert!(n > 0.5 && (n - n.round()).abs() < 0.05, "{n} holes");
    eprintln!("member holes: {n}; plug weld (no member cuts) {welded_time:?}; bolt {bolted_time:?}");
}

/// The checks of joint plate `id` in `doc`, evaluated in `model`.
fn plate_checks(doc: &crate::Document, model: &crate::Model, id: u64) -> Vec<crate::joint_plate::Check> {
    let f = doc.feature(id).unwrap();
    crate::joint_plate::checks(doc, &doc.evaluation_values(), f, &model.state_before(id)).unwrap()
}

/// The checks of the weld K joint ([`weld_k_joint`], set-back 10) with `extra`.
fn weld_checks_of(extra: serde_json::Value) -> Vec<crate::joint_plate::Check> {
    let (doc, model, id) = weld_k_joint(None, extra);
    plate_checks(&doc, &model, id)
}

/// The Eurocode set in `mode` with `extra` settings, for [`weld_k_joint`].
fn eurocode_welds(mode: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut p = serde_json::json!({"rules": eurocode_rules(mode)});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    p
}

/// The total length of `welds` of `kind`.
fn total_of(welds: &[crate::joint_plate::JointWeld], kind: crate::joint_plate::JointWeldKind) -> f64 {
    welds.iter().filter(|w| w.kind == kind).map(|w| w.length).sum()
}

/// The weld K joint with member `i`'s own reach `reach` and `extra`: (design, model, plate id).
fn weld_k_joint_reach(i: usize, reach: &str, extra: serde_json::Value) -> (crate::Document, crate::Model, u64) {
    let (mut doc, _, id) = weld_k_joint(None, extra);
    let Some(crate::FeatureKind::FrameJointPlate { joints, .. }) = doc.feature_mut(id).map(|f| &mut f.kind) else { panic!("a joint plate") };
    joints[0].members[i].reach = Some(reach.into());
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    (doc, model, id)
}

/// One Info a joint lists its runs on: the fillet along the plate's edge on each member, totalled
/// as the recorded runs are, and the welded overhang on each member, totalled as the recorded
/// flares are; both plates' runs with plates on both sides.
#[test]
fn weld_info_lists_the_run_lengths_per_member() {
    use crate::joint_plate::{JointWeldKind as K, Level};
    let (doc, model, id) = weld_k_joint(None, serde_json::json!({}));
    let welds = joint_welds(&model, id);
    let checks = plate_checks(&doc, &model, id);
    let info: Vec<&str> = checks.iter().filter(|c| c.text.starts_with("Weld runs: ")).map(|c| c.text.as_str()).collect();
    let [info] = info[..] else { panic!("one weld info: {checks:?}") };
    let toe = "the fillet's toe reaches 4 mm from the tube's edge";
    assert!(checks.iter().all(|c| c.level == Level::Info && c.clause.is_none() || c.text.starts_with(toe)), "{checks:?}");
    let round = |x: f64| crate::frame::short((x * 10.0).round() / 10.0);
    let (edge, flare) = (total_of(&welds, K::Fillet), total_of(&welds, K::Flare));
    let head = format!("Weld runs: {} mm of 6 mm fillet where the plate's edge sits on the members (chord ", round(edge));
    assert!(info.starts_with(&head), "{info}");
    assert!(info.contains(&format!("; {} mm under the overhang along the members' edges (chord ", round(flare))), "{info}");
    // Each list's lengths add up to its total, to the rounding.
    for (list, want) in info.split("; ").zip([edge, flare]) {
        let inner = list.rsplit_once('(').unwrap().1.trim_end_matches(')');
        let names: Vec<&str> = inner.split(", ").map(|m| m.split(' ').next().unwrap()).collect();
        assert_eq!(names, ["chord", "b1", "b2"], "{info}");
        let sum: f64 = inner.split(", ").map(|m| m.split(' ').nth(1).unwrap().parse::<f64>().unwrap()).sum();
        assert!((sum - want).abs() < 0.2, "{sum} vs {want}: {info}");
    }
    let (doc, model, id) = weld_k_joint(None, serde_json::json!({"sides": "both"}));
    let both = total_of(&joint_welds(&model, id), K::Fillet);
    assert!((both - 2.0 * edge).abs() < 1e-6, "{both} vs {edge}");
    let checks = plate_checks(&doc, &model, id);
    let want = format!("Weld runs: {} mm of 6 mm fillet", round(both));
    assert!(checks.iter().any(|c| c.text.starts_with(&want)), "{want} in {checks:?}");
}

/// A member welded under 1 mm on a welded-only plate (the prototype's test): an error under
/// Enforce, a warning under Warn only and without a set, named as the other checks name members.
/// The K joint's layout welds every member (each has an edge run, and a flare or a packer fillet
/// under its overhang), so with flats only it still flags none, under Enforce too.
#[test]
fn welded_only_flags_a_member_with_no_weld() {
    use crate::joint_plate::{Check, Level, no_weld_checks};
    use crate::joint_rules::Mode;
    let members = [("chord", 702.8), ("b1", 0.99), ("b2", f64::NAN), ("b3", 1.0)];
    for (mode, level) in [(Some(Mode::Enforce), Level::Error), (Some(Mode::Warn), Level::Warn), (None, Level::Warn)] {
        let want: Vec<Check> = ["b1", "b2"].iter().map(|m| Check::new(level, format!("{m} has no weld: the plate doesn't reach its face"))).collect();
        assert_eq!(no_weld_checks(members, mode), want, "{mode:?}");
    }
    for extra in [serde_json::json!({"weld": {"overhang": "none"}}), eurocode_welds("enforce", serde_json::json!({"weld": {"overhang": "none"}}))] {
        let (doc, model, id) = weld_k_joint(None, extra.clone());
        assert_eq!(error_of(&model, id), "", "{extra}");
        assert!(!plate_checks(&doc, &model, id).iter().any(|c| c.text.contains("has no weld")), "{extra}");
    }
}

/// The leg's hard limits under every set (2 mm ≤ z ≤ t, an error that fails the rebuild); EN's
/// a ≥ 3 mm (z ≥ 4.29) as a limit: an error under Enforce citing 4.5.2, met at 4.3 (throat 3.01).
#[test]
fn fillet_leg_limits_follow_the_set() {
    use crate::joint_plate::Level;
    let leg = |rules: Option<&str>, z: f64| {
        let weld = serde_json::json!({"weld": {"leg": z.to_string()}});
        let extra = rules.map_or(weld.clone(), |mode| eurocode_welds(mode, weld));
        let (doc, model, id) = weld_k_joint(None, extra);
        (plate_checks(&doc, &model, id), error_of(&model, id))
    };
    // None: over the plate (t 10) and under 2 mm are errors; 3 mm is fine.
    for (z, text) in [
        (11.0, "fillet leg 11 mm is over the plate's thickness 10 mm; make it at most 10 mm"),
        (1.5, "fillet leg 1.5 mm is under 2 mm; make it at least 2 mm"),
    ] {
        let (checks, error) = leg(None, z);
        assert!(checks.iter().any(|c| c.level == Level::Error && c.text == text && c.clause.is_none()), "{checks:?}");
        assert_eq!(error, text);
    }
    let (checks, error) = leg(None, 3.0);
    assert!(checks.iter().all(|c| c.level == Level::Info || is_weld_check(&c.text)), "{checks:?}");
    assert_eq!(error, "");
    // Eurocode: 4 mm gives a throat of 2.8, under 3.
    let (checks, error) = leg(Some("enforce"), 4.0);
    let text = "fillet leg 4 mm: throat 2.8 mm is under 3 mm (EN 1993-1-8 4.5.2); make the leg at least 4.29 mm";
    let c = checks.iter().find(|c| c.text == text).unwrap_or_else(|| panic!("{checks:?}"));
    assert_eq!((c.level, c.clause.as_deref(), c.edition.as_deref()), (Level::Error, Some("EN 1993-1-8 4.5.2"), Some("EN 1993-1-8:2005")));
    assert!(error.contains(&format!("{text}: edit the plate, or switch to Warn only")), "{error}");
    let (checks, _) = leg(Some("warn"), 4.0);
    assert!(checks.iter().any(|c| c.level == Level::Warn && c.text == text), "{checks:?}");
    let (checks, error) = leg(Some("enforce"), 4.3);
    let ok = checks.iter().find(|c| c.text == "fillet leg 4.3 mm: throat 3.01 mm ≥ 3 mm").unwrap_or_else(|| panic!("{checks:?}"));
    assert_eq!(ok.level, Level::Ok);
    assert_eq!(error, "");
    // The hard limit holds under Eurocode too, and fails with its own fix.
    let (_, error) = leg(Some("warn"), 11.0);
    assert_eq!(error, "fillet leg 11 mm is over the plate's thickness 10 mm; make it at most 10 mm");
}

/// Thin plates (Important 2 of the review): the leg's floor is min(2 mm, t), so a 1.5 mm plate's
/// default leg (1.5 mm) builds and only a leg under its thickness fails, saying so; under EN, a
/// plate too thin for a 3 mm throat gets the plate thickness it needs as its fix, not a leg
/// over the plate.
#[test]
fn thin_plates_get_fixes_they_can_apply() {
    use crate::joint_plate::Level;
    let (doc, model, id) = weld_k_joint(None, serde_json::json!({"thickness": "1.5"}));
    assert_eq!(error_of(&model, id), "");
    assert!(plate_checks(&doc, &model, id).iter().all(|c| c.level == Level::Info || is_weld_check(&c.text)));
    assert!(joint_welds(&model, id).iter().filter(|w| w.kind == crate::joint_plate::JointWeldKind::Fillet).all(|w| w.size == Some(1.5)));
    let (_, model, id) = weld_k_joint(None, serde_json::json!({"thickness": "1.5", "weld": {"leg": "1"}}));
    assert_eq!(error_of(&model, id), "fillet leg 1 mm must be the plate's thickness 1.5 mm on a plate under 2 mm thick; make it 1.5 mm");
    // EN on a 4 mm plate: its default leg, 4 mm, can't reach 4.29 mm.
    let (doc, model, id) = weld_k_joint(None, eurocode_welds("enforce", serde_json::json!({"thickness": "4"})));
    let text = "fillet leg 4 mm: throat 2.8 mm is under 3 mm (EN 1993-1-8 4.5.2); the leg can't be more than the plate's 4 mm: it needs a plate at least 4.29 mm thick, or a bevel";
    let c = plate_checks(&doc, &model, id).into_iter().find(|c| c.text.starts_with("fillet leg ")).expect("the throat check");
    assert_eq!((c.level, c.text.as_str()), (Level::Error, text));
    assert!(error_of(&model, id).contains("edit the plate, or switch to Warn only"));
}

/// A 40 mm plate with a 40 mm leg: runs must be max(30, 6 × 28) = 168 mm, longer than any of the
/// K joint's; a warning in every mode, so it builds under Enforce. The 6 mm default has none.
#[test]
fn a_short_run_warns_under_en() {
    use crate::joint_plate::Level;
    let extra = eurocode_welds("enforce", serde_json::json!({"thickness": "40", "weld": {"leg": "40"}}));
    let (doc, model, id) = weld_k_joint(None, extra);
    assert_eq!(error_of(&model, id), "");
    let checks = plate_checks(&doc, &model, id);
    let short: Vec<_> = checks.iter().filter(|c| c.text.starts_with("the shortest weld run, ")).collect();
    let [c] = short[..] else { panic!("{checks:?}") };
    assert_eq!((c.level, c.clause.as_deref()), (Level::Warn, Some("EN 1993-1-8 4.5.1")));
    let shortest = joint_welds(&model, id).iter().filter(|w| !w.hidden).map(|w| w.length).fold(f64::INFINITY, f64::min);
    let want = format!(
        "the shortest weld run, {} mm, is under max(30 mm, 6a) = 168 mm (EN 1993-1-8 4.5.1); it shouldn't be counted as carrying load",
        crate::frame::short((shortest * 10.0).round() / 10.0)
    );
    assert_eq!(c.text, want);
    let checks = weld_checks_of(eurocode_welds("enforce", serde_json::json!({})));
    assert!(!checks.iter().any(|c| c.text.starts_with("the shortest weld run")), "{checks:?}");
}

/// Ruling 9: s = 8, z = 6 on 5 mm walls (r = 2.4 × 5 = 12) reaches 2 mm from the edge: a warning
/// citing EN 10219-2 Table 3, under Enforce too; s = 18 keeps the toe on the flat.
#[test]
fn the_toe_warns_onto_the_corner_radius() {
    use crate::joint_plate::Level;
    let toe = |s: &str| {
        let (doc, model, id) = weld_k_joint(None, eurocode_welds("enforce", serde_json::json!({"setback": s})));
        assert_eq!(error_of(&model, id), "");
        plate_checks(&doc, &model, id).into_iter().filter(|c| c.text.starts_with("the fillet's toe")).collect::<Vec<_>>()
    };
    let got = toe("8");
    let [c] = &got[..] else { panic!("{got:?}") };
    let text =
        "the fillet's toe reaches 2 mm from the tube's edge, onto its corner radius (up to 12 mm); set-back s ≥ z + 12 mm keeps it on the flat";
    assert_eq!((c.level, c.text.as_str(), c.clause.as_deref()), (Level::Warn, text, Some("EN 10219-2 Table 3")));
    assert_eq!(c.confidence, Some(crate::joint_rules::Confidence::Checked));
    assert!(toe("18").is_empty());
}

/// ISO 9692-1 ref 1.9.1's ranges: β 30° is an error under Enforce (the rebuild fails), 45° is
/// within 35–60°; the Unconfirmed note is there with every bevel under Eurocode, and a bevel has no
/// fillet checks.
#[test]
fn bevel_limits_cite_iso_9692_1() {
    use crate::joint_plate::Level;
    use crate::joint_rules::Confidence;
    let bevel = |degrees: f64| {
        let weld = serde_json::json!({"weld": {"prep": "bevel_top", "angle": format!("{degrees} deg")}});
        let (doc, model, id) = weld_k_joint(None, eurocode_welds("enforce", weld));
        (plate_checks(&doc, &model, id), error_of(&model, id))
    };
    let iso = Some("ISO 9692-1 ref 1.9.1");
    let note = "ISO 9692-1 ref 1.9.1 is the nearest reference; a plate laid flat on a tube face isn't in its public part";
    let (steep, error) = bevel(30.0);
    let text = "bevel angle 30° is under 35° (ISO 9692-1 ref 1.9.1); make it at least 35°";
    let c = steep.iter().find(|c| c.text == text).unwrap_or_else(|| panic!("{steep:?}"));
    assert_eq!((c.level, c.clause.as_deref(), c.edition.as_deref()), (Level::Error, iso, Some("ISO 9692-1:2013")));
    assert!(error.contains(text), "{error}");
    let (ok, error) = bevel(45.0);
    assert_eq!(error, "");
    for t in ["plate thickness 10 mm is within 3 mm–10 mm", "bevel angle 45° is within 35°–60°", "bevel land 2 mm is within 1 mm–2 mm"] {
        assert!(ok.iter().any(|c| c.level == Level::Ok && c.text == t && c.clause.as_deref() == iso), "{t} in {ok:?}");
    }
    for checks in [steep, ok] {
        let n = checks.iter().find(|c| c.text == note).unwrap_or_else(|| panic!("{checks:?}"));
        assert_eq!((n.level, n.clause.as_deref(), n.confidence), (Level::Info, iso, Some(Confidence::Unconfirmed)));
        assert!(!checks.iter().any(|c| c.text.starts_with("fillet") || c.text.starts_with("the fillet's toe")), "{checks:?}");
    }
    // A 12 mm plate is past the plates it covers.
    let checks = weld_checks_of(eurocode_welds("warn", serde_json::json!({"thickness": "12", "weld": {"prep": "bevel_top"}})));
    let t = "plate thickness 12 mm is over 10 mm (ISO 9692-1 ref 1.9.1); use a square edge (fillet weld) or a thinner plate";
    assert!(checks.iter().any(|c| c.level == Level::Warn && c.text == t), "{checks:?}");
}

/// The flare throat under EN: AISC's 5/8 R (GMAW) or 5/16 R (SMAW) with R = 2 × the 5 mm wall,
/// shown as a guide with EN's note, on each member with a flare; none with flats only.
#[test]
fn flare_guide_under_en() {
    use crate::joint_plate::Level;
    let note = "EN 1993-1-8 Figure 7.5 gives no formula: the throat a is the weld's depth into the groove; the AISC value is a guide only";
    for (process, guide) in [("gmaw", "5/8 R = 6.25 mm"), ("smaw", "5/16 R = 3.125 mm")] {
        let checks = weld_checks_of(eurocode_welds("warn", serde_json::json!({"weld": {"process": process}})));
        let flares: Vec<_> = checks.iter().filter(|c| c.text.starts_with("flare-bevel weld along ")).collect();
        assert_eq!(flares.len(), 3, "{checks:?}");
        let want = format!("flare-bevel weld along chord: throat {guide}, R = 2 × its 5 mm wall (AISC 360-22 Table J2.2). {note}");
        assert_eq!(flares[0].text, want);
        for c in flares {
            let cite = (c.level, c.clause.as_deref(), c.edition.as_deref());
            assert_eq!(cite, (Level::Info, Some("EN 1993-1-8 4.3.6, 7.3.1(7), Figure 7.5"), Some("EN 1993-1-8:2005")), "{c:?}");
        }
    }
    let checks = weld_checks_of(eurocode_welds("warn", serde_json::json!({"weld": {"overhang": "none"}})));
    assert!(!checks.iter().any(|c| c.text.starts_with("flare-bevel")), "{checks:?}");
}

/// Flats only on unpacked members leaves the laps open: one warning (ISO 12944-3:2017 5.3), a
/// warning in every mode; none with flares.
#[test]
fn painted_laps_open_warn() {
    use crate::joint_plate::Level;
    let text = "the plate-to-tube laps are open along the tube edges; lap joints should be sealed by continuous welds against crevice corrosion";
    let open = |c: &crate::joint_plate::Check| c.text == text;
    let (doc, model, id) = weld_k_joint(None, eurocode_welds("enforce", serde_json::json!({"weld": {"overhang": "none"}})));
    assert_eq!(error_of(&model, id), "");
    let checks = plate_checks(&doc, &model, id);
    let c = checks.iter().find(|c| open(c)).unwrap_or_else(|| panic!("{checks:?}"));
    assert_eq!((c.level, c.clause.as_deref(), c.edition.as_deref()), (Level::Warn, Some("ISO 12944-3 5.3"), Some("ISO 12944-3:2017")));
    assert_eq!(checks.iter().filter(|c| open(c)).count(), 1);
    assert!(!weld_checks_of(eurocode_welds("warn", serde_json::json!({}))).iter().any(open));
}

/// The galvanizers' vents by each member's own sealed area, switching exactly at 10,000, 100,000
/// and 250,000 mm²; laps left open warn to seal or gap instead, except on packed members (ruling
/// 10).
#[test]
fn galvanized_vents_follow_the_overlap_area() {
    use crate::joint_plate::{Level, galvanizing_vents as vents};
    let (two, four, more) = ("2 vent holes Ø12+ (or 2 × 25 mm gaps)", "4 vent holes Ø12+", "Ø20+ corner holes plus more along the overlap");
    for (area, want) in [
        (10_000.0, None),
        (10_000.1, Some(two)),
        (100_000.0, Some(two)),
        (100_000.1, Some(four)),
        (250_000.0, Some(four)),
        (250_000.1, Some(more)),
        (f64::NAN, Some(more)),
    ] {
        assert_eq!(vents(area), want, "{area}");
    }
    let area_of =
        |c: &crate::joint_plate::Check| -> f64 { c.text.trim_start_matches("galvanizing: ").split_once(" mm² ").unwrap().0.parse().unwrap() };
    // On the K joint every member's lap is 10,000–100,000 mm².
    let galvanized = || serde_json::json!({"weld": {"finish": "galvanized"}});
    let checks = weld_checks_of(eurocode_welds("enforce", galvanized()));
    let galv: Vec<_> = checks.iter().filter(|c| c.text.starts_with("galvanizing: ")).collect();
    assert_eq!(galv.len(), 3, "{checks:?}");
    for (c, line) in galv.iter().zip(["chord", "b1", "b2"]) {
        assert_eq!(
            (c.level, c.clause.as_deref(), c.edition.as_deref()),
            (Level::Warn, Some("GAA Design Manual T1, UK galvanizers on ISO 14713-2 (secondary)"), None),
            "{c:?}"
        );
        let area = area_of(c);
        assert!(area > 10_000.0 && area <= 100_000.0, "{c:?}");
        assert!(c.text.ends_with(&format!(" mm² sealed lap on {line} needs {two}, or a 2.5 mm gap")), "{c:?}");
    }
    // A brace reaching 120 mm is small enough to seal.
    let (doc, model, id) = weld_k_joint_reach(1, "120", eurocode_welds("warn", galvanized()));
    let checks = plate_checks(&doc, &model, id);
    let c = checks.iter().find(|c| c.text.contains("sealed lap on b1")).unwrap_or_else(|| panic!("{checks:?}"));
    assert!(area_of(c) <= 10_000.0, "{c:?}");
    assert_eq!(c.level, Level::Ok);
    assert!(c.text.ends_with(" mm² sealed lap on b1, small enough to seal fully"), "{c:?}");
    // Flats only: each unpacked member's laps are open, and no vents are worked out.
    let flats = || serde_json::json!({"weld": {"finish": "galvanized", "overhang": "none"}});
    let checks = weld_checks_of(eurocode_welds("warn", flats()));
    let open = |line: &str| {
        format!(
            "galvanizing: the laps on {line} are open along the tube's edges; seal-weld them or keep a gap of at least 2.5 mm so acid can't be trapped"
        )
    };
    for line in ["chord", "b1", "b2"] {
        assert!(checks.iter().any(|c| c.level == Level::Warn && c.text == open(line)), "{line}: {checks:?}");
    }
    assert!(!checks.iter().any(|c| c.text.contains("vent")), "{checks:?}");
    // Packed 80 mm braces seal their laps with the packer fillets.
    let (doc, model, id) = weld_k_joint(Some((shs("SHS 80x80x5"), "XY")), eurocode_welds("warn", flats()));
    let checks = plate_checks(&doc, &model, id);
    for line in ["b1", "b2"] {
        assert!(!checks.iter().any(|c| c.text == open(line)), "{line}: {checks:?}");
        assert!(checks.iter().any(|c| c.text.contains(&format!("sealed lap on {line}"))), "{line}: {checks:?}");
    }
}

/// P3 edges need the top edge chamfered at least 2 mm (ISO 8501-3 Table 1): an error under
/// Enforce without one, met with 2 mm.
#[test]
fn p3_needs_a_2_mm_top_chamfer() {
    use crate::joint_plate::Level;
    let p3 = |chamfer: f64| {
        let mut extra = eurocode_welds("enforce", serde_json::json!({"weld": {"top_chamfer": chamfer.to_string()}}));
        extra["rules"]["edge_grade"] = "p3".into();
        let (doc, model, id) = weld_k_joint(None, extra);
        let c = plate_checks(&doc, &model, id).into_iter().find(|c| c.clause.as_deref() == Some("ISO 8501-3 Table 1")).expect("the P3 check");
        (c, error_of(&model, id))
    };
    let (c, error) = p3(0.0);
    let text = "top edge chamfer 0 mm is under 2 mm for edge grade P3, edges rounded to a radius of at least 2 mm (ISO 8501-3 Table 1); make it at least 2 mm";
    assert_eq!((c.level, c.text.as_str()), (Level::Error, text));
    assert!(error.contains(text), "{error}");
    let (c, error) = p3(2.0);
    assert_eq!((c.level, c.text.as_str()), (Level::Ok, "top edge chamfer 2 mm ≥ 2 mm for edge grade P3"));
    assert_eq!(error, "");
    // A third of a 5 mm plate can't reach 2 mm: the fix is a plate at least 6 mm thick.
    let mut extra = eurocode_welds("enforce", serde_json::json!({"thickness": "5", "weld": {"top_chamfer": "1"}}));
    extra["rules"]["edge_grade"] = "p3".into();
    let (doc, model, id) = weld_k_joint(None, extra);
    let c = plate_checks(&doc, &model, id).into_iter().find(|c| c.clause.as_deref() == Some("ISO 8501-3 Table 1")).expect("the P3 check");
    let text = "top edge chamfer 1 mm is under 2 mm for edge grade P3, edges rounded to a radius of at least 2 mm (ISO 8501-3 Table 1); the chamfer can't be more than a third of the plate's 5 mm: it needs a plate at least 6 mm thick";
    assert_eq!((c.level, c.text.as_str()), (Level::Error, text));
}

/// Without a rule set a plate with a 3 mm leg gets no EN throat check, no flare one, and a steep
/// bevel no ISO 9692-1 one: only its run lengths, and what holds under every set (ruling 9), all
/// warnings: its toe on the tube's corner radius, and its finish, the acid an open galvanized lap
/// traps or the crevice a painted one leaves.
#[test]
fn no_rule_set_checks_the_toe_and_finish_only() {
    use crate::joint_plate::Level;
    let warned = |finish: &str| -> Vec<String> {
        let checks = weld_checks_of(serde_json::json!({"setback": "0", "weld": {"leg": "3", "overhang": "none", "finish": finish}}));
        assert!(checks.iter().any(|c| c.text.starts_with("Weld runs: ")), "{checks:?}");
        assert!(checks.iter().all(|c| !c.text.contains("throat") && !c.text.contains("flare")), "{checks:?}");
        assert!(checks.iter().all(|c| matches!(c.level, Level::Info | Level::Warn)), "{checks:?}");
        checks.into_iter().filter(|c| c.level == Level::Warn).map(|c| c.text).collect()
    };
    let acid = warned("galvanized");
    assert!(acid.iter().any(|t| t.starts_with("the fillet's toe reaches 0 mm ")), "{acid:?}");
    assert!(acid.iter().any(|t| t.starts_with("galvanizing: the laps on b1 are open along the tube's edges")), "{acid:?}");
    let crevice = warned("paint");
    assert!(crevice.iter().any(|t| t.starts_with("the plate-to-tube laps are open along the tube edges")), "{crevice:?}");
    let bevel = weld_checks_of(serde_json::json!({"weld": {"prep": "bevel_top", "angle": "0.3 rad"}}));
    assert!(bevel.iter().all(|c| !c.text.contains("bevel angle") && !c.text.contains("toe")), "{bevel:?}");
}

/// Braces 184 mm long under a plate reaching 260 mm: their holes stop short of their ends, so each
/// is drilled through both walls and the plate builds.
#[test]
fn holes_stop_at_a_short_members_end() {
    let lines = vec![("chord", (-500.0, 0.0), (500.0, 0.0)), ("b1", (0.0, 0.0), (130.0, 130.0)), ("b2", (0.0, 0.0), (-130.0, 130.0))];
    let design = |extra| joint_design(&[(shs("SHS 100x100x5"), "XY", lines.clone())], &["chord", "b1", "b2"], extra);
    let (_, base, base_id) = design(serde_json::json!({}));
    let (_, model, id) = design(serde_json::json!({"lines": "one"}));
    assert_eq!(error_of(&model, id), "");
    let n = plate_holes(&base, base_id, &model, id, 22.0);
    let want = n * 2.0 * PI * 11.0 * 11.0 * 5.0;
    let lost = member_loss(&base, &model);
    assert!((lost - want).abs() <= 1e-6 * want, "{lost} vs {want}");
}

/// The members' own hole size says where their holes may sit, not the plate's. On SHS 100, lines 70
/// apart take 10 mm bores under the plate's 22 mm holes, which alone wouldn't fit the flat. On a
/// 40 mm oak bar, lines 24 apart under 10 mm holes don't take 30 mm bores, which would break out
/// of its sides. A bore as wide as the flat leaves each member without holes, as a plate hole does.
#[test]
fn the_member_hole_sets_where_holes_sit() {
    let two = |gauge: &str, edge: &str, plate: &str, member: Option<&str>| {
        let mut e = serde_json::json!({"lines": "two", "gauge": gauge, "hole_diameter": plate, "edge_distance": edge, "reach": "400"});
        if let Some(m) = member {
            e["member_hole_diameter"] = m.into();
        }
        e
    };
    let bare = |(doc, model, id): &(crate::Document, crate::Model, u64)| {
        assert_eq!(error_of(model, *id), "");
        plate_checks(doc, model, *id).iter().filter(|c| c.text.contains("oles fit on ") || c.text.starts_with("Can't fit a hole on ")).count()
    };
    assert_eq!(bare(&k_joint(None, (0.0, 0.0), two("70", "14", "22", None))), 3);
    assert_eq!(bare(&k_joint(None, (0.0, 0.0), two("70", "14", "22", Some("10")))), 0);
    let bar = serde_json::json!({"source": "library", "profile": {"kind": "bar", "width": "40", "height": "40"}});
    let oak = |extra| oak_design(vec![(bar.clone(), "XY", k_lines().to_vec())], &TIMBER, extra);
    assert_eq!(bare(&oak(two("24", "7", "10", None))), 0);
    assert_eq!(bare(&oak(two("24", "7", "10", Some("30")))), 3);
    let mut wide = two("70", "14", "22", Some("90"));
    wide["pitch"] = "100".into();
    assert_eq!(bare(&k_joint(None, (0.0, 0.0), wide)), 3);
}

/// Built-in set `set` in `mode` with bolt `bolt`, the set's own default grade and steel, for the
/// K joint.
fn set_rules(set: crate::joint_rules::Set, mode: &str, bolt: &str) -> serde_json::Value {
    use crate::joint_rules::{BoltGrade, SteelGrade, snapshot};
    serde_json::json!({"snapshot": snapshot(set).unwrap(), "mode": mode, "preset": "custom", "bolt": bolt,
        "bolt_grade": BoltGrade::default_for(set), "exc": "exc2", "edge_grade": "p1", "holes": "drilled", "exposed": true,
        "steel": SteelGrade::default_for(set)})
}

/// The K joint (plate 10 on SHS 100×100×5) with one hole line of `bolt` under `set` in `mode`:
/// its normal hole, edge 35, pitch `pitch`, end clearance 35, set-back 20 (the fillet's toe on
/// the flat).
fn set_k_joint(set: crate::joint_rules::Set, mode: &str, bolt: &str, pitch: &str) -> serde_json::Value {
    let hole = crate::joint_rules::snapshot(set).unwrap().hole(bolt).unwrap();
    serde_json::json!({"lines": "one", "hole_diameter": crate::frame::short(hole), "edge_distance": "35", "pitch": pitch,
        "end_clearance": "35", "setback": "20", "rules": set_rules(set, mode, bolt)})
}

/// Review Focus 1: an AISC plate at the Minimum preset (two lines, Enforce) passes its own checks
/// for M20 (Table J3.4M's 26 mm edge, 2⅔ d = 53.4 mm pitch and gauge) and for 3/4 in (Table J3.4's
/// 1 in edge, the 13/16 in hole): every check is met or an Info, the end clearance an unconfirmed
/// one, and the texts use d and the table rows.
#[test]
fn aisc_minimum_preset_plate_passes() {
    use crate::joint_plate::Level;
    use crate::joint_rules::{EdgeCut, Preset, Set, preset, snapshot};
    let s = snapshot(Set::Aisc).unwrap();
    let mm = crate::frame::short;
    for (bolt, texts) in [
        (
            "M20",
            [
                "hole 22 mm = M20 + 2 mm",
                "edge distance 26 mm ≥ Table J3.4M's 26 mm for M20",
                "pitch 53.4 mm ≥ 2.67 d = 53.4 mm",
                "gauge 53.4 mm ≥ 2.67 d = 53.4 mm",
            ],
        ),
        (
            "3/4 in",
            [
                "hole 20.6375 mm = 3/4 in + 1.5875 mm",
                "edge distance 25.4 mm ≥ Table J3.4's 25.4 mm for 3/4 in",
                "pitch 50.8 mm ≥ 2.67 d = 50.8 mm",
                "gauge 50.8 mm ≥ 2.67 d = 50.8 mm",
            ],
        ),
    ] {
        let row = s.bolt(bolt).unwrap();
        let sp = preset(&s, row, Preset::Minimum, false, EdgeCut::Sheared).unwrap();
        let mut extra = set_k_joint(Set::Aisc, "enforce", bolt, &mm(sp.pitch));
        for (k, v) in [
            ("lines", "two".into()),
            ("hole_diameter", mm(row.hole.value)),
            ("edge_distance", mm(sp.edge)),
            ("gauge", mm(sp.gauge)),
            ("end_clearance", mm(sp.end)),
        ] {
            extra[k] = v.into();
        }
        // A 160 mm chord: two lines at the Minimum gauge keep the edge distance on it (on SHS 100
        // they can't), so every member has holes, as Enforce asks; the set-back keeps the weld's
        // toe off its corner radius.
        let chord = vec![("chord", (-500.0, 0.0), (500.0, 0.0))];
        let braces = vec![("b1", (0.0, 0.0), (400.0, 400.0)), ("b2", (0.0, 0.0), (-400.0, 400.0))];
        let frame = [(shs("SHS 160x160x6.3"), "XY", chord), (shs("SHS 100x100x5"), "XY", braces)];
        extra["reach"] = "360".into();
        extra["setback"] = "25".into();
        let (doc, model, id) = joint_design(&frame, &["chord", "b1", "b2"], extra);
        assert_eq!(error_of(&model, id), "", "{bolt}");
        assert!(!joint_plate_bodies(&model, id).is_empty());
        let checks = plate_checks(&doc, &model, id);
        assert_eq!(checks[0].text, "AISC rules, AISC 360-22 + AWS D1.1:2025 (draft: not yet signed off against the standards)");
        assert!(checks.iter().all(|c| matches!(c.level, Level::Ok | Level::Info)), "{bolt}: {checks:?}");
        for t in texts {
            assert!(checks.iter().any(|c| c.level == Level::Ok && c.text == t), "{t} in {checks:?}");
        }
        let end = checks.iter().find(|c| c.text.starts_with("end clearance")).unwrap();
        assert_eq!((end.level, end.confidence), (Level::Info, Some(crate::joint_rules::Confidence::Unconfirmed)), "{end:?}");
        // A tabulated edge cites its table; the spacings cite J3.4.
        let edge = checks.iter().find(|c| c.text.starts_with("edge distance") && c.text.contains("Table")).unwrap();
        assert!(edge.clause.as_deref().unwrap().starts_with("AISC 360-22 Table J3.4"), "{edge:?}");
        assert!(!checks.iter().any(|c| c.text.contains("d₀")), "{checks:?}");
    }
    // 7/8 in's 28.575 mm is held at 28.6 mm, as the preset stores it: the text shows both.
    let mut extra = set_k_joint(Set::Aisc, "warn", "7/8 in", "65");
    extra["edge_distance"] = "28.58".into();
    let checks = k_joint_rule_checks(extra);
    let text = "edge distance 28.58 mm is under Table J3.4's 28.575 mm for 7/8 in → 28.6 mm (AISC 360-22 Table J3.4); make it at least 28.6 mm";
    assert!(checks.contains(&(Level::Warn, text.into(), "AISC 360-22 Table J3.4".into())), "{checks:?}");
}

/// The default fillet leg follows the set: under AISC a 6 mm plate takes J2.2b's 6 − 2 = 4 mm,
/// so leaving the leg out never breaks it; under Eurocode it stays min(6 mm, t) = 6 mm.
#[test]
fn default_leg_follows_the_set() {
    use crate::joint_plate::Level;
    use crate::joint_rules::Set;
    for (set, want) in
        [(Set::Aisc, "fillet leg 4 mm ≤ 6 − 2 = 4 mm along the plate's edge"), (Set::Eurocode, "fillet leg 6 mm: throat 4.2 mm ≥ 3 mm")]
    {
        let mut extra = set_k_joint(set, "enforce", "M20", "65");
        // Room for the 35 mm edge distance on the chord's centre line: Enforce refuses a member without holes.
        extra["setback"] = "10".into();
        extra["thickness"] = "6".into();
        let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
        assert_eq!(error_of(&model, id), "", "{set:?}");
        assert!(!joint_plate_bodies(&model, id).is_empty(), "{set:?}");
        let checks = plate_checks(&doc, &model, id);
        assert!(checks.iter().any(|c| c.level == Level::Ok && c.text == want), "{want} in {checks:?}");
        assert!(!checks.iter().any(|c| c.level == Level::Error), "{checks:?}");
    }
}

/// AS 4100 9.5.2: an M20 edge distance of 32 mm breaks 1.75 d = 35 for sheared edges, and passes
/// 1.5 d (machine-cut) and 1.25 d (rolled); each check names the cutting.
#[test]
fn as_edge_distance_follows_the_cutting() {
    use crate::joint_plate::Level;
    use crate::joint_rules::Set;
    let clause = "AS 4100 9.5.2".to_string();
    for (cut, want) in [
        (
            "sheared",
            (Level::Warn, "edge distance 32 mm is under 1.75 d = 35 mm for sheared or hand flame-cut edges (AS 4100 9.5.2); make it at least 35 mm"),
        ),
        ("machine", (Level::Ok, "edge distance 32 mm ≥ 1.5 d = 30 mm for machine flame-cut, sawn or planed edges")),
        ("rolled", (Level::Ok, "edge distance 32 mm ≥ 1.25 d = 25 mm for rolled edges")),
    ] {
        let mut extra = set_k_joint(Set::As, "warn", "M20", "65");
        extra["edge_distance"] = "32".into();
        extra["rules"]["edge_cut"] = cut.into();
        let checks = k_joint_rule_checks(extra);
        assert!(checks.contains(&(want.0, want.1.to_string(), clause.clone())), "{cut}: {checks:?}");
        assert!(checks.iter().any(|c| c.1 == "edge distance 32 mm ≤ min(12t, 150) = 60 mm for t = 5 mm"), "{checks:?}");
    }
}

/// An unconfirmed limit (AISC's end distance, the edge rule applied to the member's end) is an
/// Info saying so, never a break: an end clearance of 5 mm builds under Enforce.
#[test]
fn unconfirmed_limits_are_info_only() {
    use crate::joint_plate::Level;
    use crate::joint_rules::{Confidence, Set};
    let mut extra = set_k_joint(Set::Aisc, "enforce", "M20", "65");
    // Room for the 35 mm edge distance on the chord's centre line: Enforce refuses a member without holes.
    extra["setback"] = "10".into();
    extra["end_clearance"] = "5".into();
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
    assert_eq!(error_of(&model, id), "");
    assert!(!joint_plate_bodies(&model, id).is_empty());
    let checks = plate_checks(&doc, &model, id);
    let end = checks.iter().find(|c| c.text.starts_with("end clearance")).unwrap_or_else(|| panic!("{checks:?}"));
    let text = "end clearance 5 mm is under Table J3.4M's 26 mm for M20 (AISC 360-22 Table J3.4M, unconfirmed: check by hand)";
    assert_eq!((end.level, end.text.as_str(), end.confidence), (Level::Info, text, Some(Confidence::Unconfirmed)));
    assert!(checks.iter().filter(|c| c.confidence == Some(Confidence::Unconfirmed)).all(|c| c.level == Level::Info), "{checks:?}");
}

/// Review Focus 4: AISC on SHS 50×50×3 with a 10 mm plate. Table J2.4's least leg comes from the
/// thinner part (3 mm: 3 mm), J2.2b's greatest from the plate's edge (10 − 2 = 8 mm), each an error
/// under Enforce; the flare's throat is AISC's rule, and R = 6 mm under 10 warns it is a
/// reinforcing fillet only.
#[test]
fn aisc_weld_limits_follow_the_thinner_part() {
    use crate::joint_plate::Level;
    use crate::joint_rules::Set;
    let thin =
        serde_json::json!({"source": "library", "profile": {"kind": "rect_tube", "width": "50", "height": "50", "wall": "3", "outer_radius": "6"}});
    let lines = vec![("chord", (-500.0, 0.0), (500.0, 0.0)), ("b1", (0.0, 0.0), (300.0, 300.0)), ("b2", (0.0, 0.0), (-300.0, 300.0))];
    let plate = |leg: &str| {
        let extra = serde_json::json!({"setback": "10", "weld": {"leg": leg}, "rules": set_rules(Set::Aisc, "enforce", "M20")});
        let (doc, model, id) = joint_design(&[(thin.clone(), "XY", lines.clone())], &["chord", "b1", "b2"], extra);
        (plate_checks(&doc, &model, id), error_of(&model, id))
    };
    let (checks, error) = plate("6");
    assert_eq!(error, "");
    for (level, text, clause) in [
        (Level::Ok, "fillet leg 6 mm ≥ 3 mm for a thinner part of 3 mm at chord", "AISC 360-22 Table J2.4"),
        (Level::Ok, "fillet leg 6 mm ≤ 10 − 2 = 8 mm along the plate's edge", "AISC 360-22 J2.2b"),
        (Level::Info, "flare-bevel weld along chord: throat 5/8 R = 3.75 mm, R = 2 × its 3 mm wall", "AISC 360-22 Table J2.2"),
        (
            Level::Warn,
            "flare-bevel weld along chord: R = 6 mm is under 10 mm, so it is a reinforcing fillet only, not counted as carrying load",
            "AISC 360-22 J2.1a",
        ),
    ] {
        assert!(checks.iter().any(|c| c.level == level && c.text == text && c.clause.as_deref() == Some(clause)), "{text} in {checks:?}");
    }
    assert!(!checks.iter().any(|c| c.text.contains("EN 1993-1-8")), "{checks:?}");
    let over = "fillet leg 9 mm is over 10 − 2 = 8 mm along the plate's edge (AISC 360-22 J2.2b); make it at most 8 mm";
    let (checks, error) = plate("9");
    assert!(checks.iter().any(|c| c.level == Level::Error && c.text == over), "{checks:?}");
    assert!(error.contains(over), "{error}");
    let under = "fillet leg 2 mm is under 3 mm for a thinner part of 3 mm at chord (AISC 360-22 Table J2.4); make the leg at least 3 mm";
    let (checks, error) = plate("2");
    assert!(checks.iter().any(|c| c.level == Level::Error && c.text == under), "{checks:?}");
    assert!(error.contains(under), "{error}");
    // A 6.5 mm plate on 8 mm walls: J2.4 asks 5 mm and J2.2b allows 4.5 mm, so no leg meets both;
    // both checks say so instead of "at least 5" against "at most 4.5".
    let thick =
        serde_json::json!({"source": "library", "profile": {"kind": "rect_tube", "width": "50", "height": "50", "wall": "8", "outer_radius": "16"}});
    let extra = serde_json::json!({"thickness": "6.5", "setback": "10", "weld": {"leg": "4.7"}, "rules": set_rules(Set::Aisc, "enforce", "M20")});
    let (doc, model, id) = joint_design(&[(thick, "XY", lines.clone())], &["chord", "b1", "b2"], extra);
    let checks = plate_checks(&doc, &model, id);
    let clash = "AISC 360-22 J2.2b's 4.5 mm along this plate's edge is under AISC 360-22 Table J2.4's 5 mm: use a bevel or a thicker plate";
    for text in [
        format!("fillet leg 4.7 mm is under 5 mm for a thinner part of 6.5 mm at chord (AISC 360-22 Table J2.4); {clash}"),
        format!("fillet leg 4.7 mm is over 6.5 − 2 = 4.5 mm along the plate's edge (AISC 360-22 J2.2b); {clash}"),
    ] {
        assert!(checks.iter().any(|c| c.level == Level::Error && c.text == text), "{text} in {checks:?}");
    }
    assert!(!checks.iter().any(|c| c.text.contains("make the leg at least") || c.text.contains("make it at most")), "{checks:?}");
}

/// Table J2.4's least leg is each weld's own: on a 10 mm plate, 3 mm at the chord's 5 mm wall but
/// 5 mm at the braces' 8 mm walls, so a 4 mm leg is under it there, naming the brace. With every
/// wall 5 mm it passes.
#[test]
fn aisc_least_leg_is_the_thickest_welded_members() {
    use crate::joint_plate::Level;
    use crate::joint_rules::Set;
    let extra = || serde_json::json!({"setback": "10", "weld": {"leg": "4"}, "rules": set_rules(Set::Aisc, "warn", "M20")});
    let thick = serde_json::json!({"source": "library", "profile": {"kind": "rect_tube", "width": "100", "height": "100", "wall": "8"}});
    let leg = |braces: Option<(serde_json::Value, &str)>| {
        let (doc, model, id) = weld_k_joint(braces, extra());
        let checks = plate_checks(&doc, &model, id);
        let c = checks.iter().find(|c| c.text.starts_with("fillet leg 4 mm ") && c.clause.as_deref() == Some("AISC 360-22 Table J2.4"));
        c.map(|c| (c.level, c.text.clone())).unwrap_or_else(|| panic!("{checks:?}"))
    };
    let under = "fillet leg 4 mm is under 5 mm for a thinner part of 8 mm at b1 (AISC 360-22 Table J2.4); make the leg at least 5 mm";
    assert_eq!(leg(Some((thick, "XY"))), (Level::Warn, under.to_string()));
    assert_eq!(leg(None), (Level::Ok, "fillet leg 4 mm ≥ 3 mm for a thinner part of 5 mm at chord".to_string()));
}

/// AWS D1.1 BTC-P4's land is at least 3 mm: the default 2 mm land is an error under Enforce, 3 mm
/// is met; the angle is within 45°–55° and no plate thickness range applies.
#[test]
fn aisc_bevel_land_under_3_breaks() {
    use crate::joint_plate::Level;
    use crate::joint_rules::Set;
    let bevel = |land: &str| {
        let extra = serde_json::json!({"weld": {"prep": "bevel_top", "land": land}, "rules": set_rules(Set::Aisc, "enforce", "M20")});
        let (doc, model, id) = weld_k_joint(None, extra);
        (plate_checks(&doc, &model, id), error_of(&model, id))
    };
    let btc = Some("AWS D1.1 Figure 5.2 BTC-P4");
    let text = "bevel land 2 mm is under 3 mm (AWS D1.1 Figure 5.2 BTC-P4); make it at least 3 mm";
    let (checks, error) = bevel("2");
    let c = checks.iter().find(|c| c.text == text).unwrap_or_else(|| panic!("{checks:?}"));
    assert_eq!((c.level, c.clause.as_deref(), c.edition.as_deref()), (Level::Error, btc, Some("AWS D1.1:2025")));
    assert!(error.contains(text), "{error}");
    let (checks, error) = bevel("3");
    assert_eq!(error, "");
    for t in ["bevel land 3 mm ≥ 3 mm", "bevel angle 45° is within 45°–55°"] {
        assert!(checks.iter().any(|c| c.level == Level::Ok && c.text == t && c.clause.as_deref() == btc), "{t} in {checks:?}");
    }
    assert!(!checks.iter().any(|c| c.text.starts_with("plate thickness")), "{checks:?}");
}

/// Review Focus 2: a stored plate with a bolt grade, steel or bolt from another set fails on
/// rebuild, naming the value and the sets.
#[test]
fn a_stored_grade_from_another_set_is_refused() {
    use crate::joint_rules::Set;
    for (set, key, value, want) in [
        (Set::Aisc, "bolt_grade", "8.8", "bolt grade 8.8 belongs to the Eurocode rule set, not AISC"),
        (Set::Aisc, "steel", "s355", "steel S355 belongs to the Eurocode rule set, not AISC"),
        (Set::Aisc, "bolt", "M14", "unknown bolt `M14`: the AISC rule set takes M12, M16, M20, M22, M24, M27, M30, M36, 1/2 in, "),
        (Set::As, "steel", "a847", "steel A847 belongs to the AISC rule set, not AS"),
        (Set::Eurocode, "bolt_grade", "a325", "bolt grade A325 belongs to the AISC rule set, not Eurocode"),
    ] {
        let mut extra = set_k_joint(set, "warn", "M20", "65");
        extra["rules"][key] = value.into();
        let (_, model, id) = k_joint(None, (0.0, 0.0), extra);
        assert!(error_of(&model, id).contains(want), "{want} in {}", error_of(&model, id));
        assert!(!model.state().bodies.iter().any(|b| b.feature == id));
    }
    // A hand-edited empty bolt table says so, not "takes " and nothing.
    let mut extra = set_k_joint(Set::Aisc, "warn", "M20", "65");
    extra["rules"]["snapshot"]["bolts"] = serde_json::json!([]);
    let (_, model, id) = k_joint(None, (0.0, 0.0), extra);
    assert!(error_of(&model, id).contains("unknown bolt `M20`: the AISC rule set takes no bolts"), "{}", error_of(&model, id));
    // A long stored name is shown cut to the longest designation, as the command shows it.
    let mut extra = set_k_joint(Set::Aisc, "warn", "M20", "65");
    extra["rules"]["bolt"] = "ł".repeat(5000).into();
    let (_, model, id) = k_joint(None, (0.0, 0.0), extra);
    let want = format!("unknown bolt `{}`: the AISC rule set takes", "ł".repeat(crate::joint_rules::MAX_BOLT_NAME_CHARS));
    assert!(error_of(&model, id).contains(&want), "{want} in {}", error_of(&model, id));
}

/// Ruling 8 under AS: punching, the setscrew's engagement, the weld limits and P3's radius have no
/// confirmed value, so each is one unconfirmed Info naming its clause; no EN note or limit shows.
#[test]
fn as_plate_lists_the_missing_rules_as_info() {
    use crate::joint_plate::Level;
    use crate::joint_rules::{Confidence, Set};
    let mut extra = set_k_joint(Set::As, "enforce", "M20", "65");
    extra["fixing"] = "setscrew".into();
    extra["rules"]["holes"] = "punched".into();
    extra["rules"]["edge_grade"] = "p3".into();
    // The toe on the corner radius and open laps: ruling 9's checks, which run under AS too.
    extra["setback"] = "0".into();
    extra["weld"] = serde_json::json!({"overhang": "none"});
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra.clone());
    assert_eq!(error_of(&model, id), "");
    assert!(!joint_plate_bodies(&model, id).is_empty());
    let checks = plate_checks(&doc, &model, id);
    for clause in ["EN 10219-2 Table 3", "ISO 12944-3 5.3"] {
        assert!(checks.iter().any(|c| c.level == Level::Warn && c.clause.as_deref() == Some(clause)), "{clause} in {checks:?}");
    }
    extra["weld"]["finish"] = "galvanized".into();
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra);
    let galvanized = plate_checks(&doc, &model, id);
    assert!(galvanized.iter().any(|c| c.level == Level::Warn && c.text.starts_with("galvanizing: ")), "{galvanized:?}");
    for word in ["AS/NZS 5131 6.7", "setscrew: no AS value", "AS/NZS 1554.1", "AS/NZS 5131 9.8.4"] {
        let found: Vec<_> = checks.iter().filter(|c| c.text.contains(word)).collect();
        let [c] = found[..] else { panic!("{word} once in {checks:?}") };
        assert_eq!((c.level, c.confidence), (Level::Info, Some(Confidence::Unconfirmed)), "{c:?}");
        assert!(c.text.ends_with("(unconfirmed: check by hand)"), "{c:?}");
    }
    for word in ["EXC", "Table 5.10", "ISO 8501-3", "top edge chamfer", "throat", "d₀"] {
        assert!(!checks.iter().any(|c| c.text.contains(word)), "{word}: {checks:?}");
    }
}

/// Ruling 8 under AISC: punching has no thickness limit (✓, an Info citing M2.5 and RCSC 3.3), P3
/// is left to the specification and the setscrew's engagement has no value (unconfirmed). Ruling
/// 11: a stored AISC setscrew plate with an inch bolt fails its rebuild, naming the fix.
#[test]
fn aisc_plate_lists_its_notes_and_refuses_an_inch_setscrew() {
    use crate::joint_plate::Level;
    use crate::joint_rules::{Confidence, Set};
    let mut extra = set_k_joint(Set::Aisc, "enforce", "M20", "65");
    // Room for the 35 mm edge distance on the chord's centre line: Enforce refuses a member without holes.
    extra["setback"] = "10".into();
    extra["fixing"] = "setscrew".into();
    extra["rules"]["holes"] = "punched".into();
    extra["rules"]["edge_grade"] = "p3".into();
    let (doc, model, id) = k_joint(None, (0.0, 0.0), extra.clone());
    assert_eq!(error_of(&model, id), "");
    let checks = plate_checks(&doc, &model, id);
    let punch = checks.iter().find(|c| c.text.starts_with("punched holes")).unwrap_or_else(|| panic!("{checks:?}"));
    let want = (Level::Info, "punched holes: no thickness limit (AISC 360-22 M2.5, RCSC 3.3)", Some(Confidence::Checked));
    assert_eq!((punch.level, punch.text.as_str(), punch.confidence), want);
    let p3 = "edge grade P3: AISC leaves edges for coating to the specification; check the edge radius by hand";
    assert!(checks.iter().any(|c| c.level == Level::Info && c.text == p3), "{checks:?}");
    let setscrew = "setscrew: no AISC value for the thread's engagement in the tapped wall (unconfirmed: check by hand)";
    let c = checks.iter().find(|c| c.text == setscrew).unwrap_or_else(|| panic!("{checks:?}"));
    assert_eq!((c.level, c.confidence), (Level::Info, Some(Confidence::Unconfirmed)));
    extra["rules"]["bolt"] = "3/4 in".into();
    extra["hole_diameter"] = "20.6375".into();
    let (_, model, id) = k_joint(None, (0.0, 0.0), extra);
    let want = "bolt \"3/4 in\": a setscrew takes a metric bolt (an ISO metric coarse thread); pick a metric bolt such as M20";
    assert!(error_of(&model, id).contains(want), "{}", error_of(&model, id));
    assert!(!model.state().bodies.iter().any(|b| b.feature == id));
}

/// Ruling 6: A847 (bare weathering steel) holds the pitch to 14t ≤ 180 mm, the other AISC steels
/// to 24t ≤ 300: on the K joint (t = 5) a pitch of 100 passes on A500C and breaks on A847.
#[test]
fn a847_tightens_the_pitch() {
    use crate::joint_plate::Level;
    use crate::joint_rules::Set;
    let j3_6 = "AISC 360-22 J3.6".to_string();
    let mut extra = set_k_joint(Set::Aisc, "warn", "M20", "100");
    let checks = k_joint_rule_checks(extra.clone());
    assert!(checks.contains(&(Level::Ok, "pitch 100 mm ≤ min(24t, 300) = 120 mm for t = 5 mm".into(), j3_6.clone())), "{checks:?}");
    extra["rules"]["steel"] = "a847".into();
    let checks = k_joint_rule_checks(extra);
    let broken = "pitch 100 mm is over min(14t, 180) = 70 mm for t = 5 mm (AISC 360-22 J3.6); make it at most 70 mm";
    assert!(checks.contains(&(Level::Warn, broken.into(), j3_6)), "{checks:?}");
}

/// `member_hole_diameter` cuts the frame members with its own diameter independently of the
/// plate's `hole_diameter`, and emits a non-blocking warning when smaller than `hole_diameter`.
#[test]
fn member_hole_diameter_cuts_members_and_warns_when_smaller() {
    use crate::joint_plate::Level;
    let (_, base, _) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one", "hole_diameter": "20"}));
    let (doc_small, small, id_small) =
        k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one", "hole_diameter": "20", "member_hole_diameter": "10"}));
    let (doc_big, big, id_big) = k_joint(None, (0.0, 0.0), serde_json::json!({"lines": "one", "hole_diameter": "20", "member_hole_diameter": "30"}));
    assert_eq!(error_of(&small, id_small), "");
    assert_eq!(error_of(&big, id_big), "");
    // Smaller member holes remove less material from the chord than default 20 mm holes; larger
    // member holes remove more, while the plate body itself keeps the same 20 mm holes.
    let chord_vol =
        |m: &crate::Model| m.state().bodies.iter().find(|b| b.frame_member_line.as_deref() == Some("chord")).unwrap().mesh().measure().volume;
    assert!(chord_vol(&small) > chord_vol(&base), "smaller member holes must leave more member volume");
    assert!(chord_vol(&big) < chord_vol(&base), "larger member holes must remove more member volume");
    let checks_small = plate_checks(&doc_small, &small, id_small);
    assert!(
        checks_small.iter().any(|c| c.level == Level::Warn && c.text == "Member hole diameter (10 mm) is smaller than plate hole diameter (20 mm)"),
        "{checks_small:?}"
    );
    let checks_big = plate_checks(&doc_big, &big, id_big);
    assert!(
        !checks_big.iter().any(|c| c.text.contains("Member hole diameter")),
        "no warning when member hole diameter >= plate hole diameter: {checks_big:?}"
    );
}

/// The cubic (0, 0) (10, 14) (25, 18) (40, 0) with `weights`, closed by its chord.
fn weighted_bow(weights: [f64; 4]) -> Region2 {
    let ends = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0)];
    let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
    p[..4].copy_from_slice(&[ends[0], Vec2::new(10.0, 14.0), Vec2::new(25.0, 18.0), ends[1]]);
    let mut w = [0.0; cad_values::MAX_BEZIER_CTRL];
    w[..4].copy_from_slice(&weights);
    let segs = vec![Seg2::Rational { n: 3, p, w }, Seg2::Line { a: ends[1], b: ends[0] }];
    Region2 { outer: Loop2 { segs }, holes: Vec::new() }
}

/// Weights 1, r, r², r³ draw the plain cubic at another pace, so its figures stay however far
/// apart they are.
#[test]
fn weights_that_only_change_the_pace_keep_a_sections_figures() {
    let mut plain = weighted_bow([1.0; 4]);
    let [p0, p1, p2, p3] = [(0.0, 0.0), (10.0, 14.0), (25.0, 18.0), (40.0, 0.0)].map(|(x, y)| Vec2::new(x, y));
    plain.outer.segs[0] = Seg2::Cubic { p0, p1, p2, p3 };
    let want = section(&plain);
    for r in [2.0, 30.0, 1000.0] {
        let got = section(&weighted_bow([1.0, r, r * r, r * r * r]));
        close(got.area, want.area, "area");
        close(got.centroid[0], want.centroid[0], "centroid x");
        close(got.centroid[1], want.centroid[1], "centroid y");
        close(got.ixx, want.ixx, "ixx");
        close(got.iyy, want.iyy, "iyy");
        assert!((got.ixy - want.ixy).abs() < 1e-10 * want.iyy, "ixy: got {}, want {}", got.ixy, want.ixy);
    }
}

/// Heavy inner weights pull the curve to its control polygon and crowd it into the ends of its
/// parameter. The figures are Green's integrals summed apart from this code, over 4000 parts
/// graded towards both ends (1000 parts agree to 1e-10 of the largest).
#[test]
fn a_section_with_heavy_inner_weights_has_its_exact_figures() {
    let cases = [
        (100.0, [438.681358265, 19.7525154913, 6.77226108436, 8766.21249444, 33264.7175362, 57.2100342327]),
        (1000.0, [443.996729973, 19.7560202002, 6.87157598093, 9160.23347256, 33565.0097415, 113.489432695]),
    ];
    for (r, [area, x, y, ixx, iyy, ixy]) in cases {
        let got = section(&weighted_bow([1.0, r, r, 1.0]));
        close(got.area, area, "area");
        close(got.centroid[0], x, "centroid x");
        close(got.centroid[1], y, "centroid y");
        close(got.ixx, ixx, "ixx");
        close(got.iyy, iyy, "iyy");
        assert!((got.ixy - ixy).abs() < 1e-10 * iyy, "ixy: got {}, want {ixy}", got.ixy);
    }
}
