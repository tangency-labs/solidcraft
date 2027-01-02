#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_cmp
)]
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2, TAU};

use super::budget::{Budget, Limits};
use super::clip::{ClippedLine, Frame, PreparedRegion};
use super::generate::clip_with_limits;
use super::phase::{Dyadic, Param};
use super::support::{HatchLoop, HatchVec};
use super::{clip, Invalid, LineFamily, Mark};
use crate::math::Vec2;
use crate::prism::profile::{Loop2, Region2, Seg2, MAX_BEZIER_CTRL};

const TOL: f64 = 1e-9;
type Segment = (Vec2, Vec2);

fn p(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn polygon(points: &[(f64, f64)]) -> Loop2 {
    let vertices: Vec<Vec2> = points.iter().map(|&(x, y)| p(x, y)).collect();
    let segs = vertices
        .iter()
        .zip(vertices.iter().cycle().skip(1))
        .map(|(&a, &b)| Seg2::Line { a, b })
        .collect();
    Loop2 { segs }
}

fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
    polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
}

fn plate() -> Region2 {
    Region2 {
        outer: rectangle(0.0, 0.0, 40.0, 20.0),
        holes: vec![],
    }
}

fn perforated_plate() -> Region2 {
    Region2 {
        outer: plate().outer,
        holes: vec![polygon(&[
            (10.0, 5.0),
            (10.0, 15.0),
            (20.0, 15.0),
            (20.0, 5.0),
        ])],
    }
}

fn assert_point(actual: Vec2, expected: Vec2) {
    assert!(
        actual.dist(expected) <= TOL,
        "actual {actual:?}, expected {expected:?}"
    );
}

fn assert_spans(line: &ClippedLine, expected: &[(f64, f64)]) {
    assert_eq!(line.spans().len(), expected.len());
    for (span, &(start, end)) in line.spans().iter().zip(expected) {
        assert!(span.start < span.end);
        assert!(
            (span.start - start).abs() <= TOL,
            "actual start {}, expected {start}",
            span.start
        );
        assert!(
            (span.end - end).abs() <= TOL,
            "actual end {}, expected {end}",
            span.end
        );
    }
}

fn horizontal_with_budget(
    region: &Region2,
    y: f64,
    budget: &mut Budget,
) -> Result<ClippedLine, Invalid> {
    let prepared = PreparedRegion::new(region, budget)?;
    let frame = Frame::new(Vec2::ZERO, Vec2::new(1.0, 0.0))?;
    prepared.clip(&frame, y, budget)
}

fn horizontal(region: &Region2, y: f64) -> (ClippedLine, Budget) {
    let mut budget = Budget::default();
    let line = horizontal_with_budget(region, y, &mut budget).unwrap();
    (line, budget)
}

fn order(a: &Vec2, b: &Vec2) -> std::cmp::Ordering {
    a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y))
}

fn canonical(segments: &[Segment]) -> Vec<Segment> {
    let mut sorted: Vec<Segment> = segments
        .iter()
        .map(|&(a, b)| {
            if order(&a, &b).is_gt() {
                (b, a)
            } else {
                (a, b)
            }
        })
        .collect();
    sorted.sort_by(|(a, b), (c, d)| order(a, c).then_with(|| order(b, d)));
    sorted
}

fn assert_segments(actual: &[Segment], expected: &[Segment], total_length: f64) {
    assert_eq!(actual.len(), expected.len());
    // Rounded points on x=0 need not sort in the same order as exact points.
    // Consume each matching segment once, preserving multiplicity without
    // requiring floating-point tie ordering to reproduce the analytic order.
    let mut unmatched = canonical(actual);
    for (c, d) in canonical(expected) {
        let found = unmatched
            .iter()
            .position(|(a, b)| a.dist(c) <= TOL && b.dist(d) <= TOL);
        let Some(index) = found else {
            panic!("missing segment {c:?} -> {d:?}; remaining {unmatched:?}")
        };
        unmatched.swap_remove(index);
    }
    let length: f64 = actual.iter().map(|(a, b)| a.dist(*b)).sum();
    assert!(
        (length - total_length).abs() <= TOL,
        "actual length {length}, expected {total_length}"
    );
}

fn diagonal_segments(
    region: &Region2,
    origin: Vec2,
    spacing: f64,
    members: &[i32],
) -> Vec<Segment> {
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(region, &mut budget).unwrap();
    let frame = Frame::new(origin, p(1.0, 1.0)).unwrap();
    let mut segments = Vec::new();
    for &k in members {
        let offset = f64::from(k) * spacing;
        let line = prepared.clip(&frame, offset, &mut budget).unwrap();
        for span in line.spans() {
            assert!(span.start < span.end);
            // Independent 45-degree coordinate map, not Frame::point under test.
            let point = |t: f64| origin + p((t - offset) / SQRT_2, (t + offset) / SQRT_2);
            segments.push((point(span.start), point(span.end)));
        }
    }
    segments
}

fn generated_diagonal_segments(region: &Region2) -> Vec<Segment> {
    let pattern = [LineFamily {
        angle: FRAC_PI_4,
        origin: Vec2::ZERO,
        delta_x: 0.0,
        delta_y: 5.0,
        dashes: vec![],
    }];
    let before = pattern.clone();
    let marks = clip(&pattern, region).unwrap();
    assert_eq!(pattern, before);
    marks
        .into_iter()
        .map(|mark| match mark {
            Mark::Line { a, b } => (a, b),
            Mark::Dot { .. } => panic!("a continuous family must not produce dots"),
        })
        .collect()
}

fn diagonal_expected() -> Vec<Segment> {
    let r = SQRT_2;
    // y-x=5*sqrt(2)*k, intersected by hand with [0,40] x [0,20].
    vec![
        (p(25.0 * r, 0.0), p(40.0, 40.0 - 25.0 * r)),
        (p(20.0 * r, 0.0), p(40.0, 40.0 - 20.0 * r)),
        (p(15.0 * r, 0.0), p(40.0, 40.0 - 15.0 * r)),
        (p(10.0 * r, 0.0), p(20.0 + 10.0 * r, 20.0)),
        (p(5.0 * r, 0.0), p(20.0 + 5.0 * r, 20.0)),
        (p(0.0, 0.0), p(20.0, 20.0)),
        (p(0.0, 5.0 * r), p(20.0 - 5.0 * r, 20.0)),
        (p(0.0, 10.0 * r), p(20.0 - 10.0 * r, 20.0)),
    ]
}

fn perforated_expected() -> Vec<Segment> {
    let r = SQRT_2;
    // The hole [10,20] x [5,15] cuts only members -2, -1 and 0.
    vec![
        (p(25.0 * r, 0.0), p(40.0, 40.0 - 25.0 * r)),
        (p(20.0 * r, 0.0), p(40.0, 40.0 - 20.0 * r)),
        (p(15.0 * r, 0.0), p(40.0, 40.0 - 15.0 * r)),
        (p(10.0 * r, 0.0), p(5.0 + 10.0 * r, 5.0)),
        (p(20.0, 20.0 - 10.0 * r), p(20.0 + 10.0 * r, 20.0)),
        (p(5.0 * r, 0.0), p(5.0 + 5.0 * r, 5.0)),
        (p(20.0, 20.0 - 5.0 * r), p(20.0 + 5.0 * r, 20.0)),
        (p(0.0, 0.0), p(10.0, 10.0)),
        (p(15.0, 15.0), p(20.0, 20.0)),
        (p(0.0, 5.0 * r), p(20.0 - 5.0 * r, 20.0)),
        (p(0.0, 10.0 * r), p(20.0 - 10.0 * r, 20.0)),
    ]
}

fn permute(region: &Region2, reverse: bool, shift: usize, translation: Vec2) -> Region2 {
    let change = |boundary: &Loop2| {
        let mut vertices: Vec<Vec2> = boundary
            .segs
            .iter()
            .map(|seg| match seg {
                Seg2::Line { a, .. } => *a + translation,
                _ => panic!("this test fixture contains only lines"),
            })
            .collect();
        if reverse {
            vertices.reverse();
        }
        let len = vertices.len();
        vertices.rotate_left(shift % len);
        let coords: Vec<_> = vertices.iter().map(|v| (v.x, v.y)).collect();
        polygon(&coords)
    };
    Region2 {
        outer: change(&region.outer),
        holes: region.holes.iter().map(change).collect(),
    }
}

#[test]
fn frame_uses_a_global_origin_and_normalizes_the_tangent_once() {
    let origin = p(11.0, -7.0);
    let frame = Frame::new(origin, p(6.0, 8.0)).unwrap();
    assert_point(frame.tangent(), p(0.6, 0.8));
    assert_point(frame.normal(), p(-0.8, 0.6));
    // O + 5*(-.8,.6) + 10*(.6,.8) = (13,4).
    assert_point(frame.point(5.0, 10.0).unwrap(), p(13.0, 4.0));
    assert_point(frame.point(-5.0, -10.0).unwrap(), p(9.0, -18.0));
}

#[test]
fn original_rectangle_at_45_degrees_has_eight_analytic_segments() {
    let region = plate();
    let before = region.clone();
    let actual = diagonal_segments(&region, Vec2::ZERO, 5.0, &[-5, -4, -3, -2, -1, 0, 1, 2]);
    assert_segments(&actual, &diagonal_expected(), 220.0 * SQRT_2 - 150.0);
    assert_eq!(region, before);
}

#[test]
fn hole_splits_three_diagonal_segments_and_preserves_exact_remaining_lengths() {
    let region = perforated_plate();
    let before = region.clone();
    let actual = diagonal_segments(&region, Vec2::ZERO, 5.0, &[-5, -4, -3, -2, -1, 0, 1, 2]);
    assert_segments(&actual, &perforated_expected(), 185.0 * SQRT_2 - 120.0);
    assert_eq!(region, before);
}

#[test]
fn public_generator_enumerates_all_eight_rectangle_segments_at_45_degrees() {
    let region = plate();
    let before = region.clone();
    // The public path chooses members and constructs its own sin/cos frame.
    let actual = generated_diagonal_segments(&region);
    assert_segments(&actual, &diagonal_expected(), 220.0 * SQRT_2 - 150.0);
    assert_eq!(region, before);
}

#[test]
fn public_generator_preserves_all_eleven_segments_around_the_hole() {
    let region = perforated_plate();
    let before = region.clone();
    let actual = generated_diagonal_segments(&region);
    assert_segments(&actual, &perforated_expected(), 185.0 * SQRT_2 - 120.0);
    assert_eq!(region, before);
}

#[test]
fn cyclic_starts_reverse_winding_translation_and_signed_member_spacing_preserve_geometry() {
    for reverse in [false, true] {
        for shift in [0, 1, 3] {
            for translation in [Vec2::ZERO, p(11.0, -7.0)] {
                let region = permute(&perforated_plate(), reverse, shift, translation);
                let expected: Vec<_> = perforated_expected()
                    .into_iter()
                    .map(|(a, b)| (a + translation, b + translation))
                    .collect();
                for (spacing, members) in [
                    (5.0, [-5, -4, -3, -2, -1, 0, 1, 2]),
                    (-5.0, [-2, -1, 0, 1, 2, 3, 4, 5]),
                ] {
                    let actual = diagonal_segments(&region, translation, spacing, &members);
                    assert_segments(&actual, &expected, 185.0 * SQRT_2 - 120.0);
                }
            }
        }
    }
}

#[test]
fn conservative_normal_bounds_cover_the_original_vertices_without_rotating_the_origin() {
    let region = plate();
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let frame = Frame::new(p(11.0, -7.0), p(1.0, 1.0)).unwrap();
    let (lo, hi) = prepared.normal_bounds(&frame, &mut budget).unwrap();
    assert!(lo.is_finite() && hi.is_finite() && lo <= hi);
    // (P-O).n = (y-x+18)/sqrt(2), for the four original corners.
    for projection in [18.0 / SQRT_2, -22.0 / SQRT_2, -2.0 / SQRT_2, 38.0 / SQRT_2] {
        assert!(lo <= projection + TOL && hi >= projection - TOL);
    }
    // In the axis-aligned frame the extrema are exactly 0-(-7) and 20-(-7).
    // An inward bound is wrong even if it lies within the comparison tolerance.
    let axis_frame = Frame::new(p(11.0, -7.0), Vec2::new(1.0, 0.0)).unwrap();
    let (lo, hi) = prepared.normal_bounds(&axis_frame, &mut budget).unwrap();
    assert!(lo.is_finite() && hi.is_finite() && lo <= 7.0 && hi >= 27.0);
}

#[test]
fn outer_boundary_runs_and_vertex_only_tangencies_have_no_ink_or_dots() {
    for y in [0.0, 20.0, -1.0, 21.0] {
        let (line, mut budget) = horizontal(&plate(), y);
        assert_spans(&line, &[]);
        for t in [0.0, 10.0, 40.0] {
            assert!(!line.contains_strict(t, &mut budget).unwrap());
        }
    }
    let (interior, mut budget) = horizontal(&plate(), 10.0);
    assert_spans(&interior, &[(0.0, 40.0)]);
    assert!(!interior.contains_strict(0.0, &mut budget).unwrap());
    assert!(interior.contains_strict(20.0, &mut budget).unwrap());
    assert!(!interior.contains_strict(40.0, &mut budget).unwrap());
    let triangle = Region2 {
        outer: polygon(&[(0.0, 0.0), (8.0, 0.0), (4.0, 4.0)]),
        holes: vec![],
    };
    let (tangent, mut budget) = horizontal(&triangle, 4.0);
    assert_spans(&tangent, &[]);
    assert!(!tangent.contains_strict(4.0, &mut budget).unwrap());
}

#[test]
fn concave_collinear_shelf_and_hole_edge_are_subtracted_from_interior_spans() {
    let region = Region2 {
        outer: polygon(&[
            (0.0, 0.0),
            (12.0, 0.0),
            (12.0, 8.0),
            (8.0, 8.0),
            (8.0, 4.0),
            (4.0, 4.0),
            (4.0, 8.0),
            (0.0, 8.0),
        ]),
        holes: vec![rectangle(1.0, 2.0, 3.0, 4.0)],
    };
    for reverse in [false, true] {
        let input = permute(&region, reverse, 3, Vec2::ZERO);
        let (line, mut budget) = horizontal(&input, 4.0);
        assert_spans(&line, &[(0.0, 1.0), (3.0, 4.0), (8.0, 12.0)]);
        for t in [0.0, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0] {
            assert!(
                !line.contains_strict(t, &mut budget).unwrap(),
                "boundary or exterior at {t}"
            );
        }
        for t in [0.5, 3.5, 10.0] {
            assert!(line.contains_strict(t, &mut budget).unwrap());
        }
        let length: f64 = line.spans().iter().map(|span| span.end - span.start).sum();
        assert_eq!(length, 6.0);
    }
}

#[test]
fn reflex_tangent_contact_splits_spans_without_a_parity_change() {
    let region = Region2 {
        outer: polygon(&[
            (0.0, 0.0),
            (2.0, 0.0),
            (4.0, 4.0),
            (6.0, 0.0),
            (8.0, 0.0),
            (8.0, 6.0),
            (0.0, 6.0),
        ]),
        holes: vec![],
    };
    for reverse in [false, true] {
        let input = permute(&region, reverse, 2, Vec2::ZERO);
        let (line, mut budget) = horizontal(&input, 4.0);
        assert_spans(&line, &[(0.0, 4.0), (4.0, 8.0)]);
        assert!(line.contains_strict(3.0, &mut budget).unwrap());
        assert!(!line.contains_strict(4.0, &mut budget).unwrap());
        assert!(line.contains_strict(5.0, &mut budget).unwrap());
    }
}

#[test]
fn a_representable_skinny_hole_is_not_joined_by_a_geometric_epsilon() {
    // 2^-40 is exactly representable and far below geom::EPS. All edges are
    // axis-aligned, so this case does not need a tolerance-based repair.
    let width = 1.0 / 1_099_511_627_776.0;
    let region = Region2 {
        outer: rectangle(0.0, 0.0, 8.0, 6.0),
        holes: vec![rectangle(4.0, 2.0, 4.0 + width, 4.0)],
    };
    let (line, mut budget) = horizontal(&region, 3.0);
    let spans: Vec<_> = line
        .spans()
        .iter()
        .map(|span| (span.start, span.end))
        .collect();
    assert_eq!(spans, vec![(0.0, 4.0), (4.0 + width, 8.0)]);
    assert!(!line.contains_strict(4.0, &mut budget).unwrap());
    assert!(!line
        .contains_strict(4.0 + width / 2.0, &mut budget)
        .unwrap());
    assert!(!line.contains_strict(4.0 + width, &mut budget).unwrap());
    assert!(line.contains_strict(4.0 - width, &mut budget).unwrap());
    assert!(line
        .contains_strict(4.0 + 2.0 * width, &mut budget)
        .unwrap());
}

#[test]
fn a_strictly_negative_rounded_corner_is_not_an_uncertain_contact() {
    // The reported section's pocket corner is (5, next_down(5)). On this stored
    // tangent its exact normal numerator is negative, but separately enclosed
    // products give [-2^-51, 0]. A nonzero residual excludes the upper zero.
    let top = -crate::geom::certified::next_up(-5.0);
    let region = Region2 {
        outer: rectangle(0.0, -5.0, 5.0, top),
        holes: vec![],
    };
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let frame = Frame::new(
        Vec2::ZERO,
        p(
            f64::from_bits(0x3fe6_a09e_667f_3bcd),
            f64::from_bits(0x3fe6_a09e_667f_3bcc),
        ),
    )
    .unwrap();
    let line = prepared.clip(&frame, 0.0, &mut budget).unwrap();
    assert_spans(&line, &[(0.0, 5.0 * SQRT_2)]);
}

#[test]
fn underflowed_product_residual_is_not_an_exact_boundary_contact() {
    // u=2^-52, a=(2-u)*2^-485, b=(2-u)*2^-486, v=2^-969-2^-1021.
    let a = f64::from_bits(0x21af_ffff_ffff_ffff);
    let b = f64::from_bits(0x219f_ffff_ffff_ffff);
    let v = f64::from_bits(0x035f_ffff_ffff_fffe);
    // Exact real arithmetic gives a*b = v + 2^-1075. The product rounds to v
    // and its positive residual rounds to zero (half the smallest subnormal).
    // Thus the vertex (b,v) is below the line, not exactly on its boundary.
    assert_eq!(a, 2.0 * b);
    assert_eq!(a * b, v);
    assert_eq!(a.mul_add(b, -v), 0.0);
    let region = Region2 {
        outer: rectangle(b, v, a, 1.0),
        holes: vec![],
    };
    let before = region.clone();
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let frame = Frame::new(Vec2::ZERO, p(1.0, a)).unwrap();
    assert_eq!(
        prepared.clip(&frame, 0.0, &mut budget).unwrap_err(),
        Invalid("unresolved clipping arithmetic")
    );

    // At this angle cos(a) rounds to 1 and sin(a) to a. The public generator
    // must also refuse the uncertainty, rather than return a false contact.
    let pattern = [LineFamily {
        angle: a,
        origin: Vec2::ZERO,
        delta_x: 0.0,
        delta_y: 2.0,
        dashes: vec![],
    }];
    pattern[0].validate().unwrap();
    assert_eq!(
        clip(&pattern, &region).unwrap_err(),
        Invalid("unresolved clipping arithmetic")
    );
    assert_eq!(region, before);
}

#[test]
fn strict_membership_queries_charge_work_even_for_an_empty_clipped_line() {
    let region = Region2 {
        outer: rectangle(0.0, 0.0, 1.0, 1.0),
        holes: vec![],
    };
    let (line, _preparation_budget) = horizontal(&region, 2.0);
    assert_spans(&line, &[]);
    // Isolate the query's entry charge: there are no spans to visit.
    let mut query_budget = Budget::new(Limits {
        work: 0,
        ..Limits::default()
    });
    assert_eq!(
        line.contains_strict(0.0, &mut query_budget),
        Err(Invalid("geometry work budget exhausted"))
    );
}

#[test]
fn non_line_boundaries_are_refused_instead_of_flattened() {
    let mut controls = [Vec2::ZERO; MAX_BEZIER_CTRL];
    controls[..5].copy_from_slice(&[
        p(0.0, 0.0),
        p(2.0, -1.0),
        p(4.0, -2.0),
        p(6.0, -1.0),
        p(8.0, 0.0),
    ]);
    for curve in [
        Seg2::Cubic {
            p0: p(0.0, 0.0),
            p1: p(2.0, -1.0),
            p2: p(6.0, -1.0),
            p3: p(8.0, 0.0),
        },
        Seg2::Conic {
            a: p(0.0, 0.0),
            apex: p(4.0, -2.0),
            b: p(8.0, 0.0),
            w: 0.5,
        },
        Seg2::Bezier { n: 4, p: controls },
    ] {
        let mut region = Region2 {
            outer: rectangle(0.0, 0.0, 8.0, 6.0),
            holes: vec![],
        };
        region.outer.segs[0] = curve;
        let before = region.clone();
        assert!(PreparedRegion::new(&region, &mut Budget::default()).is_err());
        assert_eq!(region, before);
    }
    // A non-canonical arc hole inside a polygon outer remains refused.
    let region = Region2 {
        outer: plate().outer,
        holes: vec![Loop2 {
            segs: vec![Seg2::Arc {
                center: p(20.0, 10.0),
                radius: 2.0,
                start: 0.0,
                sweep: PI,
            }],
        }],
    };
    assert!(PreparedRegion::new(&region, &mut Budget::default()).is_err());
}

#[test]
fn open_degenerate_self_crossing_and_self_touching_boundaries_are_refused() {
    let mut open = rectangle(0.0, 0.0, 8.0, 6.0);
    open.segs.pop();
    let mut disconnected = rectangle(0.0, 0.0, 8.0, 6.0);
    disconnected.segs[1] = Seg2::Line {
        a: p(8.0, 1.0),
        b: p(8.0, 6.0),
    };
    for outer in [
        Loop2 { segs: vec![] },
        polygon(&[(0.0, 0.0), (8.0, 0.0)]),
        polygon(&[(0.0, 0.0), (4.0, 0.0), (8.0, 0.0)]),
        polygon(&[(0.0, 0.0), (4.0, 0.0), (4.0, 0.0), (0.0, 4.0)]),
        polygon(&[(0.0, 0.0), (8.0, 6.0), (0.0, 6.0), (8.0, 0.0)]),
        polygon(&[
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, 4.0),
            (2.0, 2.0),
            (0.0, 4.0),
            (2.0, 2.0),
        ]),
        polygon(&[(0.0, 0.0), (4.0, 0.0), (2.0, 0.0), (4.0, 4.0), (0.0, 4.0)]),
        open,
        disconnected,
    ] {
        let region = Region2 {
            outer,
            holes: vec![],
        };
        let before = region.clone();
        assert!(PreparedRegion::new(&region, &mut Budget::default()).is_err());
        assert_eq!(region, before);
    }
}

#[test]
fn outside_touching_crossing_nested_and_overlapping_holes_are_refused() {
    let outer = rectangle(0.0, 0.0, 10.0, 8.0);
    for holes in [
        vec![rectangle(11.0, 1.0, 12.0, 2.0)],
        vec![rectangle(0.0, 2.0, 2.0, 4.0)],
        vec![rectangle(-1.0, 2.0, 2.0, 4.0)],
        vec![polygon(&[(0.0, 0.0), (2.0, 1.0), (1.0, 2.0)])],
        vec![outer.clone()],
        vec![rectangle(-1.0, -1.0, 11.0, 9.0)],
        vec![rectangle(1.0, 1.0, 9.0, 7.0), rectangle(2.0, 2.0, 3.0, 3.0)],
        vec![rectangle(1.0, 1.0, 5.0, 5.0), rectangle(4.0, 2.0, 7.0, 6.0)],
        vec![rectangle(1.0, 1.0, 3.0, 3.0), rectangle(3.0, 1.0, 5.0, 3.0)],
        vec![rectangle(1.0, 1.0, 3.0, 3.0), rectangle(3.0, 3.0, 5.0, 5.0)],
    ] {
        let region = Region2 {
            outer: outer.clone(),
            holes,
        };
        let before = region.clone();
        assert!(PreparedRegion::new(&region, &mut Budget::default()).is_err());
        assert_eq!(region, before);
    }
}

#[test]
fn hostile_coordinates_and_frames_fail_before_any_clipped_result() {
    for value in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
        -f64::MAX,
    ] {
        for corner in [(value, 0.0), (0.0, value)] {
            let region = Region2 {
                outer: polygon(&[corner, (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)]),
                holes: vec![],
            };
            assert!(PreparedRegion::new(&region, &mut Budget::default()).is_err());
            assert!(Frame::new(p(corner.0, corner.1), Vec2::new(1.0, 0.0)).is_err());
        }
    }
    for tangent in [
        Vec2::ZERO,
        p(f64::NAN, 1.0),
        p(1.0, f64::INFINITY),
        p(f64::NEG_INFINITY, 1.0),
    ] {
        assert!(Frame::new(Vec2::ZERO, tangent).is_err());
    }
    let frame = Frame::new(Vec2::ZERO, Vec2::new(1.0, 0.0)).unwrap();
    let region = plate();
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let line = prepared.clip(&frame, 10.0, &mut budget).unwrap();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(frame.point(value, 1.0).is_err());
        assert!(frame.point(1.0, value).is_err());
        assert!(prepared.clip(&frame, value, &mut budget).is_err());
        assert!(line.contains_strict(value, &mut budget).is_err());
    }
}

#[test]
fn exhausted_input_work_and_event_budgets_refuse_instead_of_returning_a_prefix() {
    let region = plate();
    let mut input_budget = Budget::new(Limits {
        input_pieces: 3,
        ..Limits::default()
    });
    assert!(PreparedRegion::new(&region, &mut input_budget).is_err());
    let mut no_work = Budget::new(Limits {
        work: 0,
        ..Limits::default()
    });
    assert!(PreparedRegion::new(&region, &mut no_work).is_err());

    // Spent counters cannot become reusable scratch capacity on a later call.
    let mut work = Budget::new(Limits {
        work: 1,
        ..Limits::default()
    });
    work.work(1).unwrap();
    assert!(horizontal_with_budget(&region, 10.0, &mut work).is_err());
    let mut events = Budget::new(Limits {
        events: 1,
        ..Limits::default()
    });
    events.events(1).unwrap();
    assert!(horizontal_with_budget(&region, 10.0, &mut events).is_err());
    // A fresh request still returns the complete span; refusal never mutates input.
    let (line, _budget) = horizontal(&region, 10.0);
    assert_spans(&line, &[(0.0, 40.0)]);
    assert_eq!(region, plate());
}

fn phase_parameter(coefficient: i128, exponent: i32, budget: &mut Budget) -> Param {
    Dyadic::from_parts(coefficient, exponent, budget)
        .unwrap()
        .param(budget)
        .unwrap()
}

fn interval_contact_region() -> Region2 {
    Region2 {
        outer: rectangle(0.0, -1.0, 12.0, 1.0),
        holes: vec![rectangle(4.0, -0.5, 6.0, 0.5)],
    }
}

#[test]
fn tight_dyadic_dot_enclosures_have_one_owner_only_when_wholly_inside() {
    let (line, mut budget) = horizontal(&interval_contact_region(), 0.0);
    assert_spans(&line, &[(0.0, 4.0), (6.0, 12.0)]);
    // Each value is halfway between adjacent floats; no arbitrary interval
    // constructor is needed. Enclosures and tie-to-even results are hand-derived.
    for (coefficient, exponent, lo, hi, nearest, owner) in [
        (
            (1_i128 << 53) + 1,
            -53,
            1.0,
            crate::geom::certified::next_up(1.0_f64),
            1.0,
            Some(0),
        ),
        (
            (7_i128 << 51) + 1,
            -51,
            7.0,
            crate::geom::certified::next_up(7.0_f64),
            7.0,
            Some(1),
        ),
        (
            (5_i128 << 51) + 1,
            -51,
            5.0,
            crate::geom::certified::next_up(5.0_f64),
            5.0,
            None,
        ),
        (
            -((1_i128 << 53) + 1),
            -53,
            -crate::geom::certified::next_up(-(-1.0_f64)),
            -1.0,
            -1.0,
            None,
        ),
    ] {
        let t = phase_parameter(coefficient, exponent, &mut budget);
        assert_eq!((t.lo(), t.hi(), t.nearest()), (lo, hi, nearest));
        for i in 0..line.spans().len() {
            let expected = if owner == Some(i) {
                Some(nearest)
            } else {
                None
            };
            assert_eq!(line.dot_in_span(i, t, &mut budget).unwrap(), expected);
        }
    }
}

#[test]
fn singleton_dyadic_dots_on_outer_and_hole_contacts_are_excluded() {
    let (line, mut budget) = horizontal(&interval_contact_region(), 0.0);
    for coordinate in [0, 4, 6, 12] {
        let t = phase_parameter(coordinate, 0, &mut budget);
        assert_eq!(t.lo(), t.hi());
        for i in 0..line.spans().len() {
            assert_eq!(line.dot_in_span(i, t, &mut budget).unwrap(), None);
        }
    }
}

#[test]
fn tight_dot_enclosures_touching_material_and_a_contact_refuse_membership() {
    let region = Region2 {
        outer: rectangle(1.0, -1.0, 12.0, 1.0),
        holes: vec![rectangle(4.0, -0.5, 6.0, 0.5)],
    };
    let (line, mut budget) = horizontal(&region, 0.0);
    assert_spans(&line, &[(1.0, 4.0), (6.0, 12.0)]);
    // Exact points lie just inside material, but their tight enclosures reach
    // a contact. Their nearest values equal that contact: neither silently
    // dropping the dot nor classifying only the rounded value is permitted.
    for (coefficient, exponent, i, lo, hi, nearest) in [
        (
            (1_i128 << 53) + 1,
            -53,
            0,
            1.0,
            crate::geom::certified::next_up(1.0_f64),
            1.0,
        ),
        (
            (4_i128 << 52) - 1,
            -52,
            0,
            -crate::geom::certified::next_up(-4.0_f64),
            4.0,
            4.0,
        ),
        (
            (6_i128 << 51) + 1,
            -51,
            1,
            6.0,
            crate::geom::certified::next_up(6.0_f64),
            6.0,
        ),
        (
            (12_i128 << 50) - 1,
            -50,
            1,
            -crate::geom::certified::next_up(-12.0_f64),
            12.0,
            12.0,
        ),
    ] {
        let t = phase_parameter(coefficient, exponent, &mut budget);
        assert_eq!((t.lo(), t.hi(), t.nearest()), (lo, hi, nearest));
        assert!(line.dot_in_span(i, t, &mut budget).is_err());
        assert_eq!(line.dot_in_span(1 - i, t, &mut budget).unwrap(), None);
    }
}

#[test]
fn fractional_contacts_keep_their_enclosure_for_dot_dash_and_candidate_queries() {
    let region = Region2 {
        outer: polygon(&[(0.0, 0.0), (2.0, 0.0), (2.0, 3.0), (1.0, 3.0)]),
        holes: vec![],
    };
    let (line, mut budget) = horizontal(&region, 1.0);
    assert_eq!(line.spans().len(), 1);
    // The left edge is y=3*x, so its contact at y=1 is exactly 1/3.
    let below_third = f64::from_bits(0x3fd5_5555_5555_5555);
    let window = line.span_window(0, &mut budget).unwrap();
    assert!(window.0 <= below_third && window.1 >= 2.0);
    // This midpoint rounds up to the even neighbour. Its tight enclosure
    // straddles 1/3, regardless of the rounded geometric endpoint.
    let contact = phase_parameter(12_009_599_006_321_323, -55, &mut budget);
    assert_eq!(contact.lo(), below_third);
    assert_eq!(contact.hi(), crate::geom::certified::next_up(below_third));
    assert_eq!(
        contact.nearest(),
        crate::geom::certified::next_up(below_third)
    );
    assert!(line.dot_in_span(0, contact, &mut budget).is_err());
    let inside = phase_parameter(1, 0, &mut budget);
    assert_eq!(line.dot_in_span(0, inside, &mut budget).unwrap(), Some(1.0));
    assert!(line.dash_in_span(0, contact, inside, &mut budget).is_err());

    // A covering dash can dominate both contacts without treating their
    // rounded output coordinates as exact membership certificates.
    let a = phase_parameter(-1, 0, &mut budget);
    let b = phase_parameter(3, 0, &mut budget);
    let clipped = line.dash_in_span(0, a, b, &mut budget).unwrap().unwrap();
    assert_eq!(clipped, line.spans()[0]);
}

#[test]
fn positive_dashes_touch_boundaries_without_zero_length_marks_or_hole_bridges() {
    let (line, mut budget) = horizontal(&interval_contact_region(), 0.0);
    for (start, end, expected) in [
        (-2, 0, vec![]),
        (4, 6, vec![]),
        (12, 14, vec![]),
        (2, 4, vec![(2.0, 4.0)]),
        (6, 8, vec![(6.0, 8.0)]),
        (3, 7, vec![(3.0, 4.0), (6.0, 7.0)]),
    ] {
        let a = phase_parameter(start, 0, &mut budget);
        let b = phase_parameter(end, 0, &mut budget);
        let mut actual = Vec::new();
        for i in 0..line.spans().len() {
            if let Some(span) = line.dash_in_span(i, a, b, &mut budget).unwrap() {
                assert!(span.start < span.end);
                actual.push((span.start, span.end));
            }
        }
        assert_eq!(actual, expected);
    }
}

#[test]
fn a_positive_exact_dash_with_overlapping_endpoint_enclosures_is_refused() {
    let (line, mut budget) = horizontal(&interval_contact_region(), 0.0);
    let a = phase_parameter(1, 0, &mut budget);
    let b = phase_parameter((1_i128 << 53) + 1, -53, &mut budget);
    // Exact length is 2^-53, but a.hi == b.lo. The adapter's stated
    // conservative admission requires separated endpoint enclosures.
    assert_eq!(a.hi(), b.lo());
    assert!(line.dash_in_span(0, a, b, &mut budget).is_err());
}

#[test]
fn interval_adapter_preserves_reflex_contact_splits_and_unique_dot_ownership() {
    let region = Region2 {
        outer: polygon(&[
            (0.0, 0.0),
            (2.0, 0.0),
            (4.0, 4.0),
            (6.0, 0.0),
            (8.0, 0.0),
            (8.0, 6.0),
            (0.0, 6.0),
        ]),
        holes: vec![],
    };
    let (line, mut budget) = horizontal(&region, 4.0);
    assert_spans(&line, &[(0.0, 4.0), (4.0, 8.0)]);
    let a = phase_parameter(3, 0, &mut budget);
    let b = phase_parameter(5, 0, &mut budget);
    let contact = phase_parameter(4, 0, &mut budget);
    for (i, expected) in [(0, (3.0, 4.0)), (1, (4.0, 5.0))] {
        let span = line.dash_in_span(i, a, b, &mut budget).unwrap().unwrap();
        assert_eq!((span.start, span.end), expected);
        assert_eq!(line.dot_in_span(i, contact, &mut budget).unwrap(), None);
        assert_eq!(
            line.dot_in_span(i, a, &mut budget).unwrap(),
            if i == 0 { Some(3.0) } else { None }
        );
        assert_eq!(
            line.dot_in_span(i, b, &mut budget).unwrap(),
            if i == 1 { Some(5.0) } else { None }
        );
    }
}

#[test]
fn public_dash_crossing_a_hole_keeps_the_member_phase_after_the_gap() {
    let region = interval_contact_region();
    let pattern = [LineFamily {
        angle: 0.0,
        origin: p(-1.0, -4.0),
        delta_x: 2.0,
        delta_y: 4.0,
        dashes: vec![8.0, -4.0],
    }];
    let before = (region.clone(), pattern.clone());
    // Only k=1 meets the region: its stroke is x=1..9, cut by the hole 4..6.
    assert_eq!(
        clip(&pattern, &region).unwrap(),
        vec![
            Mark::Line {
                a: p(1.0, 0.0),
                b: p(4.0, 0.0)
            },
            Mark::Line {
                a: p(6.0, 0.0),
                b: p(9.0, 0.0)
            }
        ]
    );
    assert_eq!((region, pattern), before);
}

#[test]
fn distinct_zero_tokens_survive_hole_traversal_and_every_repeated_visit_is_charged() {
    let region = Region2 {
        outer: rectangle(-1.0, -1.0, 13.0, 1.0),
        holes: vec![rectangle(3.0, -0.5, 5.0, 0.5)],
    };
    let pattern = [LineFamily {
        angle: 0.0,
        origin: Vec2::ZERO,
        delta_x: 0.0,
        delta_y: 10.0,
        dashes: vec![0.0, 0.0, -4.0, 0.0],
    }];
    let before = (region.clone(), pattern.clone());
    // At each x, two leading tokens and the preceding cycle's trailing token
    // survive. x=4 lies in the hole. A repeated span visit adds no extra dot.
    let expected: Vec<_> = [0.0, 0.0, 0.0, 8.0, 8.0, 8.0, 12.0, 12.0, 12.0]
        .into_iter()
        .map(|x| Mark::Dot { at: p(x, 0.0) })
        .collect();
    // Windows (-1,3) and (5,13), period 4: j=-2..1 and j=0..4.
    // Nine cycle visits times four tokens = 36; repeated candidates still cost.
    let admitted = Limits {
        dash_steps: 36,
        ..Limits::default()
    };
    assert_eq!(
        clip_with_limits(&pattern, &region, admitted).unwrap(),
        expected
    );
    let exhausted = Limits {
        dash_steps: 35,
        ..Limits::default()
    };
    assert_eq!(
        clip_with_limits(&pattern, &region, exhausted),
        Err(Invalid("dash step budget exhausted"))
    );
    assert_eq!((region, pattern), before);
}

#[test]
fn interval_adapter_queries_charge_entry_before_invalid_or_empty_span_access() {
    let (line, mut budget) = horizontal(&interval_contact_region(), 0.0);
    let (empty, _empty_budget) = horizontal(&interval_contact_region(), 2.0);
    let a = phase_parameter(1, 0, &mut budget);
    let b = phase_parameter(2, 0, &mut budget);
    for clipped in [&line, &empty] {
        for i in [0, usize::MAX] {
            let mut exhausted = Budget::new(Limits {
                work: 0,
                ..Limits::default()
            });
            let expected = Invalid("geometry work budget exhausted");
            assert_eq!(
                clipped.span_window(i, &mut exhausted),
                Err(expected.clone())
            );
            assert_eq!(
                clipped.dot_in_span(i, a, &mut exhausted),
                Err(expected.clone())
            );
            assert_eq!(clipped.dash_in_span(i, a, b, &mut exhausted), Err(expected));
        }
    }
}

fn circular_region(center: Vec2, radius: f64, inner: Option<f64>) -> Region2 {
    Region2 {
        outer: Loop2::circle(center, radius),
        holes: inner
            .into_iter()
            .map(|r| Loop2::circle(center, r))
            .collect(),
    }
}

fn exact_circle_spans(line: &ClippedLine, expected: &[(f64, f64)]) {
    let actual: Vec<_> = line.spans().iter().map(|s| (s.start, s.end)).collect();
    assert_eq!(actual, expected);
    assert!(line.spans().iter().all(|s| s.start < s.end));
}

fn circle_integer_dots(line: &ClippedLine, budget: &mut Budget) -> Vec<f64> {
    let mut dots = Vec::new();
    for coordinate in -6..=6 {
        let t = phase_parameter(coordinate, 0, budget);
        for i in 0..line.spans().len() {
            if let Some(at) = line.dot_in_span(i, t, budget).unwrap() {
                dots.push(at);
            }
        }
    }
    dots
}

#[test]
fn canonical_disk_has_exact_secants_outer_tangencies_and_misses() {
    let center = p(2.0, -1.0);
    let region = circular_region(center, 5.0, None);
    let before = region.clone();
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let frame = Frame::new(center, Vec2::new(1.0, 0.0)).unwrap();
    let (lo, hi) = prepared.normal_bounds(&frame, &mut budget).unwrap();
    assert!(lo.is_finite() && hi.is_finite() && lo <= -5.0 && hi >= 5.0);
    // x^2+q^2=25 in the center's frame: the secants use 3-4-5 triangles.
    for (q, expected, dots) in [
        (
            0.0,
            vec![(-5.0, 5.0)],
            vec![-4.0, -3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0],
        ),
        (
            3.0,
            vec![(-4.0, 4.0)],
            vec![-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0],
        ),
        (
            -3.0,
            vec![(-4.0, 4.0)],
            vec![-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0],
        ),
        (5.0, vec![], vec![]),
        (-5.0, vec![], vec![]),
        (6.0, vec![], vec![]),
        (-6.0, vec![], vec![]),
    ] {
        let line = prepared.clip(&frame, q, &mut budget).unwrap();
        exact_circle_spans(&line, &expected);
        assert_eq!(circle_integer_dots(&line, &mut budget), dots);
        for (span, &(a, b)) in line.spans().iter().zip(&expected) {
            assert_eq!(frame.point(q, span.start).unwrap(), center + p(a, q));
            assert_eq!(frame.point(q, span.end).unwrap(), center + p(b, q));
        }
        if q.abs() >= 5.0 {
            assert!(!line.contains_strict(0.0, &mut budget).unwrap());
        }
    }
    assert_eq!(region, before);
}

#[test]
fn canonical_annulus_inner_tangencies_split_strokes_without_a_material_gap() {
    let center = p(2.0, -1.0);
    let region = circular_region(center, 5.0, Some(3.0));
    let before = region.clone();
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let frame = Frame::new(center, Vec2::new(1.0, 0.0)).unwrap();
    for (q, expected, dots) in [
        (0.0, vec![(-5.0, -3.0), (3.0, 5.0)], vec![-4.0, 4.0]),
        (
            3.0,
            vec![(-4.0, 0.0), (0.0, 4.0)],
            vec![-3.0, -2.0, -1.0, 1.0, 2.0, 3.0],
        ),
        (
            -3.0,
            vec![(-4.0, 0.0), (0.0, 4.0)],
            vec![-3.0, -2.0, -1.0, 1.0, 2.0, 3.0],
        ),
        (4.0, vec![(-3.0, 3.0)], vec![-2.0, -1.0, 0.0, 1.0, 2.0]),
        (-4.0, vec![(-3.0, 3.0)], vec![-2.0, -1.0, 0.0, 1.0, 2.0]),
        (5.0, vec![], vec![]),
        (-5.0, vec![], vec![]),
    ] {
        let line = prepared.clip(&frame, q, &mut budget).unwrap();
        exact_circle_spans(&line, &expected);
        assert_eq!(circle_integer_dots(&line, &mut budget), dots);
        if q.abs() == 3.0 {
            let a = phase_parameter(-1, 0, &mut budget);
            let b = phase_parameter(1, 0, &mut budget);
            let zero = phase_parameter(0, 0, &mut budget);
            for (i, endpoints) in [(0, (-1.0, 0.0)), (1, (0.0, 1.0))] {
                let stroke = line.dash_in_span(i, a, b, &mut budget).unwrap().unwrap();
                assert_eq!((stroke.start, stroke.end), endpoints);
                assert_eq!(line.dot_in_span(i, zero, &mut budget).unwrap(), None);
            }
        }
    }
    assert_eq!(region, before);
}

#[test]
fn canonical_circle_reversal_cyclic_order_and_translation_preserve_all_contacts() {
    for translation in [Vec2::ZERO, p(11.0, -7.0)] {
        let center = p(2.0, -1.0) + translation;
        for outer_reversed in [false, true] {
            for hole_reversed in [false, true] {
                for outer_shift in 0..2 {
                    for hole_shift in 0..2 {
                        let mut outer = Loop2::circle(center, 5.0);
                        let mut hole = Loop2::circle(center, 3.0);
                        if outer_reversed {
                            outer = outer.reversed();
                        }
                        if hole_reversed {
                            hole = hole.reversed();
                        }
                        outer.segs.rotate_left(outer_shift);
                        hole.segs.rotate_left(hole_shift);
                        let region = Region2 {
                            outer,
                            holes: vec![hole],
                        };
                        let before = region.clone();
                        let mut budget = Budget::default();
                        let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
                        let frame = Frame::new(center, Vec2::new(1.0, 0.0)).unwrap();
                        for (q, expected) in [
                            (0.0, vec![(-5.0, -3.0), (3.0, 5.0)]),
                            (3.0, vec![(-4.0, 0.0), (0.0, 4.0)]),
                            (4.0, vec![(-3.0, 3.0)]),
                            (5.0, vec![]),
                        ] {
                            let line = prepared.clip(&frame, q, &mut budget).unwrap();
                            exact_circle_spans(&line, &expected);
                            for (span, &(a, b)) in line.spans().iter().zip(&expected) {
                                assert_eq!(
                                    frame.point(q, span.start).unwrap(),
                                    p(2.0 + a, -1.0 + q) + translation
                                );
                                assert_eq!(
                                    frame.point(q, span.end).unwrap(),
                                    p(2.0 + b, -1.0 + q) + translation
                                );
                            }
                        }
                        assert_eq!(region, before);
                    }
                }
            }
        }
    }
}

#[test]
fn canonical_circle_admission_depends_on_fields_and_equates_signed_zero() {
    // circle_from has the admitted fields at this seam, regardless of which
    // constructor made them. Signed zero is numeric equality, not a new seam.
    let region = Region2 {
        outer: Loop2::circle_from(p(0.0, -0.0), 5.0, -0.0),
        holes: vec![Loop2::circle_from(p(-0.0, 0.0), 3.0, 0.0)],
    };
    let (line, _budget) = horizontal(&region, 0.0);
    exact_circle_spans(&line, &[(-5.0, -3.0), (3.0, 5.0)]);
}

#[test]
fn canonical_annulus_near_tangencies_keep_the_gap_contact_and_integer_dots_distinct() {
    let center = p(2.0, -1.0);
    let region = circular_region(center, 5.0, Some(3.0));
    let before = region.clone();
    let delta = 1.0 / 1_073_741_824.0; // Exact 2^-30, not a geometry tolerance.
    let below_outer = (16.0_f64 + 6.0 * delta - delta * delta).sqrt();
    let below_inner = (6.0_f64 * delta - delta * delta).sqrt();
    let above_outer = (16.0_f64 - 6.0 * delta - delta * delta).sqrt();
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let frame = Frame::new(center, Vec2::new(1.0, 0.0)).unwrap();
    for sign in [-1.0, 1.0] {
        let below = prepared
            .clip(&frame, sign * (3.0 - delta), &mut budget)
            .unwrap();
        assert_spans(
            &below,
            &[(-below_outer, -below_inner), (below_inner, below_outer)],
        );
        assert!(below.spans()[0].end < 0.0 && below.spans()[1].start > 0.0);
        assert!(below.spans()[0].start < -4.0 && below.spans()[1].end > 4.0);
        assert_eq!(
            circle_integer_dots(&below, &mut budget),
            vec![-4.0, -3.0, -2.0, -1.0, 1.0, 2.0, 3.0, 4.0]
        );
        let tangent = prepared.clip(&frame, sign * 3.0, &mut budget).unwrap();
        exact_circle_spans(&tangent, &[(-4.0, 0.0), (0.0, 4.0)]);
        assert_eq!(
            circle_integer_dots(&tangent, &mut budget),
            vec![-3.0, -2.0, -1.0, 1.0, 2.0, 3.0]
        );
        let above = prepared
            .clip(&frame, sign * (3.0 + delta), &mut budget)
            .unwrap();
        assert_spans(&above, &[(-above_outer, above_outer)]);
        assert!(above.spans()[0].start > -4.0 && above.spans()[0].end < 4.0);
        assert_eq!(
            circle_integer_dots(&above, &mut budget),
            vec![-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0]
        );
    }
    assert_eq!(region, before);
}

#[test]
fn canonical_annulus_adapter_preserves_signed_global_dash_phase_and_zero_tokens() {
    let center = p(2.0, -1.0);
    let region = circular_region(center, 5.0, Some(3.0));
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let frame = Frame::new(center, Vec2::new(1.0, 0.0)).unwrap();
    let mut total_strokes = 0;
    let mut total_length = 0.0;
    let mut total_dots = 0;
    for (k, q, expected, dot_sites) in [
        (
            -1,
            -3.0,
            vec![(-3.5, -1.5), (-0.5, 0.0), (0.0, 1.5), (2.5, 4.0)],
            vec![-2.5, -0.5, 1.5, 3.5],
        ),
        (0, 0.0, vec![(-5.0, -4.0), (3.0, 5.0)], vec![-4.0, 4.0]),
        (
            1,
            3.0,
            vec![(-4.0, -3.5), (-2.5, -0.5), (0.5, 2.5), (3.5, 4.0)],
            vec![-3.5, -1.5, 0.5, 2.5],
        ),
    ] {
        let line = prepared.clip(&frame, q, &mut budget).unwrap();
        let mut actual = Vec::new();
        let mut dots = Vec::new();
        for i in 0..line.spans().len() {
            for j in -4..=4 {
                // [2,-1]: H=k/2, P=3, so a=(k+6j)/2 and b=a+2.
                let a = phase_parameter(k + 6 * j, -1, &mut budget);
                let b = phase_parameter(k + 6 * j + 4, -1, &mut budget);
                if let Some(span) = line.dash_in_span(i, a, b, &mut budget).unwrap() {
                    actual.push((span.start, span.end));
                }
                // [0,0,-2,0]: keep each zero token, including the preceding
                // cycle's trailing zero. P=2, t=H+2j+prefix.
                for prefix in [0, 0, 2] {
                    let t = phase_parameter(k + 4 * j + 2 * prefix, -1, &mut budget);
                    if let Some(at) = line.dot_in_span(i, t, &mut budget).unwrap() {
                        dots.push(at);
                    }
                }
            }
        }
        assert_eq!(actual, expected);
        dots.sort_by(f64::total_cmp);
        let expected_dots: Vec<_> = dot_sites.into_iter().flat_map(|t| [t, t, t]).collect();
        assert_eq!(dots, expected_dots);
        total_strokes += actual.len();
        total_length += actual.iter().map(|(a, b)| b - a).sum::<f64>();
        total_dots += dots.len();
    }
    assert_eq!(total_strokes, 10);
    assert_eq!(total_length, 13.5);
    assert_eq!(total_dots, 30);
}

#[test]
fn canonical_annulus_uses_the_actual_oblique_frame_and_its_represented_norm() {
    let center = p(2.0, -1.0);
    let origin = p(-3.0, 4.0);
    let region = circular_region(center, 5.0, Some(3.0));
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let frame = Frame::new(origin, p(3.0, 4.0)).unwrap();
    assert_eq!(frame.tangent(), p(0.6, 0.8));
    // Exact binary64 significands over 2^53. Their squared norm is GREATER
    // than one, even though an ordinary f64 sum may round it to one.
    let ux_n = 5_404_319_552_844_595_i128;
    let uy_n = 7_205_759_403_792_794_i128;
    let norm_n = ux_n * ux_n + uy_n * uy_n;
    assert!(norm_n > (1_i128 << 106));
    // These independent circle equations are evaluated approximately only for
    // the existing endpoint-comparison tolerance; they are not certificates.
    let norm = norm_n as f64 / (1_i128 << 106) as f64;
    let tc = (5.0 * 0.6 - 5.0 * 0.8) / norm;
    let hc = (-5.0 * 0.8 - 5.0 * 0.6) / norm;
    let offset = -5.0;
    let distance = offset - hc;
    let outer = (25.0 / norm - distance * distance).sqrt();
    let inner = (9.0 / norm - distance * distance).sqrt();
    let expected = [(tc - outer, tc - inner), (tc + inner, tc + outer)];
    let line = prepared.clip(&frame, offset, &mut budget).unwrap();
    assert_spans(&line, &expected);
    for (span, &(a, b)) in line.spans().iter().zip(&expected) {
        let world = |t: f64| origin + p(-0.8, 0.6) * offset + p(0.6, 0.8) * t;
        assert_point(frame.point(offset, span.start).unwrap(), world(a));
        assert_point(frame.point(offset, span.end).unwrap(), world(b));
    }
    let (lo, hi) = prepared.normal_bounds(&frame, &mut budget).unwrap();
    let radius_in_frame = 5.0 / norm.sqrt();
    assert!(lo <= hc - radius_in_frame + TOL && hi >= hc + radius_in_frame - TOL);
}

#[test]
fn noncanonical_circle_encodings_and_one_ulp_signature_changes_are_refused() {
    let center = p(2.0, -1.0);
    let canonical = Loop2::circle(center, 5.0);
    // Open, over-swept, and duplicate-arc loops must be refused.
    let rejected = vec![
        Loop2 {
            segs: vec![Seg2::Arc {
                center,
                radius: 5.0,
                start: 0.0,
                sweep: crate::geom::certified::next_up(TAU),
            }],
        },
        Loop2 {
            segs: vec![canonical.segs[0]],
        },
        Loop2 {
            segs: vec![canonical.segs[0], canonical.segs[0]],
        },
        // Genuinely unclosed arc+line loop (gap > trig rounding).
        Loop2 {
            segs: vec![
                canonical.segs[0],
                Seg2::Line {
                    a: p(-3.0, -1.0 + 1e-6),
                    b: p(7.0, -1.0),
                },
            ],
        },
    ];
    for outer in rejected {
        let mut budget = Budget::new(Limits::default());
        assert!(PreparedRegion::new(
            &Region2 {
                outer,
                holes: Vec::new(),
            },
            &mut budget
        )
        .is_err());
    }

    // Valid closed non-canonical arc loops (rotated two-semicircle, four quarter-arcs,
    // and semicircle D-shape) now prepare and clip analytically.
    let accepted = vec![
        Loop2::circle_from(center, 5.0, 0.5),
        Loop2::circle_from(center, 5.0, PI),
        Loop2 {
            segs: [0.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2]
                .into_iter()
                .map(|start| Seg2::Arc {
                    center,
                    radius: 5.0,
                    start,
                    sweep: FRAC_PI_2,
                })
                .collect(),
        },
        Loop2 {
            segs: vec![
                canonical.segs[0],
                Seg2::Line {
                    a: p(-3.0, -1.0),
                    b: p(7.0, -1.0),
                },
            ],
        },
    ];
    let frame = Frame::new(p(0.0, 0.0), p(1.0, 0.0)).unwrap();
    for outer in accepted {
        let mut budget = Budget::new(Limits::default());
        let prepared = PreparedRegion::new(
            &Region2 {
                outer,
                holes: Vec::new(),
            },
            &mut budget,
        )
        .expect("closed arc loop must prepare analytically");
        let clipped = prepared.clip(&frame, 1.5, &mut budget).unwrap();
        assert_eq!(clipped.spans().len(), 1);
        let half = (25.0_f64 - 2.5 * 2.5).sqrt();
        assert!((clipped.spans()[0].start - (2.0 - half)).abs() < TOL);
        assert!((clipped.spans()[0].end - (2.0 + half)).abs() < TOL);
    }
}

#[test]
fn exact_arc_segments_clip_semicircles_wedges_slots_fillets_and_holes() {
    let h_frame = Frame::new(p(0.0, 0.0), p(1.0, 0.0)).unwrap();
    let v_frame = Frame::new(p(0.0, 0.0), p(0.0, 1.0)).unwrap();
    let d_frame = Frame::new(p(0.0, 0.0), p(1.0, 1.0)).unwrap();

    // 1. Semicircle D-shape: diameter, interior, and top tangent.
    let semi = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: p(0.0, 0.0),
                    radius: 10.0,
                    start: 0.0,
                    sweep: PI,
                },
                Seg2::Line {
                    a: p(-10.0, 0.0),
                    b: p(10.0, 0.0),
                },
            ],
        },
        holes: Vec::new(),
    };
    let mut budget = Budget::new(Limits::default());
    let prepared = PreparedRegion::new(&semi, &mut budget).unwrap();
    assert!(prepared
        .clip(&h_frame, 0.0, &mut budget)
        .unwrap()
        .spans()
        .is_empty());
    assert!(prepared
        .clip(&h_frame, 10.0, &mut budget)
        .unwrap()
        .spans()
        .is_empty());
    let mid = prepared.clip(&h_frame, 6.0, &mut budget).unwrap();
    assert_eq!(mid.spans().len(), 1);
    assert!((mid.spans()[0].start + 8.0).abs() < TOL);
    assert!((mid.spans()[0].end - 8.0).abs() < TOL);
    // Vertical line tangent at right vertex (10, 0): zero ink, clean parity.
    assert!(prepared
        .clip(&v_frame, -10.0, &mut budget)
        .unwrap()
        .spans()
        .is_empty());

    // 2. 270-degree major-arc Pac-Man wedge (exercises midpoint split of |sweep| > PI).
    let pacman = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(0.0, 0.0),
                    b: p(0.0, 10.0),
                },
                Seg2::Arc {
                    center: p(0.0, 0.0),
                    radius: 10.0,
                    start: FRAC_PI_2,
                    sweep: 1.5 * PI,
                },
                Seg2::Line {
                    a: p(10.0, 0.0),
                    b: p(0.0, 0.0),
                },
            ],
        },
        holes: Vec::new(),
    };
    let prepared_pac = PreparedRegion::new(&pacman, &mut budget).unwrap();
    // At y = 6, only the second quadrant [-8, 0] is inside the 270-deg wedge.
    let pac_top = prepared_pac.clip(&h_frame, 6.0, &mut budget).unwrap();
    assert_eq!(pac_top.spans().len(), 1);
    assert!((pac_top.spans()[0].start + 8.0).abs() < TOL);
    assert!(pac_top.spans()[0].end.abs() < TOL);
    // At y = -6, full lower half [-8, +8] is inside.
    let pac_bot = prepared_pac.clip(&h_frame, -6.0, &mut budget).unwrap();
    assert_eq!(pac_bot.spans().len(), 1);
    assert!((pac_bot.spans()[0].start + 8.0).abs() < TOL);
    assert!((pac_bot.spans()[0].end - 8.0).abs() < TOL);

    // 3. Stadium / slot outer with circular hole and rectangular hole.
    let slot = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(0.0, -5.0),
                    b: p(20.0, -5.0),
                },
                Seg2::Arc {
                    center: p(20.0, 0.0),
                    radius: 5.0,
                    start: -FRAC_PI_2,
                    sweep: PI,
                },
                Seg2::Line {
                    a: p(20.0, 5.0),
                    b: p(0.0, 5.0),
                },
                Seg2::Arc {
                    center: p(0.0, 0.0),
                    radius: 5.0,
                    start: FRAC_PI_2,
                    sweep: PI,
                },
            ],
        },
        holes: vec![
            Loop2::circle(p(5.0, 0.0), 2.0),
            Loop2 {
                segs: vec![
                    Seg2::Line {
                        a: p(12.0, -2.0),
                        b: p(16.0, -2.0),
                    },
                    Seg2::Line {
                        a: p(16.0, -2.0),
                        b: p(16.0, 2.0),
                    },
                    Seg2::Line {
                        a: p(16.0, 2.0),
                        b: p(12.0, 2.0),
                    },
                    Seg2::Line {
                        a: p(12.0, 2.0),
                        b: p(12.0, -2.0),
                    },
                ],
            },
        ],
    };
    let prepared_slot = PreparedRegion::new(&slot, &mut budget).unwrap();
    let slot_mid = prepared_slot.clip(&h_frame, 0.0, &mut budget).unwrap();
    assert_eq!(slot_mid.spans().len(), 3);
    assert!(
        (slot_mid.spans()[0].start + 5.0).abs() < TOL
            && (slot_mid.spans()[0].end - 3.0).abs() < TOL
    );
    assert!(
        (slot_mid.spans()[1].start - 7.0).abs() < TOL
            && (slot_mid.spans()[1].end - 12.0).abs() < TOL
    );
    assert!(
        (slot_mid.spans()[2].start - 16.0).abs() < TOL
            && (slot_mid.spans()[2].end - 25.0).abs() < TOL
    );

    // Verify PreparedFamily ascending & descending parity on the slot at 45 degrees.
    let mut asc = prepared_slot
        .prepare_family(d_frame, true, &mut budget)
        .unwrap();
    let mut desc = prepared_slot
        .prepare_family(d_frame, false, &mut budget)
        .unwrap();
    for k in -6..=6 {
        let param = Dyadic::from_f64(2.0, &mut budget)
            .unwrap()
            .mul_index(k, &mut budget)
            .unwrap()
            .param(&mut budget)
            .unwrap();
        let a = asc.clip_parameter(param, &mut budget).unwrap();
        let r = prepared_slot
            .clip_parameter(&d_frame, param, &mut budget)
            .unwrap();
        assert_eq!(a.spans().len(), r.spans().len());
    }
    for k in (-6..=6).rev() {
        let param = Dyadic::from_f64(2.0, &mut budget)
            .unwrap()
            .mul_index(k, &mut budget)
            .unwrap()
            .param(&mut budget)
            .unwrap();
        let d = desc.clip_parameter(param, &mut budget).unwrap();
        let r = prepared_slot
            .clip_parameter(&d_frame, param, &mut budget)
            .unwrap();
        assert_eq!(d.spans().len(), r.spans().len());
    }

    // 4. Invalid arc topologies: hole crossing outer arc, hole outside outer arc.
    let bad_crossing_hole = Region2 {
        outer: slot.outer.clone(),
        holes: vec![Loop2::circle(p(24.0, 0.0), 2.0)],
    };
    assert!(PreparedRegion::new(&bad_crossing_hole, &mut budget).is_err());

    let bad_outside_hole = Region2 {
        outer: slot.outer,
        holes: vec![Loop2::circle(p(40.0, 0.0), 2.0)],
    };
    assert!(PreparedRegion::new(&bad_outside_hole, &mut budget).is_err());
}

#[test]
fn circular_regions_reject_eccentric_multiple_and_mixed_holes_without_radius_snapping() {
    let center = p(2.0, -1.0);
    let outer = Loop2::circle(center, 5.0);
    for holes in [
        vec![Loop2::circle(center, 5.0)],
        vec![Loop2::circle(
            center,
            crate::geom::certified::next_up(5.0_f64),
        )],
        vec![Loop2::circle(p(6.0, -1.0), 1.0)], // Region boundaries touch.
        vec![Loop2::circle(p(6.5, -1.0), 1.0)], // Region boundaries cross.
        vec![Loop2::circle(p(9.0, -1.0), 1.0)], // Hole outside outer circle.
        vec![Loop2::circle(center, 3.0), Loop2::circle(center, 1.0)],
        vec![Loop2::circle(center, 3.0), Loop2::circle(center, 3.0)],
    ] {
        let region = Region2 {
            outer: outer.clone(),
            holes,
        };
        let before = region.clone();
        assert!(PreparedRegion::new(&region, &mut Budget::default()).is_err());
        assert_eq!(region, before);
    }
    // Strictly interior eccentric circular and polygonal holes are admitted without snapping.
    for hole in [
        Loop2::circle(p(crate::geom::certified::next_up(2.0_f64), -1.0), 3.0),
        Loop2::circle(p(3.0, -1.0), 1.0),
        rectangle(1.0, -2.0, 3.0, 0.0),
    ] {
        let region = Region2 {
            outer: outer.clone(),
            holes: vec![hole],
        };
        assert!(PreparedRegion::new(&region, &mut Budget::default()).is_ok());
    }
    // A distinct concentric radius is not malformed merely because its gap is
    // below a geometry epsilon.
    let thin = circular_region(
        center,
        5.0,
        Some(-crate::geom::certified::next_up(-5.0_f64)),
    );
    assert!(PreparedRegion::new(&thin, &mut Budget::default()).is_ok());
}

#[test]
fn canonical_circles_reject_hostile_fields_and_enforce_the_complete_coordinate_box() {
    let center = p(2.0, -1.0);
    for value in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
        -f64::MAX,
    ] {
        for region in [
            circular_region(p(value, -1.0), 5.0, None),
            circular_region(p(2.0, value), 5.0, None),
            circular_region(center, value, None),
            circular_region(center, 5.0, Some(value)),
        ] {
            assert!(PreparedRegion::new(&region, &mut Budget::default()).is_err());
        }
        for replacement in [
            Seg2::Arc {
                center,
                radius: 5.0,
                start: value,
                sweep: PI,
            },
            Seg2::Arc {
                center,
                radius: 5.0,
                start: 0.0,
                sweep: value,
            },
        ] {
            let mut region = circular_region(center, 5.0, None);
            region.outer.segs[0] = replacement;
            assert!(PreparedRegion::new(&region, &mut Budget::default()).is_err());
        }
    }
    for radius in [
        0.0,
        -0.0,
        -1.0,
        f64::MIN_POSITIVE,
        -crate::geom::certified::next_up(-1e-12_f64),
    ] {
        assert!(PreparedRegion::new(
            &circular_region(center, radius, None),
            &mut Budget::default()
        )
        .is_err());
    }
    let limit = super::MAX_LENGTH_MM;
    let edge_center = p(limit - 5.0, -limit + 5.0);
    let region = circular_region(edge_center, 5.0, None);
    let mut budget = Budget::default();
    let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
    let frame = Frame::new(edge_center, Vec2::new(1.0, 0.0)).unwrap();
    exact_circle_spans(
        &prepared.clip(&frame, 0.0, &mut budget).unwrap(),
        &[(-5.0, 5.0)],
    );
    for center in [
        p(
            crate::geom::certified::next_up(edge_center.x),
            edge_center.y,
        ),
        p(
            edge_center.x,
            -crate::geom::certified::next_up(-edge_center.y),
        ),
    ] {
        assert!(
            PreparedRegion::new(&circular_region(center, 5.0, None), &mut Budget::default())
                .is_err()
        );
    }
}

#[test]
fn circular_clipping_charges_original_pieces_contacts_and_empty_queries_without_prefix_success() {
    let center = p(2.0, -1.0);
    let disk = circular_region(center, 5.0, None);
    let annulus = circular_region(center, 5.0, Some(3.0));
    for (region, required) in [(&disk, 2), (&annulus, 4)] {
        let mut too_few = Budget::new(Limits {
            input_pieces: required - 1,
            ..Limits::default()
        });
        assert!(PreparedRegion::new(region, &mut too_few).is_err());
        let mut enough = Budget::new(Limits {
            input_pieces: required,
            ..Limits::default()
        });
        assert!(PreparedRegion::new(region, &mut enough).is_ok());
        let mut no_work = Budget::new(Limits {
            work: 0,
            ..Limits::default()
        });
        assert!(PreparedRegion::new(region, &mut no_work).is_err());
    }
    let mut preparation = Budget::default();
    let prepared = PreparedRegion::new(&disk, &mut preparation).unwrap();
    let frame = Frame::new(center, Vec2::new(1.0, 0.0)).unwrap();
    // Isolate query-entry costs; even an exterior query with no root is work.
    for offset in [0.0, 5.0, 6.0] {
        let mut exhausted = Budget::new(Limits {
            work: 0,
            ..Limits::default()
        });
        assert!(prepared.clip(&frame, offset, &mut exhausted).is_err());
    }
    // A tangent emits no stroke but still creates a charged contact event.
    for offset in [0.0, 5.0] {
        let mut no_events = Budget::new(Limits {
            events: 0,
            ..Limits::default()
        });
        assert!(prepared.clip(&frame, offset, &mut no_events).is_err());
    }
    let before = annulus.clone();
    let mut events = Budget::new(Limits {
        events: 3,
        ..Limits::default()
    });
    let prepared = PreparedRegion::new(&annulus, &mut events).unwrap();
    // Four distinct crossings are necessary. A budget failure must not return
    // the first material interval as a successful prefix.
    assert!(prepared.clip(&frame, 0.0, &mut events).is_err());
    let complete = prepared.clip(&frame, 0.0, &mut Budget::default()).unwrap();
    exact_circle_spans(&complete, &[(-5.0, -3.0), (3.0, 5.0)]);
    assert_eq!(annulus, before);
}

#[test]
fn current_single_turn_circle_and_legacy_semicircles_clip_identically() {
    let center = p(2.0, -1.0);
    let legacy = Region2 {
        outer: Loop2::circle(center, 5.0),
        holes: Vec::new(),
    };
    let current = Region2 {
        outer: Loop2 {
            segs: vec![Seg2::Arc {
                center,
                radius: 5.0,
                start: 0.0,
                sweep: TAU,
            }],
        },
        holes: Vec::new(),
    };
    for outer in [current.outer.clone(), current.outer.reversed()] {
        let current = Region2 {
            outer,
            holes: Vec::new(),
        };
        for y in [-6.0, -5.0, -1.0, 0.0, 3.0, 4.0] {
            let (old, _) = horizontal(&legacy, y);
            let (new, _) = horizontal(&current, y);
            assert_eq!(old.spans(), new.spans());
        }
    }
}

#[test]
fn exact_phase_open_endpoints_survive_projection_and_sign() {
    use super::phase::Dyadic;
    for sign in [1.0, -1.0] {
        let mut budget = Budget::default();
        let offset = Dyadic::from_f64(sign * 0.1, &mut budget)
            .unwrap()
            .mul_index(3, &mut budget)
            .unwrap()
            .param(&mut budget)
            .unwrap();
        let (lo, hi) = if sign > 0.0 { (0.3, 0.4) } else { (-0.4, -0.3) };
        let region = Region2 {
            outer: rectangle(-1.0, lo, 1.0, hi),
            holes: vec![],
        };
        let prepared = PreparedRegion::new(&region, &mut budget).unwrap();
        let frame = Frame::new(Vec2::ZERO, Vec2::new(1.0, 0.0)).unwrap();
        assert_spans(
            &prepared
                .clip_parameter(&frame, offset, &mut budget)
                .unwrap(),
            &[(-1.0, 1.0)],
        );
        assert!(prepared
            .clip(&frame, lo, &mut budget)
            .unwrap()
            .spans()
            .is_empty());
        assert!(prepared
            .clip(&frame, hi, &mut budget)
            .unwrap()
            .spans()
            .is_empty());
    }
}

/// One wall of a full section through a revolved part whose bore steps from R4 to R11 by 1 every
/// 5 mm, as a drawing view hands it to the hatcher: on paper round the part's middle, its
/// coordinates a few ulps off the nominal ones (#23449). A 135-degree hatch line passes the
/// corner at (10, -10) by a few ulps and crosses both of its edges inside overlapping
/// enclosures; the sweep must order them exactly, and the strokes must be the nominal wall's.
fn stepped_bore_wall(nominal: bool) -> Loop2 {
    let y = |v: f64, drawn: f64| if nominal { v } else { drawn };
    polygon(&[
        (14.0, y(20.0, 20.000000000000004)),
        (4.0, y(20.0, 20.000000000000004)),
        (4.0, y(15.0, 15.000000000000004)),
        (5.0, y(15.0, 15.000000000000004)),
        (5.0, y(10.0, 10.000000000000004)),
        (6.0, y(10.0, 10.000000000000004)),
        (6.0, y(5.0, 5.0000000000000036)),
        (7.0, y(5.0, 5.0000000000000036)),
        (7.0, y(0.0, 3.552713678800501e-15)),
        (8.0, y(0.0, 3.552713678800501e-15)),
        (8.0, y(-5.0, -4.9999999999999964)),
        (9.0, y(-5.0, -4.9999999999999964)),
        (9.0, -10.0),
        (10.0, y(-10.0, -9.999999999999996)),
        (10.0, y(-15.0, -14.999999999999996)),
        (11.0, y(-15.0, -14.999999999999996)),
        (11.0, y(-20.0, -19.999999999999996)),
        (14.0, y(-20.0, -19.999999999999996)),
    ])
}

#[test]
fn a_hatch_line_through_a_stepped_bore_corner_orders_its_contacts_exactly() {
    let pattern = [LineFamily {
        angle: 2.356194490192345,
        origin: Vec2::ZERO,
        delta_x: 0.0,
        delta_y: 1.5,
        dashes: vec![],
    }];
    let lines = |nominal: bool| -> Vec<Segment> {
        let marks = clip(
            &pattern,
            &Region2 {
                outer: stepped_bore_wall(nominal),
                holes: vec![],
            },
        )
        .unwrap_or_else(|e| panic!("nominal {nominal}: {e:?}"));
        marks
            .into_iter()
            .map(|mark| match mark {
                Mark::Line { a, b } => (a, b),
                Mark::Dot { .. } => panic!("a continuous family must not produce dots"),
            })
            .collect()
    };
    let (drawn, nominal) = (lines(false), lines(true));
    assert!(!nominal.is_empty());
    let length: f64 = nominal.iter().map(|(a, b)| a.dist(*b)).sum();
    assert_segments(&drawn, &nominal, length);
}

/// `x` moved by `n` units in the last place.
fn ulps(x: f64, n: i32) -> f64 {
    (0..n.abs()).fold(x, |x, _| {
        if n > 0 {
            crate::geom::certified::next_up(x)
        } else {
            crate::geom::certified::next_down(x)
        }
    })
}

/// The strokes of a continuous family through `origin`, at `angle` and `spacing`.
fn strokes(region: &Region2, origin: Vec2, angle: f64, spacing: f64) -> Vec<Segment> {
    let pattern = [LineFamily {
        angle,
        origin,
        delta_x: 0.0,
        delta_y: spacing,
        dashes: vec![],
    }];
    clip(&pattern, region)
        .unwrap_or_else(|e| panic!("{e}: {region:?}"))
        .into_iter()
        .map(|mark| match mark {
            Mark::Line { a, b } => (a, b),
            Mark::Dot { .. } => panic!("a continuous family must not produce dots"),
        })
        .collect()
}

/// The hatch at 1.5 mm, by hand, of one wall of a tube (60 outside, 40 long, bore 30) cut through
/// its axis, with a 5 x 45 degree chamfer on the bore: 15 < x < 30 and -20 < y < 20, less y > x.
/// Member k lies `d = 1.5 sqrt(2) k` along y from the line through the origin.
fn chamfered_wall_strokes(angle: f64) -> Vec<Segment> {
    let d = |k: i32| 1.5 * SQRT_2 * f64::from(k);
    if angle == FRAC_PI_4 {
        // y = x - d. Member 0 runs along the chamfer, and the ones above it miss the wall. The
        // others enter by the bore or the bottom and leave by the outside or the top.
        (1..=23)
            .map(|k| (d(k).max(35.0) - 20.0, (20.0 + d(k)).min(30.0), d(k)))
            .map(|(x0, x1, d)| (p(x0, x0 - d), p(x1, x1 - d)))
            .collect()
    } else {
        // x + y = d. They enter by the bore, the chamfer (where x = y) or the top.
        (-2..=23)
            .map(|k| {
                let d = d(k);
                let x0 = 15.0_f64.max(d / 2.0).max(d - 20.0);
                (x0, (20.0 + d).min(30.0), d)
            })
            .map(|(x0, x1, d)| (p(x0, d - x0), p(x1, d - x1)))
            .collect()
    }
}

/// `drawn` is the hatch of the wall above, with its corners within rounding of the round numbers.
/// Then the line along the chamfer may have any part of it just inside the wall. Every other
/// stroke is the one worked out by hand.
fn assert_chamfered_wall(drawn: Vec<Segment>, angle: f64) {
    let expected = chamfered_wall_strokes(angle);
    let total: f64 = expected.iter().map(|(a, b)| a.dist(*b)).sum();
    let (along, rest): (Vec<Segment>, Vec<Segment>) = drawn
        .into_iter()
        .partition(|(a, b)| [a, b].iter().all(|p| (p.y - p.x).abs() <= TOL));
    assert_segments(&rest, &expected, total);
    assert!(along
        .iter()
        .flat_map(|(a, b)| [a, b])
        .all(|p| p.x >= 15.0 - TOL && p.x <= 20.0 + TOL));
}

/// Both walls of the tube as a drawing view hands them to the hatcher (#33116), in paper
/// millimetres round the part's middle. With the section's arrows to the left, the chamfer is at
/// the top, and the 135 degree line through the middle crosses the left wall's chamfer at a
/// fraction of its length that only the last digits of its corners decide.
#[test]
fn a_section_through_a_chamfered_bore_is_hatched_whichever_way_it_looks() {
    let arrows_left = [
        (-15.000000000000002, -20.000000000000004),
        (-15.000000000000014, 15.000000000000018),
        (-20.000000000000007, 19.999999999999996),
        (-30.0, 19.999999999999996),
        (-30.0, -20.000000000000004),
        (14.999999999999998, 15.000000000000004),
        (14.999999999999998, -20.000000000000004),
        (30.0, -20.000000000000004),
        (30.0, 19.999999999999996),
        (20.000000000000007, 19.999999999999968),
    ];
    let arrows_right = [
        (-15.000000000000002, -14.999999999999986),
        (-15.000000000000002, 20.000000000000007),
        (-30.0, 20.000000000000007),
        (-30.0, -19.999999999999993),
        (-20.000000000000014, -20.00000000000002),
        (14.999999999999998, 20.000000000000007),
        (14.999999999999996, -14.999999999999972),
        (20.000000000000014, -19.999999999999993),
        (30.0, -19.999999999999993),
        (30.0, 20.000000000000007),
    ];
    // Each wall turned over to the one worked out by hand, where its lines are at 45 or 135.
    for (walls, up) in [(arrows_left, 1.0), (arrows_right, -1.0)] {
        for (wall, side) in walls.chunks(5).zip([-1.0, 1.0]) {
            let region = Region2 {
                outer: polygon(wall),
                holes: vec![],
            };
            let turned = |q: Vec2| p(q.x * side, q.y * up);
            let drawn = strokes(&region, Vec2::ZERO, 3.0 * FRAC_PI_4, 1.5)
                .into_iter()
                .map(|(a, b)| (turned(a), turned(b)))
                .collect();
            let angle = if side == up {
                3.0 * FRAC_PI_4
            } else {
                FRAC_PI_4
            };
            assert_chamfered_wall(drawn, angle);
        }
    }
}

#[test]
fn a_hatch_line_along_a_chamfer_is_decided_at_every_rounding_of_its_corners() {
    for code in 0..81 {
        let n = |place: i32| code / 3_i32.pow(place as u32) % 3 - 1;
        let region = Region2 {
            outer: polygon(&[
                (15.0, -20.0),
                (30.0, -20.0),
                (30.0, 20.0),
                (ulps(20.0, n(0)), ulps(20.0, n(1))),
                (ulps(15.0, n(2)), ulps(15.0, n(3))),
            ]),
            holes: vec![],
        };
        for angle in [FRAC_PI_4, 3.0 * FRAC_PI_4] {
            assert_chamfered_wall(strokes(&region, Vec2::ZERO, angle, 1.5), angle);
        }
    }
}

#[test]
fn hatch_lines_through_the_corners_of_a_square_are_decided_at_every_rounding() {
    // Lines x + y = 2, 22 and 42 at 135 degrees: two touch the square 1 < x, y < 21 at a corner
    // and one is its diagonal. Off by an ulp, a touching line cuts the corner's tip off. The
    // chord is as long as the tip is deep twice over, a few ulps, or it has no length left.
    for code in 0..6561 {
        let at = |v: f64, place: u32| ulps(v, code / 3_i32.pow(place) % 3 - 1);
        let region = Region2 {
            outer: polygon(&[
                (at(1.0, 0), at(1.0, 1)),
                (at(21.0, 2), at(1.0, 3)),
                (at(21.0, 4), at(21.0, 5)),
                (at(1.0, 6), at(21.0, 7)),
            ]),
            holes: vec![],
        };
        let drawn = strokes(&region, p(1.0, 1.0), 3.0 * FRAC_PI_4, 10.0 * SQRT_2);
        let (tips, diagonal): (Vec<Segment>, Vec<Segment>) =
            drawn.into_iter().partition(|(a, b)| a.dist(*b) < 1e-13);
        assert!(tips.len() <= 2);
        assert_segments(&diagonal, &[(p(21.0, 1.0), p(1.0, 21.0))], 20.0 * SQRT_2);
    }
}

#[test]
fn two_edges_met_at_one_rounded_point_are_ordered_when_one_reaches_across_the_others_line() {
    // The outer edge x = 2 (y + 1) / 3 meets y = 0 at 2/3. The hole's left edge lies right of it
    // by 4e-17 at y = -1/8 and by 1.1e-16 at y = 1/8, so by 7e-17 at y = 0: less than an ulp. Its
    // line meets the outer edge at y = -1/4. So the outer edge has an end on each side of that
    // line, and only the hole's edge keeps to one side of the other.
    let (below, above) = ((0.5833333333333334, -0.125), (0.7500000000000001, 0.125));
    let region = Region2 {
        outer: polygon(&[(0.0, -1.0), (4.0, -1.0), (4.0, 2.0), (2.0, 2.0)]),
        holes: vec![polygon(&[below, (3.0, 0.0), above])],
    };
    for (reverse, shift) in [(false, 0), (true, 0), (false, 2), (true, 1)] {
        let input = permute(&region, reverse, shift, Vec2::ZERO);
        let (line, _) = horizontal(&input, 0.0);
        let (last, before) = line.spans().split_last().unwrap();
        assert_eq!((last.start, last.end), (3.0, 4.0));
        assert!(before.iter().all(|s| s.end - s.start < 1e-15));
    }
}

#[test]
fn hatch_lines_tangent_to_a_disk_are_decided_at_45_degrees() {
    // Members -2 and 2 touch the circle of radius 3. The stored tangent's squared length n is
    // within 2^-52 of 1, so the half chord of a touching line, 3 sqrt(1 / n - 1), is none or
    // below 5e-8. The half chords of the others are sqrt(9 - 2.25 k^2).
    let half = |k: f64| (9.0_f64 - 2.25 * k * k).sqrt();
    for (center, inner) in [
        (Vec2::ZERO, None),
        (p(0.5, 0.5), None),
        (Vec2::ZERO, Some(1.5)),
    ] {
        let region = circular_region(center, 3.0, inner);
        let at = |h: f64, t: f64| center + p((t - h) / SQRT_2, (t + h) / SQRT_2);
        let (touching, drawn): (Vec<Segment>, Vec<Segment>) =
            strokes(&region, Vec2::ZERO, FRAC_PI_4, 1.5)
                .into_iter()
                .partition(|(a, b)| a.dist(*b) < 2e-7);
        assert!(touching.len() <= 2);
        let mut expected = vec![(at(0.0, -3.0), at(0.0, 3.0))];
        if inner.is_some() {
            expected = vec![(at(0.0, -3.0), at(0.0, -1.5)), (at(0.0, 1.5), at(0.0, 3.0))];
        }
        for k in [-1.0, 1.0] {
            let (a, b) = (at(1.5 * k, -half(k)), at(1.5 * k, half(k)));
            // Members -1 and 1 touch the hole. Within rounding of it they are one stroke or two.
            let split = drawn.iter().filter(|s| near_line(**s, a, b)).count() == 2;
            if split {
                let middle = at(1.5 * k, 0.0);
                expected.extend([(a, middle), (middle, b)]);
            } else {
                expected.push((a, b));
            }
        }
        assert_eq!(drawn.len(), expected.len());
        for (a, b) in expected {
            assert!(
                drawn
                    .iter()
                    .any(|(c, d)| c.dist(a) < 1e-7 && d.dist(b) < 1e-7),
                "missing {a:?} -> {b:?} in {drawn:?}"
            );
        }
    }
}

/// Whether both ends of a stroke lie on the line through `a` and `b`.
fn near_line((c, d): Segment, a: Vec2, b: Vec2) -> bool {
    let off = |q: Vec2| (b - a).perp().dot(q - a).abs() / b.dist(a);
    off(c) < TOL && off(d) < TOL
}

fn regular_polygon_hole(center: Vec2, radius: f64, sides: usize) -> Loop2 {
    use crate::math::det;
    let mut pts = Vec::with_capacity(sides);
    for i in 0..sides {
        let angle = TAU * (i as f64) / (sides as f64);
        pts.push((
            center.x + radius * det::cos(angle),
            center.y + radius * det::sin(angle),
        ));
    }
    polygon(&pts)
}

#[test]
fn perforated_plate_with_100_round_holes_hatches_within_work_budget() {
    // Reproduces issue #40218: 200 x 200 mm plate with a 10 x 10 grid of 6 mm
    // diameter holes (18-sided polygons as flattened at FLATTEN_MM = 0.05) spaced 18 mm apart.
    let mut holes = Vec::with_capacity(100);
    let mut centers = Vec::with_capacity(100);
    let radius = 3.0;
    let start = 19.0;
    for row in 0..10 {
        for col in 0..10 {
            let center = p(start + f64::from(col) * 18.0, start + f64::from(row) * 18.0);
            centers.push(center);
            holes.push(regular_polygon_hole(center, radius, 18));
        }
    }
    let region = Region2 {
        outer: rectangle(0.0, 0.0, 200.0, 200.0),
        holes,
    };
    // Offset origin slightly off the exact 45-degree corner (200, 200), matching
    // a drawing view placed on a sheet (where cos(pi/4) - sin(pi/4) doesn't straddle 0).
    let pos_family = [LineFamily {
        angle: FRAC_PI_4,
        origin: p(0.3, 0.0),
        delta_x: 0.0,
        delta_y: 2.5,
        dashes: vec![],
    }];
    let neg_family = [LineFamily {
        angle: FRAC_PI_4,
        origin: p(0.3, 0.0),
        delta_x: 0.0,
        delta_y: -2.5,
        dashes: vec![],
    }];
    let marks = clip(&pos_family, &region).expect("100-hole plate must hatch within budget");
    let neg_marks = clip(&neg_family, &region).expect("negative delta_y must also hatch");
    assert_eq!(marks.len(), neg_marks.len());
    assert!(
        marks.len() > 200,
        "expected hundreds of clipped hatch segments"
    );
    let total_length: f64 = marks
        .iter()
        .map(|m| match *m {
            Mark::Line { a, b } => {
                // Midpoint of every hatch stroke must lie strictly outside every hole's incircle.
                let mid = p((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
                let inradius = radius * crate::math::det::cos(PI / 18.0) - 1e-6;
                for &c in &centers {
                    assert!(
                        mid.dist(c) >= inradius,
                        "hatch segment midpoint {mid:?} fell inside hole at {c:?}"
                    );
                }
                a.dist(b)
            }
            Mark::Dot { .. } => panic!("continuous family must not produce dots"),
        })
        .sum();
    // Analytic expectation: (plate area - 100 * 18-gon area) / 2.5 mm spacing.
    let hole_area = 0.5 * 18.0 * radius * radius * crate::math::det::sin(TAU / 18.0);
    let expected_length = (200.0 * 200.0 - 100.0 * hole_area) / 2.5;
    assert!(
        (total_length - expected_length).abs() < 200.0,
        "total hatch length {total_length} deviated too far from area/spacing {expected_length}"
    );
}

#[test]
fn high_vertex_single_loop_hatches_within_work_budget() {
    // 2,000-sided polygon exceeds 2,000,000 work steps under O(m^2) simple() checks.
    let region = Region2 {
        outer: regular_polygon_hole(p(100.0, 100.0), 80.0, 2000),
        holes: vec![],
    };
    let pattern = [LineFamily {
        angle: FRAC_PI_4,
        origin: p(0.3, 0.0),
        delta_x: 0.0,
        delta_y: 5.0,
        dashes: vec![],
    }];
    let marks = clip(&pattern, &region).expect("2,000-vertex single loop must hatch within budget");
    assert!(marks.len() > 20);
}

#[test]
fn sweep_validation_handles_vertical_edges_shared_x_concave_outer_and_invalid_holes() {
    // Multiple rectangular holes sharing exact x-coordinates (vertical edges aligned).
    let aligned_holes = Region2 {
        outer: rectangle(0.0, 0.0, 40.0, 40.0),
        holes: vec![
            rectangle(10.0, 5.0, 20.0, 15.0),
            rectangle(10.0, 25.0, 20.0, 35.0),
            rectangle(25.0, 5.0, 35.0, 35.0),
        ],
    };
    let (line, _) = horizontal(&aligned_holes, 10.0);
    assert_spans(&line, &[(0.0, 10.0), (20.0, 25.0), (35.0, 40.0)]);

    // Concave U-shaped outer polygon: hole in solid arm succeeds, hole in pocket fails.
    let u_outer = polygon(&[
        (0.0, 0.0),
        (30.0, 0.0),
        (30.0, 30.0),
        (20.0, 30.0),
        (20.0, 10.0),
        (10.0, 10.0),
        (10.0, 30.0),
        (0.0, 30.0),
    ]);
    let hole_in_arm = Region2 {
        outer: u_outer.clone(),
        holes: vec![rectangle(2.0, 15.0, 8.0, 25.0)],
    };
    let (line, _) = horizontal(&hole_in_arm, 20.0);
    assert_spans(&line, &[(0.0, 2.0), (8.0, 10.0), (20.0, 30.0)]);

    let hole_in_pocket = Region2 {
        outer: u_outer,
        holes: vec![rectangle(12.0, 15.0, 18.0, 25.0)],
    };
    let err = PreparedRegion::new(&hole_in_pocket, &mut Budget::default()).unwrap_err();
    assert_eq!(err, Invalid("hole is not strictly inside outer boundary"));

    // Nested holes (including shared x alignment).
    let nested = Region2 {
        outer: rectangle(0.0, 0.0, 40.0, 40.0),
        holes: vec![
            rectangle(5.0, 5.0, 35.0, 35.0),
            rectangle(10.0, 10.0, 20.0, 20.0),
        ],
    };
    let err = PreparedRegion::new(&nested, &mut Budget::default()).unwrap_err();
    assert_eq!(err, Invalid("holes must not overlap or nest"));

    // Holes touching along a shared vertical edge.
    let touching_edge = Region2 {
        outer: rectangle(0.0, 0.0, 40.0, 40.0),
        holes: vec![
            rectangle(5.0, 5.0, 15.0, 15.0),
            rectangle(15.0, 5.0, 25.0, 15.0),
        ],
    };
    let err = PreparedRegion::new(&touching_edge, &mut Budget::default()).unwrap_err();
    assert_eq!(err, Invalid("region boundaries touch or intersect"));

    // Holes touching at a single vertex.
    let touching_vertex = Region2 {
        outer: rectangle(0.0, 0.0, 40.0, 40.0),
        holes: vec![
            rectangle(5.0, 5.0, 15.0, 15.0),
            rectangle(15.0, 15.0, 25.0, 25.0),
        ],
    };
    let err = PreparedRegion::new(&touching_vertex, &mut Budget::default()).unwrap_err();
    assert_eq!(err, Invalid("region boundaries touch or intersect"));

    // Self-intersecting bowtie outer loop.
    let bowtie = Region2 {
        outer: polygon(&[(0.0, 0.0), (10.0, 10.0), (10.0, 0.0), (0.0, 10.0)]),
        holes: vec![],
    };
    let err = PreparedRegion::new(&bowtie, &mut Budget::default()).unwrap_err();
    assert_eq!(err, Invalid("boundary is not a simple loop"));
}

#[test]
fn signed_zero_collinear_leftmost_vertex_and_mixed_zero_events_match_positive_zero() {
    // Valid loop with a collinear `-0.0` vertex on the leftmost edge must match its `+0.0` twin.
    let neg_zero_outer = Region2 {
        outer: polygon(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (-0.0, 5.0),
        ]),
        holes: vec![],
    };
    let pos_zero_outer = Region2 {
        outer: polygon(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (0.0, 5.0),
        ]),
        holes: vec![],
    };
    let (neg_line, _) = horizontal(&neg_zero_outer, 5.0);
    let (pos_line, _) = horizontal(&pos_zero_outer, 5.0);
    assert_eq!(neg_line.spans(), pos_line.spans());
    assert_spans(&neg_line, &[(0.0, 10.0)]);

    // Mixed-sign zero End (`-0.0`) and Start (`+0.0`) at a shared vertex must still detect touch.
    for x_left in [-0.0, 0.0] {
        let touching_tip = Region2 {
            outer: rectangle(-20.0, -20.0, 20.0, 20.0),
            holes: vec![
                polygon(&[(-10.0, 0.0), (x_left, 5.0), (-10.0, 10.0)]),
                polygon(&[(0.0, 5.0), (10.0, 0.0), (10.0, 10.0)]),
            ],
        };
        let err = PreparedRegion::new(&touching_tip, &mut Budget::default()).unwrap_err();
        assert_eq!(err, Invalid("region boundaries touch or intersect"));
    }

    // Mixed-sign zero Vertical (`-0.0`) and Start (`+0.0`) at x = 0 must still detect touch.
    for x_vert in [-0.0, 0.0] {
        let touching_vertical = Region2 {
            outer: rectangle(-20.0, -20.0, 20.0, 20.0),
            holes: vec![
                polygon(&[(-10.0, 0.0), (x_vert, 0.0), (x_vert, 10.0), (-10.0, 10.0)]),
                polygon(&[(0.0, 5.0), (10.0, 2.0), (10.0, 8.0)]),
            ],
        };
        let err = PreparedRegion::new(&touching_vertical, &mut Budget::default()).unwrap_err();
        assert_eq!(err, Invalid("region boundaries touch or intersect"));
    }
}

#[test]
fn prepare_family_matches_line_by_line_clip_parameter_across_regions() {
    use super::phase::Dyadic;

    // Diverse regions exercising horizontal/vertical edges, holes, collinear shelves,
    // ULP-perturbed corners, rotated polygons, and canonical circles.
    let u_outer = polygon(&[
        (0.0, 0.0),
        (30.0, 0.0),
        (30.0, 30.0),
        (20.0, 30.0),
        (20.0, 10.0),
        (10.0, 10.0),
        (10.0, 30.0),
        (0.0, 30.0),
    ]);
    let cases = vec![
        (
            "perforated_plate",
            perforated_plate(),
            vec![
                (0.0, Vec2::ZERO, 2.5),
                (0.0, Vec2::ZERO, -2.5),
                (FRAC_PI_4, Vec2::ZERO, 5.0),
                (FRAC_PI_4, Vec2::ZERO, -5.0),
                (FRAC_PI_2, p(3.0, -1.0), 3.0),
            ],
        ),
        (
            "concave_u_with_hole",
            Region2 {
                outer: u_outer,
                holes: vec![rectangle(2.0, 15.0, 8.0, 25.0)],
            },
            vec![
                (0.0, Vec2::ZERO, 5.0),
                (0.0, Vec2::ZERO, -5.0),
                (FRAC_PI_4, p(0.3, 0.0), 3.0),
            ],
        ),
        (
            "stepped_bore_wall",
            Region2 {
                outer: stepped_bore_wall(false),
                holes: vec![],
            },
            vec![
                (2.356194490192345, Vec2::ZERO, 1.5),
                (2.356194490192345, Vec2::ZERO, -1.5),
            ],
        ),
        (
            "grid_of_octagonal_holes",
            Region2 {
                outer: rectangle(0.0, 0.0, 60.0, 60.0),
                holes: (0..3)
                    .flat_map(|r| {
                        (0..3).map(move |c| {
                            regular_polygon_hole(
                                p(10.0 + f64::from(c) * 20.0, 10.0 + f64::from(r) * 20.0),
                                4.0,
                                8,
                            )
                        })
                    })
                    .collect(),
            },
            vec![
                (FRAC_PI_4, p(0.3, 0.0), 2.5),
                (FRAC_PI_4, p(0.3, 0.0), -2.5),
                (0.37, p(-1.0, 2.0), 3.0),
            ],
        ),
        (
            "canonical_annulus",
            Region2 {
                outer: Loop2::circle(p(2.0, -1.0), 5.0),
                holes: vec![Loop2::circle(p(2.0, -1.0), 3.0)],
            },
            vec![(0.0, Vec2::ZERO, 1.0), (FRAC_PI_4, p(0.2, 0.1), -1.0)],
        ),
    ];

    for (name, region, families) in cases {
        let prepared = PreparedRegion::new(&region, &mut Budget::default()).unwrap();
        for (angle, origin, delta_y) in families {
            let frame = Frame::new(origin, Vec2::from_angle(angle)).unwrap();
            let mut fam_budget = Budget::default();
            let mut ref_budget = Budget::default();
            let mut prepared_family = prepared
                .prepare_family(frame, delta_y > 0.0, &mut fam_budget)
                .unwrap();
            let ref_bounds = prepared.normal_bounds(&frame, &mut ref_budget).unwrap();
            assert_eq!(
                prepared_family.normal_bounds(),
                ref_bounds,
                "{name}: normal_bounds mismatch for angle={angle}, delta_y={delta_y}"
            );
            let (lo, hi) = ref_bounds;
            let a = lo / delta_y;
            let b = hi / delta_y;
            let start = (a.min(b).floor() - 1.0) as i64;
            let end = (a.max(b).ceil() + 1.0) as i64;
            let spacing = Dyadic::from_f64(delta_y, &mut Budget::default()).unwrap();
            for k in start..=end {
                let offset = spacing
                    .mul_index(k, &mut Budget::default())
                    .unwrap()
                    .param(&mut Budget::default())
                    .unwrap();
                let fam_res = prepared_family.clip_parameter(offset, &mut fam_budget);
                let ref_res = prepared.clip_parameter(&frame, offset, &mut ref_budget);
                match (fam_res, ref_res) {
                    (Ok(fam_line), Ok(ref_line)) => {
                        assert_eq!(
                            fam_line.spans(),
                            ref_line.spans(),
                            "{name}: span mismatch at k={k}, angle={angle}, delta_y={delta_y}"
                        );
                    }
                    (Err(fe), Err(re)) => {
                        assert_eq!(
                            fe, re,
                            "{name}: error mismatch at k={k}, angle={angle}, delta_y={delta_y}"
                        );
                    }
                    (fam_res, ref_res) => {
                        panic!(
                            "{name}: outcome mismatch at k={k}, angle={angle}, delta_y={delta_y}: family={fam_res:?} vs ref={ref_res:?}"
                        );
                    }
                }
            }
        }
    }
}

fn single_turn_circle(center: Vec2, radius: f64) -> Loop2 {
    Loop2 {
        segs: vec![Seg2::Arc {
            center,
            radius,
            start: 0.0,
            sweep: TAU,
        }],
    }
}

#[test]
fn polygon_outer_with_analytic_circular_holes_clips_exactly() {
    use super::phase::Dyadic;

    let region = Region2 {
        outer: rectangle(0.0, 0.0, 40.0, 20.0),
        holes: vec![
            Loop2::circle(p(12.0, 10.0), 3.0),
            single_turn_circle(p(28.0, 10.0), 3.0),
        ],
    };
    let (mid, _) = horizontal(&region, 10.0);
    assert_spans(&mid, &[(0.0, 9.0), (15.0, 25.0), (31.0, 40.0)]);
    // Grazing top tangency at y = 13.0 splits the span at both circle centers without gap.
    let (tangent, _) = horizontal(&region, 13.0);
    assert_spans(&tangent, &[(0.0, 12.0), (12.0, 28.0), (28.0, 40.0)]);

    // Line-by-line parity between PreparedFamily and PreparedRegion::clip_parameter.
    let prepared = PreparedRegion::new(&region, &mut Budget::default()).unwrap();
    for delta_y in [2.5, -2.5] {
        let frame = Frame::new(p(0.3, 0.0), Vec2::from_angle(FRAC_PI_4)).unwrap();
        let mut fam_budget = Budget::default();
        let mut ref_budget = Budget::default();
        let mut family = prepared
            .prepare_family(frame, delta_y > 0.0, &mut fam_budget)
            .unwrap();
        let ref_bounds = prepared.normal_bounds(&frame, &mut ref_budget).unwrap();
        assert_eq!(family.normal_bounds(), ref_bounds);
        let (lo, hi) = ref_bounds;
        let a = lo / delta_y;
        let b = hi / delta_y;
        let start = (a.min(b).floor() - 1.0) as i64;
        let end = (a.max(b).ceil() + 1.0) as i64;
        let spacing = Dyadic::from_f64(delta_y, &mut Budget::default()).unwrap();
        for k in start..=end {
            let offset = spacing
                .mul_index(k, &mut Budget::default())
                .unwrap()
                .param(&mut Budget::default())
                .unwrap();
            let fam_line = family.clip_parameter(offset, &mut fam_budget).unwrap();
            let ref_line = prepared
                .clip_parameter(&frame, offset, &mut ref_budget)
                .unwrap();
            assert_eq!(fam_line.spans(), ref_line.spans());
        }
    }
}

#[test]
fn perforated_sheet_with_2500_analytic_circular_holes_hatches_within_budget() {
    // 500 x 500 mm perforated sheet with 50 x 50 = 2,500 analytic Ø6 mm circular holes
    // at 10 mm pitch (2,504 total pieces, well under MAX_INPUT_PIECES = 8,192).
    let mut holes = Vec::with_capacity(2500);
    let radius = 3.0;
    for row in 0..50 {
        for col in 0..50 {
            let center = p(5.0 + f64::from(col) * 10.0, 5.0 + f64::from(row) * 10.0);
            holes.push(single_turn_circle(center, radius));
        }
    }
    let region = Region2 {
        outer: rectangle(0.0, 0.0, 500.0, 500.0),
        holes,
    };
    let pattern = [LineFamily {
        angle: FRAC_PI_4,
        origin: p(0.3, 0.0),
        delta_x: 0.0,
        delta_y: 4.0,
        dashes: vec![],
    }];
    let marks = clip(&pattern, &region).expect("2,500 analytic circular holes must hatch");
    assert!(marks.len() > 3000, "expected thousands of clipped strokes");
    let total_length: f64 = marks
        .iter()
        .map(|m| match *m {
            Mark::Line { a, b } => a.dist(b),
            Mark::Dot { .. } => panic!("continuous family must not produce dots"),
        })
        .sum();
    let expected_length = (500.0 * 500.0 - 2500.0 * PI * radius * radius) / 4.0;
    assert!(
        (total_length - expected_length).abs() < 400.0,
        "total length {total_length} deviated from analytic area/spacing {expected_length}"
    );
}

#[test]
fn polygon_with_circular_holes_rejects_touching_overlapping_outside_and_nested() {
    let outer = rectangle(0.0, 0.0, 40.0, 40.0);
    // Circle touching outer boundary edge.
    assert!(PreparedRegion::new(
        &Region2 {
            outer: outer.clone(),
            holes: vec![single_turn_circle(p(5.0, 20.0), 5.0)],
        },
        &mut Budget::default()
    )
    .is_err());
    // Circle crossing outer boundary edge.
    assert!(PreparedRegion::new(
        &Region2 {
            outer: outer.clone(),
            holes: vec![single_turn_circle(p(4.0, 20.0), 5.0)],
        },
        &mut Budget::default()
    )
    .is_err());
    // Circle strictly outside outer boundary.
    assert_eq!(
        PreparedRegion::new(
            &Region2 {
                outer: outer.clone(),
                holes: vec![single_turn_circle(p(50.0, 20.0), 3.0)],
            },
            &mut Budget::default()
        )
        .unwrap_err(),
        Invalid("hole is not strictly inside outer boundary")
    );
    // Two circular holes touching externally (dist == r1 + r2).
    assert!(PreparedRegion::new(
        &Region2 {
            outer: outer.clone(),
            holes: vec![
                single_turn_circle(p(10.0, 20.0), 5.0),
                single_turn_circle(p(20.0, 20.0), 5.0),
            ],
        },
        &mut Budget::default()
    )
    .is_err());
    // Two circular holes overlapping.
    assert!(PreparedRegion::new(
        &Region2 {
            outer: outer.clone(),
            holes: vec![
                single_turn_circle(p(10.0, 20.0), 5.0),
                single_turn_circle(p(18.0, 20.0), 5.0),
            ],
        },
        &mut Budget::default()
    )
    .is_err());
    // Circular hole nested inside another circular hole.
    assert_eq!(
        PreparedRegion::new(
            &Region2 {
                outer: outer.clone(),
                holes: vec![
                    single_turn_circle(p(20.0, 20.0), 10.0),
                    single_turn_circle(p(20.0, 20.0), 3.0),
                ],
            },
            &mut Budget::default()
        )
        .unwrap_err(),
        Invalid("holes must not overlap or nest")
    );
    // Circular hole nested inside a polygonal hole.
    assert_eq!(
        PreparedRegion::new(
            &Region2 {
                outer: outer.clone(),
                holes: vec![
                    rectangle(5.0, 5.0, 35.0, 35.0),
                    single_turn_circle(p(20.0, 20.0), 3.0),
                ],
            },
            &mut Budget::default()
        )
        .unwrap_err(),
        Invalid("holes must not overlap or nest")
    );
    // Polygonal hole nested inside a circular hole.
    assert_eq!(
        PreparedRegion::new(
            &Region2 {
                outer,
                holes: vec![
                    single_turn_circle(p(20.0, 20.0), 10.0),
                    rectangle(18.0, 18.0, 22.0, 22.0),
                ],
            },
            &mut Budget::default()
        )
        .unwrap_err(),
        Invalid("holes must not overlap or nest")
    );
}

#[test]
fn circular_outer_with_eccentric_and_multiple_holes_clips_analytically() {
    use crate::math::det;

    // Thin eccentric annulus: outer R=10 at (0,0), inner R=9.98 at (0.005,0) -> 0.015 mm min wall.
    let eccentric = Region2 {
        outer: single_turn_circle(Vec2::ZERO, 10.0),
        holes: vec![single_turn_circle(p(0.005, 0.0), 9.98)],
    };
    let (mid, _) = horizontal(&eccentric, 0.0);
    assert_spans(&mid, &[(-10.0, -9.975), (9.985, 10.0)]);

    // Circular flange (R=100) with 12 bolt holes around a R=75 pitch circle + center bore (R=25).
    let mut holes = vec![single_turn_circle(Vec2::ZERO, 25.0)];
    for i in 0..12 {
        let angle = TAU * f64::from(i) / 12.0;
        holes.push(single_turn_circle(
            p(75.0 * det::cos(angle), 75.0 * det::sin(angle)),
            6.0,
        ));
    }
    let flange = Region2 {
        outer: single_turn_circle(Vec2::ZERO, 100.0),
        holes,
    };
    let pattern = [LineFamily {
        angle: FRAC_PI_4,
        origin: p(0.3, 0.0),
        delta_x: 0.0,
        delta_y: 4.0,
        dashes: vec![],
    }];
    let marks = clip(&pattern, &flange).expect("circular flange with 13 analytic holes must hatch");
    assert!(marks.len() > 80);
    // Negative delta_y must produce the same number of marks.
    let neg_pattern = [LineFamily {
        angle: FRAC_PI_4,
        origin: p(0.3, 0.0),
        delta_x: 0.0,
        delta_y: -4.0,
        dashes: vec![],
    }];
    let neg_marks = clip(&neg_pattern, &flange).expect("descending sweep on circular flange");
    assert_eq!(marks.len(), neg_marks.len());
}

#[test]
fn analytic_circle_edge_cases_cover_ulp_clearance_sweep_y_concave_pockets_and_dashes() {
    use super::phase::Dyadic;
    use crate::geom::certified::{next_down, next_up};

    // 1. 1-ULP clearance vs exact tangency: circle-circle, circle-outer, and oblique segment.
    let outer = rectangle(0.0, 0.0, 40.0, 40.0);
    let one_ulp_apart = Region2 {
        outer: outer.clone(),
        holes: vec![
            single_turn_circle(p(10.0, 20.0), 5.0),
            single_turn_circle(p(next_up(20.0), 20.0), 5.0),
        ],
    };
    assert!(PreparedRegion::new(&one_ulp_apart, &mut Budget::default()).is_ok());

    // Oblique triangle outer: circle touching diagonal edge interior (0 < t < v_sq) is refused;
    // shrinking radius by 1 ULP is admitted via Exact polynomial separation.
    let tri = polygon(&[(0.0, 0.0), (20.0, 0.0), (0.0, 20.0)]);
    // Diagonal x + y = 20; distance from (6, 6) is |6 + 6 - 20| / sqrt(2) = 8 / sqrt(2) = 4*sqrt(2).
    let r_touch = 4.0 * SQRT_2;
    assert!(PreparedRegion::new(
        &Region2 {
            outer: tri.clone(),
            holes: vec![single_turn_circle(p(6.0, 6.0), next_up(r_touch))],
        },
        &mut Budget::default()
    )
    .is_err());
    assert!(PreparedRegion::new(
        &Region2 {
            outer: tri,
            holes: vec![single_turn_circle(p(6.0, 6.0), next_down(r_touch))],
        },
        &mut Budget::default()
    )
    .is_ok());

    // Eccentric circle inside circular outer: exact internal tangency refused, 1-ULP gap admitted.
    let circ_outer = single_turn_circle(p(2.0, -1.0), 5.0);
    assert!(PreparedRegion::new(
        &Region2 {
            outer: circ_outer.clone(),
            holes: vec![single_turn_circle(p(3.0, -1.0), 4.0)],
        },
        &mut Budget::default()
    )
    .is_err());
    assert!(PreparedRegion::new(
        &Region2 {
            outer: circ_outer,
            holes: vec![single_turn_circle(p(3.0, -1.0), next_down(4.0))],
        },
        &mut Budget::default()
    )
    .is_ok());

    // 2. Vertical-spread column of circular holes (exercises `sweep_y == true` in validate_circles).
    let tall_outer = rectangle(0.0, 0.0, 20.0, 200.0);
    let tall_holes: Vec<Loop2> = (0..10)
        .map(|i| single_turn_circle(p(10.0, 10.0 + f64::from(i) * 18.0), 4.0))
        .collect();
    let tall_valid = Region2 {
        outer: tall_outer.clone(),
        holes: tall_holes,
    };
    let tall_marks = clip(
        &[LineFamily {
            angle: 0.0,
            origin: Vec2::ZERO,
            delta_x: 0.0,
            delta_y: 5.0,
            dashes: vec![3.0, -1.0, 0.0, -1.0],
        }],
        &tall_valid,
    )
    .expect("vertical column of circles with dash+dot pattern must hatch");
    assert!(tall_marks.iter().any(|m| matches!(m, Mark::Line { .. })));
    assert!(tall_marks.iter().any(|m| matches!(m, Mark::Dot { .. })));

    let tall_touching = Region2 {
        outer: tall_outer,
        holes: vec![
            single_turn_circle(p(10.0, 10.0), 4.0),
            single_turn_circle(p(10.0, 18.0), 4.0),
            single_turn_circle(p(10.0, 100.0), 4.0),
        ],
    };
    assert!(PreparedRegion::new(&tall_touching, &mut Budget::default()).is_err());

    // 3. Concave U-shape pocket, left-of-outer, right-of-outer, and shared-x circle center.
    let u_outer = polygon(&[
        (0.0, 0.0),
        (30.0, 0.0),
        (30.0, 30.0),
        (20.0, 30.0),
        (20.0, 10.0),
        (10.0, 10.0),
        (10.0, 30.0),
        (0.0, 30.0),
    ]);
    // Circle strictly inside concave pocket (disjoint from all edges, outside outer).
    assert_eq!(
        PreparedRegion::new(
            &Region2 {
                outer: u_outer.clone(),
                holes: vec![single_turn_circle(p(15.0, 20.0), 2.0)],
            },
            &mut Budget::default()
        )
        .unwrap_err(),
        Invalid("hole is not strictly inside outer boundary")
    );
    // Circle strictly left of outer (before first sweep event) and right of outer (after last).
    for bad_center in [p(-10.0, 15.0), p(40.0, 15.0)] {
        assert_eq!(
            PreparedRegion::new(
                &Region2 {
                    outer: u_outer.clone(),
                    holes: vec![single_turn_circle(bad_center, 2.0)],
                },
                &mut Budget::default()
            )
            .unwrap_err(),
            Invalid("hole is not strictly inside outer boundary")
        );
    }
    // Circle center at exact same x as interior corner (x = 10.0), strictly inside lower bar.
    let shared_x_valid = Region2 {
        outer: u_outer,
        holes: vec![single_turn_circle(p(10.0, 5.0), 2.0)],
    };
    let (u_line, _) = horizontal(&shared_x_valid, 5.0);
    assert_spans(&u_line, &[(0.0, 8.0), (12.0, 30.0)]);

    // 4. Signed-zero circle center matches positive-zero twin.
    let neg_zero_circle = Region2 {
        outer: rectangle(-10.0, -10.0, 10.0, 10.0),
        holes: vec![single_turn_circle(p(-0.0, -0.0), 3.0)],
    };
    let pos_zero_circle = Region2 {
        outer: rectangle(-10.0, -10.0, 10.0, 10.0),
        holes: vec![single_turn_circle(p(0.0, 0.0), 3.0)],
    };
    let (nl, _) = horizontal(&neg_zero_circle, 0.0);
    let (pl, _) = horizontal(&pos_zero_circle, 0.0);
    assert_eq!(nl.spans(), pl.spans());

    // 5. Circle touching polygonal hole externally is refused; touching holes in circular outer refused.
    assert!(PreparedRegion::new(
        &Region2 {
            outer: outer.clone(),
            holes: vec![
                rectangle(5.0, 15.0, 15.0, 25.0),
                single_turn_circle(p(20.0, 20.0), 5.0),
            ],
        },
        &mut Budget::default()
    )
    .is_err());
    assert!(PreparedRegion::new(
        &Region2 {
            outer: single_turn_circle(Vec2::ZERO, 20.0),
            holes: vec![
                single_turn_circle(p(-5.0, 0.0), 5.0),
                single_turn_circle(p(5.0, 0.0), 5.0),
            ],
        },
        &mut Budget::default()
    )
    .is_err());

    // 6. Line-by-line PreparedFamily parity on multi-hole circular outer (ascending & descending).
    let multi_circ = Region2 {
        outer: single_turn_circle(Vec2::ZERO, 30.0),
        holes: vec![
            single_turn_circle(p(-10.0, 0.0), 4.0),
            single_turn_circle(p(10.0, 0.0), 4.0),
            single_turn_circle(p(0.0, 12.0), 3.0),
        ],
    };
    let prepared = PreparedRegion::new(&multi_circ, &mut Budget::default()).unwrap();
    for delta_y in [3.0, -3.0] {
        let frame = Frame::new(p(0.2, -0.1), Vec2::from_angle(FRAC_PI_4)).unwrap();
        let mut fb = Budget::default();
        let mut rb = Budget::default();
        let mut fam = prepared
            .prepare_family(frame, delta_y > 0.0, &mut fb)
            .unwrap();
        let bounds = prepared.normal_bounds(&frame, &mut rb).unwrap();
        assert_eq!(fam.normal_bounds(), bounds);
        let a = bounds.0 / delta_y;
        let b = bounds.1 / delta_y;
        let start = (a.min(b).floor() - 1.0) as i64;
        let end = (a.max(b).ceil() + 1.0) as i64;
        let spacing = Dyadic::from_f64(delta_y, &mut Budget::default()).unwrap();
        for k in start..=end {
            let offset = spacing
                .mul_index(k, &mut Budget::default())
                .unwrap()
                .param(&mut Budget::default())
                .unwrap();
            let fl = fam.clip_parameter(offset, &mut fb).unwrap();
            let rl = prepared.clip_parameter(&frame, offset, &mut rb).unwrap();
            assert_eq!(fl.spans(), rl.spans());
        }
    }
}

#[test]
fn mixed_filleted_plate_with_2000_aligned_holes_validates_in_budget() {
    // Filleted rectangle outer (mixes straight segments with a corner arc) plus
    // 2,000 vertically aligned circular holes, then 2,000 horizontally aligned holes.
    // Regression for O(N^2) unbudgeted validation when holes share one axis.
    let filleted_outer = |w: f64, h: f64, r: f64| Loop2 {
        segs: vec![
            Seg2::Line {
                a: p(0.0, 0.0),
                b: p(w - r, 0.0),
            },
            Seg2::Arc {
                center: p(w - r, r),
                radius: r,
                start: -FRAC_PI_2,
                sweep: FRAC_PI_2,
            },
            Seg2::Line {
                a: p(w, r),
                b: p(w, h),
            },
            Seg2::Line {
                a: p(w, h),
                b: p(0.0, h),
            },
            Seg2::Line {
                a: p(0.0, h),
                b: p(0.0, 0.0),
            },
        ],
    };

    let vertical_holes: Vec<Loop2> = (0..2000)
        .map(|i| single_turn_circle(p(10.0, 5.0 + f64::from(i) * 3.0), 1.0))
        .collect();
    let vertical_plate = Region2 {
        outer: filleted_outer(20.0, 6010.0, 2.0),
        holes: vertical_holes,
    };
    let mut vb = Budget::default();
    let v_prep = PreparedRegion::new(&vertical_plate, &mut vb).unwrap();
    let v_line = v_prep
        .clip(&Frame::new(Vec2::ZERO, p(1.0, 0.0)).unwrap(), 5.0, &mut vb)
        .unwrap();
    assert_spans(&v_line, &[(0.0, 9.0), (11.0, 20.0)]);

    let horizontal_holes: Vec<Loop2> = (0..2000)
        .map(|i| single_turn_circle(p(5.0 + f64::from(i) * 3.0, 10.0), 1.0))
        .collect();
    let horizontal_plate = Region2 {
        outer: filleted_outer(6010.0, 20.0, 2.0),
        holes: horizontal_holes,
    };
    let mut hb = Budget::default();
    let h_prep = PreparedRegion::new(&horizontal_plate, &mut hb).unwrap();
    let h_line = h_prep
        .clip(&Frame::new(Vec2::ZERO, p(0.0, 1.0)).unwrap(), -5.0, &mut hb)
        .unwrap();
    assert_spans(&h_line, &[(0.0, 9.0), (11.0, 20.0)]);
}

#[test]
fn perforated_saw_blade_with_semicircle_teeth_validates_and_clips() {
    // 60 semicircular gullet teeth around R = 150 mm plus a centered arbor hole at (0, 0)
    // and concentric ring holes at y = 0. Exercises S^1-parity resolution when a horizontal
    // hole-containment ray passes within ~1 ULP of an arc endpoint (150 * sin(PI)).
    let teeth = 60u32;
    let r_outer = 150.0;
    let dtheta = TAU / f64::from(teeth);
    let land = 0.6 * dtheta;
    let mut outer_segs = Vec::with_capacity((teeth as usize) * 2);
    for k in 0..teeth {
        let t0 = f64::from(k) * dtheta;
        let t1 = t0 + land;
        let t2 = f64::from(k + 1) * dtheta;
        outer_segs.push(Seg2::Arc {
            center: Vec2::ZERO,
            radius: r_outer,
            start: t0,
            sweep: land,
        });
        let p1 = p(
            r_outer * crate::math::det::cos(t1),
            r_outer * crate::math::det::sin(t1),
        );
        let p2 = p(
            r_outer * crate::math::det::cos(t2),
            r_outer * crate::math::det::sin(t2),
        );
        let mid = p(0.5 * (p1.x + p2.x), 0.5 * (p1.y + p2.y));
        let rg = 0.5 * p1.dist(p2);
        let a1 = crate::math::det::atan2(p1.y - mid.y, p1.x - mid.x);
        outer_segs.push(Seg2::Arc {
            center: mid,
            radius: rg,
            start: a1,
            sweep: -PI,
        });
    }
    let mut holes = vec![single_turn_circle(Vec2::ZERO, 15.0)];
    for j in 0..12u32 {
        let ang = f64::from(j) * (TAU / 12.0);
        holes.push(single_turn_circle(
            p(
                80.0 * crate::math::det::cos(ang),
                80.0 * crate::math::det::sin(ang),
            ),
            4.0,
        ));
    }
    let blade = Region2 {
        outer: Loop2 { segs: outer_segs },
        holes,
    };
    let family = [LineFamily {
        angle: FRAC_PI_4,
        origin: p(0.13, 0.27),
        delta_x: 0.0,
        delta_y: 5.0,
        dashes: vec![],
    }];
    let marks = clip(&family, &blade).unwrap();
    assert!(
        marks.len() > 50,
        "expected >50 hatch marks on saw blade, got {}",
        marks.len()
    );
}

#[test]
fn rounded_rect_with_circle_hole_and_half_circle_clip_analytically() {
    // Shape 1: Rounded rectangle (20,20)..(100,80) r=5 with circular hole r=8 at (60,50),
    // level lines 5 mm apart (angle=0, origin=(0,0), delta_y=5), including 1-ULP tangent
    // endpoint rounding on y = 20.
    let make_rounded_rect = |eps_y: f64| Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(25.0, 20.0 + eps_y),
                    b: p(95.0, 20.0),
                },
                Seg2::Arc {
                    center: p(95.0, 25.0),
                    radius: 5.0,
                    start: -FRAC_PI_2,
                    sweep: FRAC_PI_2,
                },
                Seg2::Line {
                    a: p(100.0, 25.0),
                    b: p(100.0, 75.0),
                },
                Seg2::Arc {
                    center: p(95.0, 75.0),
                    radius: 5.0,
                    start: 0.0,
                    sweep: FRAC_PI_2,
                },
                Seg2::Line {
                    a: p(95.0, 80.0),
                    b: p(25.0, 80.0),
                },
                Seg2::Arc {
                    center: p(25.0, 75.0),
                    radius: 5.0,
                    start: FRAC_PI_2,
                    sweep: FRAC_PI_2,
                },
                Seg2::Line {
                    a: p(20.0, 75.0),
                    b: p(20.0, 25.0),
                },
                Seg2::Arc {
                    center: p(25.0, 25.0),
                    radius: 5.0,
                    start: PI,
                    sweep: FRAC_PI_2,
                },
            ],
        },
        holes: vec![single_turn_circle(p(60.0, 50.0), 8.0)],
    };
    let f1 = [LineFamily {
        angle: 0.0,
        origin: Vec2::ZERO,
        delta_x: 0.0,
        delta_y: 5.0,
        dashes: vec![],
    }];
    for eps_y in [0.0, -1e-15, 1e-15] {
        let marks = clip(&f1, &make_rounded_rect(eps_y)).unwrap();
        assert_eq!(marks.len(), 14, "eps_y={eps_y} produced {}", marks.len());
    }

    // Shape 2: Half circle r=10 at (60,50) from (50,50) through (60,40) to (70,50),
    // closed by straight line (70,50)->(50,50), angle=45 deg, origin=(0,0), delta_y=2 and 3.175.
    let half_circle = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: p(60.0, 50.0),
                    radius: 10.0,
                    start: PI,
                    sweep: PI,
                },
                Seg2::Line {
                    a: p(70.0, 50.0),
                    b: p(50.0, 50.0),
                },
            ],
        },
        holes: vec![],
    };
    for (dy, expected_min) in [(2.0, 8usize), (3.175, 5usize)] {
        let f2 = [LineFamily {
            angle: FRAC_PI_4,
            origin: Vec2::ZERO,
            delta_x: 0.0,
            delta_y: dy,
            dashes: vec![],
        }];
        let marks = clip(&f2, &half_circle).unwrap();
        assert!(
            marks.len() >= expected_min,
            "dy={dy} produced {} marks",
            marks.len()
        );
        for m in &marks {
            let Mark::Line { a, b } = *m else {
                panic!("expected line mark");
            };
            for ep in [a, b] {
                let on_flat =
                    (ep.y - 50.0).abs() < 1e-6 && ep.x >= 50.0 - 1e-6 && ep.x <= 70.0 + 1e-6;
                let on_arc = ep.y <= 50.0 + 1e-6 && (ep.dist(p(60.0, 50.0)) - 10.0).abs() < 1e-6;
                assert!(
                    on_flat || on_arc,
                    "endpoint {ep:?} off half-circle boundary"
                );
            }
        }
    }
}

#[test]
fn round_plate_half_round_hole_and_slotted_plate_clip_analytically() {
    // Plate 1: Round plate R=55 at (55, 55) with half-round hole R=6 at (52, 52),
    // arc from (58, 52) over (52, 58) to (46, 52) and closing line.
    let plate1 = Region2 {
        outer: single_turn_circle(p(55.0, 55.0), 55.0),
        holes: vec![Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: p(52.0, 52.0),
                    radius: 6.0,
                    start: PI,
                    sweep: -PI,
                },
                Seg2::Line {
                    a: p(58.0, 52.0),
                    b: p(46.0, 52.0),
                },
            ],
        }],
    };
    // Plate 2: 110 x 90 plate with slot: semicircles R=2 at (30, 72) and (34, 72),
    // joined by y = 70 and y = 74.
    let plate2 = Region2 {
        outer: rectangle(0.0, 0.0, 110.0, 90.0),
        holes: vec![Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(30.0, 74.0),
                    b: p(34.0, 74.0),
                },
                Seg2::Arc {
                    center: p(34.0, 72.0),
                    radius: 2.0,
                    start: FRAC_PI_2,
                    sweep: -PI,
                },
                Seg2::Line {
                    a: p(34.0, 70.0),
                    b: p(30.0, 70.0),
                },
                Seg2::Arc {
                    center: p(30.0, 72.0),
                    radius: 2.0,
                    start: -FRAC_PI_2,
                    sweep: -PI,
                },
            ],
        }],
    };
    let offset_origin = |r: &Region2, angle: f64, spacing: f64| -> Vec2 {
        let n = Vec2::from_angle(angle).perp();
        let mut h: Vec<f64> = r
            .outer
            .segs
            .iter()
            .chain(r.holes.iter().flat_map(|l| &l.segs))
            .map(|s| {
                let st = match *s {
                    Seg2::Line { a, .. } => a,
                    Seg2::Arc {
                        center,
                        radius,
                        start,
                        ..
                    } => center + Vec2::from_angle(start) * radius,
                    _ => Vec2::ZERO,
                };
                (st.x * n.x + st.y * n.y).rem_euclid(spacing)
            })
            .collect();
        h.sort_by(f64::total_cmp);
        let mut best_gap = -1.0_f64;
        let mut best_mid = 0.0_f64;
        for i in 0..h.len() {
            let a = h[i];
            let b = if i + 1 < h.len() {
                h[i + 1]
            } else {
                h[0] + spacing
            };
            let gap = b - a;
            if gap > best_gap {
                best_gap = gap;
                best_mid = (a + 0.5 * gap).rem_euclid(spacing);
            }
        }
        p(n.x * best_mid, n.y * best_mid)
    };

    // Exact 3D-projected Regions from bherbruck's two plates where |sweep| = PI + 2..3 ULPs
    // splits a semicircle into two 90-degree arcs whose 45/135-degree chord lies within 1e-14
    // of the k = 0 hatch line through origin (0, 0).
    let plate1_projected = Region2 {
        outer: single_turn_circle(Vec2::ZERO, 55.0),
        holes: vec![Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: p(-3.0, -2.999999999999993),
                    radius: 5.9999999999999964,
                    start: 3.1415926535897944,
                    sweep: -3.141592653589796,
                },
                Seg2::Line {
                    a: p(2.9999999999999964, -3.000000000000001),
                    b: p(-8.999999999999996, -3.0),
                },
            ],
        }],
    };
    let plate2_projected = Region2 {
        outer: rectangle(-55.0, -45.0, 55.0, 45.0),
        holes: vec![Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(-21.0, -29.00000000000002),
                    b: p(-25.0, -28.999999999999996),
                },
                Seg2::Arc {
                    center: p(-25.0, -27.0),
                    radius: 1.9999999999999971,
                    start: -FRAC_PI_2,
                    sweep: -3.141592653589795,
                },
                Seg2::Line {
                    a: p(-24.999999999999996, -25.000000000000004),
                    b: p(-21.0, -25.000000000000007),
                },
                Seg2::Arc {
                    center: p(-21.000000000000007, -27.000000000000014),
                    radius: 2.0000000000000075,
                    start: 1.570796326794893,
                    sweep: -3.141592653589786,
                },
            ],
        }],
    };
    for (name, r) in [
        ("plate1_projected", &plate1_projected),
        ("plate2_projected", &plate2_projected),
    ] {
        for angle in [FRAC_PI_4, 3.0 * FRAC_PI_4] {
            for spacing in [1.5, 2.5, 4.0] {
                let family = [LineFamily {
                    angle,
                    origin: Vec2::ZERO,
                    delta_x: 0.0,
                    delta_y: spacing,
                    dashes: vec![],
                }];
                let marks = clip(&family, r).unwrap_or_else(|e| {
                    panic!("{name} angle={angle} spacing={spacing} failed: {e:?}")
                });
                assert!(
                    marks.len() >= 25,
                    "{name} angle={angle} spacing={spacing} produced too few marks: {}",
                    marks.len()
                );
            }
        }
    }

    for (name, base_region) in [("plate1", &plate1), ("plate2", &plate2)] {
        for (shift_x, shift_y) in [(0.0, 0.0), (155.0, 13.5), (155.0, 33.5)] {
            for flip_y in [false, true] {
                let xform_pt =
                    |v: Vec2| p(v.x + shift_x, if flip_y { -v.y } else { v.y } + shift_y);
                let xform_loop = |l: &Loop2| Loop2 {
                    segs: l
                        .segs
                        .iter()
                        .map(|s| match *s {
                            Seg2::Line { a, b } => Seg2::Line {
                                a: xform_pt(a),
                                b: xform_pt(b),
                            },
                            Seg2::Arc {
                                center,
                                radius,
                                start,
                                sweep,
                            } => {
                                if sweep.abs() == TAU {
                                    Seg2::Arc {
                                        center: xform_pt(center),
                                        radius,
                                        start: 0.0,
                                        sweep: TAU,
                                    }
                                } else {
                                    Seg2::Arc {
                                        center: xform_pt(center),
                                        radius,
                                        start: if flip_y { -start } else { start },
                                        sweep: if flip_y { -sweep } else { sweep },
                                    }
                                }
                            }
                            other => other,
                        })
                        .collect(),
                };
                let region = Region2 {
                    outer: xform_loop(&base_region.outer),
                    holes: base_region.holes.iter().map(xform_loop).collect(),
                };
                for angle in [FRAC_PI_4, 3.0 * FRAC_PI_4] {
                    for spacing in [1.5, 2.5, 4.0] {
                        let orig = offset_origin(&region, angle, spacing);
                        let family = [LineFamily {
                            angle,
                            origin: orig,
                            delta_x: 0.0,
                            delta_y: spacing,
                            dashes: vec![],
                        }];
                        let marks = clip(&family, &region).unwrap_or_else(|e| {
                            panic!("{name} shift=({shift_x},{shift_y}) flip_y={flip_y} angle={angle} spacing={spacing} orig={orig:?} failed: {e:?}")
                        });
                        assert!(
                            marks.len() >= 25,
                            "expected >=25 strokes on {name} angle={angle} spacing={spacing}, got {}",
                            marks.len()
                        );
                        // Verify every stroke midpoint lies strictly inside outer and outside hole,
                        // and endpoints land on the exact analytic boundaries (within 1e-6 mm).
                        for m in &marks {
                            let Mark::Line { a, b } = *m else {
                                panic!("expected line mark");
                            };
                            let mid = p(0.5 * (a.x + b.x), 0.5 * (a.y + b.y));
                            let unxform = |v: Vec2| {
                                p(
                                    v.x - shift_x,
                                    if flip_y {
                                        -(v.y - shift_y)
                                    } else {
                                        v.y - shift_y
                                    },
                                )
                            };
                            let um = unxform(mid);
                            if name == "plate1" {
                                assert!(um.dist(p(55.0, 55.0)) <= 55.0 + 1e-9);
                                assert!(
                                    !(um.y > 52.0 + 1e-9 && um.dist(p(52.0, 52.0)) < 6.0 - 1e-9)
                                );
                                for ep in [unxform(a), unxform(b)] {
                                    let on_outer = (ep.dist(p(55.0, 55.0)) - 55.0).abs() < 1e-6;
                                    let on_arc = ep.y >= 52.0 - 1e-6
                                        && (ep.dist(p(52.0, 52.0)) - 6.0).abs() < 1e-6;
                                    let on_flat = (ep.y - 52.0).abs() < 1e-6
                                        && ep.x >= 46.0 - 1e-6
                                        && ep.x <= 58.0 + 1e-6;
                                    assert!(
                                        on_outer || on_arc || on_flat,
                                        "plate1 endpoint {ep:?} off exact boundary"
                                    );
                                }
                            } else {
                                assert!(um.x > 0.0 && um.x < 110.0 && um.y > 0.0 && um.y < 90.0);
                                let sd = |q: Vec2| q.dist(p(q.x.clamp(30.0, 34.0), 72.0));
                                assert!(sd(um) > 2.0 - 1e-6);
                                for ep in [unxform(a), unxform(b)] {
                                    let on_outer = ep.x.abs() < 1e-6
                                        || (ep.x - 110.0).abs() < 1e-6
                                        || ep.y.abs() < 1e-6
                                        || (ep.y - 90.0).abs() < 1e-6;
                                    let on_slot = (sd(ep) - 2.0).abs() < 1e-6;
                                    assert!(
                                        on_outer || on_slot,
                                        "plate2 endpoint {ep:?} off exact boundary"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
