//! What sweeps and lofts name their faces, and what they say when they can't be made.

use std::f64::consts::{FRAC_PI_2, TAU};

use solidcraft_kernel_api::{Loop2, PathSpan, Plane, RailFit, Region2, Seg2, SweepOptions, Vec2};

use super::*;

const TOP: Plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };

fn square(half: f64) -> Loop2 {
    Loop2::polygon(&[(-half, -half), (half, -half), (half, half), (-half, half)].map(|(x, y)| Vec2::new(x, y)))
}

fn up(height: f64) -> PathSpan {
    PathSpan::Line { a: Vec3::ZERO, b: v(0.0, 0.0, height) }
}

/// A quarter turn of radius `r` from the origin, from straight up towards +x.
fn bend(r: f64) -> PathSpan {
    PathSpan::Arc { a: Vec3::ZERO, center: v(r, 0.0, 0.0), axis: Vec3::Y, angle: FRAC_PI_2 }
}

fn swept(region: &Region2, path: &[PathSpan], options: &SweepOptions) -> Result<Arc<dyn HeldBody>, BackendError> {
    ScxKernel.sweep(&TOP, region, path, options).expect("scx takes it")
}

/// The origins of every face, in order.
fn origins(b: &dyn HeldBody) -> Vec<Vec<FaceOrigin>> {
    let mut all: Vec<_> = b.history().unwrap().unwrap().faces.into_iter().map(|(_, from)| from.origins).collect();
    all.sort();
    all
}

/// Round a bend each side of a square tube, and its bore of one circle, is one wall, known by its
/// segment, the bore's after the outline's.
#[test]
fn a_swept_tube_names_each_wall_by_its_segment() {
    let bore = Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius: 2.0, start: 0.0, sweep: TAU }] };
    let tube = Region2 { outer: square(4.0), holes: vec![bore] };
    let made = swept(&tube, &[bend(20.0)], &SweepOptions::default()).unwrap();
    let mut want: Vec<Vec<FaceOrigin>> = (0..5).map(|segment| vec![FaceOrigin::Profile { segment }]).collect();
    want.extend([false, true].map(|end| vec![FaceOrigin::Cap { end }]));
    want.sort();
    assert_eq!(origins(&*made), want);
}

/// Each wall of a loft is known by the segment it has on every section: 0 to 3 on the first square
/// and 4 to 7 on the second.
#[test]
fn a_lofts_wall_is_named_by_a_segment_of_every_section() {
    let top = Plane { origin: v(0.0, 0.0, 20.0), ..TOP };
    let made = ScxKernel.loft(&[(TOP, square(10.0)), (top, square(5.0))], &[], RailFit::Scale).unwrap().unwrap();
    let mut want: Vec<Vec<FaceOrigin>> = (0..4).map(|s| vec![FaceOrigin::Profile { segment: s }, FaceOrigin::Profile { segment: s + 4 }]).collect();
    want.extend([false, true].map(|end| vec![FaceOrigin::Cap { end }]));
    want.sort();
    assert_eq!(origins(&*made), want);
}

/// 100,000 half circles in a row, a corner between any two: the turn of them all is added up once, and not
/// once for each, which would take 10,000,000,000 steps that no cancel ends.
#[test]
fn a_path_of_many_arcs_is_turned_down_at_once() {
    let arcs: Vec<PathSpan> = (0..100_000)
        .map(|i| f64::from(i) * 10.0)
        .map(|x| PathSpan::Arc { a: v(x, 0.0, 0.0), center: v(x + 5.0, 0.0, 0.0), axis: Vec3::Y, angle: std::f64::consts::PI })
        .collect();
    let refused = swept(&Region2 { outer: square(1.0), holes: Vec::new() }, &arcs, &SweepOptions::default()).err().expect("turned down");
    assert!(refused.to_string().contains("more than half a circle"), "{refused}");
}

/// A rail that stops 5 mm short of a path 100 long says so, and a profile that reaches 4 into a bend of
/// radius 3 is told the bend's piece as the user counts it.
#[test]
fn a_refused_sweep_says_what_to_change() {
    let region = Region2 { outer: square(4.0), holes: Vec::new() };
    let short = SweepOptions { rails: vec![vec![v(4.0, 0.0, 0.0), v(4.0, 0.0, 95.0)]], ..SweepOptions::default() };
    let said = swept(&region, &[up(100.0)], &short).unwrap_err().to_string();
    assert!(said.contains("stops 5 mm short of the path's end") && said.contains("95.0%"), "{said}");

    let tight = PathSpan::Arc { a: v(0.0, 0.0, 10.0), center: v(3.0, 0.0, 10.0), axis: Vec3::Y, angle: FRAC_PI_2 };
    let twist = SweepOptions { twist: 0.1, ..SweepOptions::default() };
    let said = swept(&region, &[up(10.0), tight], &twist).unwrap_err().to_string();
    assert!(said.contains("in piece 2 of the path the radius is 3 mm"), "{said}");
}
