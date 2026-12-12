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
    let member =
        MemberRecord { feature: 1, line: "l1".into(), body: "Bar".into(), ends: [None, None], built: Some(body.clone()), trimmed: [false; 2] };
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
