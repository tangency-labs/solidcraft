//! The loft that follows a centerline, through ops (`sweep::centerline`), against closed forms.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic,
    clippy::disallowed_methods // closed-form oracles, not ops geometry
)]

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

use solidcore::math::det;
use solidcore_ops::sweep::centerline::{loft_centerline, straightened_planes};
use solidcore_ops::sweep::controlled::Piece;
use solidcore_ops::sweep::railed::RailSection;
use solidcore_ops::sweep::Curve;
use solidcore_ops::Error;
use solidcore_record::{Plane, Vec3};

const R: f64 = 10.0;

/// The quarter circle of radius [`R`] about the z axis from `(R, 0, 0)` to `(0, R, 0)`.
fn quarter() -> Vec<Piece> {
    vec![Piece::Arc {
        centre: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        start: [R, 0.0, 0.0],
        angle: FRAC_PI_2,
    }]
}

fn wire(corners: [[f64; 3]; 4]) -> Vec<Curve> {
    (0..4)
        .map(|i| Curve::Line {
            start: corners[i],
            end: corners[(i + 1) % 4],
        })
        .collect()
}

/// The square of side `2 h` about the quarter circle's start, in the plane y = 0 square to it.
fn first(h: f64) -> RailSection {
    RailSection {
        origin: [R, 0.0, 0.0],
        normal: [0.0, 1.0, 0.0],
        curves: wire([
            [R + h, 0.0, -h],
            [R + h, 0.0, h],
            [R - h, 0.0, h],
            [R - h, 0.0, -h],
        ]),
    }
}

/// The square of side `2 h` about the quarter circle's end, in the plane x = 0 square to it:
/// [`first`] turned a quarter turn about z.
fn last(h: f64) -> RailSection {
    RailSection {
        origin: [0.0, R, 0.0],
        normal: [-1.0, 0.0, 0.0],
        curves: wire([
            [0.0, R + h, -h],
            [0.0, R + h, h],
            [0.0, R - h, h],
            [0.0, R - h, -h],
        ]),
    }
}

/// Squares of side 2 and 4 at the ends of a quarter circle, each square to it: every station
/// is a square about the circle, square to it, its side growing evenly, so by Pappus the
/// volume is `R (pi / 2) (2^2 + 2 * 4 + 4^2) / 3`. The cubic skin through stations one degree
/// apart is asked within `h^2 / 6` of it, the share a skin straight between the stations would
/// lose (`h = pi / 180`).
#[test]
fn squares_lofted_along_a_quarter_circle_have_the_pappus_volume() {
    let body = loft_centerline(&[first(1.0), last(2.0)], &quarter(), true, false).unwrap();
    let v = body.volume(1e-10).unwrap();
    let want = R * FRAC_PI_2 * 28.0 / 3.0;
    let h = PI / 180.0;
    assert!((v - want).abs() <= h * h / 6.0 * want, "{v} against {want}");
}

/// The same sections given from the far end build the same solid.
#[test]
fn the_sections_may_run_against_the_centerline() {
    let body = loft_centerline(&[last(2.0), first(1.0)], &quarter(), true, false).unwrap();
    let v = body.volume(1e-10).unwrap();
    let want = R * FRAC_PI_2 * 28.0 / 3.0;
    let h = PI / 180.0;
    assert!((v - want).abs() <= h * h / 6.0 * want, "{v} against {want}");
}

/// Pulled straight, the end plane lies the arc's length along the start tangent +y, turned
/// back a quarter turn about z.
#[test]
fn the_end_plane_straightens_onto_the_start_tangent() {
    let v = Vec3::new;
    let planes = [
        Plane {
            origin: v(R, 0.0, 0.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, 0.0, 1.0),
        },
        Plane {
            origin: v(0.0, R, 0.0),
            x: v(0.0, 1.0, 0.0),
            y: v(0.0, 0.0, 1.0),
        },
    ];
    let middles = [[R, 0.0, 0.0], [0.0, R, 0.0]];
    let moved = straightened_planes(&quarter(), &planes, &middles).unwrap();
    let near = |a: Vec3, b: [f64; 3]| {
        [a.x - b[0], a.y - b[1], a.z - b[2]]
            .iter()
            .all(|d| d.abs() <= 1e-11)
    };
    assert!(near(moved[0].origin, [R, 0.0, 0.0]), "{:?}", moved[0]);
    assert!(
        near(moved[1].origin, [R, FRAC_PI_2 * R, 0.0]),
        "{:?}",
        moved[1]
    );
    assert!(near(moved[1].x, [1.0, 0.0, 0.0]) && near(moved[1].y, [0.0, 0.0, 1.0]));
}

/// The kernel's refusals reach ops in its words: a centerline that stops short of a section's
/// plane, and one with a corner. No centerline at all is an argument refused.
#[test]
fn a_centerline_that_cannot_carry_the_sections_is_refused() {
    let short = [Piece::Arc {
        centre: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        start: [R, 0.0, 0.0],
        angle: 1.0,
    }];
    match loft_centerline(&[first(1.0), last(2.0)], &short, true, false) {
        Err(Error::Refused { reason, .. }) => {
            assert!(
                reason.contains("does not reach a section's plane"),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
    let cornered = [
        Piece::Line {
            a: [R, 0.0, 0.0],
            b: [R, R, 0.0],
        },
        Piece::Line {
            a: [R, R, 0.0],
            b: [0.0, R, 0.0],
        },
    ];
    match loft_centerline(&[first(1.0), last(2.0)], &cornered, true, false) {
        Err(Error::Unsupported(reason)) => {
            assert!(reason.contains("a centerline with a corner"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        loft_centerline(&[first(1.0), last(2.0)], &[], true, false).err(),
        Some(Error::Argument)
    );
}

/// An outline of four quarters as its points on the axes, `(a, 0)`, `(0, b)`, `(-a, 0)` and
/// `(0, -b)`, `x` away from the path's centre: ellipse arcs, or cubics whose handles are the
/// share `k` of the half axes.
#[derive(Clone, Copy)]
enum Outline {
    Arcs(f64, f64),
    Cubics(f64, f64, f64),
}

impl Outline {
    /// The control points `[x, y, weight]` of the quarter `i`.
    fn quarter(self, i: usize) -> Vec<[f64; 3]> {
        let (a, b) = match self {
            Outline::Arcs(a, b) | Outline::Cubics(a, b, _) => (a, b),
        };
        let ends = [[a, 0.0], [0.0, b], [-a, 0.0], [0.0, -b]];
        let (p, q) = (ends[i], ends[(i + 1) % 4]);
        let by = |k: f64, from: [f64; 2], to: [f64; 2]| [from[0] + k * to[0], from[1] + k * to[1]];
        match self {
            // the middle weight is the cosine of half the quarter turn
            Outline::Arcs(..) => vec![
                [p[0], p[1], 1.0],
                [p[0] + q[0], p[1] + q[1], FRAC_1_SQRT_2],
                [q[0], q[1], 1.0],
            ],
            Outline::Cubics(_, _, k) => {
                let (m, n) = (by(k, p, q), by(k, q, p));
                vec![
                    [p[0], p[1], 1.0],
                    [m[0], m[1], 1.0],
                    [n[0], n[1], 1.0],
                    [q[0], q[1], 1.0],
                ]
            }
        }
    }

    /// The point of the quarter `i` at `t`, by de Casteljau on the homogeneous points.
    fn at(self, i: usize, t: f64) -> [f64; 2] {
        let mut c: Vec<[f64; 3]> = self
            .quarter(i)
            .iter()
            .map(|p| [p[0] * p[2], p[1] * p[2], p[2]])
            .collect();
        while c.len() > 1 {
            c = c
                .windows(2)
                .map(|w| std::array::from_fn(|j| w[0][j] * (1.0 - t) + w[1][j] * t))
                .collect();
        }
        [c[0][0] / c[0][2], c[0][1] / c[0][2]]
    }

    /// The section at the angle of cosine `c` and sine `s` along [`quarter`], square to it.
    fn section(self, place: [f64; 2]) -> RailSection {
        placed((0..4).map(|i| self.quarter(i)), place)
    }
}

/// The section at the angle of cosine `c` and sine `s` along [`quarter`], square to it, of
/// `curves` in order, each by its Bezier control points `[x, y, weight]`, `x` away from the
/// path's centre.
fn placed(curves: impl Iterator<Item = Vec<[f64; 3]>>, [c, s]: [f64; 2]) -> RailSection {
    RailSection {
        origin: [R * c, R * s, 0.0],
        normal: [-s, c, 0.0],
        curves: curves
            .map(|curve| {
                let points: Vec<[f64; 4]> = curve
                    .iter()
                    .map(|p| [(R + p[0]) * c, (R + p[0]) * s, p[1], p[2]])
                    .collect();
                let n = points.len();
                Curve::Nurbs {
                    degree: n - 1,
                    points,
                    knots: [vec![0.0; n], vec![1.0; n]].concat(),
                }
            })
            .collect(),
    }
}

/// `n` sections evenly along [`quarter`], `outline(f)` the curves of the one at the share `f`
/// of the way ([`placed`]).
fn along_the_quarter(n: usize, outline: impl Fn(f64) -> Vec<Vec<[f64; 3]>>) -> Vec<RailSection> {
    (0..n)
        .map(|i| {
            let f = i as f64 / (n - 1) as f64;
            let angle = f * FRAC_PI_2;
            placed(outline(f).into_iter(), [det::cos(angle), det::sin(angle)])
        })
        .collect()
}

/// Half the integral of `p x dq` once round, `p` and `q` read at the same parameter: the
/// area where both are one outline. The steps are chords, whose error falls with the square of
/// their number, and the Richardson step takes that term away.
fn swept(p: Outline, q: Outline) -> f64 {
    let chords = |n: usize| -> f64 {
        let mut sum = 0.0;
        for i in 0..4 {
            for j in 0..n {
                let (t, u) = (j as f64 / n as f64, (j + 1) as f64 / n as f64);
                let (a, b) = (p.at(i, t), p.at(i, u));
                let (c, d) = (q.at(i, t), q.at(i, u));
                sum += (a[0] + b[0]) / 2.0 * (d[1] - c[1]) - (a[1] + b[1]) / 2.0 * (d[0] - c[0]);
            }
        }
        sum / 2.0
    };
    (4.0 * chords(2000) - chords(1000)) / 3.0
}

/// A curved cubic outline and an arc outline loft along a centerline, either way round and with
/// arcs on both sides of the cubics.
///
/// The station at the share `f` of the way is `sum L_i(f) S_i(t)`, `L_i` the straight blend of
/// two sections and the parabolas through 0, 1/2 and 1 of three. Every outline here is even about
/// the path, so each station's centroid lies on it, and by Pappus the volume is `R pi / 2` times
/// the mean of the stations' areas: `sum_ij m_ij A_ij` with `m_ij` the integral of `L_i L_j`
/// over 0 to 1 and `A_ij` half the integral of `S_i x dS_j`. The skin is the cubic through
/// stations one degree apart (`h`), whose error falls with `h^4`.
#[test]
fn curved_cubics_and_arcs_loft_along_a_quarter_circle() {
    let arcs = Outline::Arcs(2.0, 2.0);
    let cubics = Outline::Cubics(3.0, 1.5, 0.8);
    let two = vec![vec![1.0 / 3.0, 1.0 / 6.0], vec![1.0 / 6.0, 1.0 / 3.0]];
    let three = vec![
        vec![4.0 / 30.0, 2.0 / 30.0, -1.0 / 30.0],
        vec![2.0 / 30.0, 16.0 / 30.0, 2.0 / 30.0],
        vec![-1.0 / 30.0, 2.0 / 30.0, 4.0 / 30.0],
    ];
    let h = PI / 180.0;
    for (outlines, m) in [
        (vec![cubics, arcs], &two),
        (vec![arcs, cubics], &two),
        (vec![arcs, cubics, Outline::Arcs(1.0, 2.5)], &three),
        (vec![cubics, arcs, Outline::Cubics(2.0, 2.0, 0.3)], &three),
    ] {
        let n = outlines.len();
        let half = [FRAC_1_SQRT_2, FRAC_1_SQRT_2];
        let places = if n == 2 {
            vec![[1.0, 0.0], [0.0, 1.0]]
        } else {
            vec![[1.0, 0.0], half, [0.0, 1.0]]
        };
        let sections: Vec<RailSection> = outlines
            .iter()
            .zip(places)
            .map(|(o, place)| o.section(place))
            .collect();
        let mut mean = 0.0;
        for i in 0..n {
            for j in 0..n {
                mean += m[i][j] * swept(outlines[i], outlines[j]);
            }
        }
        let want = R * FRAC_PI_2 * mean;
        let body = loft_centerline(&sections, &quarter(), true, false).unwrap();
        let v = body.volume(1e-10).unwrap();
        assert!(
            (v - want).abs() <= h * h * h * h * want,
            "{n} sections: {v} against {want}"
        );
    }
}

/// Lenses of two arcs over the chord of half length 2, their half angle growing evenly along the
/// path from 0.5 to 1.1, are lofted through 9 and 14 of them as through 8 (#46883): the arcs of
/// every section have a weight of their own, and putting nine quadratics over one denominator
/// would take degree 18, past the kernel's 17.
///
/// An arc of half angle `b` has the radius `2 / sin b`, so a lens has the area
/// `8 (b / sin^2 b - cot b)`, whose integral is `-8 b cot b`. The lenses are even about the path,
/// so by Pappus the volume is `R pi / 2` times the mean area. The stations between nine sections
/// are 8e-7 of it off that (a cubic through nine heights of the arc), between fourteen 6e-8.
#[test]
fn lenses_of_as_many_arcs_as_sections_loft_along_a_quarter_circle() {
    let cot = |b: f64| det::cos(b) / det::sin(b);
    let (b0, b1) = (0.5, 1.1);
    let want = R * FRAC_PI_2 * 8.0 * (b0 * cot(b0) - b1 * cot(b1)) / (b1 - b0);
    let lens = |f: f64| {
        let b = b0 + (b1 - b0) * f;
        let (top, w) = (2.0 * det::sin(b) / det::cos(b), det::cos(b));
        vec![
            vec![[2.0, 0.0, 1.0], [0.0, top, w], [-2.0, 0.0, 1.0]],
            vec![[-2.0, 0.0, 1.0], [0.0, -top, w], [2.0, 0.0, 1.0]],
        ]
    };
    for n in [8, 9, 14] {
        let body = loft_centerline(&along_the_quarter(n, lens), &quarter(), true, false).unwrap();
        let v = body.volume(1e-10).unwrap();
        assert!(
            (v - want).abs() <= 2e-6 * want,
            "{n} sections: {v} against {want}"
        );
    }
}

/// The square of side `2 h` about the path, its first side a rational curve with these weights
/// at evenly spaced control points.
fn weighted_square(h: f64, weights: &[f64]) -> Vec<Vec<[f64; 3]>> {
    let last = (weights.len() - 1) as f64;
    let side = weights
        .iter()
        .enumerate()
        .map(|(i, w)| [h, h * (2.0 * i as f64 / last - 1.0), *w])
        .collect();
    let straight = |a: [f64; 2], b: [f64; 2]| vec![[a[0], a[1], 1.0], [b[0], b[1], 1.0]];
    vec![
        side,
        straight([h, h], [-h, h]),
        straight([-h, h], [-h, -h]),
        straight([-h, -h], [h, -h]),
    ]
}

/// Weights that differ at a curve's two ends and from section to section leave the loft's corners
/// closed and its flat sides flat: squares of side 2 to 4, one side a rational curve along the
/// straight line, have the volume of [`squares_lofted_along_a_quarter_circle_have_the_pappus_volume`].
/// Nine sections are crossed by a cubic, two by a straight blend. Nine quadratics, or two curves
/// of degree 9, over one denominator would be of degree 18.
#[test]
fn sides_whose_end_weights_differ_still_meet_their_neighbours() {
    let want = R * FRAC_PI_2 * 28.0 / 3.0;
    let nine = along_the_quarter(9, |f| {
        weighted_square(1.0 + f, &[1.0, 1.1 + 0.8 * f, 1.2 + 1.6 * f])
    });
    let two = along_the_quarter(2, |f| {
        let weights: Vec<f64> = (0..10)
            .map(|i| 1.0 + 0.1 * (1.0 + f) * f64::from(i))
            .collect();
        weighted_square(1.0 + f, &weights)
    });
    for sections in [nine, two] {
        let body = loft_centerline(&sections, &quarter(), true, false).unwrap();
        let v = body.volume(1e-10).unwrap();
        assert!(
            (v - want).abs() <= 1e-6 * want,
            "{} sections: {v} against {want}",
            sections.len()
        );
    }
}

/// Eight flat conics and a sharp one of weight 200 in the middle: the cubic through the weights
/// falls below 0 beside the sharp one, and the loft is refused with what to change.
#[test]
fn one_sharp_conic_among_flat_ones_is_refused_by_name() {
    let sections = along_the_quarter(9, |f| {
        let w = if f == 0.5 { 200.0 } else { 1.1 + 0.1 * f };
        vec![
            vec![[2.0, 0.0, 1.0], [0.0, 3.0, w], [-2.0, 0.0, 1.0]],
            vec![[-2.0, 0.0, 1.0], [2.0, 0.0, 1.0]],
        ]
    });
    match loft_centerline(&sections, &quarter(), true, false) {
        Err(Error::Refused { reason, .. }) => {
            assert!(
                reason.contains("add a section between the two that differ most"),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
}
