//! Rigid motions of the flat, applied exactly to every kind of profile segment, loop, region and
//! pcurve.
//!
//! A [`Rigid2`] is a turn about the origin then a shift. It never reflects: a laid-out face keeps
//! its handedness, and an arc keeps its sense. Every kind of segment maps to its own kind (a line
//! to a line, an arc to an arc of the same radius and sweep, a Bézier or conic to one with its
//! control points moved), so the image is exact rather than sampled. A pcurve moves by its
//! control points: the motion is affine, so it moves a rational pcurve's weighted controls.
//!
//! Upstream: none (not in SMLib). A plane rigid motion, the isometry of the plane.
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`Rigid2`]           | (none)   |
//! | [`Rigid2::IDENTITY`] | (none)   |
//! | [`Rigid2::turn`]     | (none)   |
//! | [`Rigid2::shifted`]  | (none)   |
//! | [`Rigid2::cos`]      | (none)   |
//! | [`Rigid2::sin`]      | (none)   |
//! | [`Rigid2::shift`]    | (none)   |
//! | [`Rigid2::onto`]     | (none)   |
//! | [`Rigid2::angle`]    | (none)   |
//! | [`Rigid2::vector`]   | (none)   |
//! | [`Rigid2::point`]    | (none)   |
//! | [`Rigid2::then`]     | (none)   |
//! | [`Rigid2::inverse`]  | (none)   |
//! | [`Rigid2::seg`]      | (none)   |
//! | [`Rigid2::loop2`]    | (none)   |
//! | [`Rigid2::region`]   | (none)   |
//! | [`Rigid2::curve2`]   | (none)   |
//! | [`Uncertainty`]      | (none)   |
//! | [`Uncertainty::at`]  | (none)   |
//! | [`Uncertainty::laid`] | (none)  |
//!
//! Deviations: no upstream counterpart. No recursion.

use crate::develop::DevelopFailure;
use crate::eval::Curve2;
use crate::math::{det, Point2, Vec2};
use crate::nurbs::math::gamma;
use crate::prism::profile::{Loop2, Region2, Seg2};
use crate::SolidError;

/// A rigid motion of the flat: a turn about the origin (its cosine and sine), then a shift.
///
/// Its parts are private, so no value scales or reflects: it is made only by its constructors.
///
/// ```compile_fail
/// use solidcore_develop::develop::rigid::Rigid2;
/// use solidcore_kernel::math::Vec2;
/// let scaled = Rigid2 { cos: 2.0, sin: 0.0, shift: Vec2::ZERO };
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rigid2 {
    /// The cosine of the turn.
    cos: f64,
    /// The sine of the turn.
    sin: f64,
    /// The shift applied after the turn.
    shift: Vec2,
}

impl Rigid2 {
    /// The motion that moves nothing.
    pub const IDENTITY: Rigid2 = Rigid2 {
        cos: 1.0,
        sin: 0.0,
        shift: Vec2::ZERO,
    };

    /// The turn by `angle` radians about the origin (counter-clockwise for a positive angle).
    #[must_use]
    pub fn turn(angle: f64) -> Rigid2 {
        let (sin, cos) = det::sin_cos(angle);
        Rigid2 {
            cos,
            sin,
            shift: Vec2::ZERO,
        }
    }

    /// The pure shift by `by`, no turn.
    #[must_use]
    pub fn shifted(by: Vec2) -> Rigid2 {
        Rigid2 {
            cos: 1.0,
            sin: 0.0,
            shift: by,
        }
    }

    /// The cosine of the turn.
    #[must_use]
    pub fn cos(&self) -> f64 {
        self.cos
    }

    /// The sine of the turn.
    #[must_use]
    pub fn sin(&self) -> f64 {
        self.sin
    }

    /// The shift applied after the turn.
    #[must_use]
    pub fn shift(&self) -> Vec2 {
        self.shift
    }

    /// The motion that lays the edge `from` (its two ends) onto the edge `to`: `from[0]` onto
    /// `to[0]`, the direction `from[0] → from[1]` onto `to[0] → to[1]`. `slack` is the most the
    /// two images' own constructions may put their lengths apart (their bounds summed; 0 for
    /// exact images).
    ///
    /// The lengths may differ by `slack` plus the rounding of the comparison, from the ends taken
    /// as rounded once at their size and the lengths' own operations (Higham's standard model,
    /// docs/definitions-and-certificates.md §4.4):
    /// `γ4 (lf + lt) + γ1 Σ (|x| + |y|)` over the four ends.
    ///
    /// # Errors
    ///
    /// `NotFinite` for an end that is not finite, an edge whose length overflows, or a `slack`
    /// that is negative or not finite;
    /// `EdgeNoLength` for an edge whose ends coincide; `EdgesDiffer` when the lengths differ by
    /// more than the allowance.
    pub fn onto(from: [Point2; 2], to: [Point2; 2], slack: f64) -> crate::Result<Rigid2> {
        let fail = |f| SolidError::develop("develop::rigid", f);
        let [f0, f1] = from;
        let [t0, t1] = to;
        let ends = [f0, f1, t0, t1];
        if !(ends.iter().all(|p| p.x.is_finite() && p.y.is_finite())
            && slack >= 0.0
            && slack.is_finite())
        {
            return Err(fail(DevelopFailure::NotFinite));
        }
        let df = f1 - f0;
        let dt = t1 - t0;
        let lf = df.length();
        let lt = dt.length();
        // Finite ends can still span a length past the largest double.
        if !(lf.is_finite() && lt.is_finite()) {
            return Err(fail(DevelopFailure::NotFinite));
        }
        if !(lf > 0.0 && lt > 0.0) {
            return Err(fail(DevelopFailure::EdgeNoLength));
        }
        let magnitude: f64 = ends.iter().map(|p| p.x.abs() + p.y.abs()).sum();
        let allowed = slack + gamma(4) * (lf + lt) + gamma(1) * magnitude;
        let agree = (lf - lt).abs() <= allowed;
        if !agree {
            return Err(fail(DevelopFailure::EdgesDiffer {
                from: lf,
                to: lt,
                allowed,
            }));
        }
        let f = df * (1.0 / lf);
        let t = dt * (1.0 / lt);
        let cos = f.dot(t);
        let sin = f.x * t.y - f.y * t.x;
        let turned = Rigid2 {
            cos,
            sin,
            shift: Vec2::ZERO,
        }
        .vector(f0);
        Ok(Rigid2 {
            cos,
            sin,
            shift: t0 - turned,
        })
    }

    /// The angle of the turn, in `(-pi, pi]`.
    #[must_use]
    pub fn angle(&self) -> f64 {
        det::atan2(self.sin, self.cos)
    }

    /// The turn applied to a vector (the shift does not act on directions).
    #[must_use]
    pub fn vector(&self, v: Vec2) -> Vec2 {
        Vec2::new(
            self.cos * v.x - self.sin * v.y,
            self.sin * v.x + self.cos * v.y,
        )
    }

    /// The motion applied to a point: the turn, then the shift.
    #[must_use]
    pub fn point(&self, p: Point2) -> Point2 {
        self.vector(p) + self.shift
    }

    /// This motion, then `next`.
    #[must_use]
    pub fn then(&self, next: &Rigid2) -> Rigid2 {
        Rigid2 {
            cos: next.cos * self.cos - next.sin * self.sin,
            sin: next.sin * self.cos + next.cos * self.sin,
            shift: next.vector(self.shift) + next.shift,
        }
    }

    /// The motion that undoes this one.
    #[must_use]
    pub fn inverse(&self) -> Rigid2 {
        let back = Rigid2 {
            cos: self.cos,
            sin: -self.sin,
            shift: Vec2::ZERO,
        };
        Rigid2 {
            cos: back.cos,
            sin: back.sin,
            shift: -back.vector(self.shift),
        }
    }

    /// The segment moved: each kind to its own kind, its points moved, an arc's radius and sweep
    /// kept.
    #[must_use]
    pub fn seg(&self, s: &Seg2) -> Seg2 {
        match s {
            Seg2::Line { a, b } => Seg2::Line {
                a: self.point(*a),
                b: self.point(*b),
            },
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => Seg2::Arc {
                center: self.point(*center),
                radius: *radius,
                start: *start + self.angle(),
                sweep: *sweep,
            },
            Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
                p0: self.point(*p0),
                p1: self.point(*p1),
                p2: self.point(*p2),
                p3: self.point(*p3),
            },
            Seg2::Conic { a, apex, b, w } => Seg2::Conic {
                a: self.point(*a),
                apex: self.point(*apex),
                b: self.point(*b),
                w: *w,
            },
            Seg2::Bezier { n, p } => {
                let mut moved = *p;
                for q in moved.iter_mut().take(usize::from(*n) + 1) {
                    *q = self.point(*q);
                }
                Seg2::Bezier { n: *n, p: moved }
            }
            Seg2::Rational { n, p, w } => {
                let mut moved = *p;
                for q in moved.iter_mut().take(usize::from(*n) + 1) {
                    *q = self.point(*q);
                }
                Seg2::Rational {
                    n: *n,
                    p: moved,
                    w: *w,
                }
            }
        }
    }

    /// The loop moved, segment by segment.
    #[must_use]
    pub fn loop2(&self, l: &Loop2) -> Loop2 {
        Loop2 {
            segs: l.segs.iter().map(|s| self.seg(s)).collect(),
        }
    }

    /// The region moved, loop by loop.
    #[must_use]
    pub fn region(&self, r: &Region2) -> Region2 {
        Region2 {
            outer: self.loop2(&r.outer),
            holes: r.holes.iter().map(|h| self.loop2(h)).collect(),
        }
    }

    /// The pcurve moved by its control points: the knots kept, and a rational pcurve's weights
    /// kept (the motion is affine, so the weighted controls move by the same map).
    #[must_use]
    pub fn curve2(&self, c: &Curve2) -> Curve2 {
        match c {
            Curve2::Spline { knots, points } => Curve2::Spline {
                knots: knots.clone(),
                points: points
                    .iter()
                    .map(|p| self.point(Vec2::from_array(*p)).to_array())
                    .collect(),
            },
            Curve2::RationalSpline { knots, homogeneous } => Curve2::RationalSpline {
                knots: knots.clone(),
                homogeneous: homogeneous
                    .iter()
                    .map(|h| {
                        [
                            self.cos * h[0] - self.sin * h[1] + self.shift.x * h[2],
                            self.sin * h[0] + self.cos * h[1] + self.shift.y * h[2],
                            h[2],
                        ]
                    })
                    .collect(),
            },
        }
    }
}

/// The sum of the magnitudes of a point's coordinates.
pub(crate) fn l1(p: Point2) -> f64 {
    p.x.abs() + p.y.abs()
}

/// How far a laid face may lie from where it truly lies, relative to the first face laid: at a
/// flat point `q`, at most `offset + lever·|q − anchor|`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Uncertainty {
    /// The point the lever acts from.
    pub anchor: Point2,
    /// The bound at the anchor.
    pub offset: f64,
    /// The bound's growth per unit of distance from the anchor.
    pub lever: f64,
}

impl Uncertainty {
    /// The first face's: exact.
    pub const NONE: Uncertainty = Uncertainty {
        anchor: Vec2::ZERO,
        offset: 0.0,
        lever: 0.0,
    };

    /// The bound at `q`, its own rounding included.
    #[must_use]
    pub fn at(&self, q: Point2) -> f64 {
        // The difference, the length's three, the product and the sum.
        (self.offset + self.lever * (q - self.anchor).length()) * (1.0 + gamma(6))
    }

    /// The uncertainty of a face laid by `Rigid2::onto(from, to, _)` against a face of
    /// uncertainty `self`: `to` are the laid-against image's ends (placed) with their bounds
    /// `to_bounds`, `from` the laid face's own ends with `from_bounds`.
    ///
    /// The laid motion and the true one differ at `q` by `|a0 − T0| + |b0 − S0| + ‖R − R*‖·|q − A|`
    /// (true ends `T`, `S`). A chord of length `l` whose ends move by `e0`, `e1` turns its unit
    /// direction by at most `2(e0 + e1)/l` (`‖x/‖x‖ − y/‖y‖‖ ≤ 2‖x − y‖/‖x‖`), and turns compose
    /// by the triangle inequality, so the laid-against face's own lever adds. The rounding is
    /// the unit vectors, the cosine and sine, the differences (as a chord perturbation) and the
    /// shift.
    ///
    /// # Errors
    ///
    /// `EdgeNoLength` for an edge whose ends coincide; `NotFinite` for an end or bound that is
    /// not finite, or an edge whose length overflows.
    pub fn laid(
        &self,
        from: [Point2; 2],
        from_bounds: [f64; 2],
        to: [Point2; 2],
        to_bounds: [f64; 2],
    ) -> crate::Result<Uncertainty> {
        let fail = |f| SolidError::develop("develop::rigid", f);
        let ends = [from[0], from[1], to[0], to[1]];
        let bounds = [from_bounds[0], from_bounds[1], to_bounds[0], to_bounds[1]];
        if !(ends.iter().all(|p| p.x.is_finite() && p.y.is_finite())
            && bounds.iter().all(|b| *b >= 0.0 && b.is_finite())
            && self.at(to[0]).is_finite())
        {
            return Err(fail(DevelopFailure::NotFinite));
        }
        let lf = (from[1] - from[0]).length();
        let lt = (to[1] - to[0]).length();
        if !(lf.is_finite() && lt.is_finite()) {
            return Err(fail(DevelopFailure::NotFinite));
        }
        if !(lf > 0.0 && lt > 0.0) {
            return Err(fail(DevelopFailure::EdgeNoLength));
        }
        let [a, _] = to;
        let lever = self.lever
            + 2.0 * (to_bounds[0] + to_bounds[1]) / lt
            + 2.0 * (from_bounds[0] + from_bounds[1]) / lf
            + 2.0 * gamma(9)
            + 2.0 * gamma(1) * ((l1(from[0]) + l1(from[1])) / lf + (l1(to[0]) + l1(to[1])) / lt);
        let offset = self.at(a) + to_bounds[0] + from_bounds[0] + gamma(3) * (l1(a) + l1(from[0]));
        Ok(Uncertainty {
            anchor: a,
            offset,
            lever,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Rigid2, Uncertainty};
    use crate::develop::DevelopFailure;
    use crate::eval::Curve2;
    use crate::math::{Point2, Vec2};
    use crate::prism::profile::{Loop2, Region2, Seg2, MAX_BEZIER_CTRL};
    use std::f64::consts::FRAC_1_SQRT_2;

    /// Relative agreement of two points: `|a - b| <= 1e-12 * max(1, scale)`.
    fn near(a: Point2, b: Point2, scale: f64) -> bool {
        (a - b).length() <= 1e-12 * scale.max(1.0)
    }

    /// The motion of the tests: a turn of 0.7 rad then a shift of (3, -2).
    fn motion() -> Rigid2 {
        Rigid2::turn(0.7).then(&Rigid2::shifted(Vec2::new(3.0, -2.0)))
    }

    /// The refusal of a call that must refuse with a development failure.
    fn refusal<T: std::fmt::Debug>(r: crate::Result<T>) -> DevelopFailure {
        match r {
            Ok(v) => panic!("not refused: {v:?}"),
            Err(e) => *e
                .develop_failure()
                .unwrap_or_else(|| panic!("not a development refusal: {e:?}")),
        }
    }

    const SAMPLES: [Point2; 3] = [
        Vec2 { x: 0.0, y: 0.0 },
        Vec2 { x: 1.0, y: 2.0 },
        Vec2 { x: -40.0, y: 7.0 },
    ];

    #[test]
    fn onto_lays_an_edge_on_its_target() {
        let from = [Vec2::new(1.0, 2.0), Vec2::new(3.0, 2.0)];
        let to = [Vec2::new(5.0, -3.0), Vec2::new(5.0, -1.0)];
        let m = Rigid2::onto(from, to, 0.0).unwrap();
        assert_eq!(m.cos(), 0.0);
        assert_eq!(m.sin(), 1.0);
        assert_eq!(m.point(from[0]), to[0]);
        assert_eq!(m.point(from[1]), to[1]);
        assert_eq!(m.shift(), Vec2::new(7.0, -4.0));
    }

    #[test]
    fn onto_refuses_edges_whose_lengths_differ() {
        let from = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)];
        let to = [Vec2::new(0.0, 0.0), Vec2::new(0.0, 2.0)];
        match refusal(Rigid2::onto(from, to, 0.0)) {
            DevelopFailure::EdgesDiffer {
                from: lf,
                to: lt,
                allowed,
            } => {
                assert_eq!((lf, lt), (1.0, 2.0));
                assert!(allowed > 0.0 && allowed < 1e-12, "{allowed}");
            }
            other => panic!("not EdgesDiffer: {other:?}"),
        }
        // The images' own bounds, stated by the caller, widen what is allowed.
        assert!(Rigid2::onto(from, to, 1.5).is_ok());
    }

    #[test]
    fn onto_allows_the_rounding_of_the_ends() {
        // The same 0.3-long edge, its ends rounded at 1000: the target's far end two ulps of
        // 1000.3 further, so the lengths differ in the last bits of the ends' coordinates (about
        // 2.3e-13), not of the lengths (whose own rounding is about 1e-16).
        let from = [Vec2::new(1000.0, 0.0), Vec2::new(1000.3, 0.0)];
        let to = [
            Vec2::new(0.0, 1000.0),
            Vec2::new(0.0, f64::from_bits(1000.3_f64.to_bits() + 2)),
        ];
        let (lf, lt) = ((from[1] - from[0]).length(), (to[1] - to[0]).length());
        assert_ne!(lf, lt, "the fixture's lengths differ by rounding");
        let m = Rigid2::onto(from, to, 0.0).unwrap();
        assert!(near(m.point(from[1]), to[1], 1000.0));
    }

    #[test]
    fn onto_refuses_an_edge_with_no_length_and_numbers_not_finite() {
        let p = Vec2::new(1.0, 1.0);
        let edge = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)];
        assert_eq!(
            refusal(Rigid2::onto([p, p], edge, 0.0)),
            DevelopFailure::EdgeNoLength
        );
        assert_eq!(
            refusal(Rigid2::onto(edge, [p, p], 0.0)),
            DevelopFailure::EdgeNoLength
        );
        let nan = Vec2::new(f64::NAN, 0.0);
        assert_eq!(
            refusal(Rigid2::onto([nan, p], edge, 0.0)),
            DevelopFailure::NotFinite
        );
        assert_eq!(
            refusal(Rigid2::onto(edge, edge, f64::NAN)),
            DevelopFailure::NotFinite
        );
        assert_eq!(
            refusal(Rigid2::onto(edge, edge, -1.0)),
            DevelopFailure::NotFinite
        );
        // Ends that are finite but an edge whose length overflows: refused, never a NaN turn.
        let huge = [Vec2::new(-1e308, 0.0), Vec2::new(1e308, 0.0)];
        assert_eq!(
            refusal(Rigid2::onto(huge, edge, 0.0)),
            DevelopFailure::NotFinite
        );
        assert_eq!(
            refusal(Rigid2::onto(huge, huge, 0.0)),
            DevelopFailure::NotFinite
        );
    }

    #[test]
    fn a_shift_and_a_turn_are_their_parts() {
        let s = Rigid2::shifted(Vec2::new(3.0, -2.0));
        assert_eq!(
            (s.cos(), s.sin(), s.shift()),
            (1.0, 0.0, Vec2::new(3.0, -2.0))
        );
        let t = Rigid2::turn(0.7);
        assert_eq!(t.shift(), Vec2::ZERO);
        assert!((t.angle() - 0.7).abs() <= 1e-15);
    }

    #[test]
    fn a_motion_then_its_inverse_moves_nothing() {
        let m = motion();
        for p in SAMPLES {
            assert!(near(m.then(&m.inverse()).point(p), p, p.length()));
            assert!(near(m.inverse().point(m.point(p)), p, p.length()));
        }
    }

    #[test]
    fn then_is_the_motions_in_turn() {
        let a = Rigid2::turn(0.3).then(&Rigid2::shifted(Vec2::new(1.0, 0.0)));
        let b = Rigid2::turn(-1.1).then(&Rigid2::shifted(Vec2::new(0.0, 2.0)));
        for p in SAMPLES {
            assert!(near(a.then(&b).point(p), b.point(a.point(p)), p.length()));
        }
    }

    #[test]
    fn a_motion_keeps_lengths() {
        let m = motion();
        let p = Vec2::new(1.0, 2.0);
        let q = Vec2::new(-40.0, 7.0);
        let before = (p - q).length();
        let after = (m.point(p) - m.point(q)).length();
        assert!((after - before).abs() <= 1e-12 * before);
    }

    #[test]
    fn an_arc_moved_keeps_its_radius_and_sweep() {
        let m = motion();
        let arc = Seg2::Arc {
            center: Vec2::new(1.0, 0.0),
            radius: 2.0,
            start: 0.3,
            sweep: 1.0,
        };
        let moved = m.seg(&arc);
        let Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } = moved
        else {
            panic!("an arc moves to an arc");
        };
        assert_eq!(radius, 2.0);
        assert_eq!(sweep, 1.0);
        assert!(near(center, m.point(Vec2::new(1.0, 0.0)), 1.0));
        assert!((start - (0.3 + 0.7)).abs() <= 1e-12);
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let expect = m.point(arc.point_at(t));
            assert!(near(moved.point_at(t), expect, expect.length()));
        }
    }

    #[test]
    fn every_segment_kind_moves_as_its_points() {
        let m = motion();
        let mut bez_p = [Vec2::ZERO; MAX_BEZIER_CTRL];
        let pts = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 2.0),
            Vec2::new(3.0, 2.0),
            Vec2::new(4.0, 0.0),
        ];
        for (slot, p) in bez_p.iter_mut().zip(pts) {
            *slot = p;
        }
        let segs = [
            Seg2::Line {
                a: Vec2::new(0.0, 0.0),
                b: Vec2::new(2.0, 1.0),
            },
            Seg2::Cubic {
                p0: pts[0],
                p1: pts[1],
                p2: pts[2],
                p3: pts[3],
            },
            Seg2::Conic {
                a: Vec2::new(1.0, 0.0),
                apex: Vec2::new(1.0, 1.0),
                b: Vec2::new(0.0, 1.0),
                w: FRAC_1_SQRT_2,
            },
            Seg2::Bezier { n: 3, p: bez_p },
        ];
        for s in &segs {
            let moved = m.seg(s);
            for i in 0..=8 {
                let t = f64::from(i) / 8.0;
                let expect = m.point(s.point_at(t));
                assert!(near(moved.point_at(t), expect, expect.length()));
            }
        }
        let Seg2::Bezier { p, .. } = m.seg(&segs[3]) else {
            panic!("a Bézier moves to a Bézier");
        };
        for (moved, src) in p.iter().zip(bez_p.iter()).skip(4) {
            assert_eq!(moved, src, "the unused tail stays as it was");
        }
    }

    #[test]
    fn a_region_moves_loop_by_loop() {
        let m = motion();
        let square = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let c = [
                Vec2::new(x0, y0),
                Vec2::new(x1, y0),
                Vec2::new(x1, y1),
                Vec2::new(x0, y1),
            ];
            Loop2 {
                segs: (0..4)
                    .map(|i| Seg2::Line {
                        a: c[i],
                        b: c[(i + 1) % 4],
                    })
                    .collect(),
            }
        };
        let region = Region2 {
            outer: square(0.0, 0.0, 4.0, 4.0),
            holes: vec![square(1.0, 1.0, 2.0, 2.0)],
        };
        let moved = m.region(&region);
        assert_eq!(moved.holes.len(), 1);
        for (out, src) in moved.loops().zip(region.loops()) {
            assert_eq!(out.segs.len(), src.segs.len());
            for (o, s) in out.segs.iter().zip(&src.segs) {
                assert_eq!(*o, m.seg(s));
            }
        }
    }

    #[test]
    fn a_rational_pcurve_moves_by_its_weighted_controls() {
        let m = motion();
        let h = FRAC_1_SQRT_2;
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let rational = Curve2::RationalSpline {
            knots: knots.clone(),
            homogeneous: vec![[1.0, 0.0, 1.0], [h, h, h], [0.0, 1.0, 1.0]],
        };
        let polynomial = Curve2::Spline {
            knots,
            points: vec![[1.0, 0.0], [h, h], [0.0, 1.0]],
        };
        for c in [rational, polynomial] {
            let moved = m.curve2(&c);
            for i in 0..=8 {
                let t = f64::from(i) / 8.0;
                let src = c.eval(t).expect("inside the interval");
                let got = moved.eval(t).expect("inside the interval");
                let expect = m.point(Vec2::new(src[0], src[1]));
                assert!(near(Vec2::new(got[0], got[1]), expect, expect.length()));
            }
        }
    }

    /// A face laid where its edge is longer than its partner's by the two bounds lies within the
    /// uncertainty at the far end, which the per-end allowance alone did not cover.
    #[test]
    fn a_laid_face_is_within_its_uncertainty_where_its_lengths_differ() {
        let to = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)];
        let to_bounds = [5e-7, 1e-12];
        let from = [Vec2::new(5.0, 5.0), Vec2::new(5.0, 15.0 + 1e-6)];
        let from_bounds = [5e-7, 1e-12];
        let m = Rigid2::onto(from, to, 1e-6 + 2e-12).unwrap();
        let u = Uncertainty::NONE
            .laid(from, from_bounds, to, to_bounds)
            .unwrap();
        let gap = (m.point(from[1]) - to[1]).length();
        assert!(gap <= to_bounds[1] + from_bounds[1] + u.at(to[1]), "{gap}");
        assert!(gap > to_bounds[1] + from_bounds[1], "{gap}");
    }

    /// The bound grows with the distance from its anchor; a zero-length edge cannot be laid.
    #[test]
    fn an_uncertainty_grows_with_its_lever() {
        let u = Uncertainty {
            anchor: Vec2::ZERO,
            offset: 1e-9,
            lever: 1e-6,
        };
        assert!((u.at(Vec2::new(3.0, 4.0)) - (1e-9 + 5e-6)).abs() <= 1e-20);
        assert!(u.at(Vec2::ZERO) >= 1e-9);
        let one = [Vec2::new(1.0, 1.0); 2];
        let to = [Vec2::ZERO, Vec2::new(1.0, 0.0)];
        assert_eq!(
            Uncertainty::NONE
                .laid(one, [0.0; 2], to, [0.0; 2])
                .unwrap_err()
                .develop_failure(),
            Some(&DevelopFailure::EdgeNoLength)
        );
    }
}
