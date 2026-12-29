//! Sweeps that keep the profile at a fixed angle to the faces their path lies on (#40204), against
//! closed forms: a strip and a bar along a helix on a cylinder, a leaning strip along an ellipse on
//! it, over a ball's pole, over a block's edge; and the paths they refuse.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcore_record::brep::{Curve, Frame};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::{Body, PathSeg, SweepOptions, SweepOrientation, box_solid, curve_path, cylinder, measure, sphere, sweep_over_faces, sweep_with};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn line(a: Vec3, b: Vec3) -> PathSeg {
    PathSeg::Line { a, b }
}

/// The faces of `body` that hold `p`.
fn at(body: &Body, p: Vec3) -> Vec<usize> {
    body.faces_within(p, 1e-6).unwrap().into_iter().map(|(f, _)| f).collect()
}

/// A right-handed helix of radius 10 about Z from (10, 0, 0), one turn, rising 10.
fn helix() -> Vec<PathSeg> {
    let matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let placed = cad_geom::helix::HelixPlacement {
        matrix,
        height: 10.0,
        radius_start: 10.0,
        radius_end: 10.0,
        turns: 1.0,
        pitch: 10.0,
        right_handed: true,
        start: [10.0, 0.0, 0.0],
        end: [10.0, 0.0, 10.0],
    };
    let (curve, interval) = crate::helix_curve(&placed).unwrap();
    curve_path(&curve, interval).unwrap()
}

/// The sketch line from the plane's origin to (1, 0), swept to a sheet.
fn strip(plane: &Plane, path: &[PathSeg], ctl: &SweepOptions) -> crate::Result<Body> {
    let chain = vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(1.0, 0.0) }];
    crate::sweep_sheet_with(plane, &[chain], path, ctl)
}

fn over(body: &Body, faces: &[usize], path: &[PathSeg], twist: f64) -> SweepOptions {
    SweepOptions { orientation: sweep_over_faces(body, faces, path, twist).unwrap(), twist, ..SweepOptions::default() }
}

/// How far `sheet` is from the furthest of `points`.
fn furthest(sheet: &Body, points: &[Vec3]) -> f64 {
    let faces: Vec<usize> = (0..sheet.face_count()).collect();
    let xyz: Vec<[f64; 3]> = points.iter().map(|p| (*p).into()).collect();
    sheet.closest_to_points(&faces, &xyz).unwrap().into_iter().map(|c| c.unwrap().distance).fold(0.0, f64::max)
}

/// The strip between radius 10 and 11 of the helicoid rising c = 10/2π a radian: its area is
/// 2π ∫ √(r² + c²) dr from 10 to 11, with ∫ = (r √(r² + c²) + c² asinh(r/c)) / 2.
fn helicoid_area() -> f64 {
    let c = 10.0 / TAU;
    let part = |r: f64| 0.5 * (r * (r * r + c * c).sqrt() + c * c * (r / c).det_asinh());
    TAU * (part(11.0) - part(10.0))
}

#[test]
fn a_strip_standing_on_a_cylinder_is_a_helicoid() {
    let drum = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 10.0).unwrap();
    let path = helix();
    let ctl = over(&drum, &at(&drum, v(-10.0, 0.0, 5.0)), &path, 0.0);
    assert!((helicoid_area() - 66.728).abs() < 5e-4, "the issue's area");
    // Drawn at the start of the path, and a quarter turn along it at (0, 10, 2.5), on a plane the
    // start is not on (a profile whose plane holds the start stays where it is).
    let start = Plane { origin: v(10.0, 0.0, 0.0), x: Vec3::X, y: Vec3::Z };
    let quarter = Plane { origin: v(0.0, 10.0, 2.5), x: Vec3::Y, y: Vec3::Z };
    for plane in [start, quarter] {
        let sheet = strip(&plane, &path, &ctl).unwrap();
        assert_eq!(sheet.face_count(), 1);
        let area = measure(&sheet).unwrap().area;
        assert!((area - helicoid_area()).abs() < 1e-3, "{area}");
        let places: Vec<Vec3> = (0..=1000)
            .flat_map(|i| {
                let turn = TAU * f64::from(i) / 1000.0;
                let (s, c) = turn.det_sin_cos();
                [10.0, 10.5, 11.0].map(|r| v(r * c, r * s, 10.0 * turn / TAU))
            })
            .collect();
        let off = furthest(&sheet, &places);
        assert!(off < 1e-4, "{off}");
    }
}

/// A square bar on the cylinder moves as a screw, so its volume is Pappus's: the section's area by
/// the way its centroid goes round the axis, 1 × 2π · 10.5.
#[test]
fn a_bar_on_a_cylinder_has_the_screws_volume() {
    let drum = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 10.0).unwrap();
    let path = helix();
    let ctl = over(&drum, &at(&drum, v(-10.0, 0.0, 5.0)), &path, 0.0);
    let region = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)]), holes: vec![] };
    let plane = Plane { origin: v(10.0, 0.0, 0.0), x: Vec3::X, y: Vec3::Z };
    let volume = measure(&sweep_with(&plane, &region, &path, &ctl).unwrap()).unwrap().volume;
    assert!((volume - TAU * 10.5).abs() < 2e-3, "{volume}");
}

/// Along the ellipse where the plane z = x/2 cuts the cylinder, the section's angle to the face
/// is held wherever the path climbs or turns: at the point (10 cos u, 10 sin u, 5 cos u) with the
/// radius n and the direction of travel t, the strip leaning by 30 degrees runs out along
/// n cos 30° + (t × n) sin 30°, right-handed about t.
#[test]
fn a_leaning_strip_keeps_its_angle_to_the_face_along_an_ellipse() {
    let drum = cylinder(v(0.0, 0.0, -10.0), Vec3::Z, 10.0, 20.0).unwrap();
    let long = 1.25f64.sqrt();
    let frame = Frame { origin: [0.0; 3], x_axis: [1.0 / long, 0.0, 0.5 / long], y_axis: [0.0, 1.0, 0.0] };
    let path = curve_path(&Curve::Ellipse { frame, radii: [10.0 * long, 10.0] }, [0.0, 1.5 * PI]).unwrap();
    let mut ctl = over(&drum, &at(&drum, v(-10.0, 0.0, 0.0)), &path, 0.0);
    ctl.lean = PI / 6.0;
    let plane = Plane { origin: v(10.0, 0.0, 5.0), x: Vec3::X, y: Vec3::Z };
    let sheet = strip(&plane, &path, &ctl).unwrap();
    let places: Vec<Vec3> = (0..=1000)
        .flat_map(|i| {
            let (s, c) = (1.5 * PI * f64::from(i) / 1000.0).det_sin_cos();
            let p = v(10.0 * c, 10.0 * s, 5.0 * c);
            let (n, t) = (v(c, s, 0.0), v(-10.0 * s, 10.0 * c, -5.0 * s).normalized().unwrap());
            let out = n * 0.75f64.sqrt() + t.cross(n) * 0.5;
            [p, p + out * 0.5, p + out]
        })
        .collect();
    let off = furthest(&sheet, &places);
    // 1e-5 over the strip's 1 mm is 6e-4 degrees.
    assert!(off < 1e-5, "{off}");
}

/// A quarter of a great circle over the ball's pole on either side: a flat ring sector between
/// radius 10 and 11, of area (π/2) (11² - 10²) / 2, though the ball's surface is singular there.
#[test]
fn a_path_over_a_balls_pole_is_followed() {
    let ball = sphere(Vec3::ZERO, 10.0).unwrap();
    let r = 10.0 * 0.5f64.sqrt();
    let path = [PathSeg::Arc { a: v(-r, 0.0, r), center: Vec3::ZERO, axis: Vec3::Y, angle: FRAC_PI_2 }];
    let ctl = over(&ball, &(0..ball.face_count()).collect::<Vec<_>>(), &path, 0.0);
    let out = v(-r, 0.0, r) * 0.1;
    let sheet = strip(&Plane { origin: v(-r, 0.0, r), x: out, y: Vec3::Y }, &path, &ctl).unwrap();
    let area = measure(&sheet).unwrap().area;
    assert!((area - FRAC_PI_2 * 10.5).abs() < 1e-5, "{area}");
}

/// Along a flat face the orientation is the direction of its normal, so the solid is the one that
/// makes, bit for bit.
#[test]
fn along_a_flat_face_it_is_the_direction_of_its_normal() {
    let block = box_solid(v(-20.0, -20.0, -20.0), v(20.0, 20.0, 0.0)).unwrap();
    let path =
        [line(v(-10.0, 0.0, 0.0), v(0.0, 0.0, 0.0)), PathSeg::Arc { a: Vec3::ZERO, center: v(0.0, 5.0, 0.0), axis: Vec3::Z, angle: FRAC_PI_2 }];
    let ctl = over(&block, &at(&block, v(-10.0, 3.0, 0.0)), &path, 0.0);
    assert_eq!(ctl.orientation, SweepOrientation::Direction(Vec3::Z));
}

/// A bar of section 1 × 1 over the block's edge: 10 along the top, 10 down the front, and the
/// corner's 1 × 1 outside it: an L of area 11² - 10² = 21, 1 wide.
#[test]
fn a_bar_turns_over_an_edge_crossed_squarely() {
    let block = box_solid(v(-20.0, -20.0, -20.0), Vec3::new(0.0, 20.0, 0.0)).unwrap();
    let path = [line(v(-10.0, 0.0, 0.0), Vec3::ZERO), line(Vec3::ZERO, v(0.0, 0.0, -10.0))];
    let faces = at(&block, Vec3::ZERO);
    assert_eq!(faces.len(), 2);
    let ctl = over(&block, &faces, &path, 0.0);
    let region = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)]), holes: vec![] };
    let plane = Plane { origin: v(-10.0, -0.5, 0.0), x: Vec3::Y, y: Vec3::Z };
    let m = measure(&sweep_with(&plane, &region, &path, &ctl).unwrap()).unwrap();
    assert!((m.volume - 21.0).abs() < 1e-6, "{}", m.volume);
    // A quarter of the block's height further back the same path crosses the edge at 45 degrees.
    let slant = [line(v(-10.0, 0.0, 0.0), v(0.0, 10.0, 0.0)), line(v(0.0, 10.0, 0.0), v(0.0, 15.0, -5.0))];
    let e = sweep_over_faces(&block, &faces, &slant, 0.0).unwrap_err().to_string();
    assert!(e.contains("crosses a sharp edge at a slant at (0.000, 10.000, 0.000)"), "{e}");
}

/// With a twist of a quarter turn and an end scale of 2, the strip ends 2 long along t × n: the
/// right-handed quarter turn of the radius about the direction of travel.
#[test]
fn twist_and_scale_run_on_top() {
    let drum = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 10.0).unwrap();
    let path = helix();
    let mut ctl = over(&drum, &at(&drum, v(-10.0, 0.0, 5.0)), &path, FRAC_PI_2);
    ctl.scale = 2.0;
    let sheet = strip(&Plane { origin: v(10.0, 0.0, 0.0), x: Vec3::X, y: Vec3::Z }, &path, &ctl).unwrap();
    let c = 10.0 / TAU;
    let t = v(0.0, 10.0, c) * (1.0 / (100.0 + c * c).sqrt());
    // Half way the strip is 1.5 long, 45 degrees round from the radius there, (-1, 0, 0).
    let (back, n) = (v(0.0, -t.y, t.z), v(-1.0, 0.0, 0.0));
    let half = v(-10.0, 0.0, 5.0) + (n + back.cross(n)) * (1.5 * 0.5f64.sqrt());
    let off = furthest(&sheet, &[v(10.0, 0.0, 10.0) + t.cross(Vec3::X) * 2.0, half]);
    assert!(off < 1e-5, "{off}");
}

#[test]
fn paths_the_faces_do_not_carry_are_refused_with_the_place() {
    let block = box_solid(v(-20.0, -20.0, -20.0), v(20.0, 20.0, 0.0)).unwrap();
    let top = at(&block, Vec3::ZERO);
    let refused = |faces: &[usize], path: &[PathSeg]| sweep_over_faces(&block, faces, path, 0.0).unwrap_err().to_string();
    // 3 past the top's edge at x = 20.
    let e = refused(&top, &[line(Vec3::ZERO, v(23.0, 0.0, 0.0))]);
    assert!(e.contains("leaves the picked faces: at (23.000, 0.000, 0.000) it is 3.000 mm from them"), "{e}");
    // Beside the face: 2 above it all along.
    let e = refused(&top, &[line(v(0.0, 0.0, 2.0), v(10.0, 0.0, 2.0))]);
    assert!(e.contains("it is 2.000 mm from them"), "{e}");
    // The front's own edge with the top, both picked.
    let along = [line(v(20.0, -5.0, 0.0), v(20.0, 5.0, 0.0))];
    let e = refused(&at(&block, v(20.0, 0.0, 0.0)), &along);
    assert!(e.contains("along the edge between two of the picked faces"), "{e}");
    assert_eq!(sweep_over_faces(&block, &top, &along, 0.0).unwrap(), SweepOrientation::Direction(Vec3::Z));
    // Nothing to follow, faces there are not, and numbers that are none.
    for (faces, path) in [
        (vec![], along.to_vec()),
        (vec![99], along.to_vec()),
        (top.clone(), vec![]),
        (top.clone(), vec![line(Vec3::ZERO, Vec3::ZERO)]),
        (top.clone(), vec![line(Vec3::ZERO, v(f64::NAN, 0.0, 0.0))]),
    ] {
        assert!(sweep_over_faces(&block, &faces, &path, 0.0).is_err());
    }
}

/// Stations and leans that no sweep can take are refused before anything is built.
#[test]
fn hostile_options_are_refused() {
    let plane = Plane { origin: v(10.0, 0.0, 0.0), x: Vec3::X, y: Vec3::Z };
    let path = helix();
    let drum = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 10.0).unwrap();
    let good = over(&drum, &at(&drum, v(-10.0, 0.0, 5.0)), &path, 0.0);
    let SweepOrientation::Stations(runs) = good.orientation.clone() else { panic!("stations") };
    let mut bad = runs.clone();
    bad[0][3].normal = v(f64::NAN, 0.0, 0.0);
    let with = |stations| SweepOptions { orientation: SweepOrientation::Stations(stations), ..SweepOptions::default() };
    for ctl in [
        with(vec![]),
        with(vec![vec![]]),
        with(bad),
        with(vec![runs[0].clone(), runs[0].clone()]),
        SweepOptions { lean: f64::NAN, ..good.clone() },
        SweepOptions { lean: 7.0, ..good.clone() },
        SweepOptions { lean: 1.0, ..SweepOptions::default() },
    ] {
        assert!(strip(&plane, &path, &ctl).is_err(), "{:?}", ctl.lean);
    }
}
