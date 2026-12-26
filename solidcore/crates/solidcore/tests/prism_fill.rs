//! Channel fills (`prism::fill`): the section of every standard groove and of grooves that
//! match no standard against closed-form areas, the contour of each face (a flat root, or a
//! second face of its own), the depth `s` and its notes, and the refusals.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::f64::consts::{FRAC_PI_2, PI};

use solidcore::error::Result;
use solidcore::error::{Bound, Failure, Reason, Remedy};
use solidcore::math::det;
use solidcore::math::{Point2, Vec2};
use solidcore::prism::fill::{
    fill, margin, Channel, Contour, FillFailure, FillNote, FillOptions, FillSide, Filled,
};
use solidcore::prism::profile::{loop_crosses, Loop2, Seg2};
use solidcore::{Kernel, SolidError};

/// Gap between the plates in every example.
const G: f64 = 1.0;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn line(a: Point2, b: Point2) -> Seg2 {
    Seg2::Line { a, b }
}

fn tan(deg: f64) -> f64 {
    det::tan(deg.to_radians())
}

fn mirror(wall: &[Seg2]) -> Vec<Seg2> {
    wall.iter()
        .map(|s| match *s {
            Seg2::Line { a, b } => line(p(-a.x, a.y), p(-b.x, b.y)),
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => Seg2::Arc {
                center: p(-center.x, center.y),
                radius,
                start: PI - start,
                sweep: -sweep,
            },
            other => other,
        })
        .collect()
}

/// The kernel's default zone tolerance: the depth margin of these sections (their rounding
/// allowance, 1e-9 of their size, is smaller).
const ZONE: f64 = 1e-5;

/// One test case: the groove's section and the options it is filled with, flat faces and the
/// whole groove unless a case says otherwise.
#[derive(Debug, Clone)]
struct Case {
    left: Vec<Seg2>,
    right: Vec<Seg2>,
    depth_normal: Option<Vec2>,
    face: Contour,
    second_face: Option<Contour>,
    depth: Option<f64>,
    run_out: Option<f64>,
}

impl Default for Case {
    fn default() -> Self {
        Self {
            left: Vec::new(),
            right: Vec::new(),
            depth_normal: None,
            face: Contour::Flat,
            second_face: None,
            depth: None,
            run_out: None,
        }
    }
}

fn channel(left: Vec<Seg2>, right: Vec<Seg2>) -> Case {
    Case {
        left,
        right,
        ..Case::default()
    }
}

/// The two kernel steps: the groove's section (here built by hand), then the fill.
fn run(c: &Case) -> Result<Filled> {
    let section = Channel {
        left: c.left.clone(),
        right: c.right.clone(),
        depth_normal: c.depth_normal,
    };
    let options = FillOptions {
        face: c.face,
        second_face: c.second_face,
        depth: c.depth,
        run_out: c.run_out,
    };
    fill(&Kernel::default(), &section, &options)
}

fn section(w: &Case) -> Filled {
    run(w).unwrap()
}

fn area(w: &Case) -> f64 {
    let s = section(w);
    assert!(s.region.holes.is_empty());
    s.region.signed_area().unwrap().value
}

fn close(got: f64, want: f64) {
    assert!(
        (got - want).abs() <= 1e-9 * want.abs().max(1.0),
        "area {got} != {want}"
    );
}

/// The circular segment between a chord of half-length `a` and its arc of sagitta `h`.
fn segment(a: f64, h: f64) -> f64 {
    let r = (a * a + h * h) / (2.0 * h);
    let theta = 2.0 * det::atan2(a, r - h);
    r * r / 2.0 * (theta - det::sin(theta))
}

/// A single-V (or Y with root face `c`) groove in plates `t` thick, included angle `angle`.
fn v_walls(t: f64, angle: f64, c: f64) -> (Vec<Seg2>, Vec<Seg2>) {
    let top = G / 2.0 + (t - c) * tan(angle / 2.0);
    let mut left = vec![line(p(-top, 0.0), p(-G / 2.0, -(t - c)))];
    if c > 0.0 {
        left.push(line(p(-G / 2.0, -(t - c)), p(-G / 2.0, -t)));
    }
    let right = mirror(&left);
    (left, right)
}

/// A single-bevel (or HY with root face `c`) groove: the left edge square, the right bevelled.
fn bevel_walls(t: f64, angle: f64, c: f64) -> (Vec<Seg2>, Vec<Seg2>) {
    let left = vec![line(p(-G / 2.0, 0.0), p(-G / 2.0, -t))];
    let mut right = vec![line(
        p(G / 2.0 + (t - c) * tan(angle), 0.0),
        p(G / 2.0, -(t - c)),
    )];
    if c > 0.0 {
        right.push(line(p(G / 2.0, -(t - c)), p(G / 2.0, -t)));
    }
    (left, right)
}

const U_T: f64 = 10.0;
const U_C: f64 = 1.5;
const U_R: f64 = 3.0;
const U_FLANK: f64 = 8.0;

/// The right half of a U groove: a flank of `U_FLANK` degrees, a quarter round of `U_R` at the
/// bottom, a root face of `U_C`.
fn u_right() -> Vec<Seg2> {
    let yb = -(U_T - U_C);
    let cy = yb + U_R;
    let cx = G / 2.0;
    let top = cx + U_R + (-cy) * tan(U_FLANK);
    vec![
        line(p(top, 0.0), p(cx + U_R, cy)),
        Seg2::Arc {
            center: p(cx, cy),
            radius: U_R,
            start: 0.0,
            sweep: -FRAC_PI_2,
        },
        line(p(cx, yb), p(cx, -U_T)),
    ]
}

/// One half of the U groove past the gap: the flank's trapezoid and the quarter round.
fn u_half_area() -> f64 {
    let cy = -(U_T - U_C) + U_R;
    U_R * -cy + tan(U_FLANK) * cy * cy / 2.0 + PI * U_R * U_R / 4.0
}

/// A double-V groove in plates `t` thick with a root face `c` in the middle, 60 degrees a side.
fn x_walls(t: f64, c: f64) -> (Vec<Seg2>, Vec<Seg2>) {
    let d = (t - c) / 2.0;
    let top = G / 2.0 + d * tan(30.0);
    let left = vec![
        line(p(-top, 0.0), p(-G / 2.0, -d)),
        line(p(-G / 2.0, -d), p(-G / 2.0, -d - c)),
        line(p(-G / 2.0, -d - c), p(-top, -t)),
    ];
    let right = mirror(&left);
    (left, right)
}

#[test]
fn every_standard_groove_is_filled_to_its_closed_form_area() {
    let t = 6.0;
    let (l, r) = v_walls(t, 60.0, 0.0);
    let v = channel(l, r);
    close(area(&v), G * t + t * t * tan(30.0));
    let s = section(&v);
    assert!(s.through);
    assert!((s.channel_depth - t).abs() < 1e-12);
    assert!(s.notes.is_empty());

    let (l, r) = bevel_walls(t, 45.0, 0.0);
    close(area(&channel(l, r)), G * t + t * t / 2.0);

    let c = 2.0;
    let (l, r) = v_walls(t, 60.0, c);
    close(area(&channel(l, r)), G * t + (t - c) * (t - c) * tan(30.0));

    let (l, r) = bevel_walls(t, 45.0, c);
    close(area(&channel(l, r)), G * t + (t - c) * (t - c) / 2.0);

    let right = u_right();
    close(
        area(&channel(mirror(&right), right.clone())),
        G * U_T + 2.0 * u_half_area(),
    );
    let square = vec![line(p(-G / 2.0, 0.0), p(-G / 2.0, -U_T))];
    close(area(&channel(square, right)), G * U_T + u_half_area());

    let (t2, c2) = (12.0, 2.0);
    let d = (t2 - c2) / 2.0;
    let (l, r) = x_walls(t2, c2);
    close(area(&channel(l, r)), G * t2 + 2.0 * d * d * tan(30.0));

    let k_right = vec![
        line(p(G / 2.0 + d, 0.0), p(G / 2.0, -d)),
        line(p(G / 2.0, -d), p(G / 2.0, -d - c2)),
        line(p(G / 2.0, -d - c2), p(G / 2.0 + d, -t2)),
    ];
    let k_left = vec![line(p(-G / 2.0, 0.0), p(-G / 2.0, -t2))];
    close(area(&channel(k_left, k_right)), G * t2 + d * d);
}

#[test]
fn a_groove_that_matches_no_standard_is_filled_as_modelled() {
    // unequal bevels (25 and 35 degrees), the right plate 1 mm thinner, flush underneath
    let left = vec![line(
        p(-(G / 2.0 + 8.0 * tan(25.0)), 0.0),
        p(-G / 2.0, -8.0),
    )];
    let right = vec![line(p(G / 2.0 + 7.0 * tan(35.0), -1.0), p(G / 2.0, -8.0))];
    let corners = [
        left[0].start(),
        right[0].start(),
        right[0].end(),
        left[0].end(),
    ];
    // the quadrilateral's area by the shoelace formula, the corners clockwise
    let shoelace = -0.5
        * (0..4)
            .map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                a.x * b.y - a.y * b.x
            })
            .sum::<f64>();
    close(area(&channel(left, right)), shoelace);

    // a square groove 6 wide whose left plate has its top corner rounded (radius 1)
    let left = vec![
        Seg2::Arc {
            center: p(-4.0, -1.0),
            radius: 1.0,
            start: FRAC_PI_2,
            sweep: -FRAC_PI_2,
        },
        line(p(-3.0, -1.0), p(-3.0, -6.0)),
    ];
    let right = vec![line(p(3.0, 0.0), p(3.0, -6.0))];
    close(area(&channel(left, right)), 36.0 + 1.0 - PI / 4.0);
}

#[test]
fn convex_faces_add_their_segments_and_a_one_sided_root_stays_flat() {
    let t = 6.0;
    let (l, r) = v_walls(t, 60.0, 0.0);
    let groove = G * t + t * t * tan(30.0);
    let half = G / 2.0 + t * tan(30.0);
    let w = Case {
        face: Contour::Convex { height: 1.5 },
        ..channel(l.clone(), r.clone())
    };
    close(area(&w), groove + segment(half, 1.5));
    // with a flat root, the root closes the 1 mm gap flat: nothing below the plate
    let s = section(&w);
    let lowest = s
        .region
        .outer
        .segs
        .iter()
        .flat_map(|seg| (0..=16).map(move |i| seg.point_at(f64::from(i) / 16.0).y))
        .fold(f64::MAX, f64::min);
    assert!((lowest + t).abs() < 1e-12, "root at {lowest}");
    assert!(s.notes.is_empty());

    // with a second face: each face follows its own contour, flat by default
    let (t2, c2) = (12.0, 2.0);
    let d = (t2 - c2) / 2.0;
    let (l, r) = x_walls(t2, c2);
    let half = G / 2.0 + d * tan(30.0);
    let x_groove = G * t2 + 2.0 * d * d * tan(30.0);
    let w = Case {
        face: Contour::Convex { height: 1.0 },
        second_face: Some(Contour::Convex { height: 1.2 }),
        ..channel(l.clone(), r.clone())
    };
    close(area(&w), x_groove + segment(half, 1.0) + segment(half, 1.2));
    let w = Case {
        face: Contour::Convex { height: 1.0 },
        second_face: Some(Contour::Flat),
        ..channel(l.clone(), r.clone())
    };
    close(area(&w), x_groove + segment(half, 1.0));
    let w = Case {
        second_face: Some(Contour::Convex { height: 1.2 }),
        ..channel(l, r)
    };
    close(area(&w), x_groove + segment(half, 1.2));
}

/// The blended face's area above the chord: the convex arc between the toes and a concave
/// blend `o` long past each (handover §4.4).
fn blended_cap(a: f64, h: f64, o: f64) -> f64 {
    let x = a + o;
    let sum = (x * x + h * h) / (2.0 * h);
    let big = a * sum / x;
    let small = sum - big;
    let main =
        2.0 * a * (h - big) + a * (big * big - a * a).sqrt() + big * big * det::asin(a / big);
    let blend = small * o
        - o / 2.0 * (small * small - o * o).sqrt()
        - small * small / 2.0 * det::asin(o / small);
    main + 2.0 * blend
}

#[test]
fn blended_toes_run_out_tangentially_past_the_groove() {
    let t = 6.0;
    let (l, r) = v_walls(t, 60.0, 0.0);
    let groove = G * t + t * t * tan(30.0);
    let a = G / 2.0 + t * tan(30.0);
    let h = 1.5;
    // the plates' outer faces along the chord (plates in one plane): blended toes build
    let flat = Case {
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(l.clone(), r.clone())
    };
    // an overlap equal to the crest height (ops' default)
    let w = Case {
        face: Contour::ConvexBlended {
            height: h,
            overlap: h,
        },
        ..flat.clone()
    };
    close(area(&w), groove + blended_cap(a, h, h));
    let s = section(&w);
    // the face reaches the crest height and no higher, and runs out h past each toe
    let (mut lo_x, mut hi_x, mut top) = (f64::MAX, f64::MIN, f64::MIN);
    for seg in &s.region.outer.segs {
        for i in 0..=64 {
            let q = seg.point_at(f64::from(i) / 64.0);
            lo_x = lo_x.min(q.x);
            hi_x = hi_x.max(q.x);
            top = top.max(q.y);
        }
    }
    assert!((top - h).abs() < 1e-6, "crest {top}");
    assert!((hi_x - (a + h)).abs() < 1e-9 && (lo_x + a + h).abs() < 1e-9);
    // where the arcs meet they share their tangent (the blend is smooth)
    let arcs: Vec<&Seg2> = s
        .region
        .outer
        .segs
        .iter()
        .filter(|seg| matches!(seg, Seg2::Arc { .. }))
        .collect();
    assert_eq!(arcs.len(), 3);
    for pair in arcs.windows(2) {
        let (d1, d2) = (tangent_at(pair[0], 1.0), tangent_at(pair[1], 0.0));
        assert!(pair[0].end().distance(pair[1].start()) < 1e-12);
        assert!(
            (d1.x * d2.y - d1.y * d2.x).abs() < 1e-9 && d1.x * d2.x + d1.y * d2.y > 0.0,
            "a kink where arcs meet"
        );
    }

    // a chosen overlap
    let w = Case {
        face: Contour::ConvexBlended {
            height: h,
            overlap: 0.5,
        },
        ..flat
    };
    close(area(&w), groove + blended_cap(a, h, 0.5));

    // no overlap is the plain convex face
    let w = Case {
        face: Contour::ConvexBlended {
            height: h,
            overlap: 0.0,
        },
        ..channel(l, r)
    };
    close(area(&w), groove + segment(a, h));
}

/// The unit direction an arc runs in at the fraction `t` of its sweep.
fn tangent_at(seg: &Seg2, t: f64) -> Point2 {
    let Seg2::Arc { start, sweep, .. } = *seg else {
        panic!("not an arc");
    };
    let ang = start + sweep * t;
    let s = sweep.signum();
    p(-det::sin(ang) * s, det::cos(ang) * s)
}

#[test]
fn a_concave_face_is_built_and_says_how_deep_it_dips() {
    let t = 6.0;
    let (l, r) = v_walls(t, 60.0, 0.0);
    let groove = G * t + t * t * tan(30.0);
    let a = G / 2.0 + t * tan(30.0);
    let w = Case {
        face: Contour::Concave { depth: 1.0 },
        ..channel(l, r)
    };
    close(area(&w), groove - segment(a, 1.0));
    assert_eq!(
        section(&w).notes,
        vec![FillNote::BelowToes {
            side: FillSide::Face,
            depth: 1.0,
            below: [1.0, 1.0],
            ratio: 1.0 / 6.0,
        }]
    );
    // a fill with a second face with its second face concave says so for that side
    let (t2, c2) = (12.0, 2.0);
    let d = (t2 - c2) / 2.0;
    let (xl, xr) = x_walls(t2, c2);
    let w = Case {
        second_face: Some(Contour::Concave { depth: 0.5 }),
        ..channel(xl, xr)
    };
    close(
        area(&w),
        G * t2 + 2.0 * d * d * tan(30.0) - segment(G / 2.0 + d * tan(30.0), 0.5),
    );
    assert_eq!(
        section(&w).notes,
        vec![FillNote::BelowToes {
            side: FillSide::Second,
            depth: 0.5,
            below: [0.5, 0.5],
            ratio: 0.5 / 12.0,
        }]
    );
}

#[test]
fn a_concave_face_across_the_walls_is_refused_with_the_deepest_that_builds() {
    let t = 6.0;
    let (l, r) = v_walls(t, 60.0, 0.0);
    let a = G / 2.0 + t * tan(30.0);
    let w = Case {
        face: Contour::Concave { depth: 3.0 },
        ..channel(l, r)
    };
    let err = run(&w).unwrap_err();
    let SolidError::Failed(failure) = &err else {
        panic!("not a typed refusal: {err:?}");
    };
    assert_eq!(
        failure.reason,
        Reason::Fill(FillFailure::ConcaveFaceCrossesWall {
            side: FillSide::Face,
            depth: 3.0,
        })
    );
    // the arc touches the 60 degree V where its end tangent is as steep as the wall: at
    // 2 atan(d / a) = 60 degrees, a tan 30 (closed form, not searched). It stops a little short
    // of that, at the circle through the wall's line just behind the toe (`toe_touch`), and the
    // deepest that builds keeps the depth margin, here the zone tolerance, from that
    let touch = toe_touch(&w, a, 60.0);
    assert!(
        touch < a * tan(30.0) && a * tan(30.0) - touch < 1e-6,
        "{touch}"
    );
    let fit = err
        .fit()
        .expect("the refusal says the depth that builds")
        .size;
    assert!((fit - (touch - ZONE)).abs() < 1e-12, "fit {fit}");
    let just = |depth: f64| {
        run(&Case {
            face: Contour::Concave { depth },
            ..w.clone()
        })
    };
    // the fit builds when retried; past it, and at the touch, it is refused
    assert!(just(fit).is_ok());
    assert!(just(fit + 1e-9).is_err());
    assert!(just(touch).is_err());
    assert!(just(a * tan(30.0)).is_err());
}

/// The depth margin a concave face keeps from what it touches is the one [`margin`] gives (one
/// implementation, which a caller comparing walls reads too; brett19's point 5 on #22504). A
/// concave face too deep for the 60 degree V, whose touch is F = a tan 30 in closed form, is
/// refused with the fit `touch - margin`: F - fit - margin lies within the sides' growth
/// ([`grown`], twice the crossing check's near miss), and the fit builds.
#[test]
fn a_concave_face_s_fit_keeps_the_margin_the_fill_gives() {
    let t = 6.0;
    let (l, r) = v_walls(t, 60.0, 0.0);
    let a = G / 2.0 + t * tan(30.0);
    let w = Case {
        face: Contour::Concave { depth: 3.0 },
        ..channel(l, r)
    };
    let section = Channel {
        left: w.left.clone(),
        right: w.right.clone(),
        depth_normal: w.depth_normal,
    };
    // here the zone tolerance: the section's allowance, 1e-9 of its size, is smaller
    let delta = margin(&Kernel::default(), &section);
    assert!((delta - ZONE).abs() < 1e-18, "{delta}");
    let err = run(&w).unwrap_err();
    let SolidError::Failed(failure) = &err else {
        panic!("not a typed refusal: {err:?}");
    };
    assert!(
        matches!(
            failure.reason,
            Reason::Fill(FillFailure::ConcaveFaceCrossesWall { .. })
        ),
        "{err:?}"
    );
    let fit = err
        .fit()
        .expect("the refusal says the depth that builds")
        .size;
    let short = a * tan(30.0) - fit - delta;
    assert!(
        (0.0..=grown(&w)).contains(&short),
        "{short} (growth {})",
        grown(&w)
    );
    assert!(run(&Case {
        face: Contour::Concave { depth: fit },
        ..w.clone()
    })
    .is_ok());
}

#[test]
fn a_depth_fills_the_channel_only_that_deep() {
    let t = 6.0;
    let (l, r) = v_walls(t, 60.0, 0.0);
    let s = 4.0;
    // a second face does not apply: the fill ends inside the groove
    let w = Case {
        depth: Some(s),
        second_face: Some(Contour::Convex { height: 0.8 }),
        ..channel(l.clone(), r.clone())
    };
    close(area(&w), G * s + tan(30.0) * (t * t - (t - s) * (t - s)));
    assert!(section(&w).notes.is_empty());

    // as deep as the plate: full penetration, nothing to say
    let w = Case {
        depth: Some(t),
        ..channel(l.clone(), r.clone())
    };
    close(area(&w), G * t + t * t * tan(30.0));
    assert!(section(&w).notes.is_empty());

    // past the plate: full penetration, and the user is told
    let w = Case {
        depth: Some(8.0),
        ..channel(l, r)
    };
    close(area(&w), G * t + t * t * tan(30.0));
    assert_eq!(
        section(&w).notes,
        vec![FillNote::DeeperThanOpening {
            asked: 8.0,
            opening: 6.0
        }]
    );

    // a U groove cut on its round
    let right = u_right();
    let w = Case {
        depth: Some(8.0),
        ..channel(mirror(&right), right)
    };
    let cy = -(U_T - U_C) + U_R;
    // below the round's centre (at -cy) the cut keeps the strip of the round above y = -8
    let dy = 8.0 + cy;
    let round = U_R * U_R / 2.0 * det::asin(dy / U_R) + dy / 2.0 * (U_R * U_R - dy * dy).sqrt();
    let half = U_R * -cy + tan(U_FLANK) * cy * cy / 2.0 + round;
    close(area(&w), G * 8.0 + 2.0 * half);
}

#[test]
fn a_depth_past_a_closed_groove_fills_the_groove_and_says_so() {
    // a partial-penetration preparation: a 60 degree V 6 deep, the plates touching below it
    let top = 6.0 * tan(30.0);
    let left = vec![line(p(-top, 0.0), p(0.0, -6.0))];
    let right = mirror(&left);
    let w = Case {
        depth: Some(8.0),
        second_face: Some(Contour::Convex { height: 1.0 }),
        ..channel(left, right)
    };
    let s = section(&w);
    assert!(!s.through);
    close(area(&w), 36.0 * tan(30.0));
    assert_eq!(
        s.notes,
        vec![FillNote::DeeperThanChannel {
            asked: 8.0,
            channel: 6.0
        }]
    );
}

#[test]
fn bad_walls_contours_and_depths_are_refused_as_invalid_input() {
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    let ok = channel(l.clone(), r.clone());
    let cubic = Seg2::Cubic {
        p0: p(-4.0, 0.0),
        p1: p(-3.0, -2.0),
        p2: p(-1.0, -4.0),
        p3: p(-0.5, -6.0),
    };
    let bad = [
        channel(Vec::new(), r.clone()),
        channel(vec![cubic], r.clone()),
        // a wall whose two pieces do not join
        channel(
            vec![
                line(p(-4.0, 0.0), p(-2.0, -3.0)),
                line(p(-1.9, -3.0), p(-0.5, -6.0)),
            ],
            r.clone(),
        ),
        channel(vec![line(p(f64::NAN, 0.0), p(-0.5, -6.0))], r.clone()),
        // left and right swapped
        channel(r.clone(), l.clone()),
        // walls that cross each other
        channel(
            vec![line(p(-4.0, 0.0), p(2.0, -6.0))],
            vec![line(p(4.0, 0.0), p(-2.0, -6.0))],
        ),
        Case {
            face: Contour::Convex { height: 0.0 },
            ..ok.clone()
        },
        Case {
            face: Contour::Concave { depth: -1.0 },
            ..ok.clone()
        },
        Case {
            second_face: Some(Contour::ConvexBlended {
                height: 1.0,
                overlap: f64::NAN,
            }),
            ..ok.clone()
        },
        Case {
            depth: Some(0.0),
            ..ok.clone()
        },
    ];
    for (i, w) in bad.iter().enumerate() {
        let err = run(w).unwrap_err();
        assert!(
            matches!(err, SolidError::InvalidInput { .. }),
            "case {i}: {err:?}"
        );
    }
    assert!(run(&ok).is_ok());
}

/// The area of a polygon, its corners in either order.
fn polygon(corners: &[Point2]) -> f64 {
    let n = corners.len();
    0.5 * (0..n)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % n]);
            a.x * b.y - a.y * b.x
        })
        .sum::<f64>()
        .abs()
}

/// The lowest point of a fill's section.
fn lowest(w: &Filled) -> f64 {
    w.region
        .outer
        .segs
        .iter()
        .flat_map(|seg| (0..=16).map(move |i| seg.point_at(f64::from(i) / 16.0).y))
        .fold(f64::MAX, f64::min)
}

/// The x of a straight wall `y` on a straight wall from `a` to `b`.
fn x_at(a: Point2, b: Point2, y: f64) -> f64 {
    a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y)
}

#[test]
fn the_depth_is_measured_from_the_deeper_toe_along_the_depth_normal() {
    let up = Some(Vec2::new(0.0, 1.0));
    // a 60 degree V between plates 10 and 8 thick, their undersides flush (at -10)
    let (l0, lb) = (p(-(G / 2.0 + 10.0 * tan(30.0)), 0.0), p(-G / 2.0, -10.0));
    let (r0, rb) = (p(G / 2.0 + 8.0 * tan(30.0), -2.0), p(G / 2.0, -10.0));
    let unequal = Case {
        depth_normal: up,
        ..channel(vec![line(l0, lb)], vec![line(r0, rb)])
    };
    // s = 6 from the thinner (lower) plate's face: the fill's bottom level at -8, 6 into the
    // thinner plate and 8 into the thicker
    let w = Case {
        depth: Some(6.0),
        ..unequal.clone()
    };
    let got = section(&w);
    assert!(
        (lowest(&got) + 8.0).abs() < 1e-12,
        "bottom at {}",
        lowest(&got)
    );
    assert!((got.filled_depth - 6.0).abs() < 1e-12);
    assert!((got.channel_depth - 8.0).abs() < 1e-12);
    assert!(got.notes.is_empty());
    close(
        area(&w),
        polygon(&[
            l0,
            p(x_at(l0, lb, -8.0), -8.0),
            p(x_at(r0, rb, -8.0), -8.0),
            r0,
        ]),
    );
    // past the thinner plate: full penetration, and the user is told
    let w = Case {
        depth: Some(9.0),
        ..unequal.clone()
    };
    let got = section(&w);
    close(area(&w), polygon(&[l0, lb, rb, r0]));
    assert!((got.filled_depth - 8.0).abs() < 1e-12);
    assert_eq!(
        got.notes,
        vec![FillNote::DeeperThanOpening {
            asked: 9.0,
            opening: 8.0
        }]
    );
    // without the plates' normal the depth is measured from the chord: not level
    let chord = section(&Case {
        depth: Some(6.0),
        depth_normal: None,
        ..unequal
    });
    assert!((lowest(&chord) + 8.0).abs() > 0.1);

    // two 8 mm plates, the right one 2 lower: s from the right plate's face
    let (l0, lb) = (p(-(G / 2.0 + 8.0 * tan(30.0)), 0.0), p(-G / 2.0, -8.0));
    let (r0, rb) = (p(G / 2.0 + 8.0 * tan(30.0), -2.0), p(G / 2.0, -10.0));
    let offset = Case {
        depth_normal: up,
        ..channel(vec![line(l0, lb)], vec![line(r0, rb)])
    };
    let w = Case {
        depth: Some(5.0),
        ..offset.clone()
    };
    assert!((lowest(&section(&w)) + 7.0).abs() < 1e-12);
    close(
        area(&w),
        polygon(&[
            l0,
            p(x_at(l0, lb, -7.0), -7.0),
            p(x_at(r0, rb, -7.0), -7.0),
            r0,
        ]),
    );
    // the groove opens under the upper plate 6 below the lower plate's face: deeper is full
    // penetration, the whole groove filled to its deepest point
    let w = Case {
        depth: Some(7.0),
        ..offset
    };
    let got = section(&w);
    close(area(&w), polygon(&[l0, lb, rb, r0]));
    assert!((got.filled_depth - 8.0).abs() < 1e-12);
    assert_eq!(
        got.notes,
        vec![FillNote::DeeperThanOpening {
            asked: 7.0,
            opening: 6.0
        }]
    );
}

#[test]
fn a_concave_face_between_offset_toes_says_how_deep_it_dips_below_each() {
    let (l0, lb) = (p(-(G / 2.0 + 8.0 * tan(30.0)), 0.0), p(-G / 2.0, -8.0));
    let (r0, rb) = (p(G / 2.0 + 8.0 * tan(30.0), -2.0), p(G / 2.0, -10.0));
    let w = Case {
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        face: Contour::Concave { depth: 1.0 },
        ..channel(vec![line(l0, lb)], vec![line(r0, rb)])
    };
    let got = section(&w);
    let [FillNote::BelowToes {
        side, depth, below, ..
    }] = got.notes[..]
    else {
        panic!("{:?}", got.notes);
    };
    assert_eq!((side, depth), (FillSide::Face, 1.0));
    // the face's lowest point below each plate's face: the plates' step apart, and below the
    // lower plate's face too (the arc leaves the lower toe rising more steeply than the chord
    // falls)
    assert!((below[0] - below[1] - 2.0).abs() < 1e-9, "{below:?}");
    assert!(below[1] > 0.0, "{below:?}");
    // the lowest point of the face's arc, sampled, agrees
    let face_low = got
        .region
        .outer
        .segs
        .iter()
        .filter(|seg| matches!(seg, Seg2::Arc { .. }))
        .flat_map(|seg| (0..=4096).map(move |i| seg.point_at(f64::from(i) / 4096.0).y))
        .fold(f64::MAX, f64::min);
    assert!((face_low + below[0]).abs() < 1e-6, "{face_low} {below:?}");
}

#[test]
fn a_depth_normal_that_is_not_finite_or_points_into_the_channel_is_refused() {
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    for n in [
        Vec2::new(0.0, -1.0),
        Vec2::new(0.0, 0.0),
        Vec2::new(f64::NAN, 1.0),
    ] {
        let err = run(&Case {
            depth_normal: Some(n),
            ..channel(l.clone(), r.clone())
        })
        .unwrap_err();
        assert!(
            matches!(err, SolidError::InvalidInput { .. }),
            "{n:?}: {err:?}"
        );
    }
    // a normal of any length works, the tiny and the huge too, and on plates in one plane
    // changes nothing
    for n in [
        Vec2::new(0.0, 1e-200),
        Vec2::new(0.0, 1e200),
        Vec2::new(0.0, 1e-310),
    ] {
        let tiny_or_huge = run(&Case {
            depth_normal: Some(n),
            depth: Some(4.0),
            ..channel(l.clone(), r.clone())
        })
        .unwrap();
        let unit = run(&Case {
            depth_normal: Some(Vec2::new(0.0, 1.0)),
            depth: Some(4.0),
            ..channel(l.clone(), r.clone())
        })
        .unwrap();
        assert_eq!(tiny_or_huge, unit, "{n:?}");
    }
    // a subnormal normal tilted by 1e-10 is read as that tilt, not refused
    assert!(run(&Case {
        depth_normal: Some(Vec2::new(1e-320, 1e-310)),
        depth: Some(4.0),
        ..channel(l.clone(), r.clone())
    })
    .is_ok());
    let one_plane = run(&Case {
        depth_normal: Some(Vec2::new(0.0, 3.0)),
        depth: Some(4.0),
        ..channel(l.clone(), r.clone())
    })
    .unwrap();
    let chord = run(&Case {
        depth: Some(4.0),
        ..channel(l, r)
    })
    .unwrap();
    assert_eq!(one_plane, chord);
}

#[test]
fn a_concave_face_on_square_walls_is_refused_where_it_touches_them() {
    // a square groove 6 wide: its walls stand square to the face, so the face touches them at
    // the half circle, 3 deep; it stops just short of that (`toe_touch`), and the deepest that
    // builds keeps the depth margin from there
    let w = Case {
        face: Contour::Concave { depth: 4.0 },
        ..channel(
            vec![line(p(-3.0, 0.0), p(-3.0, -6.0))],
            vec![line(p(3.0, 0.0), p(3.0, -6.0))],
        )
    };
    let err = run(&w).unwrap_err();
    let SolidError::Failed(failure) = &err else {
        panic!("not a typed refusal: {err:?}");
    };
    assert_eq!(
        failure.reason,
        Reason::Fill(FillFailure::ConcaveFaceCrossesWall {
            side: FillSide::Face,
            depth: 4.0,
        })
    );
    let fit = err.fit().unwrap().size;
    let touch = toe_touch(&w, 3.0, 90.0);
    assert!(touch < 3.0 && 3.0 - touch < 1e-6, "{touch}");
    assert!((fit - (touch - ZONE)).abs() < 1e-12, "fit {fit}");
    assert!(run(&Case {
        face: Contour::Concave { depth: fit },
        ..w
    })
    .is_ok());
}

/// The typed refusal of a fill, and its fit.
fn refused(w: &Case) -> (FillFailure, Option<f64>) {
    let err = run(w).unwrap_err();
    let SolidError::Failed(failure) = &err else {
        panic!("not a typed refusal: {err:?}");
    };
    let Reason::Fill(why) = failure.reason else {
        panic!("not a fill refusal: {err:?}");
    };
    (why, err.fit().map(|f| f.size))
}

#[test]
fn a_convex_face_past_half_a_circle_is_refused_with_the_highest_that_builds() {
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    let a = G / 2.0 + 6.0 * tan(30.0);
    let flat = Case {
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(l, r)
    };
    // a plain convex face: half the toe distance
    let (why, fit) = refused(&Case {
        face: Contour::Convex { height: 4.5 },
        ..flat.clone()
    });
    assert_eq!(
        why,
        FillFailure::ConvexFaceTooHigh {
            side: FillSide::Face,
            height: 4.5
        }
    );
    assert!((fit.unwrap() - a).abs() < 1e-12);
    assert!(run(&Case {
        face: Contour::Convex {
            height: a * (1.0 - 1e-9)
        },
        ..flat.clone()
    })
    .is_ok());
    // blended toes: half the toe distance plus the overlap
    let (why, fit) = refused(&Case {
        face: Contour::ConvexBlended {
            height: a + 1.5,
            overlap: 1.0,
        },
        ..flat.clone()
    });
    assert_eq!(
        why,
        FillFailure::ConvexFaceTooHigh {
            side: FillSide::Face,
            height: a + 1.5
        }
    );
    assert!((fit.unwrap() - (a + 1.0)).abs() < 1e-12);
    assert!(run(&Case {
        face: Contour::ConvexBlended {
            height: (a + 1.0) * (1.0 - 1e-9),
            overlap: 1.0,
        },
        ..flat
    })
    .is_ok());
}

#[test]
fn blended_toes_where_the_sides_beyond_do_not_run_along_the_chord_are_refused() {
    let blended = Contour::ConvexBlended {
        height: 1.0,
        overlap: 1.0,
    };
    // no common plate normal (a T- or corner joint)
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    let joint = Case {
        face: blended,
        ..channel(l, r)
    };
    let (why, fit) = refused(&joint);
    assert_eq!(
        why,
        FillFailure::BlendedToesOffChord {
            side: FillSide::Face
        }
    );
    assert_eq!(fit, None);
    // no size is the way out, so the remedy is the kind's own
    let err = run(&joint).unwrap_err();
    assert_eq!(
        err.failure().and_then(Failure::remedy),
        Some(Remedy::Unsupported),
        "{err}"
    );
    // offset plates too far apart in level for the blend: the right one 4 lower, an overlap of 2
    // and a crest of 1 give the right blend no circle tangent to its plate and the crest's arc
    let (l0, lb) = (p(-(G / 2.0 + 8.0 * tan(30.0)), 0.0), p(-G / 2.0, -8.0));
    let (r0, rb) = (p(G / 2.0 + 8.0 * tan(30.0), -4.0), p(G / 2.0, -12.0));
    let (why, fit) = refused(&Case {
        face: Contour::ConvexBlended {
            height: 1.5,
            overlap: 2.0,
        },
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(vec![line(l0, lb)], vec![line(r0, rb)])
    });
    assert_eq!(
        why,
        FillFailure::BlendedToesOffChord {
            side: FillSide::Face
        }
    );
    assert_eq!(fit, None);
    // below the blended toes' height floor (about 5 here, 2e5 wide) without a depth normal:
    // refused as off the chord, not with a height fit that would be refused off the chord
    // (CodeRabbit on #18947)
    let wide = 1e5;
    let (why, fit) = refused(&Case {
        face: blended,
        ..channel(
            vec![line(p(-wide, 0.0), p(-(wide - 1.0), -6.0))],
            vec![line(p(wide, 0.0), p(wide - 1.0, -6.0))],
        )
    });
    assert_eq!(
        why,
        FillFailure::BlendedToesOffChord {
            side: FillSide::Face
        }
    );
    assert_eq!(fit, None);
}

#[test]
fn an_overlap_within_the_zone_tolerance_is_built_with_sharp_toes() {
    // a blend that runs 1e-6 past the toe (the zone tolerance is 1e-5): its end is one point
    // with the toe, and its arcs build at no height; built as the sharp convex face, with a
    // note, also without a depth normal
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    for depth_normal in [Some(Vec2::new(0.0, 1.0)), None] {
        let w = Case {
            depth_normal,
            ..channel(l.clone(), r.clone())
        };
        let blended = section(&Case {
            face: Contour::ConvexBlended {
                height: 1.0,
                overlap: 1e-6,
            },
            ..w.clone()
        });
        let sharp = section(&Case {
            face: Contour::Convex { height: 1.0 },
            ..w.clone()
        });
        assert_eq!(blended.region, sharp.region);
        assert_eq!(
            blended.notes,
            vec![FillNote::SharpToes {
                side: FillSide::Face,
                overlap: 1e-6,
                asked: 1.0,
                height: 1.0
            }]
        );
        // a height the blended face allows (up to a + o) but the sharp one does not (past a):
        // built at a, within the overlap of what was asked (brett19 on #18947)
        let a = G / 2.0 + 6.0 * tan(30.0);
        let top = |height: f64| Case {
            face: Contour::ConvexBlended {
                height,
                overlap: 1e-6,
            },
            ..w.clone()
        };
        let half = section(&Case {
            face: Contour::Convex { height: a },
            ..w.clone()
        });
        let capped = section(&top(a + 0.5e-6));
        assert_eq!(capped.region, half.region);
        assert_eq!(
            capped.notes,
            vec![FillNote::SharpToes {
                side: FillSide::Face,
                overlap: 1e-6,
                asked: a + 0.5e-6,
                height: a
            }]
        );
        // the second face, capped at its own half chord (the root gap's, 0.5)
        let root = |second_face: Contour| Case {
            second_face: Some(second_face),
            ..w.clone()
        };
        let capped = section(&root(Contour::ConvexBlended {
            height: 0.5 + 0.5e-6,
            overlap: 1e-6,
        }));
        assert_eq!(
            capped.region,
            section(&root(Contour::Convex { height: 0.5 })).region
        );
        assert_eq!(
            capped.notes,
            vec![FillNote::SharpToes {
                side: FillSide::Second,
                overlap: 1e-6,
                asked: 0.5 + 0.5e-6,
                height: 0.5
            }]
        );
        // past a + o: refused with the sharp face's limit, which builds
        let (why, fit) = refused(&top(a + 1e-4));
        assert_eq!(
            why,
            FillFailure::ConvexFaceTooHigh {
                side: FillSide::Face,
                height: a + 1e-4
            }
        );
        let fit = fit.unwrap();
        assert!((fit - a).abs() < 1e-12, "{fit}");
        section(&top(fit));
    }
}

#[test]
fn the_crossing_check_flags_a_corner_within_its_tolerance_of_a_side() {
    // the corner (4, 0.005) comes 0.005 from the bottom side without crossing it, and the lines
    // through its two sides meet the bottom 0.05 from it (CodeRabbit on #18947)
    let corners = [
        p(0.0, 0.0),
        p(10.0, 0.0),
        p(10.0, 5.0),
        p(5.0, 0.105),
        p(4.0, 0.005),
        p(3.0, 0.105),
        p(0.0, 5.0),
    ];
    let segs: Vec<Seg2> = (0..corners.len())
        .map(|i| line(corners[i], corners[(i + 1) % corners.len()]))
        .collect();
    assert!(loop_crosses(&segs, &[0; 7], 0.01));
    assert!(!loop_crosses(&segs, &[0; 7], 0.001));
}

#[test]
fn a_section_past_the_profile_budget_is_refused_before_the_crossing_check() {
    // a wall of 10 000 steps: refused on its count, at once (not after some 5e7 pairs)
    let n = 10_000;
    let wall = |x: f64| -> Vec<Seg2> {
        (0..n)
            .map(|i| {
                let y = |j: usize| -6.0 * j as f64 / n as f64;
                line(p(x, y(i)), p(x, y(i + 1)))
            })
            .collect()
    };
    let (right, wide) = (wall(3.0), wall(1e5));
    // faces too high, too deep or (2e5 wide, the smallest arc about 5 high) too shallow for
    // the walls too, with sharp toes and blended toes that stay blended: refused on the count,
    // not with a fit that the count would then refuse (brett19 on #18947)
    let cases = [
        (Contour::Flat, &right),
        (Contour::Concave { depth: 5.0 }, &right),
        (Contour::Convex { height: 100.0 }, &right),
        (
            Contour::ConvexBlended {
                height: 100.0,
                overlap: 1e-6,
            },
            &right,
        ),
        (
            Contour::ConvexBlended {
                height: 100.0,
                overlap: 0.5,
            },
            &right,
        ),
        (Contour::Convex { height: 1e-7 }, &right),
        (Contour::Convex { height: 1.0 }, &wide),
    ];
    for (face, right) in cases {
        let err = run(&Case {
            face,
            depth_normal: Some(Vec2::new(0.0, 1.0)),
            ..channel(mirror(right), right.clone())
        })
        .unwrap_err();
        assert!(
            matches!(err, SolidError::InvalidInput { reason, .. } if reason.contains("MAX_SEGMENTS")),
            "{face:?}: {err:?}"
        );
    }
}

/// How far `fill` grows each side towards a concave face: twice the crossing check's
/// near-miss tolerance, 100 times the conservative allowance (1e-9 of the section's size, its
/// largest coordinate and at least 1). The size is read from the sides' end points only: an
/// arc wall bulging past its ends is not counted, so this is for line walls.
fn grown(c: &Case) -> f64 {
    let size = c
        .left
        .iter()
        .chain(&c.right)
        .flat_map(|s| [s.start(), s.end()])
        .fold(1.0_f64, |m, q| m.max(q.x.abs()).max(q.y.abs()));
    2.0 * 100.0 * 1e-9 * size
}

/// Where a concave face between the toes (-a, 0) and (a, 0) stops against a straight wall
/// leaving the toe (a, 0) at `angle` degrees below the chord: the circle through the toes and
/// the point of the wall's line `grown` back past the toe, the wall grown like every side.
/// Its centre (0, k) is read from the three points (not the fill's tangency quadratics), with
/// `x² - a²` as `dx (2a + dx)`: no cancellation however close the point is to the toe.
fn toe_touch(c: &Case, a: f64, angle: f64) -> f64 {
    let b = grown(c);
    let t = angle.to_radians();
    let (dx, y) = (b * det::cos(t), b * det::sin(t));
    let k = (dx * (2.0 * a + dx) + y * y) / (2.0 * y);
    a * a / (det::hypot(a, k) + k)
}

#[test]
fn a_concave_face_is_sized_against_every_other_side_of_the_section() {
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    // filled 1 deep: the cut line under the face is what the arc reaches first, at 1
    let (why, fit) = refused(&Case {
        face: Contour::Concave { depth: 1.5 },
        depth: Some(1.0),
        ..channel(l, r)
    });
    assert_eq!(
        why,
        FillFailure::ConcaveFaceCrossesWall {
            side: FillSide::Face,
            depth: 1.5
        }
    );
    // the lowest point meets the cut line, grown towards it: the dip falls by the growth
    let (vl, vr) = v_walls(6.0, 60.0, 0.0);
    let off = grown(&channel(vl, vr));
    assert!((fit.unwrap() - (1.0 - off - ZONE)).abs() < 1e-12, "{fit:?}");
    // just short of the touch: still the typed refusal (the crossing check never decides)
    let cut = |depth: f64| Case {
        face: Contour::Concave { depth },
        depth: Some(1.0),
        ..channel(v_walls(6.0, 60.0, 0.0).0, v_walls(6.0, 60.0, 0.0).1)
    };
    let (why, fit) = refused(&cut(1.0 - 1e-7));
    assert!(
        matches!(why, FillFailure::ConcaveFaceCrossesWall { .. }),
        "{why:?}"
    );
    let fit = fit.unwrap();
    assert!((fit - (1.0 - off - ZONE)).abs() < 1e-12);
    assert!(run(&cut(1.0)).is_err());
    assert!(run(&cut(fit)).is_ok());
    assert!(run(&cut(fit + 1e-9)).is_err());
    // both faces concave on a thin X, each past what builds: a typed refusal, the face first.
    // The second face is past its half circle, so its chord stands in, and the toe decides:
    // just short of a tan 30 with a = 0.5 + tan 30 (`toe_touch`)
    let (l, r) = x_walls(2.0, 0.0);
    let thin_x = Case {
        face: Contour::Concave { depth: 1.5 },
        second_face: Some(Contour::Concave { depth: 1.5 }),
        ..channel(l, r)
    };
    let (why, fit) = refused(&thin_x);
    assert!(
        matches!(
            why,
            FillFailure::ConcaveFaceCrossesWall {
                side: FillSide::Face,
                ..
            }
        ),
        "{why:?}"
    );
    let fit = fit.unwrap();
    let touch = toe_touch(&thin_x, 0.5 + tan(30.0), 60.0);
    assert!((0.622_008_467_928_146_2 - touch).abs() < 1e-6, "{touch}");
    assert!((fit - (touch - ZONE)).abs() < 1e-12, "{fit}");

    // a square groove 10 wide and 4 deep through the plate: a concave face meets a concave
    // second face 2 high in the middle, at 4 - 2
    let square = channel(
        vec![line(p(-5.0, 0.0), p(-5.0, -4.0))],
        vec![line(p(5.0, 0.0), p(5.0, -4.0))],
    );
    let (why, fit) = refused(&Case {
        face: Contour::Concave { depth: 2.0 },
        second_face: Some(Contour::Concave { depth: 2.0 }),
        ..square.clone()
    });
    assert_eq!(
        why,
        FillFailure::ConcaveFaceCrossesWall {
            side: FillSide::Face,
            depth: 2.0
        }
    );
    let fit = fit.unwrap();
    let off = grown(&square);
    assert!((fit - (2.0 - off - ZONE)).abs() < 1e-12, "{fit}");
    assert!(run(&Case {
        face: Contour::Concave { depth: fit },
        second_face: Some(Contour::Concave { depth: 2.0 }),
        ..square.clone()
    })
    .is_ok());
    // the second face against a flat face 4 above it: the touch at 4, refused there
    let second = |depth: f64| Case {
        second_face: Some(Contour::Concave { depth }),
        ..square.clone()
    };
    let (why, fit) = refused(&second(4.0));
    assert_eq!(
        why,
        FillFailure::ConcaveFaceCrossesWall {
            side: FillSide::Second,
            depth: 4.0
        }
    );
    let fit = fit.unwrap();
    assert!((fit - (4.0 - off - ZONE)).abs() < 1e-12, "{fit}");
    assert!(run(&second(fit)).is_ok());
    assert!(run(&second(fit + 1e-9)).is_err());
}

#[test]
fn a_concave_face_that_touches_nothing_builds_up_to_its_half_circle() {
    // walls that open outwards under the face (an undercut, 135 degrees from the chord): the
    // half circle touches nothing and builds; deeper is refused as too deep, with the half
    // circle
    let w = |depth: f64| Case {
        face: Contour::Concave { depth },
        ..channel(
            vec![line(p(-3.0, 0.0), p(-9.0, -6.0))],
            vec![line(p(3.0, 0.0), p(9.0, -6.0))],
        )
    };
    assert!(run(&w(3.0)).is_ok());
    let (why, fit) = refused(&w(3.5));
    assert_eq!(
        why,
        FillFailure::ConcaveFaceTooDeep {
            side: FillSide::Face,
            depth: 3.5
        }
    );
    assert!((fit.unwrap() - 3.0).abs() < 1e-12, "{fit:?}");
}

#[test]
fn a_face_shallower_than_any_arc_is_built_flat_or_refused_with_the_smallest_arc() {
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    let flat = area(&channel(l.clone(), r.clone()));
    // within the zone tolerance: built flat, and the note says so
    for depth in [1e-300, 1e-12, 1e-9, ZONE] {
        let w = Case {
            face: Contour::Concave { depth },
            ..channel(l.clone(), r.clone())
        };
        let got = section(&w);
        assert_eq!(area(&w), flat, "{depth}");
        assert_eq!(
            got.notes,
            vec![FillNote::BuiltFlat {
                side: FillSide::Face,
                asked: depth
            }]
        );
    }
    // a groove 2000 wide: no arc of radius 1e9 or more builds, so past the zone tolerance
    // and below a^2 / 2e9 (5e-4) the face is refused, with that smallest arc (for a concave
    // face too: it is nearer than the deepest that builds)
    let wide = channel(
        vec![line(p(-1000.0, 0.0), p(-999.0, -6.0))],
        vec![line(p(1000.0, 0.0), p(999.0, -6.0))],
    );
    for face in [
        Contour::Concave { depth: 1e-4 },
        Contour::Convex { height: 1e-4 },
    ] {
        let (why, fit) = refused(&Case {
            face,
            ..wide.clone()
        });
        assert_eq!(
            why,
            FillFailure::FaceTooShallow {
                side: FillSide::Face,
                size: 1e-4
            }
        );
        // the fit is the nearest size that builds: the smallest arc, for either face
        let fit = fit.unwrap();
        assert!((fit - 5e-4).abs() < 1e-9, "{fit}");
        let at_fit = match face {
            Contour::Concave { .. } => Contour::Concave { depth: fit },
            _ => Contour::Convex { height: fit },
        };
        assert!(run(&Case {
            face: at_fit,
            ..wide.clone()
        })
        .is_ok());
    }
}

#[test]
fn the_fit_of_a_convex_face_builds_when_retried() {
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    let flat = Case {
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(l, r)
    };
    for face in [
        Contour::Convex { height: 9.0 },
        Contour::ConvexBlended {
            height: 9.0,
            overlap: 1.0,
        },
    ] {
        let (_, fit) = refused(&Case {
            face,
            ..flat.clone()
        });
        let retry = match face {
            Contour::Convex { .. } => Contour::Convex {
                height: fit.unwrap(),
            },
            _ => Contour::ConvexBlended {
                height: fit.unwrap(),
                overlap: 1.0,
            },
        };
        assert!(
            run(&Case {
                face: retry,
                ..flat.clone()
            })
            .is_ok(),
            "{face:?}"
        );
    }
}

#[test]
fn a_face_is_checked_against_the_walls_as_built_not_as_its_chord() {
    // walls that lean out over the plates before running down to the root
    let over = |corner: Point2| {
        let left = vec![line(p(-5.0, 0.0), corner), line(corner, p(-1.0, -6.0))];
        let right = mirror(&left);
        Case {
            depth_normal: Some(Vec2::new(0.0, 1.0)),
            ..channel(left, right)
        }
    };
    // a blended toe runs out under the wall's overhang and crosses it: refused
    let err = run(&Case {
        face: Contour::ConvexBlended {
            height: 0.5,
            overlap: 1.0,
        },
        ..over(p(-5.5, 0.3))
    })
    .unwrap_err();
    assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
    // a convex face that clears the walls' inner corners builds, though its chord crosses
    // the walls
    assert!(run(&Case {
        face: Contour::Convex { height: 3.0 },
        ..over(p(-3.0, 2.0))
    })
    .is_ok());
}

/// A fill's fit says which way the size must move and whether the fit itself builds: a face
/// deeper than its walls allow is held at most to the deepest that builds, and a face shallower
/// than the smallest arc at least to that arc, and a convex face too high at most to half a
/// circle (a bulge of exactly 1, which builds): each met at the fit itself. The fit is each
/// refusal's remedy, though the fill's refusals are of the kind `Unsupported`.
#[test]
fn a_fills_fit_says_which_way_the_size_moves_and_whether_the_fit_builds() {
    let resize = |err: SolidError| {
        let fit = err.fit().unwrap();
        let remedy = err.failure().and_then(Failure::remedy);
        assert_eq!(remedy, Some(Remedy::Resize { fit: Some(fit) }), "{err}");
        fit
    };
    // a concave face 4 deep in a square groove 6 wide touches the walls (3 deep): at most
    let square = Case {
        face: Contour::Concave { depth: 4.0 },
        ..channel(
            vec![line(p(-3.0, 0.0), p(-3.0, -6.0))],
            vec![line(p(3.0, 0.0), p(3.0, -6.0))],
        )
    };
    let fit = resize(run(&square).unwrap_err());
    assert_eq!((fit.bound, fit.inclusive), (Bound::AtMost, true));
    assert!(fit.size < 4.0);
    assert!(run(&Case {
        face: Contour::Concave { depth: fit.size },
        ..square
    })
    .is_ok());
    // a face 1e-4 high or deep in a groove 2000 wide, below its smallest arc (5e-4): at least
    let wide = channel(
        vec![line(p(-1000.0, 0.0), p(-999.0, -6.0))],
        vec![line(p(1000.0, 0.0), p(999.0, -6.0))],
    );
    for face in [
        Contour::Concave { depth: 1e-4 },
        Contour::Convex { height: 1e-4 },
    ] {
        let fit = resize(
            run(&Case {
                face,
                ..wide.clone()
            })
            .unwrap_err(),
        );
        assert_eq!(
            (fit.bound, fit.inclusive),
            (Bound::AtLeast, true),
            "{face:?}"
        );
        assert!(fit.size > 1e-4, "{face:?}");
        let at_fit = match face {
            Contour::Concave { .. } => Contour::Concave { depth: fit.size },
            _ => Contour::Convex { height: fit.size },
        };
        assert!(run(&Case {
            face: at_fit,
            ..wide.clone()
        })
        .is_ok());
    }
    // a convex face 4.5 high between walls whose half toe distance is less: at most
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    let flat = Case {
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(l, r)
    };
    let fit = resize(
        run(&Case {
            face: Contour::Convex { height: 4.5 },
            ..flat.clone()
        })
        .unwrap_err(),
    );
    assert_eq!((fit.bound, fit.inclusive), (Bound::AtMost, true));
    assert!(fit.size < 4.5);
    assert!(run(&Case {
        face: Contour::Convex { height: fit.size },
        ..flat
    })
    .is_ok());
}

/// Retries a refused fill at its fit until it builds (at most three times): the last fill.
fn retry_until_built(mut w: Case, at: fn(f64) -> Contour) -> (Case, usize) {
    for tries in 0..3 {
        let Err(err) = run(&w) else {
            return (w, tries);
        };
        w.face = at(err.fit().expect("every refusal here has a fit").size);
    }
    panic!("still refused after three retries: {:?}", run(&w));
}

#[test]
fn a_shallow_concave_face_and_what_it_touches_agree_on_one_fit_that_builds() {
    // a groove 2000 wide filled 3e-4 deep: the cut line is touched below the smallest arc
    // (5e-4), so the only face that builds there is the flat one, at the zone tolerance
    let w = Case {
        face: Contour::Concave { depth: 1e-3 },
        depth: Some(3e-4),
        ..channel(
            vec![line(p(-1000.0, 0.0), p(-999.0, -6.0))],
            vec![line(p(1000.0, 0.0), p(999.0, -6.0))],
        )
    };
    let (why, fit) = refused(&w);
    assert!(
        matches!(why, FillFailure::ConcaveFaceCrossesWall { .. }),
        "{why:?}"
    );
    assert_eq!(fit, Some(ZONE));
    let (built, tries) = retry_until_built(w, |depth| Contour::Concave { depth });
    assert_eq!(tries, 1);
    assert_eq!(
        section(&built)
            .notes
            .last()
            .map(|n| matches!(n, FillNote::BuiltFlat { .. })),
        Some(true)
    );
}

#[test]
fn shallow_blended_toes_build_or_are_refused_with_a_fit_that_builds() {
    let blended = |height: f64| Contour::ConvexBlended {
        height,
        overlap: 1.0,
    };
    let groove = |a: f64| Case {
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(
            vec![line(p(-a, 0.0), p(-(a - 1.0), -6.0))],
            vec![line(p(a, 0.0), p(a - 1.0, -6.0))],
        )
    };
    for (a, height) in [(3.0, 1e-3), (100.0, 1e-2), (1000.0, 1e-3)] {
        assert!(
            run(&Case {
                face: blended(height),
                ..groove(a)
            })
            .is_ok(),
            "a {a}, h {height}: {:?}",
            run(&Case {
                face: blended(height),
                ..groove(a)
            })
        );
    }
    // a 2000 wide: below the blended toes' own floor (x a / 2e9, x = a + o) refused typed, and
    // the fit builds
    let (why, fit) = refused(&Case {
        face: blended(1e-4),
        ..groove(1000.0)
    });
    assert_eq!(
        why,
        FillFailure::FaceTooShallow {
            side: FillSide::Face,
            size: 1e-4
        }
    );
    let fit = fit.unwrap();
    assert!((fit - 1001.0 * 1000.0 / 2e9).abs() < 1e-9, "{fit}");
    let (_, tries) = retry_until_built(
        Case {
            face: blended(1e-4),
            ..groove(1000.0)
        },
        |h| Contour::ConvexBlended {
            height: h,
            overlap: 1.0,
        },
    );
    assert_eq!(tries, 1);
    // an overlap longer than half the groove: the blend arcs are the largest (radius
    // o (x² + h²) / 2hx), so the floor is x o / 2e9 (7.5e-4 here), and its retry builds
    let wide_blend = |height: f64| Contour::ConvexBlended {
        height,
        overlap: 1000.0,
    };
    let (_, fit) = refused(&Case {
        face: wide_blend(1e-4),
        ..groove(500.0)
    });
    let fit = fit.unwrap();
    assert!((fit - 1500.0 * 1000.0 / 2e9).abs() < 1e-9, "{fit}");
    let (_, tries) = retry_until_built(
        Case {
            face: wide_blend(1e-4),
            ..groove(500.0)
        },
        |h| Contour::ConvexBlended {
            height: h,
            overlap: 1000.0,
        },
    );
    assert_eq!(tries, 1);
}

#[test]
fn a_concave_fit_against_a_wall_builds_on_a_large_section() {
    // a groove 200 wide, filled 2 deep: the concave face asked for touches the walls away from
    // the toes; its fit stays clear of the walls by more than the crossing check's tolerance
    let w = Case {
        face: Contour::Concave { depth: 3.0 },
        depth: Some(2.0),
        ..channel(
            vec![line(p(-100.0, 0.0), p(-99.0, -200.0))],
            vec![line(p(100.0, 0.0), p(99.0, -200.0))],
        )
    };
    let (why, _) = refused(&w);
    assert!(
        matches!(why, FillFailure::ConcaveFaceCrossesWall { .. }),
        "{why:?}"
    );
    let (_, tries) = retry_until_built(w, |d| Contour::Concave { depth: d });
    assert_eq!(tries, 1);
}

/// The right wall of a groove with a step just under the toe: (1, 0) to (1, -0.001), in to
/// (0.9, -0.0015), down to (0.9, -2).
fn step_wall() -> Vec<Seg2> {
    vec![
        line(p(1.0, 0.0), p(1.0, -0.001)),
        line(p(1.0, -0.001), p(0.9, -0.0015)),
        line(p(0.9, -0.0015), p(0.9, -2.0)),
    ]
}

#[test]
fn a_concave_fit_against_a_step_in_the_wall_builds_on_every_scale() {
    for f in [1.0, 10.0, 100.0, 1e3, 1e4] {
        let right: Vec<Seg2> = step_wall()
            .iter()
            .map(|s| {
                line(
                    p(s.start().x * f, s.start().y * f),
                    p(s.end().x * f, s.end().y * f),
                )
            })
            .collect();
        let w = Case {
            face: Contour::Concave { depth: 0.5 * f },
            ..channel(mirror(&right), right)
        };
        let (why, _) = refused(&w);
        assert!(
            matches!(why, FillFailure::ConcaveFaceCrossesWall { .. }),
            "{f}: {why:?}"
        );
        let (_, tries) = retry_until_built(w, |d| Contour::Concave { depth: d });
        assert_eq!(tries, 1, "{f}");
    }
}

/// An arc wall of radius `rho` leaving the toe (1, 0) at `t` degrees below the chord, towards
/// the other toe: curving down (away from the chord, `down`) half a unit long, or curving up
/// (towards it) through half its angle, so that it ends below the chord.
fn toe_arc(t: f64, rho: f64, down: bool) -> Seg2 {
    let t = t.to_radians();
    // the side the centre is on, square to the wall's direction (-cos t, -sin t) at the toe
    let (side, sweep) = if down {
        (1.0, (0.5 / rho).min(0.25))
    } else {
        (-1.0, -(0.5 / rho).min(0.5 * t))
    };
    let center = p(1.0 + side * rho * det::sin(t), -side * rho * det::cos(t));
    let start = det::atan2(0.0 - center.y, 1.0 - center.x);
    Seg2::Arc {
        center,
        radius: rho,
        start,
        sweep,
    }
}

/// An arc wall of the sweep by (angle, radius, curving down); `None` for the others.
type WallName = Option<(f64, f64, bool)>;

#[test]
fn concave_fits_build_when_retried_on_every_scale() {
    // V walls of several slopes (down to 0.002 degrees), arc walls leaving the toe at shallow
    // angles curving either way (radii 0.5 to 1000 times half the chord, up-curving down to
    // 0.002 degrees), a square groove, the
    // U groove and the stepped wall, from 1 to 1e5 wide, each asked for concave faces that
    // reach past what they touch: every refusal's fit builds
    let grow = |wall: Vec<Seg2>, f: f64| -> Vec<Seg2> {
        wall.into_iter()
            .map(|s| match s {
                Seg2::Line { a, b } => line(p(a.x * f, a.y * f), p(b.x * f, b.y * f)),
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => Seg2::Arc {
                    center: p(center.x * f, center.y * f),
                    radius: radius * f,
                    start,
                    sweep,
                },
                other => other,
            })
            .collect()
    };
    let sizes = [1.0, 10.0, 100.0, 1e3, 1e4, 1e5];
    let mut refused_fits = Vec::new();
    // the walls whose flat channel is refused: the arc walls by (angle, radius, down), the
    // others as None
    let mut flat_refused = Vec::new();
    for f in sizes {
        let mut walls: Vec<(WallName, Vec<Seg2>)> = vec![
            (None, u_right()),
            (None, vec![line(p(3.0, 0.0), p(3.0, -6.0))]),
            (None, step_wall()),
        ];
        for (dx, dy) in [
            (0.01, -0.02),
            (0.01, -2.0),
            (0.001, -0.01),
            (-0.01, -0.03),
            (0.05, -0.01),
            // shallow toe angles, about 5 and 2 degrees
            (0.5, -0.043_744),
            (0.5, -0.017_455),
        ] {
            walls.push((None, vec![line(p(1.0, 0.0), p(1.0 - dx, dy))]));
        }
        for t in [0.5_f64, 0.05, 0.002] {
            let t = t.to_radians();
            walls.push((
                None,
                vec![line(
                    p(1.0, 0.0),
                    p(1.0 - 0.5 * det::cos(t), -0.5 * det::sin(t)),
                )],
            ));
        }
        // arc walls leaving the toe: down at 5, 1, 0.05 and 0.01 degrees, up at 5, 1, 0.2,
        // 0.05, 0.01 and 0.002 (walls whose flat channel is refused are skipped below)
        for (t, down) in [
            (5.0, true),
            (1.0, true),
            (0.05, true),
            (0.01, true),
            (5.0, false),
            (1.0, false),
            (0.2, false),
            (0.05, false),
            (0.01, false),
            (0.002, false),
        ] {
            for rho in [0.5, 2.0, 5.0, 10.0, 30.0, 100.0, 300.0, 1000.0] {
                walls.push((Some((t, rho, down)), vec![toe_arc(t, rho, down)]));
            }
        }
        for (name, right) in walls {
            let right = grow(right, f);
            let top = right.first().map_or(f, |s| s.start().x);
            // a wall whose channel is refused even flat is not one a concave face can be asked
            // of (a wall too short or too tight to run away from the face at this size): counted
            // below by name, so a change that refuses another or builds one of these fails
            if run(&channel(mirror(&right), right.clone())).is_err() {
                flat_refused.push((name, f));
                continue;
            }
            for want in [0.5, 0.9, 2.0] {
                for depth in [None, Some(0.02 * top), Some(0.5 * top)] {
                    let mut w = Case {
                        face: Contour::Concave { depth: want * top },
                        depth,
                        ..channel(mirror(&right), right.clone())
                    };
                    // asked past the half circle (2 top deep, the toes 2 top apart): refused.
                    // A refusal's own fit builds at the first retry, or the case fails.
                    let err = match run(&w) {
                        Ok(_) if want < 1.0 => continue,
                        Ok(_) => {
                            refused_fits.push((f, want, depth, None));
                            continue;
                        }
                        Err(err) => err,
                    };
                    let Some(fit) = err.fit() else {
                        refused_fits.push((f, want, depth, Some(err)));
                        continue;
                    };
                    w.face = Contour::Concave { depth: fit.size };
                    if let Err(err) = run(&w) {
                        refused_fits.push((f, want, depth, Some(err)));
                    }
                }
            }
        }
    }
    assert!(refused_fits.is_empty(), "{refused_fits:?}");
    // the walls curving up whose flat channel is refused, at each of the six sizes: at 0.01
    // degrees radius 0.5, 2 and 5, at 0.002 degrees radius 0.5, 2, 5, 10, 30 and 100
    let up_refused = [
        (0.01, 0.5),
        (0.01, 2.0),
        (0.01, 5.0),
        (0.002, 0.5),
        (0.002, 2.0),
        (0.002, 5.0),
        (0.002, 10.0),
        (0.002, 30.0),
        (0.002, 100.0),
    ];
    let want: Vec<_> = sizes
        .iter()
        .flat_map(|&f| up_refused.map(|(t, rho)| (Some((t, rho, false)), f)))
        .collect();
    assert_eq!(flat_refused, want);
}

#[test]
fn concave_fits_build_beside_shallow_and_curved_walls_that_leave_the_toe() {
    // an arc wall of radius 2 leaving the toe at 0.05 degrees, curving down, and a line wall
    // at 0.002 degrees 1000 wide: refused with fits that build when retried (brett19's cases on
    // #18947, 24 Nov)
    let arc = vec![toe_arc(0.05, 2.0, true)];
    let t = 0.002_f64.to_radians();
    let line_wall = vec![line(
        p(1000.0, 0.0),
        p(1000.0 - 500.0 * det::cos(t), -500.0 * det::sin(t)),
    )];
    for (right, depth) in [(arc, 0.9), (line_wall, 900.0)] {
        let w = Case {
            face: Contour::Concave { depth },
            ..channel(mirror(&right), right.clone())
        };
        let err = run(&w).expect_err("past what it touches");
        let fit = err.fit().expect("a fit").size;
        assert!(
            run(&Case {
                face: Contour::Concave { depth: fit },
                ..w
            })
            .is_ok(),
            "fit {fit} does not build"
        );
    }
}

#[test]
fn a_depth_cut_on_a_large_section_lies_at_its_level() {
    // the right wall (f, 0) -> (f, -0.4 f) -> (0.1 f, -1.4 f), mirrored, filled 0.4 f + d deep
    // from the chord: the band below the wall's corner has the closed-form area 2 f d - 0.9 d²
    // (brett19 on #18947, 24 Nov: the cut snapped to the corner, 2e4 short)
    let (f, d) = (1e5, 0.1);
    let right = vec![
        line(p(f, 0.0), p(f, -0.4 * f)),
        line(p(f, -0.4 * f), p(0.1 * f, -1.4 * f)),
    ];
    let w = Case {
        depth: Some(0.4 * f + d),
        ..channel(mirror(&right), right.clone())
    };
    let got = area(&w);
    let want = 0.8 * f * f + 2.0 * f * d - 0.9 * d * d;
    assert!((got - want).abs() < 1e-3, "area {got}, want {want}");
}

#[test]
fn nearly_straight_arcs_far_from_the_origin_keep_a_tight_area_bound() {
    // the concave face of a 200 wide channel 0.00084 deep (#21152): radius 5.9e6, its centre
    // 5.9e6 up. Its term against its value to 60 digits (Python's decimal: the chord's term
    // from the exact ends plus r^2 (θ - sin θ) / 2); the old reading, r^2 θ + r c x (s1 - s0)
    // - r c y (c1 - c0), bounded it at 0.06
    let arc = Seg2::Arc {
        center: p(0.0, 5_933_563.257_067_442),
        radius: 5_933_563.257_910_106,
        start: -1.570_779_473_515_398_8,
        sweep: -3.370_655_899_603_755e-5,
    };
    let (value, bound) = arc.area_term().unwrap();
    let exact = -0.112_355_238_245_863_43;
    assert!(
        (value - exact).abs() <= bound,
        "{value} vs {exact}, bound {bound}"
    );
    assert!(bound < 1e-6, "{bound}");
    // a half turn about the origin and one far from it: the bound still holds
    for (c, exact) in [(p(0.0, 0.0), PI / 2.0), (p(1e6, -2e6), PI / 2.0 - 2e6)] {
        let half = Seg2::Arc {
            center: c,
            radius: 1.0,
            start: 0.0,
            sweep: PI,
        };
        let (value, bound) = half.area_term().unwrap();
        assert!(
            (value - exact).abs() <= bound,
            "{value} vs {exact}, bound {bound}"
        );
    }
}

#[test]
fn a_small_circle_far_from_the_origin_keeps_its_area_sign() {
    // two half turns of radius 1 about (1e8, 1e8): area π. Read from its chord alone, each
    // arc's bound is about 12 (the ends' coordinates squared), so the loop had no sign
    // (CodeRabbit on #22552); read about its centre it is 4e-7, as before #22552, and the
    // tighter reading is the one kept
    let c = p(1e8, 1e8);
    let half = |start: f64| Seg2::Arc {
        center: c,
        radius: 1.0,
        start,
        sweep: PI,
    };
    let (_, bound) = half(0.0).area_term().unwrap();
    assert!(bound < 1e-6, "{bound}");
    let circle = Loop2 {
        segs: vec![half(0.0), half(PI)],
    };
    let area = circle.signed_area().unwrap();
    assert_eq!(area.sign(), Some(true), "{area:?}");
    assert!((area.value - PI).abs() <= area.bound, "{area:?}");
}

#[test]
fn an_arc_whose_end_angle_rounds_away_keeps_an_honest_area_bound() {
    // CodeRabbit on #22653: from 2^53 a sweep of 1 rounds `start + sweep` back to `start`, so
    // the reading about the centre gave 0.5 with a bound of 3e-15; the exact term is
    // (1 + sin 1) / 2, about 0.92. That reading's bound now holds the end angle's rounding
    let start = det::powi(2f64, 53);
    let arc = Seg2::Arc {
        center: p(det::cos(start), det::sin(start)),
        radius: 1.0,
        start,
        sweep: 1.0,
    };
    let (value, bound) = arc.area_term().unwrap();
    let exact = (1.0 + det::sin(1f64)) * 0.5;
    assert!(
        (value - exact).abs() <= bound,
        "{value} vs {exact}, bound {bound}"
    );
}

#[test]
fn very_wide_blends_and_near_flat_walls_build_or_refuse_with_a_fit_that_builds() {
    // #21152: blended toes running 1000 past toes 7.9 apart, at small heights, were refused as
    // no area (the arc's area bound) or not one closed loop (its ends' rounding past 10 eps)
    let (l, r) = v_walls(6.0, 60.0, 0.0);
    let blend = |height: f64| Case {
        face: Contour::ConvexBlended {
            height,
            overlap: 1000.0,
        },
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(l.clone(), r.clone())
    };
    for h in [1e-3, 2e-3, 5e-3, 1e-2, 0.1] {
        let s = section(&blend(h));
        assert!(s.region.signed_area().unwrap().sign() == Some(true), "{h}");
    }
    let (why, fit) = refused(&blend(1e-4));
    assert_eq!(
        why,
        FillFailure::FaceTooShallow {
            side: FillSide::Face,
            size: 1e-4
        }
    );
    section(&blend(fit.unwrap()));
    // concave faces against the walls brett19 found refused at their fit (#18947, 24 Nov):
    // straight walls at 0.001 to 1e-4 degrees, arcs curving up and down; and arcs of radius 1e5
    // to 3e6 times the half chord
    let grow = |s: Seg2, f: f64| match s {
        Seg2::Line { a, b } => line(p(a.x * f, a.y * f), p(b.x * f, b.y * f)),
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center: p(center.x * f, center.y * f),
            radius: radius * f,
            start,
            sweep,
        },
        other => other,
    };
    let mut walls = Vec::new();
    for (deg, f) in [(0.001, 100.0), (0.001, 1e4), (3e-4, 100.0), (1e-4, 100.0)] {
        let t = f64::to_radians(deg);
        walls.push((
            line(p(1.0, 0.0), p(1.0 - 0.5 * det::cos(t), -0.5 * det::sin(t))),
            f,
        ));
    }
    for (t, rho, down, sizes) in [
        (0.002, 3000.0, false, &[100.0, 1e3][..]),
        (0.002, 1e4, false, &[10.0, 100.0, 1e3][..]),
        (0.2, 1.0, false, &[10.0, 100.0, 1e3][..]),
        (3e-5, 30.0, true, &[100.0][..]),
        (3e-5, 1000.0, true, &[100.0][..]),
        (1e-4, 1000.0, true, &[100.0][..]),
        (0.002, 1e5, false, &[1.0, 100.0][..]),
        (0.002, 1e6, false, &[1.0, 100.0][..]),
        (0.002, 3e6, false, &[1.0, 100.0][..]),
    ] {
        for &f in sizes {
            walls.push((toe_arc(t, rho, down), f));
        }
    }
    let mut refused_fits = Vec::new();
    for (wall, f) in walls {
        let right = vec![grow(wall, f)];
        let top = right[0].start().x;
        section(&channel(mirror(&right), right.clone()));
        for want in [0.5, 0.9, 2.0] {
            let mut c = Case {
                face: Contour::Concave { depth: want * top },
                ..channel(mirror(&right), right.clone())
            };
            let Err(err) = run(&c) else { continue };
            let Some(fit) = err.fit() else {
                refused_fits.push((f, want, err));
                continue;
            };
            c.face = Contour::Concave { depth: fit.size };
            if let Err(err) = run(&c) {
                refused_fits.push((f, want, err));
            }
        }
    }
    assert!(refused_fits.is_empty(), "{refused_fits:?}");
}

/// Every point of a section's loop sampled along its lines and arcs.
fn samples(w: &Filled, n: u32) -> Vec<Point2> {
    w.region
        .outer
        .segs
        .iter()
        .flat_map(|seg| (0..=n).map(move |i| seg.point_at(f64::from(i) / f64::from(n))))
        .collect()
}

/// Whether the loop of `w` has a corner at `at` (within 1e-9).
fn has_corner(w: &Filled, at: Point2) -> bool {
    w.region
        .outer
        .segs
        .iter()
        .any(|seg| seg.start().distance(at) < 1e-9)
}

/// The arcs of `w` that meet each other share their tangent there (the face is smooth).
fn smooth_arcs(w: &Filled) {
    let segs = &w.region.outer.segs;
    for (s, t) in segs.iter().zip(segs.iter().cycle().skip(1)) {
        if let (Seg2::Arc { .. }, Seg2::Arc { .. }) = (s, t) {
            let (d1, d2) = (tangent_at(s, 1.0), tangent_at(t, 0.0));
            assert!(s.end().distance(t.start()) < 1e-12);
            assert!(
                (d1.x * d2.y - d1.y * d2.x).abs() < 1e-9 && d1.x * d2.x + d1.y * d2.y > 0.0,
                "a kink where arcs meet"
            );
        }
    }
}

/// T142 (brett19's point 3 on #18947): blended toes on plates not level, the right one 2 lower,
/// and on the root side of plates of unequal thickness (10 and 8, faces flush). Each blend runs
/// out the overlap along its own plate's surface, ends tangent to it, and meets the crest's arc
/// smoothly; the crest stands its height off the chord.
#[test]
fn blended_toes_on_sides_at_two_levels_are_tangent_to_each_side() {
    let (h, o) = (1.5, 2.0);
    let (l0, lb) = (p(-(G / 2.0 + 8.0 * tan(30.0)), 0.0), p(-G / 2.0, -8.0));
    let (r0, rb) = (p(G / 2.0 + 8.0 * tan(30.0), -2.0), p(G / 2.0, -10.0));
    let w = section(&Case {
        face: Contour::ConvexBlended {
            height: h,
            overlap: o,
        },
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(vec![line(l0, lb)], vec![line(r0, rb)])
    });
    // the run-outs end on each plate's surface, o past its toe
    assert!(has_corner(&w, p(l0.x - o, 0.0)) && has_corner(&w, p(r0.x + o, -2.0)));
    let pts = samples(&w, 4096);
    let (lo_x, hi_x) = pts
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), q| (a.min(q.x), b.max(q.x)));
    assert!((lo_x - (l0.x - o)).abs() < 1e-9 && (hi_x - (r0.x + o)).abs() < 1e-9);
    // nothing of the face dips below either plate's surface beside the groove
    assert!(pts.iter().filter(|q| q.x < l0.x).all(|q| q.y >= -1e-9));
    assert!(pts
        .iter()
        .filter(|q| q.x > r0.x)
        .all(|q| q.y >= -2.0 - 1e-9));
    // the crest: h off the chord
    let chord = r0 - l0;
    let up = Vec2::new(-chord.y, chord.x) * (1.0 / chord.length());
    let top = pts
        .iter()
        .map(|q| (*q - l0).dot(up))
        .fold(f64::MIN, f64::max);
    assert!(top <= h + 1e-9 && top > h - 1e-6, "crest {top}");
    smooth_arcs(&w);
    // each blend leaves its run-out along the plate (its tangent there level)
    let arcs: Vec<&Seg2> = w
        .region
        .outer
        .segs
        .iter()
        .filter(|seg| matches!(seg, Seg2::Arc { .. }))
        .collect();
    assert_eq!(arcs.len(), 3);
    for (arc, t) in [(arcs[0], 0.0), (arcs[2], 1.0)] {
        assert!(tangent_at(arc, t).y.abs() < 1e-9, "{arc:?}");
    }

    // the root side of plates of unequal thickness: the second face blended, 1 high, 1 past each
    // root toe along that plate's underside
    let (l0, lb) = (p(-(G / 2.0 + 10.0 * tan(30.0)), 0.0), p(-G / 2.0, -10.0));
    let (r0, rb) = (p(G / 2.0 + 8.0 * tan(30.0), 0.0), p(G / 2.0, -8.0));
    let w = section(&Case {
        second_face: Some(Contour::ConvexBlended {
            height: 1.0,
            overlap: 1.0,
        }),
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(vec![line(l0, lb)], vec![line(r0, rb)])
    });
    assert!(has_corner(&w, p(rb.x + 1.0, -8.0)) && has_corner(&w, p(lb.x - 1.0, -10.0)));
    smooth_arcs(&w);
}

/// Review on #23749: a crest 0.001 over a chord 2000 long (its arc's radius about 5e8), the
/// right toe 0.001 lower, blends running 0.1 out. Taken about the arc's centre the blends' radii
/// are lost to cancellation (one came out 113792 against 44448); taken about its top they keep
/// it. The exact radii from a 60-digit evaluation of the same construction:
/// 44448.3950179544266 (left) and 48004.6079815838692 (right).
#[test]
fn a_two_level_blend_keeps_its_radius_under_a_large_crest_arc() {
    let w = section(&Case {
        face: Contour::ConvexBlended {
            height: 0.001,
            overlap: 0.1,
        },
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(
            vec![line(p(-1000.0, 0.0), p(-999.0, -6.0))],
            vec![line(p(1000.0, -0.001), p(999.0, -8.0))],
        )
    });
    // the loop runs reversed: the right blend first, the left one last
    let radii: Vec<f64> = w
        .region
        .outer
        .segs
        .iter()
        .filter_map(|seg| match *seg {
            Seg2::Arc { radius, .. } => Some(radius),
            _ => None,
        })
        .collect();
    assert_eq!(radii.len(), 3, "{radii:?}");
    for (got, want) in [
        (radii[0], 48_004.607_981_583_87),
        (radii[2], 44_448.395_017_954_43),
    ] {
        assert!((got - want).abs() <= 1e-9 * want, "{got} != {want}");
    }
}

/// Review on #23749: toes 2000 apart, the right one 2 lower, a crest asked 1e-4 high with
/// blends 1 out. Too shallow for an arc, but the fit that would be offered (about 5e-4) gives one
/// blend no circle: refused as blended toes the sides cannot take, with no fit, rather than with
/// a fit that does not build.
#[test]
fn a_two_level_fit_the_blends_cannot_take_is_not_offered() {
    let (why, fit) = refused(&Case {
        face: Contour::ConvexBlended {
            height: 1e-4,
            overlap: 1.0,
        },
        depth_normal: Some(Vec2::new(0.0, 1.0)),
        ..channel(
            vec![line(p(-1000.0, 0.0), p(-999.0, -6.0))],
            vec![line(p(1000.0, -2.0), p(999.0, -8.0))],
        )
    });
    assert_eq!(
        why,
        FillFailure::BlendedToesOffChord {
            side: FillSide::Face
        }
    );
    assert_eq!(fit, None);
}

/// A fillet's corner: the root at the origin, the legs `z` up the left wall (x = 0) and along
/// the right one (y = 0), the face outside up and to the right.
fn fillet_corner(z: f64) -> Case {
    channel(
        vec![line(p(0.0, z), p(0.0, 0.0))],
        vec![line(p(z, 0.0), p(0.0, 0.0))],
    )
}

#[test]
fn a_run_out_blends_a_fillet_s_flat_face_into_both_legs() {
    let (z, o) = (6.0, 2.0);
    let filled = section(&Case {
        run_out: Some(o),
        ..fillet_corner(z)
    });
    // each run-out: the circle tangent to its leg's side `o` past the toe and to the chord, here
    // of radius o (√2 + 1), meeting the chord `o` from the toe a quarter of a half turn round
    let r = o * (2.0_f64.sqrt() + 1.0);
    let corner = 0.5 * o * r * (1.0 - 1.0 / 2.0_f64.sqrt());
    let sliver = 0.5 * r * r * (PI / 4.0 - det::sin(PI / 4.0));
    close(
        filled.region.signed_area().unwrap().value,
        0.5 * z * z + 2.0 * (corner - sliver),
    );
    // the loop: two legs, and toe, side, run-out, chord, run-out, side, toe
    assert_eq!(filled.region.outer.segs.len(), 7);
    // it runs out to (0, z + o) and (z + o, 0), on the parts' faces
    for end in [p(0.0, z + o), p(z + o, 0.0)] {
        assert!(
            filled
                .region
                .outer
                .segs
                .iter()
                .any(|s| s.start().distance(end) < 1e-9),
            "{end:?}"
        );
    }
}

#[test]
fn a_run_out_blends_a_convex_or_concave_fillet_face_and_grows_it() {
    let z = 6.0;
    for face in [
        Contour::Convex { height: 1.0 },
        Contour::Concave { depth: 1.0 },
    ] {
        let sharp = area(&Case {
            face,
            ..fillet_corner(z)
        });
        let blended = area(&Case {
            face,
            run_out: Some(1.5),
            ..fillet_corner(z)
        });
        assert!(blended > sharp, "{face:?}: {blended} <= {sharp}");
    }
}

#[test]
fn a_run_out_past_half_the_face_or_on_blended_toes_is_refused() {
    // a flat face's run-out meets the chord `o` from its toe: past half the chord (z / √2) it
    // would cross the other's
    let (why, fit) = refused(&Case {
        run_out: Some(5.0),
        ..fillet_corner(6.0)
    });
    assert_eq!(
        why,
        FillFailure::BlendedToesOffChord {
            side: FillSide::Face
        }
    );
    assert_eq!(fit, None);
    for (face, o) in [
        (
            Contour::ConvexBlended {
                height: 1.0,
                overlap: 1.0,
            },
            1.0,
        ),
        (Contour::Flat, 0.0),
        (Contour::Flat, f64::NAN),
    ] {
        let err = run(&Case {
            face,
            run_out: Some(o),
            ..fillet_corner(6.0)
        })
        .unwrap_err();
        assert!(
            matches!(err, SolidError::InvalidInput { .. }),
            "{face:?} {o}: {err:?}"
        );
    }
}
