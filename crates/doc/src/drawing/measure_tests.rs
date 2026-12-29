use cad_geom::det::DetMath;
use std::f64::consts::PI;

use super::*;
use solidcraft_geom::drawing_view::{NamedView, basis_looking};

use AngleFrom::{Edge, ModelAxis};
use LinearDirection::{Aligned, Along, Horizontal, Vertical};
use Reading::{Projected, True};
use SetKind::{Baseline, Ordinate};

/// Paper x along X, y along Z.
fn front() -> Plane {
    NamedView::Front.basis()
}

/// From the (1, -1, 1) corner.
fn iso() -> Plane {
    NamedView::IsoFrontRight.basis()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * b.abs().max(1.0)
}

fn reads(m: Result<Measured>) -> (f64, bool) {
    let m = m.unwrap();
    (m.value, m.foreshortened)
}

fn degrees(m: Result<Measured>) -> f64 {
    m.unwrap().value.to_degrees()
}

fn refused<T: std::fmt::Debug>(result: Result<T>, says: &str) {
    match result {
        Err(Invalid(message)) => assert!(message.contains(says), "{message:?} doesn't say {says:?}"),
        other => panic!("expected a refusal saying {says:?}, got {other:?}"),
    }
}

/// From (0, 0, 0) to (30, 0, 40) in the front view: 30 across, 40 up, 50 aligned, 70/√2 along
/// (1, 1), 30 along (-2, 0); none foreshortened, and the true length is 50 too.
#[test]
fn a_segment_in_the_views_plane_reads_its_lengths() {
    let (a, b) = (Vec3::ZERO, Vec3::new(30.0, 0.0, 40.0));
    let cases = [
        (Horizontal, 30.0),
        (Vertical, 40.0),
        (Aligned, 50.0),
        (Along(Vec2::new(1.0, 1.0)), 70.0 / 2f64.sqrt()),
        (Along(Vec2::new(-2.0, 0.0)), 30.0),
    ];
    for (direction, value) in cases {
        let (v, foreshortened) = reads(linear(&front(), a, b, direction, Projected));
        assert!(close(v, value) && !foreshortened, "{direction:?}: {v}");
    }
    assert_eq!(reads(linear(&front(), a, b, Aligned, True)), (50.0, false));
}

/// The same segment 20 mm deeper at one end, to (30, 20, 40): still 30, 40 and 50 as the view
/// shows it, now foreshortened; its true length √2900. Scale and place don't enter: a view moved
/// along its normal reads the same.
#[test]
fn a_segment_out_of_the_views_plane_is_foreshortened() {
    let (a, b) = (Vec3::ZERO, Vec3::new(30.0, 20.0, 40.0));
    for (direction, value) in [(Horizontal, 30.0), (Vertical, 40.0), (Aligned, 50.0)] {
        let (v, foreshortened) = reads(linear(&front(), a, b, direction, Projected));
        assert!(close(v, value) && foreshortened, "{direction:?}: {v}");
    }
    let (v, foreshortened) = reads(linear(&front(), a, b, Aligned, True));
    assert!(close(v, 2900f64.sqrt()) && foreshortened);
    let moved = Plane { origin: Vec3::new(5.0, -300.0, 7.0), ..front() };
    let (v, foreshortened) = reads(linear(&moved, a, b, Aligned, Projected));
    assert!(close(v, 50.0) && foreshortened, "{v}");
}

/// A 50 mm cube edge along X in the front-right isometric view: 50·√(2/3) as drawn, 50 true,
/// foreshortened either way.
#[test]
fn a_cube_edge_in_an_isometric_view() {
    let edge = (Vec3::ZERO, Vec3::new(50.0, 0.0, 0.0));
    let (drawn, foreshortened) = reads(linear(&iso(), edge.0, edge.1, Aligned, Projected));
    assert!(close(drawn, 50.0 * (2.0f64 / 3.0).sqrt()) && foreshortened, "{drawn}");
    let (true_length, foreshortened) = reads(linear(&iso(), edge.0, edge.1, Aligned, True));
    assert!(close(true_length, 50.0) && foreshortened);
}

/// A 30° bevel in the front view, from its low end: 30° to the horizontal, 60° to the vertical,
/// 30° to the X axis and 60° to a vertical edge, none foreshortened; from its high end it reads
/// the other side, 150° to the horizontal. The true angle to X is 30° too; to an axis leaning out
/// of the view, (1, 1, 0), it is 30° as drawn and foreshortened. The Y axis is seen end-on in
/// this view, so an angle to it is refused.
#[test]
fn a_bevel_reads_its_angles_to_the_view_and_the_model() {
    let rise = 30f64.to_radians();
    let bevel = (Vec3::ZERO, Vec3::new(rise.det_cos(), 0.0, rise.det_sin()) * 10.0);
    let upright = Edge(Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0));
    for (from, value) in [(AngleFrom::Horizontal, 30.0), (AngleFrom::Vertical, 60.0), (ModelAxis(Vec3::X), 30.0), (upright, 60.0)] {
        let m = angle(&front(), bevel, from, Projected).unwrap();
        assert!(close(m.value.to_degrees(), value) && !m.foreshortened, "{from:?}: {}", m.value.to_degrees());
    }
    assert!(close(degrees(angle(&front(), (bevel.1, bevel.0), AngleFrom::Horizontal, Projected)), 150.0));
    assert!(close(degrees(angle(&front(), bevel, ModelAxis(Vec3::X), True)), 30.0));
    let leaning = angle(&front(), bevel, ModelAxis(Vec3::new(1.0, 1.0, 0.0)), Projected).unwrap();
    assert!(close(leaning.value.to_degrees(), 30.0) && leaning.foreshortened, "an axis leaning out of the view: {leaning:?}");
    refused(angle(&front(), bevel, ModelAxis(Vec3::Y), Projected), "end-on");
}

/// The X and Z axes in the front-right isometric view (both toward the viewer) are 120° apart as
/// drawn and 90° in the model, foreshortened; X and Y, one away from the viewer, are 60° as drawn.
#[test]
fn model_axes_in_an_isometric_view() {
    let x = (Vec3::ZERO, Vec3::X * 50.0);
    let drawn = angle(&iso(), x, ModelAxis(Vec3::Z), Projected).unwrap();
    assert!(close(drawn.value.to_degrees(), 120.0) && drawn.foreshortened, "{drawn:?}");
    assert!(close(degrees(angle(&iso(), x, ModelAxis(Vec3::Z), True)), 90.0));
    assert!(close(degrees(angle(&iso(), x, Edge(Vec3::ZERO, Vec3::Y), Projected)), 60.0));
}

/// What can't be measured, each refused with its reason.
#[test]
fn what_cant_be_measured_is_refused() {
    let (a, b) = (Vec3::ZERO, Vec3::new(30.0, 0.0, 40.0));
    for p in [Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(0.0, f64::INFINITY, 0.0), Vec3::new(0.0, 0.0, 1.000_000_1e12)] {
        refused(linear(&front(), a, p, Aligned, Projected), "model point");
        refused(angle(&front(), (p, b), AngleFrom::Horizontal, Projected), "model point");
    }
    linear(&front(), Vec3::new(-1e12, 0.0, 0.0), Vec3::new(1e12, 0.0, 0.0), Horizontal, Projected).unwrap();
    refused(linear(&front(), a, a, Aligned, True), "no length");
    refused(linear(&front(), a, a + Vec3::X * 1e-10, Horizontal, Projected), "no length");
    let skewed = Plane { x: Vec3::new(2.0, 0.0, 0.0), ..front() };
    refused(linear(&skewed, a, b, Horizontal, Projected), "basis");
    refused(angle(&skewed, (a, b), AngleFrom::Horizontal, Projected), "basis");
    for along in [Vec2::ZERO, Vec2::new(f64::NAN, 1.0), Vec2::new(f64::INFINITY, 0.0)] {
        refused(linear(&front(), a, b, Along(along), Projected), "direction to measure along");
    }
    refused(linear(&front(), a, Vec3::new(0.0, 0.0, 40.0), Horizontal, Projected), "would read 0");
    refused(linear(&front(), a, Vec3::new(0.0, 25.0, 0.0), Aligned, Projected), "would read 0");
    for direction in [Horizontal, Vertical, Along(Vec2::X)] {
        refused(linear(&front(), a, b, direction, True), "true length");
    }
    let edge = (a, b);
    refused(angle(&front(), edge, Edge(a, b * 2.0), Projected), "parallel");
    refused(angle(&front(), edge, Edge(b, a), Projected), "parallel");
    refused(angle(&front(), edge, Edge(b, a), True), "parallel");
    refused(angle(&front(), (a, Vec3::new(0.0, 25.0, 0.0)), AngleFrom::Horizontal, Projected), "end-on");
    refused(angle(&front(), edge, AngleFrom::Horizontal, True), "true angle");
    refused(angle(&front(), edge, AngleFrom::Vertical, True), "true angle");
    for axis in [Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 1.0), Vec3::new(1e308, 1e308, 0.0)] {
        refused(angle(&front(), edge, ModelAxis(axis), Projected), "model axis");
    }
    refused(angle(&front(), edge, Edge(a, a), Projected), "no length");
    // A chain is 3 points or more, each past the one before along its line.
    let (p, q) = (Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 5.0));
    refused(chain(&front(), &[], Horizontal), "no points");
    refused(chain(&front(), &[a, p], Horizontal), "at least 3 points");
    refused(chain(&front(), &[a, q, p], Horizontal), "one way");
    refused(chain(&front(), &[a, Vec3::new(0.0, 0.0, 9.0), q], Horizontal), "one way");
    refused(chain(&front(), &[a, p, p, q], Horizontal), "no length");
    refused(chain(&front(), &[a, p, Vec3::new(0.0, 30.0, 0.0)], Aligned), "one point in this view");
    refused(chain(&front(), &[a, p, q], Along(Vec2::ZERO)), "direction to measure along");
    refused(chain(&front(), &[a, Vec3::new(f64::NAN, 0.0, 0.0), q], Horizontal), "model point");
    refused(chain(&skewed, &[a, p, q], Horizontal), "basis");
}

/// A linear dimension that would read 0 is still refused, and the refusal names the direction it
/// measured along and what to use instead (#34609): the 40 x 30 x 20 box's corners (0,0,0) and
/// (0,0,20) are one above the other in the front view (paper x along X, y along Z), so a horizontal
/// dimension between them reads 0 while a vertical or aligned one reads 20; (0,0,0) and (40,0,0) are
/// side by side, so a vertical one reads 0. Corners one behind the other (along Y, the view's
/// normal) read 0 whichever way they are measured, so their refusal says so and not a direction.
#[test]
fn a_linear_dimension_that_reads_0_names_its_direction() {
    let (corner, above, beside, behind) = (Vec3::ZERO, Vec3::new(0.0, 0.0, 20.0), Vec3::new(40.0, 0.0, 0.0), Vec3::new(0.0, 30.0, 0.0));
    let says = |result: Result<Measured>, message: &str| match result {
        Err(Invalid(why)) => assert_eq!(why, message),
        other => panic!("expected the refusal {message:?}, got {other:?}"),
    };
    says(linear(&front(), corner, above, Horizontal, Projected), READS_ZERO_HORIZONTAL);
    assert!(READS_ZERO_HORIZONTAL.contains("horizontal") && READS_ZERO_HORIZONTAL.contains("vertical or aligned"));
    assert!(close(reads(linear(&front(), corner, above, Vertical, Projected)).0, 20.0));
    assert!(close(reads(linear(&front(), corner, above, Aligned, Projected)).0, 20.0));
    says(linear(&front(), corner, beside, Vertical, Projected), READS_ZERO_VERTICAL);
    assert!(READS_ZERO_VERTICAL.contains("vertical") && READS_ZERO_VERTICAL.contains("horizontal or aligned"));
    says(linear(&front(), corner, above, Along(Vec2::new(2.0, 0.0)), Projected), READS_ZERO_ALONG);
    for direction in [Horizontal, Vertical, Aligned, Along(Vec2::X)] {
        says(linear(&front(), corner, behind, direction, Projected), READS_ZERO_END_ON);
    }
}

/// A corner at 0 and hole centres at 10, 30 and 60 along the front view's horizontal read 10, 20
/// and 30, adding up to the overall 60; given the other way round, the members come last to first,
/// and a direction given against the chain's way reads the same. Aligned up a slope, each member is
/// its own part of the line, and a point behind the view's plane makes its members, and so the
/// chain, foreshortened.
#[test]
fn a_chain_reads_each_point_to_the_next_along_one_line() {
    let values = |c: Chain| c.members.iter().map(|m| m.value).collect::<Vec<_>>();
    let holes = [Vec3::ZERO, Vec3::new(10.0, 0.0, 15.0), Vec3::new(30.0, 0.0, 15.0), Vec3::new(60.0, 0.0, 15.0)];
    let across = chain(&front(), &holes, Horizontal).unwrap();
    assert_eq!(across.overall, Measured { value: 60.0, foreshortened: false });
    assert!((across.members.iter().map(|m| m.value).sum::<f64>() - 60.0).abs() <= 1e-9);
    assert_eq!(values(across), [10.0, 20.0, 30.0]);
    let mut back = holes;
    back.reverse();
    assert_eq!(values(chain(&front(), &back, Horizontal).unwrap()), [30.0, 20.0, 10.0]);
    assert_eq!(values(chain(&front(), &holes, Along(Vec2::new(-3.0, 0.0))).unwrap()), [10.0, 20.0, 30.0]);
    // Up a 3-4-5 slope, then with its third point 7 behind the view's plane.
    let slope = [Vec3::ZERO, Vec3::new(3.0, 0.0, 4.0), Vec3::new(9.0, 0.0, 12.0), Vec3::new(12.0, 0.0, 16.0)];
    let parts = |c: Chain| values(c).iter().zip([5.0, 10.0, 5.0]).all(|(v, part)| close(*v, part));
    assert!(parts(chain(&front(), &slope, Aligned).unwrap()));
    let mut behind = slope;
    behind[2].y = 7.0;
    let tilted = chain(&front(), &behind, Aligned).unwrap();
    assert_eq!(tilted.members.iter().map(|m| m.foreshortened).collect::<Vec<_>>(), [false, true, true]);
    assert!(tilted.overall.foreshortened && close(tilted.overall.value, 20.0), "{tilted:?}");
    assert!(parts(tilted), "as the view shows them");
}

/// From a corner at 0, hole centres at 10, 30 and 60 along the front view's horizontal read 10, 30
/// and 60 in any order, the farthest 60; a centre above another reads the same, and one in line with
/// the origin reads 0. The line runs from the origin to the last target, whichever way that is, and
/// a target before the origin along it is refused; a point behind the view's plane is foreshortened.
#[test]
fn a_set_reads_each_target_from_its_origin() {
    let values = |set: FromOrigin| set.members.iter().map(|m| m.value).collect::<Vec<_>>();
    let at = |x: f64, z: f64| Vec3::new(x, 0.0, z);
    let holes = [at(30.0, 15.0), at(10.0, 15.0), at(60.0, 15.0)];
    let set = from_origin(&front(), Vec3::ZERO, &holes, Horizontal, Baseline).unwrap();
    assert_eq!(set.farthest, Measured { value: 60.0, foreshortened: false });
    assert_eq!(values(set), [30.0, 10.0, 60.0]);
    let column = [at(30.0, 5.0), at(30.0, 25.0), at(0.0, 40.0), at(60.0, 0.0)];
    assert_eq!(values(from_origin(&front(), Vec3::ZERO, &column, Horizontal, Baseline).unwrap()), [30.0, 30.0, 0.0, 60.0]);
    // From the right-hand end, the line runs left: the same distances.
    let from_right = from_origin(&front(), at(60.0, 0.0), &[at(30.0, 15.0), at(0.0, 15.0)], Horizontal, Baseline).unwrap();
    assert_eq!(values(from_right), [30.0, 60.0]);
    assert_eq!(values(from_origin(&front(), Vec3::ZERO, &[at(0.0, 30.0), at(0.0, 10.0)], Vertical, Baseline).unwrap()), [30.0, 10.0]);
    let slope = from_origin(&front(), Vec3::ZERO, &[at(3.0, 4.0), at(6.0, 8.0)], Aligned, Baseline).unwrap();
    assert!(values(slope).iter().zip([5.0, 10.0]).all(|(v, w)| close(*v, w)));
    // Aligned runs from the origin to the last target, whichever way the others lie.
    assert_eq!(values(from_origin(&front(), Vec3::ZERO, &[at(10.0, 0.0), at(0.0, 10.0)], Aligned, Baseline).unwrap()), [0.0, 10.0]);
    let behind = from_origin(&front(), Vec3::ZERO, &[Vec3::new(10.0, 7.0, 0.0), at(20.0, 0.0)], Horizontal, Baseline).unwrap();
    assert_eq!(behind.members.iter().map(|m| m.foreshortened).collect::<Vec<_>>(), [true, false]);
    refused(from_origin(&front(), Vec3::ZERO, &[], Horizontal, Baseline), "no targets");
    refused(from_origin(&front(), Vec3::ZERO, &[at(-5.0, 0.0), at(20.0, 0.0)], Horizontal, Baseline), "before its origin");
    // The line runs toward the farthest target, whatever the order: one in line with the origin
    // reads 0 wherever it comes, the origin itself among them, and noise on it changes nothing.
    let reads = |set: FromOrigin, want: [f64; 3]| values(set).iter().zip(want).all(|(v, w)| (v - w).abs() <= 1e-9);
    for in_line in [at(0.0, 5.0), Vec3::ZERO, at(-1e-12, 5.0), at(1e-12, 5.0)] {
        let left = [at(-10.0, 0.0), at(-20.0, 0.0), in_line];
        assert!(reads(from_origin(&front(), Vec3::ZERO, &left, Horizontal, Baseline).unwrap(), [10.0, 20.0, 0.0]), "{in_line:?} last");
        let first = [in_line, at(-10.0, 0.0), at(-20.0, 0.0)];
        assert!(reads(from_origin(&front(), Vec3::ZERO, &first, Horizontal, Baseline).unwrap(), [0.0, 10.0, 20.0]), "{in_line:?} first");
    }
    refused(from_origin(&front(), Vec3::ZERO, &[at(0.0, 5.0), Vec3::ZERO], Horizontal, Baseline), "all lie in line with its origin");
    refused(from_origin(&front(), Vec3::ZERO, &[at(10.0, 0.0), Vec3::ZERO], Aligned, Baseline), "one point in this view");
    refused(from_origin(&front(), Vec3::ZERO, &[at(f64::NAN, 0.0), at(20.0, 0.0)], Horizontal, Baseline), "model point");
    refused(from_origin(&front(), Vec3::ZERO, &[at(10.0, 0.0)], Along(Vec2::ZERO), Baseline), "direction to measure along");
}

/// An ordinate set reads each target's distance with a sign (#15539): from the hole at x = 30, holes
/// at 10, 30 and 60 read -20, 0 and 30, in any order, the farthest 30 away. A horizontal line runs
/// right and a vertical one up: a set wholly before its origin reads negative, one after it as a
/// baseline set does. An aligned line, or one along a direction, runs toward the last target, so a
/// saved leftward set of either keeps its positive numbers. A target in line with the origin, or within noise of it, reads 0, never -0;
/// a set whose targets are all in line with its origin is refused, and so is a hostile point.
#[test]
fn an_ordinate_set_reads_targets_before_its_origin_as_negative() {
    let values = |set: &FromOrigin| set.members.iter().map(|m| m.value).collect::<Vec<_>>();
    let at = |x: f64, z: f64| Vec3::new(x, 0.0, z);
    let plate = from_origin(&front(), at(30.0, 15.0), &[at(10.0, 15.0), at(30.0, 15.0), at(60.0, 15.0)], Horizontal, Ordinate).unwrap();
    assert_eq!(values(&plate), [-20.0, 0.0, 30.0]);
    assert_eq!(plate.farthest, Measured { value: 30.0, foreshortened: false });
    let shuffled = from_origin(&front(), at(30.0, 15.0), &[at(60.0, 15.0), at(10.0, 15.0)], Horizontal, Ordinate).unwrap();
    assert_eq!(values(&shuffled), [30.0, -20.0]);
    // The farther side decides nothing: the farthest is 50 away, before the origin.
    let left_far = from_origin(&front(), at(40.0, 0.0), &[at(-10.0, 0.0), at(60.0, 0.0)], Horizontal, Ordinate).unwrap();
    assert_eq!((values(&left_far), left_far.farthest.value), (vec![-50.0, 20.0], 50.0));
    // Wholly before the origin, right or down of it: negative. After it: a baseline set's numbers.
    assert_eq!(values(&from_origin(&front(), at(60.0, 0.0), &[at(30.0, 15.0), at(0.0, 15.0)], Horizontal, Ordinate).unwrap()), [-30.0, -60.0]);
    assert_eq!(values(&from_origin(&front(), at(0.0, 30.0), &[at(0.0, 10.0)], Vertical, Ordinate).unwrap()), [-20.0]);
    let after = [at(30.0, 15.0), at(10.0, 15.0), at(60.0, 15.0)];
    assert_eq!(
        values(&from_origin(&front(), Vec3::ZERO, &after, Horizontal, Ordinate).unwrap()),
        values(&from_origin(&front(), Vec3::ZERO, &after, Horizontal, Baseline).unwrap())
    );
    // Aligned, or along a direction, the last target's side is positive, whichever way it lies: a
    // leftward set saved before reads +10 and +20 still, as a baseline set does.
    for direction in [Aligned, Along(Vec2::new(2.0, 0.0)), Along(Vec2::new(-2.0, 0.0))] {
        let leftward = [at(-10.0, 0.0), at(-20.0, 0.0)];
        let set = from_origin(&front(), Vec3::ZERO, &leftward, direction, Ordinate).unwrap();
        assert_eq!(values(&set), [10.0, 20.0], "{direction:?}");
        assert_eq!(values(&set), values(&from_origin(&front(), Vec3::ZERO, &leftward, direction, Baseline).unwrap()), "{direction:?}");
        let both = from_origin(&front(), Vec3::ZERO, &[at(-10.0, 0.0), at(20.0, 0.0)], direction, Ordinate).unwrap();
        assert_eq!(values(&both), [-10.0, 20.0], "{direction:?}");
    }
    // A last target in line with the origin decides nothing: the farthest target does.
    let in_line = from_origin(&front(), Vec3::ZERO, &[at(-10.0, 0.0), at(0.0, 5.0)], Along(Vec2::new(2.0, 0.0)), Ordinate).unwrap();
    assert_eq!(values(&in_line), [10.0, 0.0]);
    let aligned = from_origin(&front(), Vec3::ZERO, &[at(3.0, 4.0), at(-6.0, -8.0)], Aligned, Ordinate).unwrap();
    assert!(values(&aligned).iter().zip([-5.0, 10.0]).all(|(v, w)| close(*v, w)), "{aligned:?}");
    // At the origin, a hair either side of it, or a -0 coordinate: 0, with a plus sign.
    for in_line in [Vec3::ZERO, at(0.0, 5.0), at(-1e-12, 5.0), at(1e-12, 5.0), Vec3::new(-0.0, 3.0, -0.0)] {
        let set = from_origin(&front(), Vec3::ZERO, &[in_line, at(-20.0, 0.0)], Horizontal, Ordinate).unwrap();
        assert!(set.members[0].value == 0.0 && set.members[0].value.is_sign_positive(), "{in_line:?}: {set:?}");
    }
    let tiny = from_origin(&front(), Vec3::ZERO, &[at(-1e-6, 0.0)], Horizontal, Ordinate).unwrap();
    assert!(tiny.members[0].value < 0.0, "a micron before the origin is still before it: {tiny:?}");
    let huge = from_origin(&front(), at(1e12, 0.0), &[at(-1e12, 0.0)], Horizontal, Ordinate).unwrap();
    assert_eq!(values(&huge), [-2e12]);
    refused(from_origin(&front(), Vec3::ZERO, &[], Horizontal, Ordinate), "no targets");
    refused(from_origin(&front(), Vec3::ZERO, &[at(0.0, 5.0), Vec3::ZERO], Horizontal, Ordinate), "all lie in line with its origin");
    refused(from_origin(&front(), Vec3::ZERO, &[at(10.0, 0.0), Vec3::ZERO], Aligned, Ordinate), "one point in this view");
    refused(from_origin(&front(), Vec3::ZERO, &[at(f64::NAN, 0.0)], Horizontal, Ordinate), "model point");
    refused(from_origin(&front(), Vec3::ZERO, &[at(10.0, 0.0)], Along(Vec2::ZERO), Ordinate), "direction to measure along");
}

/// A cylinder along X seen from the front has its silhouettes above and below its axis, and so does
/// one leaning back toward Y; in the isometric view every way is square to the axis and the view's
/// normal. Seen along its axis, a cylinder has no silhouettes.
#[test]
fn a_cylinders_silhouettes_are_square_to_its_axis_and_the_view() {
    let up = silhouette_side(&front(), Vec3::X * 5.0).unwrap();
    assert!(up.dist(Vec3::Z) < 1e-12 || up.dist(-Vec3::Z) < 1e-12, "{up:?}");
    let leaning = silhouette_side(&front(), Vec3::new(1.0, 1.0, 0.0)).unwrap();
    assert!(leaning.cross(Vec3::Z).len() < 1e-12, "{leaning:?}");
    for axis in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(1.0, -2.0, 0.5)] {
        let side = silhouette_side(&iso(), axis).unwrap();
        assert!(close(side.len(), 1.0) && side.dot(axis).abs() < 1e-12 && side.dot(iso().normal()).abs() < 1e-12, "{axis:?}");
    }
    refused(silhouette_side(&front(), Vec3::Y), "end-on");
    refused(silhouette_side(&front(), Vec3::new(0.0, -3.0, 0.0)), "end-on");
    refused(silhouette_side(&front(), Vec3::new(1e-12, 1.0, 0.0)), "end-on");
    refused(silhouette_side(&front(), Vec3::ZERO), "axis");
    refused(silhouette_side(&front(), Vec3::new(f64::NAN, 0.0, 1.0)), "axis");
    refused(silhouette_side(&Plane { x: Vec3::new(2.0, 0.0, 0.0), ..front() }, Vec3::X), "basis");
}

/// A ball of radius 5 at (1, 2, 3): its contour in a view is the great circle square to the view's
/// normal, from the view's horizontal round.
#[test]
fn a_spheres_contour_is_its_great_circle_square_to_the_view() {
    let ball = Sphere { center: Vec3::new(1.0, 2.0, 3.0), radius: 5.0 };
    for basis in [front(), iso()] {
        for k in 0..8 {
            let p = ball.contour_point(&basis, f64::from(k) * 0.8);
            assert!(close(p.dist(ball.center), 5.0) && (p - ball.center).dot(basis.normal()).abs() < 1e-12, "{p:?}");
        }
    }
    assert!(ball.contour_point(&front(), 0.0).dist(ball.center + front().x * 5.0) < 1e-12);
}

/// A cone's silhouettes are its two sides whose tangent planes hold the view's direction: each at
/// its half-angle to the axis, both in the view's plane and twice the half-angle apart when the
/// view's plane holds the axis (true), and still on the cone but foreshortened when it doesn't. Seen
/// along its axis, or within its half-angle of it, it has none.
#[test]
fn a_cones_silhouettes_are_its_sides_the_view_sees_edge_on() {
    let quarter = std::f64::consts::FRAC_PI_4;
    let cone = Cone { apex: Vec3::new(1.0, 2.0, 3.0), axis: Vec3::X * 2.0, half_angle: quarter };
    let ([a, b], foreshortened) = cone.silhouettes(&front()).unwrap();
    assert!(!foreshortened);
    for side in [a, b] {
        assert!(close(side.len(), 1.0) && close(side.dot(Vec3::X), quarter.det_cos()) && side.dot(front().normal()).abs() < 1e-12, "{side:?}");
    }
    assert!(close(a.dot(b), (2.0 * quarter).det_cos()), "{a:?} {b:?}");
    // Its axis up the view's normal's slant: each side still holds the view's direction in its tangent plane.
    let tilted = Cone { axis: Vec3::Z, half_angle: PI / 6.0, ..cone };
    let ([a, b], foreshortened) = tilted.silhouettes(&iso()).unwrap();
    assert!(foreshortened);
    for side in [a, b] {
        let normal = side.cross(Vec3::Z.cross(side));
        assert!(close(side.dot(Vec3::Z), (PI / 6.0).det_cos()) && normal.dot(iso().normal()).abs() < 1e-12, "{side:?}");
    }
    refused(Cone { axis: front().normal(), ..cone }.silhouettes(&front()), "end-on");
    refused(Cone { axis: Vec3::Z, half_angle: PI / 3.0, ..cone }.silhouettes(&iso()), "end-on");
    refused(Cone { half_angle: 0.0, ..cone }.silhouettes(&front()), "half-angle");
    refused(Cone { half_angle: std::f64::consts::FRAC_PI_2, ..cone }.silhouettes(&front()), "half-angle");
    refused(Cone { apex: Vec3::new(f64::NAN, 0.0, 0.0), ..cone }.silhouettes(&front()), "apex");
    refused(Cone { axis: Vec3::ZERO, ..cone }.silhouettes(&front()), "axis");
}

fn cylinder(origin: Vec3, axis: Vec3, radius: f64) -> Cylinder {
    Cylinder { origin, axis, radius }
}

/// Two shafts along X in the front view, radius 5 at the origin and radius 3 at z = 30: near to
/// near 22, near to far 28, far to near 32, far to far 38, whichever is given first; the same up
/// the view and 22√2 along (1, 1). Behind the first, or leaning back, the second still reads 22,
/// foreshortened. In the isometric view, two posts along Z read 10√2 between their axes.
#[test]
fn two_cylinders_read_between_the_silhouettes_given() {
    use SilhouetteSide::{Far, Near};
    let (a, b) = (cylinder(Vec3::ZERO, Vec3::X, 5.0), cylinder(Vec3::new(0.0, 0.0, 30.0), Vec3::X * 2.0, 3.0));
    let read = |a: &Cylinder, a_side, b: &Cylinder, b_side, direction| between_silhouettes(&front(), a, a_side, b, b_side, direction);
    let is = |read: Result<(Measured, [Vec3; 2])>, value, foreshortened| {
        let (v, f) = reads(read.map(|(m, _)| m));
        assert!(close(v, value) && f == foreshortened, "{v} {f}, not {value} {foreshortened}");
    };
    for (a_side, b_side, value) in [(Near, Near, 22.0), (Near, Far, 28.0), (Far, Near, 32.0), (Far, Far, 38.0)] {
        is(read(&a, a_side, &b, b_side, Aligned), value, false);
        is(read(&b, b_side, &a, a_side, Vertical), value, false);
    }
    let (m, ways) = read(&a, Near, &b, Near, Along(Vec2::new(1.0, 1.0))).unwrap();
    assert!(close(m.value, 22.0 * 2f64.sqrt()) && ways[0].dist(Vec3::Z) < 1e-12 && ways[1].dist(-Vec3::Z) < 1e-12, "{m:?} {ways:?}");
    let behind = cylinder(Vec3::new(0.0, 40.0, 30.0), -Vec3::X, 3.0);
    is(read(&a, Near, &behind, Near, Aligned), 22.0, true);
    let leaning = cylinder(Vec3::new(0.0, 0.0, 30.0), Vec3::new(1.0, 1.0, 0.0), 3.0);
    is(read(&a, Near, &leaning, Near, Aligned), 22.0, true);
    let posts = (cylinder(Vec3::ZERO, Vec3::Z, 2.0), cylinder(Vec3::new(10.0, 10.0, -7.0), Vec3::Z, 1.0));
    is(between_silhouettes(&iso(), &posts.0, Near, &posts.1, Near, Aligned), 200f64.sqrt() - 3.0, false);

    refused(read(&a, Near, &cylinder(Vec3::new(30.0, 0.0, 0.0), Vec3::Z, 3.0), Near, Aligned), "aren't parallel");
    refused(read(&a, Near, &cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 5.0), Near, Aligned), "would read 0");
    refused(read(&a, Near, &b, Near, Horizontal), "run along the direction");
    refused(read(&a, Near, &b, Near, Along(Vec2::ZERO)), "zero or not finite");
    refused(read(&cylinder(Vec3::ZERO, Vec3::Y, 5.0), Near, &b, Near, Aligned), "end-on");
    refused(read(&a, Near, &cylinder(b.origin, Vec3::ZERO, 3.0), Near, Aligned), "axis");
    for radius in [0.0, -1.0, f64::NAN, f64::INFINITY, 2e12] {
        refused(read(&a, Near, &cylinder(b.origin, Vec3::X, radius), Near, Aligned), "a radius over 0");
    }
    refused(read(&cylinder(Vec3::new(f64::NAN, 0.0, 0.0), Vec3::X, 5.0), Near, &b, Near, Aligned), "a radius over 0");
    refused(read(&cylinder(Vec3::new(2e12, 0.0, 0.0), Vec3::X, 5.0), Near, &b, Near, Aligned), "a radius over 0");
    refused(between_silhouettes(&Plane { x: Vec3::new(2.0, 0.0, 0.0), ..front() }, &a, Near, &b, Near, Aligned), "basis");
}

/// Cylinders on one axis across the front view, a turned part's flange (radius 30) and shaft (15),
/// the shaft's axis farther along and deeper: a near and a far silhouette lie on one side of the
/// axis and read the step, 15; two near or two far lie on opposite sides and read 45, either given
/// first. On one side both ways run one way. Two of one radius on one side are one line, refused.
#[test]
fn cylinders_on_one_axis_read_the_step_or_the_sum() {
    use SilhouetteSide::{Far, Near};
    let (flange, shaft) = (cylinder(Vec3::ZERO, Vec3::X, 30.0), cylinder(Vec3::new(20.0, 10.0, 0.0), -Vec3::X, 15.0));
    let read = |a: &Cylinder, a_side, b: &Cylinder, b_side| between_silhouettes(&front(), a, a_side, b, b_side, Aligned);
    for (a_side, b_side, value) in [(Near, Far, 15.0), (Far, Near, 15.0), (Near, Near, 45.0), (Far, Far, 45.0)] {
        for (a, b) in [(&flange, &shaft), (&shaft, &flange)] {
            let (m, ways) = read(a, a_side, b, b_side).unwrap();
            assert!(close(m.value, value), "{a_side:?} {b_side:?}: {m:?}");
            assert_eq!(ways[0].dot(ways[1]) > 0.0, value == 15.0, "{a_side:?} {b_side:?}: {ways:?}");
        }
    }
    refused(read(&flange, Near, &cylinder(Vec3::new(50.0, 0.0, 0.0), Vec3::X, 30.0), Far), "would read 0");
}

fn random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Points, edges, bases and directions, three cases in four tidy (the named views and views
/// looking any way, points within a metre) and the rest hostile (non-finite, huge, repeated,
/// along the view's normal), 20,000 seeded cases: nothing panics; across² + up² = aligned²; a
/// projected aligned length is never more than the true one; every angle is from 0 to π, and a
/// true angle and its projection agree in a view square to both lines; a chain's members are each
/// more than 0 and add up to its overall; between two cylinders parallel on the view, far to far
/// is the most of the four, and aligned the least of the directions.
#[test]
fn measurements_seeded_never_panic_and_keep_their_rules() {
    let mut seed = 0x4896_19a0_d1e5_7c3b;
    let hostile = [0.0, -0.0, 1e-10, 1e12, 1.1e12, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -5.0];
    let (mut lengths, mut angles, mut chains, mut silhouettes, mut sets) = (0, 0, 0, 0, 0);
    for case in 0..20_000 {
        let tidy = !random(&mut seed).is_multiple_of(4);
        let number = |seed: &mut u64| {
            if tidy {
                (random(seed) % 2_001) as f64 / 2.0 - 500.0
            } else {
                hostile.get((random(seed) % hostile.len() as u64) as usize).copied().unwrap_or(0.0)
            }
        };
        let point = |seed: &mut u64| Vec3::new(number(seed), number(seed), number(seed));
        let basis = match random(&mut seed) % 3 {
            0 => NamedView::ALL.get((random(&mut seed) % 10) as usize).map(|v| v.basis()).unwrap_or_else(front),
            1 => basis_looking(point(&mut seed), Vec3::Z, Vec3::ZERO).unwrap_or_else(|_| iso()),
            _ => Plane { origin: point(&mut seed), x: point(&mut seed), y: point(&mut seed) },
        };
        let (a, b, c, d) = (point(&mut seed), point(&mut seed), point(&mut seed), point(&mut seed));
        let along = Vec2::new(number(&mut seed), number(&mut seed));
        let read = |direction| linear(&basis, a, b, direction, Projected).map(|m| m.value);
        if let (Ok(h), Ok(v), Ok(aligned)) = (read(Horizontal), read(Vertical), read(Aligned)) {
            lengths += 1;
            assert!((h * h + v * v - aligned * aligned).abs() <= 1e-9 * aligned * aligned, "case {case}");
            let true_length = linear(&basis, a, b, Aligned, True).map(|m| m.value);
            assert!(true_length.is_ok_and(|t| aligned <= t * (1.0 + 1e-12)), "case {case}");
        }
        let _ = linear(&basis, a, b, Along(along), Projected);
        for direction in [Horizontal, Vertical, Aligned, Along(along)] {
            if let Ok(chained) = chain(&basis, &[a, b, c, d], direction) {
                chains += 1;
                let sum: f64 = chained.members.iter().map(|m| m.value).sum();
                assert!(chained.members.iter().all(|m| m.value > EPS), "case {case}: {chained:?}");
                assert!((sum - chained.overall.value).abs() <= 1e-9 * chained.overall.value.max(1.0), "case {case}: {chained:?}");
            }
        }
        for direction in [Horizontal, Vertical, Aligned, Along(along)] {
            let baseline = from_origin(&basis, a, &[b, c, d], direction, Baseline);
            if let Ok(set) = &baseline {
                sets += 1;
                assert!(set.members.iter().all(|m| m.value.is_finite() && m.value >= 0.0), "case {case}: {set:?}");
                assert!(set.members.iter().all(|m| m.value <= set.farthest.value) && set.members.contains(&set.farthest), "case {case}: {set:?}");
            }
            // An ordinate set reads the same distances with a sign, never -0, the farthest either way.
            if let Ok(set) = from_origin(&basis, a, &[b, c, d], direction, Ordinate) {
                assert!(set.members.iter().all(|m| m.value.is_finite() && (m.value != 0.0 || m.value.is_sign_positive())), "case {case}: {set:?}");
                assert!(set.members.iter().all(|m| m.value.abs() <= set.farthest.value), "case {case}: {set:?}");
                assert!(set.members.iter().any(|m| m.value.abs() == set.farthest.value), "case {case}: {set:?}");
                if let Ok(unsigned) = &baseline {
                    let same = set.members.iter().zip(&unsigned.members).all(|(m, u)| (m.value.abs() - u.value).abs() <= EPS);
                    assert!(same, "case {case}: {set:?} against {unsigned:?}");
                }
            }
        }
        for from in [AngleFrom::Horizontal, AngleFrom::Vertical, ModelAxis(c - d), Edge(c, d)] {
            for reading in [Projected, True] {
                if let Ok(m) = angle(&basis, (a, b), from, reading) {
                    angles += 1;
                    assert!(m.value > 0.0 && m.value < std::f64::consts::PI, "case {case}: {m:?}");
                }
            }
        }
        // The second axis is the first, leaning toward or from the view, so the two are parallel there.
        let first = Cylinder { origin: a, axis: c - d, radius: number(&mut seed).abs() };
        let second = Cylinder { origin: b, axis: (c - d) + basis.normal() * number(&mut seed), radius: number(&mut seed).abs() };
        let read = |a_side, b_side, direction| between_silhouettes(&basis, &first, a_side, &second, b_side, direction).map(|(m, _)| m.value).ok();
        let far = read(SilhouetteSide::Far, SilhouetteSide::Far, Aligned);
        let sides = [SilhouetteSide::Near, SilhouetteSide::Far];
        for (a_side, b_side) in sides.iter().flat_map(|a| sides.map(|b| (*a, b))) {
            let aligned = read(a_side, b_side, Aligned);
            if let (Some(v), Some(far)) = (aligned, far) {
                silhouettes += 1;
                assert!(v.is_finite() && v > EPS && v <= far * (1.0 + 1e-9), "case {case}: {v} {far}");
            }
            for direction in [Horizontal, Vertical, Along(along)] {
                if let (Some(v), Some(slanted)) = (aligned, read(a_side, b_side, direction)) {
                    assert!(v <= slanted * (1.0 + 1e-9), "case {case}: {v} {slanted}");
                }
            }
        }
        if let (Ok(drawn), Ok(model)) = (angle(&basis, (a, b), Edge(c, d), Projected), angle(&basis, (a, b), Edge(c, d), True))
            && !drawn.foreshortened
        {
            assert!((drawn.value - model.value).abs() <= 1e-6, "case {case}: {drawn:?} {model:?}");
        }
    }
    assert!(
        lengths > 5_000 && angles > 20_000 && chains > 2_000 && silhouettes > 20_000 && sets > 2_000,
        "{lengths} {angles} {chains} {silhouettes} {sets}"
    );
}

/// Two faces the front view sees edge-on, square to X and 80 apart: 80 along the view or aligned, 80
/// over cos 45° along a diagonal, whichever way round they are and whichever way they face. Refused:
/// a face seen other than edge-on, faces not parallel, one plane, a direction along them, and a
/// point or a normal that isn't a number.
#[test]
fn flat_faces_read_across_them_as_the_view_shows_them() {
    let basis = front();
    let (a, b) = ((Vec3::ZERO, Vec3::X), (Vec3::new(80.0, 40.0, 30.0), -Vec3::X));
    for (direction, value) in [(Aligned, 80.0), (Horizontal, 80.0), (Along(Vec2::new(1.0, 1.0)), 80.0 * 2f64.sqrt())] {
        for (x, y) in [(a, b), (b, a)] {
            let read = between_faces(&basis, x, y, direction).unwrap();
            assert!((read.value - value).abs() < 1e-9 && !read.foreshortened, "{direction:?}: {read:?}");
        }
    }
    let refused = |a, b, direction, why: &str| {
        let e = between_faces(&basis, a, b, direction).unwrap_err();
        assert!(e.0.contains(why), "{}", e.0);
    };
    let facing_the_view = (Vec3::ZERO, Vec3::Y);
    refused(facing_the_view, b, Aligned, "edge-on");
    refused(a, facing_the_view, Aligned, "edge-on");
    let tilted = (Vec3::new(80.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0));
    refused(a, tilted, Aligned, "parallel");
    refused(a, (Vec3::new(0.0, 5.0, 9.0), Vec3::X), Aligned, "one plane");
    refused(a, b, Vertical, "run along the direction");
    refused(a, b, Along(Vec2::ZERO), "zero or not finite");
    refused((Vec3::new(f64::NAN, 0.0, 0.0), Vec3::X), b, Aligned, "within 1e12");
    refused((Vec3::new(2e12, 0.0, 0.0), Vec3::X), b, Aligned, "within 1e12");
    refused((Vec3::ZERO, Vec3::ZERO), b, Aligned, "normal");
    refused((Vec3::ZERO, Vec3::new(f64::INFINITY, 0.0, 0.0)), b, Aligned, "normal");
}
