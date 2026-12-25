//! Tests for planar 3D loop detection (#741): the pyramid of the issue report, skew loops,
//! nesting, tolerance, and the no-duplication rule against the 2D profiles.

use cad_geom::det::DetMath;
use cad_values::{Plane, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::model::{CurveKind, Sketch};
use crate::profiles3d::find_planar_3d_profiles;
use crate::wire::WireSpace;

fn wire(id: &str, pts: &[Vec3]) -> crate::wire::Wire {
    crate::wire::Wire {
        id: id.into(),
        pts: pts.to_vec(),
        space: WireSpace::Component,
        link: None,
        fit: Vec::new(),
        ink_diameter: None,
        ink_color: None,
        arc: None,
        control: None,
        exact: Vec::new(),
        blend: None,
    }
}

/// The issue's pyramid: a 20×20 square on XY, 3D lines from its corners to an apex at (0,0,15).
fn pyramid() -> Sketch {
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let corners = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
    let mut pts = Vec::new();
    for c in corners {
        pts.push(sk.add_point(Vec2 { x: c[0], y: c[1] }, None).unwrap());
    }
    for k in 0..4 {
        sk.add_curve(CurveKind::Line { a: pts[k], b: pts[(k + 1) % 4] }, None).unwrap();
    }
    let apex = Vec3 { x: 0.0, y: 0.0, z: 15.0 };
    for (k, c) in corners.iter().enumerate() {
        let c = Vec3 { x: c[0], y: c[1], z: 0.0 };
        sk.wires.push(wire(&format!("w{k}"), &[c, apex]));
    }
    sk
}

/// Triangle area: base 20, the apex 15 above the centre, so the slant height is √(15²+10²) = √325.
const TRI_AREA: f64 = 180.277_563_773_199_46;

fn dist_to_plane(p: &Plane, w: Vec3) -> f64 {
    (p.normal().dot(w - p.origin)).abs()
}

#[test]
fn pyramid_sides_are_four_planar_profiles_in_their_own_planes() {
    let sk = pyramid();
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 4, "one triangle per side: {:?}", ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>());
    let apex = Vec3 { x: 0.0, y: 0.0, z: 15.0 };
    for p in &ps {
        assert!((p.area - TRI_AREA).abs() < 1e-6, "area {}", p.area);
        assert_eq!(p.outer_curves.len(), 3, "two 3D lines and one outline edge: {:?}", p.outer_curves);
        assert!(p.hole_curves.is_empty());
        // The plane holds the apex and the mapped centroid floats above the sketch plane.
        assert!(dist_to_plane(&p.plane, apex) < 1e-6);
        assert!(p.centroid.z > 0.0 && p.centroid.z < 15.0);
    }
    // The square itself is not listed again: it is bounded only by in-plane curves.
    assert!(ps.iter().all(|p| p.area < TRI_AREA + 1.0), "the square must not appear: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
}

#[test]
fn the_issue_repro_lists_the_triangle() {
    // Exactly the repro: rectangle, two 3D lines to the apex, one triangle expected.
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let mut pts = Vec::new();
    for c in [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]] {
        pts.push(sk.add_point(Vec2 { x: c[0], y: c[1] }, None).unwrap());
    }
    for k in 0..4 {
        sk.add_curve(CurveKind::Line { a: pts[k], b: pts[(k + 1) % 4] }, None).unwrap();
    }
    let apex = Vec3 { x: 0.0, y: 0.0, z: 15.0 };
    sk.wires.push(wire("w0", &[Vec3 { x: -10.0, y: -10.0, z: 0.0 }, apex]));
    sk.wires.push(wire("w1", &[Vec3 { x: 10.0, y: -10.0, z: 0.0 }, apex]));
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 1);
    assert!((ps[0].area - TRI_AREA).abs() < 1e-6);
}

#[test]
fn a_skew_quadrilateral_is_not_a_profile_but_a_planar_one_is() {
    // Four 3D lines closing a quadrilateral: skew → nothing; flat → one profile.
    for (lift, want) in [(1.0, 0), (0.0, 1)] {
        let mut sk = Sketch::new();
        sk.view.three_d = true;
        let corners =
            [Vec3 { x: 0.0, y: 0.0, z: 0.0 }, Vec3 { x: 10.0, y: 0.0, z: 0.0 }, Vec3 { x: 10.0, y: 10.0, z: 0.0 }, Vec3 { x: 0.0, y: 10.0, z: lift }];
        for k in 0..4 {
            sk.wires.push(wire(&format!("w{k}"), &[corners[k], corners[(k + 1) % 4]]));
        }
        let ps = find_planar_3d_profiles(&sk, Plane::XY);
        assert_eq!(ps.len(), want, "lift {lift}: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
        if want == 1 {
            assert!((ps[0].area - 100.0).abs() < 1e-6);
        }
    }
}

#[test]
fn a_bent_leg_breaks_the_two_sides_that_use_it() {
    // The pyramid with one apex leg bent through a point off its planes: each triangle uses the
    // legs at both its corners, so the bent leg's two neighbours lose their loop (the bent path
    // contributes no edge lying in either plane); the two far sides stay.
    let mut sk = pyramid();
    sk.wires.retain(|w| w.id != "w2");
    let corner = Vec3 { x: 10.0, y: 10.0, z: 0.0 };
    let apex = Vec3 { x: 0.0, y: 0.0, z: 15.0 };
    sk.wires.push(wire("w2b", &[corner, Vec3 { x: 10.0, y: 8.0, z: 7.0 }, apex]));
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 2, "{:?}", ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>());
}

#[test]
fn a_tilted_loop_with_a_hole_nests() {
    // Two nested rectangles on the tilted plane z = x: one profile with one hole.
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let ring = |sk: &mut Sketch, id: &str, half: f64| {
        let corners = [
            Vec3 { x: -half, y: -half, z: -half },
            Vec3 { x: half, y: -half, z: half },
            Vec3 { x: half, y: half, z: half },
            Vec3 { x: -half, y: half, z: -half },
        ];
        for k in 0..4 {
            sk.wires.push(wire(&format!("{id}{k}"), &[corners[k], corners[(k + 1) % 4]]));
        }
    };
    ring(&mut sk, "o", 10.0);
    ring(&mut sk, "i", 4.0);
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    // As in the sketch plane: the outer with its hole, and the inner loop on its own.
    assert_eq!(ps.len(), 2, "{:?}", ps.iter().map(|p| (p.area, p.hole_curves.len())).collect::<Vec<_>>());
    // The rectangles' sides are 2·half·√2 and 2·half, so the areas are 4√2·half²:
    // outer 400√2 − inner 64√2 = 336√2, and the inner 64√2.
    assert!((ps[0].area - 336.0 * 2.0f64.sqrt()).abs() < 1e-6, "area {}", ps[0].area);
    assert_eq!(ps[0].hole_curves.len(), 1);
    assert!((ps[1].area - 64.0 * 2.0f64.sqrt()).abs() < 1e-6, "area {}", ps[1].area);
    assert!(ps[1].hole_curves.is_empty());
}

#[test]
fn flat_wire_loops_on_the_sketch_plane_are_listed_once() {
    // A square drawn entirely with 3D lines flat on the sketch plane: it is not a 2D profile
    // (2D detection ignores wires), so it must appear here exactly once.
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let corners = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
    for k in 0..4 {
        let a = Vec3 { x: corners[k][0], y: corners[k][1], z: 0.0 };
        let b = Vec3 { x: corners[(k + 1) % 4][0], y: corners[(k + 1) % 4][1], z: 0.0 };
        sk.wires.push(wire(&format!("w{k}"), &[a, b]));
    }
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 1);
    assert!((ps[0].area - 100.0).abs() < 1e-6);
}

#[test]
fn a_loop_closed_by_a_drawn_spline_is_a_profile() {
    // #17296: a 3D spline through 5 points in the plane y = 0, closed by a 3-segment 3D
    // polyline in the same plane. The spline is sampled into ~100 points; the loop must still be
    // found (it was refused as soon as one curve was a spline).
    let v = |x: f64, z: f64| Vec3 { x, y: 0.0, z };
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    // As `sketch.spline3d` and `sketch.line3d` draw them: one wire for the spline, one per segment.
    let draw = |sk: &mut Sketch, fit: &[Vec3]| sk.add_drawn_wire_in(fit, WireSpace::Component).unwrap();
    draw(&mut sk, &[v(-40.0, -4.0), v(-20.0, -1.0), v(0.0, 0.0), v(20.0, -1.0), v(40.0, -4.0)]);
    draw(&mut sk, &[v(40.0, -4.0), v(40.0, -30.0)]);
    draw(&mut sk, &[v(40.0, -30.0), v(-40.0, -30.0)]);
    draw(&mut sk, &[v(-40.0, -30.0), v(-40.0, -4.0)]);
    assert!(sk.wires[0].pts.len() > 64, "the spline is sampled finely: {}", sk.wires[0].pts.len());
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 1, "{:?}", ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>());
    // The issue's 2D twin of this loop patches to 2291.5 mm²; the 80 × 26 rectangle below the
    // spline's ends is 2080 mm², and the spline bulges up to 4 mm above them.
    assert!(ps[0].area > 2080.0 + 150.0 && ps[0].area < 2080.0 + 320.0, "area {}", ps[0].area);
    assert_eq!(ps[0].outer_curves.len(), 4, "{:?}", ps[0].outer_curves);
    assert!(dist_to_plane(&ps[0].plane, v(0.0, 0.0)) < 1e-6);
}

#[test]
fn a_half_disc_closed_by_a_drawn_arc_is_a_profile() {
    // A 3D arc of radius 10 in the plane y = 5 (start, through, end), closed by a 3D line.
    let v = |x: f64, z: f64| Vec3 { x, y: 5.0, z };
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    sk.add_drawn_arc_in(&[v(-10.0, 0.0), v(0.0, 10.0), v(10.0, 0.0)], WireSpace::Component).unwrap();
    sk.add_drawn_wire_in(&[v(10.0, 0.0), v(-10.0, 0.0)], WireSpace::Component).unwrap();
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 1, "{:?}", ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>());
    let half_disc = std::f64::consts::PI * 100.0 / 2.0;
    assert!((ps[0].area - half_disc).abs() < 0.01 * half_disc, "area {} vs {half_disc}", ps[0].area);
    assert!(dist_to_plane(&ps[0].plane, v(0.0, 10.0)) < 1e-6);
}

#[test]
fn a_closed_wire_whose_quarter_points_line_up_is_a_profile() {
    // One closed wire in the plane y = 0: a triangle with a zigzag bottom. Its start, quarter,
    // half and three-quarter points all lie on z = 0, and its ends meet, so the line through its
    // ends has no direction. A point off that line must still span the wire's plane.
    let v = |x: f64, z: f64| Vec3 { x, y: 0.0, z };
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let pts = [v(0.0, 0.0), v(5.0, -3.0), v(10.0, 0.0), v(15.0, -3.0), v(20.0, 0.0), v(25.0, -3.0), v(30.0, 0.0), v(15.0, 20.0), v(0.0, 0.0)];
    sk.wires.push(wire("w", &pts));
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 1, "{:?}", ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>());
    // The 30 × 20 triangle (300 mm²) and three notches of 10 × 3 / 2 below it.
    assert!((ps[0].area - 345.0).abs() < 1e-6, "area {}", ps[0].area);
    assert!(dist_to_plane(&ps[0].plane, v(15.0, 20.0)) < 1e-6);
}

#[test]
fn every_tooth_of_a_zigzag_wire_is_a_profile() {
    // One 3D polyline zigzags from base points on the x axis to apexes leaning out to both sides,
    // and in-plane lines join the base points. Each tooth is a triangle in a plane of its own,
    // which holds an apex that is none of the wire's key points (ends, quarters, farthest), so a
    // sketch this small spans planes by all its points.
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let lean = [5.0, -5.0, 8.0, -8.0];
    let mut pts = Vec::new();
    let mut base = Vec::new();
    for k in 0..=4 {
        let x = 10.0 * k as f64;
        base.push(sk.add_point(Vec2 { x, y: 0.0 }, None).unwrap());
        pts.push(Vec3 { x, y: 0.0, z: 0.0 });
        if let Some(&y) = lean.get(k) {
            pts.push(Vec3 { x: x + 5.0, y, z: 10.0 });
        }
    }
    for k in 0..4 {
        sk.add_curve(CurveKind::Line { a: base[k], b: base[k + 1] }, None).unwrap();
    }
    sk.wires.push(wire("w", &pts));
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 4, "one triangle per tooth: {:?}", ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>());
    // Base 10; the apex is sqrt(lean² + 10²) from the base line.
    let mut want: Vec<f64> = lean.iter().map(|y: &f64| 5.0 * (y * y + 100.0).sqrt()).collect();
    let mut got: Vec<f64> = ps.iter().map(|p| p.area).collect();
    want.sort_by(f64::total_cmp);
    got.sort_by(f64::total_cmp);
    for (g, w) in got.iter().zip(&want) {
        assert!((g - w).abs() < 1e-6, "areas {got:?} vs {want:?}");
    }
}

#[test]
fn many_curves_in_a_planar_3d_loop_finds_profile() {
    for n in [20, 40] {
        let mut sk = Sketch::new();
        sk.view.three_d = true;
        let r = 50.0;
        for i in 0..n {
            let t0 = 2.0 * std::f64::consts::PI * (i as f64) / (n as f64);
            let t1 = 2.0 * std::f64::consts::PI * ((i + 1) as f64) / (n as f64);
            let tm = 0.5 * (t0 + t1);
            let p0 = Vec3 { x: r * t0.det_cos(), y: 0.0, z: r * t0.det_sin() };
            let pm = Vec3 { x: r * tm.det_cos(), y: 0.0, z: r * tm.det_sin() };
            let p1 = Vec3 { x: r * t1.det_cos(), y: 0.0, z: r * t1.det_sin() };
            sk.add_drawn_wire_in(&[p0, pm, p1], WireSpace::Component).unwrap();
        }
        let ps = find_planar_3d_profiles(&sk, Plane::XY);
        assert_eq!(ps.len(), 1, "profile should be found even with {n} curves: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
        let expected_area = std::f64::consts::PI * r * r;
        assert!((ps[0].area - expected_area).abs() < 0.01 * expected_area, "area {} vs expected {expected_area}", ps[0].area);
    }
}

#[test]
fn tilted_non_circular_loop_with_many_curves_is_a_profile() {
    // Reporter case from #19093 requested by maintainer @raykholo: a 3-lobed loop
    // r = 60(1 + 0.3 cos 3t) in a tilted plane (x_dir (0, 1, 0), y_dir (0.287, 0, 0.958))
    // with 5 fit points per curve, which failed on 14..20 curves before downsampling.
    for n in [16, 20] {
        let mut sk = Sketch::new();
        sk.view.three_d = true;
        let x_dir = Vec3 { x: 0.0, y: 1.0, z: 0.0 };
        let y_raw = Vec3 { x: 0.287, y: 0.0, z: 0.958 };
        let y_dir = y_raw / y_raw.len();
        for i in 0..n {
            let t0 = 2.0 * std::f64::consts::PI * (i as f64) / (n as f64);
            let t1 = 2.0 * std::f64::consts::PI * ((i + 1) as f64) / (n as f64);
            let pts: Vec<Vec3> = (0..5)
                .map(|s| {
                    let t = t0 + (t1 - t0) * (s as f64) / 4.0;
                    let r = 60.0 * (1.0 + 0.3 * (3.0 * t).det_cos());
                    let (u, v) = (r * t.det_cos(), r * t.det_sin());
                    x_dir * u + y_dir * v
                })
                .collect();
            sk.add_drawn_wire_in(&pts, WireSpace::Component).unwrap();
        }
        let ps = find_planar_3d_profiles(&sk, Plane::XY);
        assert_eq!(ps.len(), 1, "tilted loop profile should be found with {n} curves");
        let expected_area = 1800.0 * std::f64::consts::PI * (2.0 + 0.3 * 0.3);
        assert!((ps[0].area - expected_area).abs() < 0.01 * expected_area, "area {} vs expected {expected_area}", ps[0].area);
    }
}

#[test]
fn planar_loop_of_over_two_thousand_segments_is_a_profile() {
    // #19464: 11 curves of 9 fit points round a circle of R 50 in y = 0, 24 segments a span.
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let (curves, fit, per_span) = (11usize, 9usize, 24usize);
    let steps = curves * (fit - 1) * per_span;
    let at = |k: usize| {
        let t = 2.0 * std::f64::consts::PI * (k % steps) as f64 / steps as f64;
        Vec3 { x: 50.0 * t.det_cos(), y: 0.0, z: 50.0 * t.det_sin() }
    };
    let per_curve = (fit - 1) * per_span;
    for c in 0..curves {
        let pts: Vec<Vec3> = (0..=per_curve).map(|s| at(c * per_curve + s)).collect();
        sk.wires.push(wire(&format!("w{c}"), &pts));
    }
    assert!(sk.wires.iter().map(|w| w.pts.len() - 1).sum::<usize>() > 2000);
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 1);
    let expected = std::f64::consts::PI * 2500.0;
    assert!((ps[0].area - expected).abs() < 0.01 * expected, "area {}", ps[0].area);
}

#[test]
fn closed_triangle_survives_many_short_wires_elsewhere() {
    // #19464 review: 100 short wires at z = 100 push the node count past `MAX_NODES`; the
    // triangle in z = 0 is still a profile.
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let v = |x: f64, y: f64, z: f64| Vec3 { x, y, z };
    sk.wires.push(wire("tri", &[v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 0.0)]));
    for i in 0..100 {
        let x = 10.0 + 3.0 * i as f64;
        sk.wires.push(wire(&format!("s{i}"), &[v(x, 0.0, 100.0), v(x + 1.0, 0.0, 100.0)]));
    }
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 1);
    assert!((ps[0].area - 0.5).abs() < 1e-9, "area {}", ps[0].area);
}

#[test]
fn closed_triangle_survives_many_wires_joined_to_it() {
    // #19464 review: 100 wires from the triangle's corner (0,0,0) to points at z = 100 make one
    // chain with over 100 key points; thinning dropped (0,1,0) and the z = 0 plane was lost.
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let v = |x: f64, y: f64, z: f64| Vec3 { x, y, z };
    sk.wires.push(wire("tri", &[v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 0.0)]));
    for i in 0..100 {
        sk.wires.push(wire(&format!("s{i}"), &[v(0.0, 0.0, 0.0), v(10.0 + 3.0 * i as f64, 0.0, 100.0)]));
    }
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(ps.len(), 1);
    assert!((ps[0].area - 0.5).abs() < 1e-9, "area {}", ps[0].area);
}

#[test]
fn a_loop_after_a_long_open_wire_still_spans_its_plane() {
    // A helix of 40 points comes first: the planes its own points span are more than the planes
    // budget. A closed triangle wire after it, in a plane of its own, is still found, as the
    // curves' key points span planes before every other point does.
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let helix: Vec<Vec3> = (0..40)
        .map(|i| {
            let t = f64::from(i) * 0.3;
            Vec3 { x: 10.0 * t.det_cos(), y: 10.0 * t.det_sin(), z: 2.0 * t }
        })
        .collect();
    sk.wires.push(wire("helix", &helix));
    let a = Vec3 { x: 50.0, y: 0.0, z: 30.0 };
    sk.wires.push(wire("tri", &[a, Vec3 { x: 60.0, y: 0.0, z: 30.0 }, Vec3 { x: 55.0, y: 8.0, z: 30.0 }, a]));
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    assert!(
        ps.iter().any(|p| p.outer_curves == ["tri"] && (p.area - 40.0).abs() < 1e-6),
        "the triangle (area 40): {:?}",
        ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>()
    );
}

#[test]
fn nothing_without_3d_wires() {
    let mut sk = Sketch::new();
    let a = sk.add_point(Vec2 { x: 0.0, y: 0.0 }, None).unwrap();
    let b = sk.add_point(Vec2 { x: 10.0, y: 0.0 }, None).unwrap();
    sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
    assert!(find_planar_3d_profiles(&sk, Plane::XY).is_empty());
    sk.view.three_d = true;
    assert!(find_planar_3d_profiles(&sk, Plane::XY).is_empty());
}

/// A 3D sketch of open polylines and splines in z = 0: each list of points one drawn curve, a
/// line through two points and a spline through more, `w1`, `w2`… in order.
fn drawn_flat(curves: &[&[[f64; 2]]]) -> Sketch {
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    for pts in curves {
        let pts: Vec<Vec3> = pts.iter().map(|[x, y]| Vec3 { x: *x, y: *y, z: 0.0 }).collect();
        sk.add_drawn_wire_in(&pts, WireSpace::Component).unwrap();
    }
    sk
}

/// The sides of the square of half side `h` about the origin.
fn square_sides(h: f64) -> [[[f64; 2]; 2]; 4] {
    [[[-h, -h], [h, -h]], [[h, -h], [h, h]], [[h, h], [-h, h]], [[-h, h], [-h, -h]]]
}

/// Two splines from (−20, 0) to (12, 0), each the other's mirror image in the x axis, that cross
/// at (4, 0): a figure eight.
const EIGHT: [[[f64; 2]; 5]; 2] =
    [[[-20.0, 0.0], [-8.0, 8.0], [4.0, 0.0], [8.0, -4.0], [12.0, 0.0]], [[-20.0, 0.0], [-8.0, -8.0], [4.0, 0.0], [8.0, 4.0], [12.0, 0.0]]];

/// A loop says whether it runs along the whole of each of its curves (#32026: a solid loft takes
/// the whole curves). Drawn curves that meet only at their ends do: lines, splines, arcs met
/// tangentially, one closed spline.
#[test]
fn a_loop_of_curves_that_meet_at_their_ends_uses_them_whole() {
    let whole = |sk: &Sketch, what: &str| {
        let ps = find_planar_3d_profiles(sk, Plane::XY);
        assert_eq!(ps.len(), 1, "{what}: {:?}", ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>());
        assert!(ps[0].outer_whole && ps[0].holes_whole.is_empty(), "{what}");
    };
    let sides = square_sides(10.0);
    whole(&drawn_flat(&sides.each_ref().map(|s| &s[..])), "a square of lines");
    whole(&drawn_flat(&[&[[-10.0, 0.0], [-4.0, 7.0], [5.0, 6.0], [10.0, 0.0]], &[[10.0, 0.0], [-10.0, 0.0]]]), "a spline and its chord");
    whole(&drawn_flat(&[&[[10.0, 0.0], [0.0, 8.0], [-10.0, 0.0], [0.0, -8.0], [10.0, 0.0]]]), "one closed spline");
    // A slot: two half circles of radius 5 tangent to the lines between them.
    let at = |x: f64, y: f64| Vec3 { x, y, z: 0.0 };
    let mut slot = drawn_flat(&[&[[0.0, 5.0], [40.0, 5.0]], &[[40.0, -5.0], [0.0, -5.0]]]);
    slot.add_drawn_arc_in(&[at(40.0, 5.0), at(45.0, 0.0), at(40.0, -5.0)], WireSpace::Component).unwrap();
    slot.add_drawn_arc_in(&[at(0.0, -5.0), at(-5.0, 0.0), at(0.0, 5.0)], WireSpace::Component).unwrap();
    whole(&slot, "a slot");
}

/// Curves that cross each other or themselves, or run on past the loop, are not used whole; a
/// curve another one ends on is, where the loop goes on along it.
#[test]
fn a_loop_of_parts_of_curves_says_so() {
    let sides = square_sides(10.0);
    let with = |more: &[&[[f64; 2]]]| -> Sketch { drawn_flat(&sides.iter().map(|s| &s[..]).chain(more.iter().copied()).collect::<Vec<_>>()) };
    let found = |sk: &Sketch| {
        let ps = find_planar_3d_profiles(sk, Plane::XY);
        assert!(!ps.is_empty());
        ps
    };

    // A square halved by a line, ending on its sides or running past them: each half has half of
    // two sides.
    for y in [10.0, 15.0] {
        let halves = found(&with(&[&[[0.0, -y], [0.0, y]]]));
        assert_eq!(halves.len(), 2);
        assert!(halves.iter().all(|p| !p.outer_whole && (p.area - 200.0).abs() < 1e-6), "a line to {y}");
    }
    // The figure eight's lobe, and the lobe of one spline that crosses itself.
    let lobe = found(&drawn_flat(&EIGHT.each_ref().map(|s| &s[..])));
    assert!(lobe.iter().all(|p| !p.outer_whole && p.outer_curves.len() == 2), "two splines that cross");
    let own = [[12.0, 0.0], [8.0, 6.0], [0.0, 0.0], [-5.0, -4.0], [-8.0, 0.0], [-5.0, 4.0], [0.0, 0.5], [8.0, -6.0], [12.0, 0.0]];
    assert!(found(&drawn_flat(&[&own])).iter().all(|p| !p.outer_whole), "a spline that crosses itself");
    // A half disc cut by a line across it: the cap above the line has part of the arc and of the
    // line, the band below it two parts of the arc.
    let mut cap = drawn_flat(&[&[[-10.0, 0.0], [10.0, 0.0]], &[[-12.0, 5.0], [12.0, 5.0]]]);
    let at = |x: f64, y: f64| Vec3 { x, y, z: 0.0 };
    cap.add_drawn_arc_in(&[at(-10.0, 0.0), at(0.0, 10.0), at(10.0, 0.0)], WireSpace::Component).unwrap();
    assert!(found(&cap).iter().all(|p| !p.outer_whole), "an arc cut by a line");

    // A triangle on the middle of the square's right side: the square has all of that side, in
    // three parts, the triangle one part of it.
    let ps = found(&with(&[&[[10.0, -5.0], [18.0, 0.0]], &[[18.0, 0.0], [10.0, 5.0]]]));
    assert_eq!(ps.len(), 2, "{:?}", ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>());
    for p in &ps {
        assert_eq!(p.outer_whole, (p.area - 400.0).abs() < 1e-6, "{:?} {}", p.outer_curves, p.area);
    }

    // The figure eight as the holes of a square round it: the square whole, no hole.
    let big = square_sides(30.0);
    let ps = found(&drawn_flat(&big.iter().map(|s| &s[..]).chain(EIGHT.iter().map(|s| &s[..])).collect::<Vec<_>>()));
    let framed = ps.iter().find(|p| !p.hole_curves.is_empty()).expect("a square with holes");
    assert!(framed.outer_whole);
    assert_eq!(framed.holes_whole.len(), framed.hole_curves.len());
    assert!(framed.holes_whole.iter().all(|w| !w), "{:?}", framed.holes_whole);
}

/// Two circles of radius 10 whose centres are 8 apart, in one plane off the sketch's, bound a lens
/// and two crescents by the same curves: all three are listed (#39730). The lens is
/// 2·10²·acos(0.4) − 4·√(4·10² − 8²) mm², a crescent the disc without it. The lens, the one listed
/// before, keeps its place ahead of the square in a later plane; the crescents come after both.
#[test]
fn two_circles_that_cross_in_a_plane_bound_three_regions() {
    let at = |x: f64, y: f64, z: f64| Vec3 { x, y, z };
    let (lens, crescent) = (158.534_685_026_188_24, 155.624_580_332_791_08);
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    for x in [0.0, 8.0] {
        sk.add_drawn_arc_in(&[at(x + 10.0, 0.0, 20.0), at(x, 10.0, 20.0), at(x - 10.0, 0.0, 20.0)], WireSpace::Component).unwrap();
        sk.add_drawn_arc_in(&[at(x - 10.0, 0.0, 20.0), at(x, -10.0, 20.0), at(x + 10.0, 0.0, 20.0)], WireSpace::Component).unwrap();
    }
    for [a, b] in square_sides(10.0) {
        sk.add_drawn_wire_in(&[at(a[0], a[1], 30.0), at(b[0], b[1], 30.0)], WireSpace::Component).unwrap();
    }
    let ps = find_planar_3d_profiles(&sk, Plane::XY);
    let found: Vec<(f64, Vec3)> = ps.iter().map(|p| (p.area, p.centroid)).collect();
    assert_eq!(found.len(), 4, "{found:?}");
    for ((area, _), want) in found.iter().zip([lens, 400.0, crescent, crescent]) {
        assert!((area - want).abs() < 1e-6, "{found:?}");
    }
    // The figure is its own mirror image in x = 4: the lens there, a crescent on either side.
    assert!((found[0].1.x - 4.0).abs() < 1e-6, "{found:?}");
    assert!((found[2].1.x + found[3].1.x - 8.0).abs() < 1e-6 && (found[2].1.x - 4.0).abs() > 1.0, "{found:?}");
    assert!([0, 2, 3].iter().all(|&k| (found[k].1.z - 20.0).abs() < 1e-6 && !ps[k].outer_whole), "{found:?}");
}

/// Both lobes of a figure eight of two splines are listed, one on each side of the crossing at
/// x = 4 (#39730).
#[test]
fn both_lobes_of_two_splines_that_cross_are_listed() {
    let ps = find_planar_3d_profiles(&drawn_flat(&EIGHT.each_ref().map(|s| &s[..])), Plane::XY);
    let found: Vec<(f64, f64)> = ps.iter().map(|p| (p.centroid.x, p.area)).collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found.iter().filter(|(x, _)| *x < 4.0).count(), 1, "{found:?}");
}

/// #36574: a saved Patch keeps its loops by number, so exact arcs must not move their loop ahead
/// of the loops drawn before it.
#[test]
fn loops_of_exact_arcs_are_listed_in_drawing_order() {
    let v = |x: f64, y: f64| Vec3 { x, y, z: 0.0 };
    let draw_square = |sk: &mut Sketch| {
        let c = [v(-20.0, -20.0), v(20.0, -20.0), v(20.0, 20.0), v(-20.0, 20.0)];
        for k in 0..4 {
            sk.add_drawn_wire_in(&[c[k], c[(k + 1) % 4]], WireSpace::Component).unwrap();
        }
    };
    let draw_circle = |sk: &mut Sketch| {
        sk.add_drawn_arc_in(&[v(5.0, 0.0), v(0.0, 5.0), v(-5.0, 0.0)], WireSpace::Component).unwrap();
        sk.add_drawn_arc_in(&[v(-5.0, 0.0), v(0.0, -5.0), v(5.0, 0.0)], WireSpace::Component).unwrap();
    };
    let areas = |square_first: bool| {
        let mut sk = Sketch::new();
        sk.view.three_d = true;
        if square_first {
            draw_square(&mut sk);
            draw_circle(&mut sk);
        } else {
            draw_circle(&mut sk);
            draw_square(&mut sk);
        }
        find_planar_3d_profiles(&sk, Plane::XY).iter().map(|p| p.area).collect::<Vec<_>>()
    };
    // The hole is the disc of radius 5, 25π, and the square is 40 × 40.
    let disc = 25.0 * std::f64::consts::PI;
    for (got, want) in [(areas(true), [1600.0 - disc, disc]), (areas(false), [disc, 1600.0 - disc])] {
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{got:?}, expected {want:?}");
    }
}
