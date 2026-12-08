use std::f64::consts::{FRAC_PI_2, PI};

use super::*;

/// A circle of radius 20 about the origin in the XY plane, along X: the whole circle reaches both
/// ends; its upper half (from (20, 0) a half turn counter-clockwise) reaches both, ends included;
/// a quarter only one; a quarter and the opposite quarter together both; an arc of another circle
/// helps nothing; a way along the axis reaches nothing.
#[test]
fn arcs_span_across_a_circle_only_where_they_reach_both_ends() {
    let z = Vec3::new(0.0, 0.0, 1.0);
    let arc = |center: Vec3, start: Vec3, angle: f64| CircleArc { center, axis: z, radius: 20.0, start, angle };
    let o = Vec3::new(0.0, 0.0, 0.0);
    let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    let (east, west) = (Vec3::new(20.0, 0.0, 0.0), Vec3::new(-20.0, 0.0, 0.0));
    let span = |arcs: &[CircleArc], way: Vec3| arcs_span_across(arcs, 0, way, 1e-9);
    assert!(span(&[arc(o, east, TAU)], x));
    assert!(span(&[arc(o, east, PI)], x));
    assert!(!span(&[arc(o, east, PI)], y), "the upper half misses (0, -20)");
    assert!(!span(&[arc(o, east, FRAC_PI_2)], x), "a quarter misses (-20, 0)");
    assert!(span(&[arc(o, east, FRAC_PI_2), arc(o, west, FRAC_PI_2)], x));
    assert!(!span(&[arc(o, east, FRAC_PI_2), arc(Vec3::new(1.0, 0.0, 0.0), west, FRAC_PI_2)], x));
    assert!(!span(&[arc(o, east, TAU)], z));
    assert!(span(&[arc(o, east, TAU)], Vec3::new(1.0, 0.0, 5.0)), "the way's part in the plane counts");
    assert!(!arcs_span_across(&[], 0, x, 1e-9));
    assert!(!arcs_span_across(&[arc(o, east, f64::NAN)], 0, x, 1e-9));
}
