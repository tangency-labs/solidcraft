use super::*;
use crate::basis::local_basis;
use crate::spline::NurbsSurface;
use crate::tspline::cage::MAX_ATLAS_WORK;
use crate::tspline::sheet::{SideCut, Unkeyed};
use cad_geom::prelude::*;

/// A small deterministic generator (a 64-bit LCG), for reproducible cages.
struct Lcg(u64);
impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A cubic cage over 100 × 60, its corner at the origin.
fn cage(spans: [usize; 2]) -> TSpline {
    TSpline::flat_cage([100.0, 60.0], spans, 3).unwrap()
}

/// `ts` with every point moved by up to 2 along x and y and 5 along z, and, when `rational`,
/// weights between 0.5 and 1.5.
fn bumpy(ts: &TSpline, seed: u64, rational: bool) -> TSpline {
    let mut rng = Lcg(seed);
    let points: Vec<Vec3> = ts
        .points()
        .iter()
        .map(|p| {
            *p + Vec3::new(
                4.0 * (rng.unit() - 0.5),
                4.0 * (rng.unit() - 0.5),
                10.0 * (rng.unit() - 0.5),
            )
        })
        .collect();
    let weights: Vec<f64> = ts
        .weights()
        .iter()
        .map(|&w| if rational { 0.5 + rng.unit() } else { w })
        .collect();
    TSpline::new(ts.mesh().clone(), ts.degree(), &points, &weights).unwrap()
}

/// The largest distance between two T-splines on the same domain, on a 41 × 41 grid.
fn max_deviation(a: &TSpline, b: &TSpline) -> f64 {
    assert_eq!(a.domain(), b.domain());
    let [[s0, s1], [t0, t1]] = a.domain();
    let mut worst = 0.0f64;
    for i in 0..=40 {
        for j in 0..=40 {
            let s = s0 + (s1 - s0) * f64::from(i) / 40.0;
            let t = t0 + (t1 - t0) * f64::from(j) / 40.0;
            worst = worst.max(a.eval(s, t).unwrap().dist(b.eval(s, t).unwrap()));
        }
    }
    worst
}

/// The point and the first two derivatives across `side` of a T-spline at `x` along it, summed
/// from every blending function's own knots (the quotient rule on the homogeneous sums).
fn jet(ts: &TSpline, side: Side, x: f64) -> [Vec3; 3] {
    let [[s0, s1], [t0, t1]] = ts.domain();
    let (s, t) = match side {
        Side::S0 => (s0, x),
        Side::S1 => (s1, x),
        Side::T0 => (x, t0),
        Side::T1 => (x, t1),
    };
    let limit = |v: f64, hi: f64| if v >= hi { Limit::Left } else { Limit::Right };
    let mut a = [Vec3::ZERO; 3];
    let mut w = [0.0; 3];
    for (k, h) in ts.homogeneous().iter().enumerate() {
        let (ks, kt) = ts.local_knots(k).unwrap();
        let bs = local_basis(ks, s, limit(s, s1), 2);
        let bt = local_basis(kt, t, limit(t, t1), 2);
        let b: Vec<f64> = match side.across() {
            Dir::S => bs.iter().map(|d| d * bt[0]).collect(),
            Dir::T => bt.iter().map(|d| d * bs[0]).collect(),
        };
        for ((ai, wi), bi) in a.iter_mut().zip(w.iter_mut()).zip(&b) {
            *ai += h.xyz() * *bi;
            *wi += h.w * bi;
        }
    }
    let p = a[0] / w[0];
    let d1 = (a[1] - p * w[1]) / w[0];
    let d2 = (a[2] - d1 * (2.0 * w[1]) - p * w[2]) / w[0];
    [p, d1, d2]
}

/// A piece's point at `(s, t)`.
fn piece_at(piece: &Piece, s: f64, t: f64) -> Vec3 {
    let n = &piece.surface;
    let [x, y, z] = crate::tensor::point(
        n.degree,
        &n.knots,
        n.count().unwrap(),
        &n.ctrl,
        [s, t],
        |h| [h.x, h.y, h.z, h.w],
    )
    .unwrap();
    Vec3::new(x, y, z)
}

/// A split square on the bottom side leaves a row that stops short along it, and one a square in
/// leaves a column that stops short of it: the rule carries the row along the whole side and the
/// column out to the frame, by knot insertion, so the surface stays, and a cage that keeps the
/// rule comes back as it is. A split leaves the cage short of analysis-suitability, so the rule
/// closes it first, its new points placed by the split rule: the surface the
/// knot insertion keeps is the closed cage's. On a cage one span deep, two G2 sides lock rows in common; the rule
/// adds the two lines at the thirds, and their locked rows are apart. A linear cage takes G0 only.
#[test]
fn the_rule_makes_the_side_one_tensor_and_keeps_the_surface() {
    let split = cage([4, 4])
        .split_squares(&[[1.5, 0.5], [2.5, 1.5]])
        .unwrap();
    let ts = bumpy(&split, 3, true);
    assert!(ts.strip(Side::T0).is_err(), "the split breaks the rule");
    assert!(!ts.is_analysis_suitable());
    let (closed, added) = ts.closed_to_suitable().unwrap();
    assert!(closed.is_analysis_suitable() && !added.is_empty());
    let (ruled, reported) = ts.attach_rule_closed(&[(Side::T0, 2)]).unwrap();
    assert_eq!(reported, added, "the rule reports the closure's lines");
    assert!(ruled.strip(Side::T0).is_ok());
    let moved = max_deviation(&closed, &ruled);
    assert!(moved < 1e-10, "the surface moved by {moved}");
    assert_eq!(ruled.attach_rule(&[(Side::T0, 2)]).unwrap(), ruled);

    let thin = bumpy(&cage([3, 1]), 5, false);
    let both = [(Side::T0, 2), (Side::T1, 2)];
    let shared = |ts: &TSpline| {
        let (a, b) = (ts.locked(&both[..1]), ts.locked(&both[1..]));
        a.iter().zip(&b).filter(|(x, y)| **x && **y).count()
    };
    assert!(shared(&thin) > 0);
    let ruled = thin.attach_rule(&both).unwrap();
    assert_eq!(shared(&ruled), 0);
    assert_eq!(
        ruled.mesh().t_knots(),
        [-1.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 2.0]
    );
    let moved = max_deviation(&thin, &ruled);
    assert!(moved < 1e-10, "the surface moved by {moved}");

    let linear = TSpline::flat_cage([100.0, 60.0], [2, 2], 1).unwrap();
    assert!(matches!(
        linear.attach_rule(&[(Side::S1, 1)]),
        Err(SplineError::Unsupported(_))
    ));
    assert!(linear.attach_rule(&[(Side::S1, 0)]).is_ok());
}

/// G0: a flat cage fitted to its own bottom side's points is unchanged. Fitted on its right side to
/// a cubic curve of that side's padded space (knots −1, −1, −1, 0 … 4, 4, 4 along t, stations 0,
/// ½, 1, 2, 2½, 3), its edge points are that curve's coefficients and its side is that curve.
#[test]
fn a_g0_fit_keeps_its_own_side_and_takes_a_curve_of_its_space() {
    let ts = cage([4, 3]);
    let own: Vec<[[f64; 3]; 3]> = ts
        .side_stations(Side::T0)
        .unwrap()
        .iter()
        .map(|&s| [ts.eval(s, 0.0).unwrap().into(), [0.0; 3], [0.0; 3]])
        .collect();
    let same = ts.fit_side(Side::T0, 0, &own).unwrap();
    let moved = ts
        .points()
        .iter()
        .zip(same.points())
        .map(|(a, b)| a.dist(b))
        .fold(0.0, f64::max);
    assert!(moved < 1e-10, "a point moved by {moved}");
    assert_eq!(same.weights(), ts.weights());

    let lines = ts.mesh().t_knots();
    let (lo, hi) = (lines[0], lines[lines.len() - 1]);
    let knots: Vec<f64> = [lo, lo]
        .iter()
        .chain(lines)
        .chain(&[hi, hi])
        .copied()
        .collect();
    let end = lines[lines.len() - 2];
    let mut rng = Lcg(9);
    let ctrl: Vec<Vec3> = (0..knots.len() - 4)
        .map(|_| {
            Vec3::new(
                100.0 + 5.0 * rng.unit(),
                60.0 * rng.unit(),
                20.0 * rng.unit(),
            )
        })
        .collect();
    let curve = |t: f64| {
        let limit = if t >= end { Limit::Left } else { Limit::Right };
        ctrl.iter().enumerate().fold(Vec3::ZERO, |sum, (a, q)| {
            sum + *q * local_basis(&knots[a..a + 5], t, limit, 0)[0]
        })
    };
    let stations = ts.side_stations(Side::S1).unwrap();
    assert_eq!(stations, [0.0, 0.5, 1.0, 2.0, 2.5, 3.0]);
    let jets: Vec<[[f64; 3]; 3]> = stations
        .iter()
        .map(|&t| [curve(t).into(), [0.0; 3], [0.0; 3]])
        .collect();
    let fit = ts.fit_side(Side::S1, 0, &jets).unwrap();
    // The edge points (column s = 4, grid column 5) are the curve's coefficients.
    let fitted = fit.points();
    for (j, want) in ctrl.iter().enumerate() {
        let v = fit.mesh().vertex_at(5, j).unwrap();
        let off = fitted[v].dist(*want);
        assert!(
            off < 1e-9,
            "edge point {j} is {off} off the curve's coefficient"
        );
    }
    for k in 0..=30 {
        let t = end * f64::from(k) / 30.0;
        let off = fit.eval(4.0, t).unwrap().dist(curve(t));
        assert!(off < 1e-9, "t = {t}: the side is {off} off the curve");
    }
}

/// G1 and G2 on each side: a cage with weights other than 1, fitted to the jets of another cage's
/// side, meets them at every station (its point and its first two derivatives across, in the
/// T-spline's own parameter), and its weights stay. On an even cage the cross functions at the
/// bottom side are: frame 1/4, −3/4, 3/2; edge 7/12, 1/4, −5/2; first inner row
/// 1/6, 1/2, 1; the second inner row 0 to second order.
#[test]
fn g1_and_g2_fits_meet_their_jets_at_the_stations() {
    let flat = cage([4, 3]);
    let table = flat.cross_jets(&flat.strip(Side::T0).unwrap());
    let want = [
        [0.25, -0.75, 1.5],
        [7.0 / 12.0, 0.25, -2.5],
        [1.0 / 6.0, 0.5, 1.0],
        [0.0; 3],
    ];
    assert_eq!(table[3].len(), want.len());
    for (got, want) in table[3].iter().zip(want) {
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-14, "{got:?} is not {want:?}");
        }
    }

    let target = bumpy(&flat, 21, false);
    let start = bumpy(&flat, 22, true);
    for side in Side::ALL {
        let stations = start.side_stations(side).unwrap();
        let jets: Vec<[[f64; 3]; 3]> = stations
            .iter()
            .map(|&x| jet(&target, side, x).map(Into::into))
            .collect();
        for order in [1, 2] {
            let fit = start.fit_side(side, order, &jets).unwrap();
            assert_eq!(fit.weights(), start.weights());
            for (&x, want) in stations.iter().zip(&jets) {
                let got = jet(&fit, side, x);
                for (j, (g, w)) in got.iter().zip(want).enumerate().take(order + 1) {
                    let off = g.dist(Vec3::from(*w));
                    assert!(
                        off < 1e-8,
                        "{side:?} G{order} at {x}: derivative {j} is {off} off"
                    );
                }
            }
        }
    }
}

/// Thin bands (the `attach` module notes): G1 and G2 on each side of a rational
/// cage, the band at its least and at its most fraction `f` of the first cell (1 here). The
/// band adds `k + 1` lines at `j f / (k + 1)` from the side and no other; adding them keeps the
/// surface; the fit on the banded cage meets the jets at every station; and from `B = f` on the
/// surface is the banded cage's before the fit, since every function of a row the fit sets ends
/// at `B`. Asserted to 10⁻¹⁰ where the surface stays (knot insertion's rounding at these sizes, as
/// [`the_rule_makes_the_side_one_tensor_and_keeps_the_surface`]) and 10⁻⁸ for the jets, as
/// [`g1_and_g2_fits_meet_their_jets_at_the_stations`].
#[test]
fn a_thin_band_keeps_the_surface_and_its_fit_stays_inside_it() {
    let flat = cage([4, 3]);
    let target = bumpy(&flat, 21, false);
    let start = bumpy(&flat, 22, true);
    let [[s0, s1], [t0, t1]] = start.domain();
    for side in Side::ALL {
        let (at, inner) = match side {
            Side::S0 => (s0, s0 + 1.0),
            Side::S1 => (s1, s1 - 1.0),
            Side::T0 => (t0, t0 + 1.0),
            Side::T1 => (t1, t1 - 1.0),
        };
        let lines = |ts: &TSpline| -> Vec<f64> {
            side.across()
                .pick(ts.mesh().s_knots(), ts.mesh().t_knots())
                .to_vec()
        };
        for order in [1, 2] {
            for fraction in [BAND_LEAST, BAND_MOST] {
                let sides = [(0, side, order)];
                let banded = start
                    .banded_on(&sides, &[(0, side, order, fraction)])
                    .unwrap()
                    .unwrap();
                let moved = max_deviation(&start, &banded);
                assert!(
                    moved < 1e-10,
                    "{side:?} G{order}: the band moved the sheet by {moved}"
                );
                let mut want = lines(&start);
                want.extend(
                    (1..=order + 1)
                        .map(|j| at + (inner - at) * (fraction * j as f64 / (order + 1) as f64)),
                );
                want.sort_by(f64::total_cmp);
                assert_eq!(lines(&banded), want, "{side:?} G{order} {fraction}");

                let stations = banded.side_stations(side).unwrap();
                let jets: Vec<[[f64; 3]; 3]> = stations
                    .iter()
                    .map(|&x| jet(&target, side, x).map(Into::into))
                    .collect();
                let fit = banded.fit_side(side, order, &jets).unwrap();
                for (&x, want) in stations.iter().zip(&jets) {
                    let got = jet(&fit, side, x);
                    for (j, (g, w)) in got.iter().zip(want).enumerate().take(order + 1) {
                        let off = g.dist(Vec3::from(*w));
                        assert!(
                            off < 1e-8,
                            "{side:?} G{order} at {x}: derivative {j} is {off} off"
                        );
                    }
                }
                let band = fraction * (inner - at).abs();
                for i in 0..=40 {
                    for j in 0..=40 {
                        let s = s0 + (s1 - s0) * f64::from(i) / 40.0;
                        let t = t0 + (t1 - t0) * f64::from(j) / 40.0;
                        if (side.across().pick(s, t) - at).abs() < band {
                            continue;
                        }
                        let off = fit.eval(s, t).unwrap().dist(banded.eval(s, t).unwrap());
                        assert!(
                            off < 1e-10,
                            "{side:?} G{order} {fraction}: ({s}, {t}) beyond the band moved by {off}"
                        );
                    }
                }
            }
        }
    }
}

/// A sheet attached at G1 on its bottom and G2 on its left, with a split point at s = 2.5 on the
/// bottom: a corner face [0, 1]², the bottom strip in two, [1, 2.5] and [2.5, 4] × [0, 1], the left
/// strip [0, 1] × [1, 3] and the core [1, 4] × [1, 3]. They tile the domain, each is the sheet, and
/// the six pairs that share a stretch of side agree along it. The split cage is closed to
/// analysis-suitability before the rule, so the sheet is the closed cage's.
#[test]
fn attached_pieces_are_the_sheet_and_meet_along_their_sides() {
    let split = cage([4, 3]).split_squares(&[[2.5, 1.5]]).unwrap();
    let ts = bumpy(&split, 31, true);
    let sides = [(Side::T0, 1), (Side::S0, 2)];
    let ruled = ts.attach_rule(&sides).unwrap();
    let (closed, _) = ts.closed_to_suitable().unwrap();
    let pieces = ruled
        .attached_pieces(&sides, &[(Side::T0, vec![2.5])])
        .unwrap();
    assert_eq!(pieces.corners.len(), 1);
    assert_eq!(pieces.corners[0].0, [Side::S0, Side::T0]);
    let lengths: Vec<usize> = pieces.strips.iter().map(|(_, list)| list.len()).collect();
    assert_eq!(lengths, [2, 1]);
    let core = pieces.core.as_ref().unwrap();
    assert_eq!(core.rect, [[1.0, 4.0], [1.0, 3.0]]);

    let all = pieces.all();
    assert_eq!(all.len(), 5);
    let [[s0, s1], [t0, t1]] = ruled.domain();
    let area: f64 = all
        .iter()
        .map(|p| (p.rect[0][1] - p.rect[0][0]) * (p.rect[1][1] - p.rect[1][0]))
        .sum();
    assert!((area - (s1 - s0) * (t1 - t0)).abs() < 1e-12);
    for p in &all {
        let [[a, b], [c, d]] = p.rect;
        for i in 0..=6 {
            for j in 0..=6 {
                let s = a + (b - a) * f64::from(i) / 6.0;
                let t = c + (d - c) * f64::from(j) / 6.0;
                let off = piece_at(p, s, t).dist(closed.eval(s, t).unwrap());
                assert!(off < 1e-9, "{:?} at ({s}, {t}) is {off} off", p.rect);
            }
        }
    }

    let mut shared = 0;
    for (k, p) in all.iter().enumerate() {
        for q in &all[k + 1..] {
            for (across, other) in [(0, 1), (1, 0)] {
                let at = if p.rect[across][1] == q.rect[across][0] {
                    p.rect[across][1]
                } else if p.rect[across][0] == q.rect[across][1] {
                    p.rect[across][0]
                } else {
                    continue;
                };
                let lo = p.rect[other][0].max(q.rect[other][0]);
                let hi = p.rect[other][1].min(q.rect[other][1]);
                if !(lo < hi) {
                    continue;
                }
                shared += 1;
                for i in 0..=8 {
                    let y = lo + (hi - lo) * f64::from(i) / 8.0;
                    let (s, t) = if across == 0 { (at, y) } else { (y, at) };
                    let off = piece_at(p, s, t).dist(piece_at(q, s, t));
                    assert!(
                        off < 1e-9,
                        "{:?} and {:?} part at ({s}, {t})",
                        p.rect,
                        q.rect
                    );
                }
            }
        }
    }
    assert_eq!(shared, 6);
}

// Sides of an atlas: runs of chart sides through joins.

/// The `n`-gon start of `spans` spans per kite (the `star_atlas` module notes), every point moved
/// by a seeded amount, up to ½ along x and y and 2 along z, weights 1.
fn polygon(n: usize, spans: usize, seed: u64) -> TSpline {
    let ts = TSpline::polygon_cage(n, [100.0, 80.0], spans, 3).unwrap();
    let mut rng = Lcg(seed);
    let ctrl: Vec<HPoint> = ts
        .homogeneous()
        .iter()
        .map(|h| {
            let p = h.project().unwrap();
            let by = Vec3::new(rng.unit() - 0.5, rng.unit() - 0.5, 4.0 * (rng.unit() - 0.5));
            HPoint::weighted(p + by, 1.0)
        })
        .collect();
    TSpline::from_charts([3, 3], &ts.chart_defs(), ts.joins(), ctrl).unwrap()
}

/// The point and the first two derivatives across `side` of chart `c` of an atlas at `(s, t)` on
/// that side, summed from its extended chart's functions (as `jet` sums a plain T-spline's), in
/// the chart's own cross parameter.
fn jet_in(ts: &TSpline, c: usize, side: Side, s: f64, t: f64) -> [Vec3; 3] {
    let e = &ts.atlas.as_ref().unwrap().ext[c].spline;
    let [[_, s1], [_, t1]] = ts.chart_domain(c).unwrap();
    let limit = |v: f64, hi: f64| if v >= hi { Limit::Left } else { Limit::Right };
    let mut a = [Vec3::ZERO; 3];
    let mut w = [0.0; 3];
    for (b, h) in e.blends.iter().zip(&e.ctrl) {
        let bs = local_basis(&b.sv, s, limit(s, s1), 2);
        let bt = local_basis(&b.tv, t, limit(t, t1), 2);
        let d: Vec<f64> = match side.across() {
            Dir::S => bs.iter().map(|x| x * bt[0]).collect(),
            Dir::T => bt.iter().map(|x| x * bs[0]).collect(),
        };
        for ((ai, wi), di) in a.iter_mut().zip(w.iter_mut()).zip(&d) {
            *ai += h.xyz() * *di;
            *wi += h.w * di;
        }
    }
    let p = a[0] / w[0];
    let d1 = (a[1] - p * w[1]) / w[0];
    let d2 = (a[2] - d1 * (2.0 * w[1]) - p * w[2]) / w[0];
    [p, d1, d2]
}

/// The jet of `ts` across the run `run` at its parameter `u`, on the part that holds it, in the
/// named part's own cross parameter (as the fit takes its jets, the `run` module notes): a part
/// whose side is high where the named part's is low, or the other way, has its first derivative
/// across turned round.
fn run_jet(ts: &TSpline, run: &SheetRun, u: f64) -> [Vec3; 3] {
    let part = run.part_at(u).unwrap();
    let w = part.in_chart(u);
    let [[s0, s1], [t0, t1]] = ts.chart_domain(part.chart).unwrap();
    let (s, t) = match part.side {
        Side::S0 => (s0, w),
        Side::S1 => (s1, w),
        Side::T0 => (w, t0),
        Side::T1 => (w, t1),
    };
    let [p, d1, d2] = jet_in(ts, part.chart, part.side, s, t);
    let flip = part.side.is_high() != run.side.is_high();
    [p, if flip { -d1 } else { d1 }, d2]
}

/// The runs: a side of the pentagon is two chart sides, kite 1's `T1` (its own parameter
/// the run's) and kite 2's `S1` (against it), joined at the middle of the polygon's side (u = 0),
/// between its two sheet corners; either part names it; the five sides are five runs; on the flat
/// start the side is straight through the join. A joined side is no side of the sheet. (A ring's
/// side, a closed run, is `a_ring_s_side_is_a_closed_run_fitted_round_its_loop`'s.)
#[test]
fn a_side_of_a_polygon_is_two_chart_sides_through_a_join() {
    let ts = TSpline::polygon_cage(5, [100.0, 80.0], 2, 3).unwrap();
    let run = ts.sheet_run(1, Side::T1).unwrap();
    assert_eq!((run.chart, run.side), (1, Side::T1));
    let parts: Vec<(usize, Side, bool)> = run
        .parts
        .iter()
        .map(|p| (p.chart, p.side, p.reversed))
        .collect();
    assert_eq!(parts, [(2, Side::S1, true), (1, Side::T1, false)]);
    assert_eq!(run.range(), [-2.0, 2.0]);
    assert_eq!(run.joins(), [0.0]);
    assert_eq!(run.ends, [(2, Side::T1), (1, Side::S1)]);
    assert_eq!(
        ts.sheet_run(2, Side::S1).unwrap(),
        run,
        "either part names the run"
    );
    assert_eq!(ts.run_lines(&run), [-2.0, -1.0, 0.0, 1.0, 2.0]);
    let at = |u: f64| ts.run_point(&run, u).unwrap();
    let off = at(0.0).dist((at(-2.0) + at(2.0)) * 0.5);
    assert!(off < 1e-12, "the join is {off} off the side's middle");
    let names: std::collections::BTreeSet<(usize, Side)> = ts
        .sheet_sides()
        .iter()
        .map(|s| {
            let r = ts.sheet_run(s.chart, s.side).unwrap();
            assert_eq!(r.parts.len(), 2);
            (r.chart, r.side)
        })
        .collect();
    assert_eq!(names.len(), 5);
    assert!(matches!(
        ts.sheet_run(1, Side::S0),
        Err(SplineError::Invalid(_))
    ));
    assert!(!run.closed && !run.meets_itself());
}

/// A ring of four charts round a hole, each on the lines `lines` along it (from 0 to 2) and three
/// spans deep, its points on the square ring of `super::super::tests::ring`, every point moved by a
/// seeded amount (up to 0.1 along x and y and ½ along z), weights 1.
fn ring_cage(seed: u64, lines: &[f64]) -> TSpline {
    let rows = [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0];
    let defs: Vec<crate::tspline::ChartDef> = (0..4).map(|_| tensor_def(lines, &rows)).collect();
    let joins: Vec<crate::tspline::Join> = (0..4)
        .map(|k| crate::tspline::Join {
            a: (k, Side::S1),
            b: ((k + 1) % 4, Side::S0),
        })
        .collect();
    let points: Vec<Vec<HPoint>> = defs
        .iter()
        .enumerate()
        .map(|(k, d)| {
            grid_points(d, |s, t| {
                // a point a join shares has one `a`, bit for bit (8 = 0 on the square's corner)
                let a = (k as f64 * 2.0 + s) / 8.0;
                let (x, y) = match (4.0 * a) as u32 {
                    0 => (8.0 * a - 1.0, -1.0),
                    1 => (1.0, 8.0 * (a - 0.25) - 1.0),
                    2 => (1.0 - 8.0 * (a - 0.5), 1.0),
                    _ => (-1.0, 1.0 - 8.0 * (a - 0.75)),
                };
                let r = 3.0 + t;
                HPoint::weighted(Vec3::new(r * x, r * y, 0.5 * t * t), 1.0)
            })
        })
        .collect();
    let ts = TSpline::from_chart_points([3, 3], &defs, &joins, &points).unwrap();
    let mut rng = Lcg(seed);
    let ctrl: Vec<HPoint> = ts
        .homogeneous()
        .iter()
        .map(|h| {
            let p = h.project().unwrap();
            let by = Vec3::new(
                0.2 * (rng.unit() - 0.5),
                0.2 * (rng.unit() - 0.5),
                rng.unit() - 0.5,
            );
            HPoint::weighted(p + by, 1.0)
        })
        .collect();
    TSpline::from_charts([3, 3], &ts.chart_defs(), ts.joins(), ctrl).unwrap()
}

/// Closed runs and stops. A ring's inner side, named
/// by any chart's part, is one closed run: named by chart 0, its four parts from chart 0's start
/// (the anchor, u = 0) round to it again (u = 8), joined at 2, 4 and 6, its ends the anchor's two
/// joined sides. The rule adds nothing (the band holds on every part, the run closing on
/// itself), and its stations are its eight knots, the anchor once. Fitted at G0, G1 and G2 to
/// another ring's jets, it meets them at every station and at the anchor read on its last chart
/// (u = 8), locking its eight columns' frame and edge rows (and first inner row at G2), and its free
/// row closes at the anchor. All of it on uniform knots and on knots of two spacings (each chart's
/// lines at 0, ½ and 2), where the periodic interpolation is unique too (the `loops` notes). Stops:
/// chart 2's corner at the join (s₀, t₀) is u = 4, its line 1 is u = 4 + its value; a stop on a
/// joined side, on a missing chart, or behind the one before is refused.
#[test]
fn a_ring_s_side_is_a_closed_run_fitted_round_its_loop() {
    for lines in [[0.0, 1.0, 2.0], [0.0, 0.5, 2.0]] {
        let target = ring_cage(71, &lines);
        let start = ring_cage(72, &lines);
        let run = start.sheet_run(2, Side::T0).unwrap();
        assert!(run.closed && !run.meets_itself());
        assert_eq!((run.chart, run.side), (0, Side::T0));
        let parts: Vec<usize> = run.parts.iter().map(|p| p.chart).collect();
        assert_eq!(parts, [0, 1, 2, 3]);
        assert!(run.parts.iter().all(|p| p.side == Side::T0 && !p.reversed));
        assert_eq!(run.range(), [0.0, 8.0]);
        assert_eq!(run.joins(), [2.0, 4.0, 6.0]);
        assert_eq!(run.ends, [(0, Side::S0), (3, Side::S1)]);
        let (ruled, report) = start.attach_rule_report(&[(1, Side::T0, 2)]).unwrap();
        assert_eq!(ruled, start, "{lines:?}: the band holds round the loop");
        assert_eq!(report, crate::tspline::SplitReport::default());
        let stations = start.side_stations_on(0, Side::T0).unwrap();
        let knots: Vec<f64> = (0..4)
            .flat_map(|k| [2.0 * f64::from(k) + lines[0], 2.0 * f64::from(k) + lines[1]])
            .collect();
        assert_eq!(stations, knots, "{lines:?}: the knots, the anchor once");
        let mut at: Vec<f64> = stations.clone();
        at.push(8.0);
        let jets: Vec<[[f64; 3]; 3]> = stations
            .iter()
            .map(|&u| run_jet(&target, &run, u).map(Into::into))
            .collect();
        let anchor = run_jet(&target, &run, 0.0);
        for order in 0..=2 {
            let fit = start.fit_sides_on(&[(0, Side::T0, order, &jets)]).unwrap();
            assert_eq!(fit.weights(), start.weights());
            for &u in &at {
                let want = if u == 8.0 {
                    anchor
                } else {
                    run_jet(&target, &run, u)
                };
                let got = run_jet(&fit, &run, u);
                for (j, (g, w)) in got.iter().zip(&want).enumerate().take(order + 1) {
                    let off = g.dist(*w);
                    assert!(
                        off < 1e-8,
                        "{lines:?}, G{order} at {u}: derivative {j} is {off} off"
                    );
                }
            }
            let rows = if order == 2 { 3 } else { 2 };
            let locked = fit.locked_on(&[(3, Side::T0, order)]);
            assert_eq!(locked.iter().filter(|&&f| f).count(), rows * 8, "G{order}");
            let free = fit
                .free_direction_on(0, Side::T0, order.max(1), 8.0)
                .unwrap();
            let again = fit
                .free_direction_on(0, Side::T0, order.max(1), 0.0)
                .unwrap();
            let gap: f64 = free.iter().zip(&again).map(|(a, b)| (a - b).abs()).sum();
            assert!(gap < 1e-9, "the free row closes at the anchor: {gap}");
        }
        let stop = |chart: usize, pin: StopPin| Stop { chart, pin };
        assert_eq!(
            start
                .run_stops(
                    &run,
                    &[
                        stop(2, StopPin::Corner(0)),
                        stop(2, StopPin::Line(Side::T0, 1))
                    ]
                )
                .unwrap(),
            [4.0, 4.0 + lines[1]]
        );
        for bad in [
            vec![stop(2, StopPin::Line(Side::S0, 1))],
            vec![stop(7, StopPin::Corner(0))],
            vec![stop(2, StopPin::Corner(4))],
            vec![stop(3, StopPin::Corner(0)), stop(2, StopPin::Corner(0))],
        ] {
            assert!(
                matches!(start.run_stops(&run, &bad), Err(SplineError::Invalid(_))),
                "{bad:?}"
            );
        }
    }
}

/// The band: on triangles and pentagons with the star point 2 and 3 squares from
/// the side, the cage keeps the band along the whole side, across its join (read on every chart's
/// extended chart): the rule adds nothing, closes nothing and splits no ring. Chart 0's
/// side names its run on an atlas too. (A split square at the side, which this test refused before
/// refinement across charts was built, is `the_rule_refines_a_polygon_side_across_its_join`'s.)
#[test]
fn a_polygon_side_keeps_the_band_across_its_join() {
    for (n, spans) in [(3, 2), (5, 2), (3, 3), (5, 3)] {
        let ts = polygon(n, spans, 41);
        let (ruled, report) = ts.attach_rule_report(&[(1, Side::T1, 2)]).unwrap();
        assert_eq!(ruled, ts, "n {n}, {spans} spans: nothing is added");
        assert_eq!(report, crate::tspline::SplitReport::default());
        // one station per function of the run: 2 spans of 2 parts, the cubic's padding
        let stations = ts.side_stations_on(1, Side::T1).unwrap();
        assert_eq!(stations.len(), 2 * spans + 3, "n {n}, {spans} spans");
        assert_eq!(ts.attach_rule(&[(Side::T1, 1)]).unwrap(), ts);
    }
}

/// The fit: a polygon side fitted at G0, G1 and G2 to another polygon's jets along its whole
/// run meets them at every station, on both charts and at the join, its weights kept; it locks
/// its frame and edge rows (and its first inner row at G2) on both charts, the join's points once.
#[test]
fn fits_along_a_polygon_side_meet_their_jets_on_both_charts() {
    for (n, spans) in [(5, 2), (3, 3)] {
        let target = polygon(n, spans, 51);
        let start = polygon(n, spans, 52);
        let run = start.sheet_run(1, Side::T1).unwrap();
        let stations = start.side_stations_on(1, Side::T1).unwrap();
        let jets: Vec<[[f64; 3]; 3]> = stations
            .iter()
            .map(|&u| run_jet(&target, &run, u).map(Into::into))
            .collect();
        for order in 0..=2 {
            let fit = start.fit_sides_on(&[(1, Side::T1, order, &jets)]).unwrap();
            assert_eq!(fit.weights(), start.weights());
            for (&u, want) in stations.iter().zip(&jets) {
                let got = run_jet(&fit, &run, u);
                for (j, (g, w)) in got.iter().zip(want).enumerate().take(order + 1) {
                    let off = g.dist(Vec3::from(*w));
                    assert!(
                        off < 1e-8,
                        "n {n}, G{order} at {u}: derivative {j} is {off} off"
                    );
                }
            }
            let rows = if order == 2 { 3 } else { 2 };
            let locked = fit.locked_on(&[(2, Side::S1, order)]);
            assert_eq!(
                locked.iter().filter(|&&f| f).count(),
                rows * (2 * spans + 3),
                "n {n}, G{order}"
            );
        }
    }
}

/// The faces: two sides of a pentagon meeting at its vertex 2 (a corner of kite 1), one of
/// them split at a point in each of its two charts. Every chart is cut into its pieces: kite 1
/// has the corner face and two strips, kite 2 its strip in two; every piece is the sheet; the two
/// strips of the first side meet along the join as one surface; and keyed with the star faces,
/// every edge has two faces but those on the sheet's side.
#[test]
fn a_polygon_side_is_cut_chart_by_chart_and_its_faces_pair_across_the_join() {
    let ts = polygon(5, 3, 61);
    let sides = [(1, Side::T1, 1), (1, Side::S1, 2)];
    let (ts, _) = ts.attach_rule_report(&sides).unwrap();
    let pieces = ts
        .attached_pieces_on(
            &sides,
            &[((1, Side::T1), vec![1.3]), ((2, Side::S1), vec![0.7])],
        )
        .unwrap();
    assert_eq!(pieces.len(), 5);
    let one = &pieces[1];
    assert_eq!(one.corners.len(), 1);
    assert_eq!(one.corners[0].0, [Side::S1, Side::T1]);
    let strips = |p: &ChartPieces, side: Side| {
        p.strips
            .iter()
            .find(|(s, _)| *s == side)
            .map_or(0, |(_, l)| l.len())
    };
    assert_eq!(strips(one, Side::T1), 2, "kite 1: T1 split at s = 1.3");
    assert_eq!(
        strips(one, Side::S1),
        1,
        "kite 1: S1 whole, up to the corner"
    );
    assert_eq!(
        strips(&pieces[2], Side::S1),
        2,
        "kite 2: S1 split at t = 0.7"
    );
    assert_eq!(
        strips(&pieces[0], Side::T1),
        1,
        "kite 0: the second side's other part"
    );
    assert_eq!(pieces[3].strips.len() + pieces[4].strips.len(), 0);
    let all = |p: &ChartPieces| -> Vec<Piece> {
        p.core
            .iter()
            .chain(p.strips.iter().flat_map(|(_, l)| l))
            .chain(p.corners.iter().flat_map(|(_, l)| l))
            .cloned()
            .collect()
    };
    for cp in &pieces {
        for p in all(cp) {
            let [[a, b], [c, d]] = p.rect;
            for i in 0..=4 {
                for j in 0..=4 {
                    let s = a + (b - a) * f64::from(i) / 4.0;
                    let t = c + (d - c) * f64::from(j) / 4.0;
                    let off = piece_at(&p, s, t).dist(ts.eval_in(cp.chart, s, t).unwrap());
                    assert!(
                        off < 1e-9,
                        "chart {} {:?} at ({s}, {t}) is {off} off",
                        cp.chart,
                        p.rect
                    );
                }
            }
        }
    }
    // kite 1's T1 strip from the join (s = 0) and kite 2's S1 strip from the join (t = 0): the
    // join is kite 1's s = 0 and kite 2's t = 0, both running out from the star point
    let near = |p: &ChartPieces, side: Side, lo: usize| -> Piece {
        let (_, list) = p.strips.iter().find(|(s, _)| *s == side).unwrap();
        list.iter().find(|q| q.rect[lo][0] == 0.0).cloned().unwrap()
    };
    let (a, b) = (near(one, Side::T1, 0), near(&pieces[2], Side::S1, 1));
    for j in 0..=8 {
        let d = 2.0 + f64::from(j) / 8.0;
        let off = piece_at(&a, 0.0, d).dist(piece_at(&b, d, 0.0));
        assert!(off < 1e-9, "the strips part by {off} at depth {d}");
    }
    let mut faces = Vec::new();
    for cp in &pieces {
        for p in all(cp) {
            let n = &p.surface;
            let surface =
                NurbsSurface::from_homogeneous(n.degree, n.knots.clone(), n.ctrl.clone()).unwrap();
            faces.push((
                cp.chart,
                Unkeyed {
                    surface,
                    sheet: p.rect,
                    cut: SideCut::Iso,
                    rounding: None,
                },
            ));
        }
    }
    let count = faces.len();
    let keyed = ts.keyed_chart_faces(faces).unwrap();
    assert_eq!(keyed.len(), count + 5, "the star faces come after");
    let side: Vec<u32> = ts
        .sheet_sides()
        .iter()
        .flat_map(|s| s.points.iter().map(|&p| p as u32))
        .collect();
    super::super::tests::assert_faces_pair(&keyed, ts.homogeneous().len(), &side);
}

/// Beside a star point: G2 on a side with the star point 2 and 3 squares from it, on triangles and
/// pentagons. The cage keeps the band; the fit moves the locked rows; no strip meets a star square
/// in an area (rule (Z)); and at 2 squares the rows the fit moved are inputs of Fan and Peters'
/// faces: the star faces of the fitted cage are not the unfitted cage's.
#[test]
fn a_g2_side_near_a_star_point_keeps_the_band_and_feeds_the_star_faces() {
    for n in [3, 5] {
        for spans in [2, 3] {
            let ts = polygon(n, spans, 71);
            let sides = [(1, Side::T1, 2)];
            let (ruled, _) = ts.attach_rule_report(&sides).unwrap();
            let run = ruled.sheet_run(1, Side::T1).unwrap();
            let target = polygon(n, spans, 72);
            let jets: Vec<[[f64; 3]; 3]> = ruled
                .side_stations_on(1, Side::T1)
                .unwrap()
                .iter()
                .map(|&u| run_jet(&target, &run, u).map(Into::into))
                .collect();
            let fit = ruled.fit_sides_on(&[(1, Side::T1, 2, &jets)]).unwrap();
            let pieces = fit.attached_pieces_on(&sides, &[]).unwrap();
            let stars: Vec<(usize, [[f64; 2]; 2])> = fit
                .atlas
                .as_ref()
                .unwrap()
                .star
                .squares
                .iter()
                .map(|q| (q.chart, q.rect))
                .collect();
            for cp in &pieces {
                for (_, list) in &cp.strips {
                    for p in list {
                        let [[a, b], [c, d]] = p.rect;
                        assert!(
                            !stars.iter().any(|&(k, [[x0, x1], [y0, y1]])| k == cp.chart
                                && a < x1
                                && x0 < b
                                && c < y1
                                && y0 < d),
                            "n {n}, {spans} spans: a strip over a star square"
                        );
                    }
                }
            }
            let star_faces = |t: &TSpline| -> Vec<NurbsSurface> {
                let faces = t.sheet_faces().unwrap();
                faces[faces.len() - n..]
                    .iter()
                    .map(|f| f.surface.clone())
                    .collect()
            };
            if spans == 2 {
                assert_ne!(
                    star_faces(&fit),
                    star_faces(&ruled),
                    "n {n}: the locked rows feed the star faces"
                );
            }

            // A thin band of half the first cell: its lines lie 1½ to 2 squares from the star point
            // at 2 squares (2½ to 3 at 3), inside its rings' reach of 3 squares, so it does not fit
            // the grid. With the star point's rings split, as the user rounds it, it does: the lines
            // keep the surface, and the fit, whose rows lie in the band, more than one (halved) ring
            // square from the star point, meets its jets and does not feed the star faces.
            let bands = [(1, Side::T1, 2, BAND_MOST)];
            assert_eq!(ruled.banded_on(&sides, &bands).unwrap(), None);
            assert_eq!(ruled.bands_fitting(&sides, &bands).unwrap(), []);
            let (round, split) = ts.split_squares_report(&[(0, [0.5, 0.5])]).unwrap();
            assert_eq!(split.round_star.len(), 1, "n {n}, {spans} spans");
            let (saved, report) = round.attach_rule_report(&sides).unwrap();
            assert!(
                report.round_star.is_empty() && report.closed.is_empty(),
                "n {n}, {spans} spans: {report:?}"
            );
            assert_eq!(saved.bands_fitting(&sides, &bands).unwrap(), bands);
            let banded = saved.banded_on(&sides, &bands).unwrap().unwrap();
            same_surface(&saved, &banded);
            let run = banded.sheet_run(1, Side::T1).unwrap();
            let stations = banded.side_stations_on(1, Side::T1).unwrap();
            let jets: Vec<[[f64; 3]; 3]> = stations
                .iter()
                .map(|&u| run_jet(&target, &run, u).map(Into::into))
                .collect();
            let fit = banded.fit_sides_on(&[(1, Side::T1, 2, &jets)]).unwrap();
            for (&u, want) in stations.iter().zip(&jets) {
                for (j, (g, w)) in run_jet(&fit, &run, u).iter().zip(want).enumerate() {
                    let off = g.dist(Vec3::from(*w));
                    assert!(
                        off < 1e-8,
                        "n {n}, {spans} spans, at {u}: derivative {j} is {off} off"
                    );
                }
            }
            assert_eq!(
                star_faces(&fit),
                star_faces(&banded),
                "n {n}, {spans} spans: the band's rows reach the star faces"
            );
        }
    }
}

/// Two charts with a quarter-turned join (test fixture): chart 0 on lines −1 … 3 each way, its side
/// `S1` joined to chart 1's `T0`; chart 1 turned a quarter, its `s` on 10 … 14 (carried from chart
/// 0's `t` through the join, the two running opposite ways: chart 1's `s = 13 − t`) and its `t` on
/// 50 … 53. Chart 0's point at `(s, t)` is `(s, t, z(s, t))`, chart 1's at `(s, t)` is
/// `(3 + (t − 50), 13 − s, z)`, with `z = bump · x y`: the shared points are one. Chart 0's side
/// `T0` (low, along `s`) runs on through the join as chart 1's `S1` (high, along `t`): a run of a
/// low part and a high part, whose strips' values across differ (`t ∈ [0, 1]`, `s ∈ [12, 13]`).
fn turned(bump: f64) -> TSpline {
    let a = tensor_def(&[-1.0, 0.0, 1.0, 2.0, 3.0], &[-1.0, 0.0, 1.0, 2.0, 3.0]);
    let b = tensor_def(&[10.0, 11.0, 12.0, 13.0, 14.0], &[50.0, 51.0, 52.0, 53.0]);
    let at = |x: f64, y: f64| HPoint::weighted(Vec3::new(x, y, bump * x * y), 1.0);
    let points = [
        grid_points(&a, at),
        grid_points(&b, |s, t| at(3.0 + (t - 50.0), 13.0 - s)),
    ];
    let join = crate::tspline::Join {
        a: (0, Side::S1),
        b: (1, Side::T0),
    };
    TSpline::from_chart_points([3, 3], &[a, b], &[join], &points).unwrap()
}

/// A chart with every line complete on the given lines, every value saved.
fn tensor_def(s: &[f64], t: &[f64]) -> crate::tspline::ChartDef {
    let (ns, nt) = (s.len(), t.len());
    let mut segments: Vec<crate::tspline::Segment> = (0..ns)
        .map(|i| crate::tspline::Segment::Column {
            i,
            j0: 0,
            j1: nt - 1,
        })
        .collect();
    segments.extend((0..nt).map(|j| crate::tspline::Segment::Row {
        j,
        i0: 0,
        i1: ns - 1,
    }));
    crate::tspline::ChartDef {
        s: s.iter().map(|&v| Some(v)).collect(),
        t: t.iter().map(|&v| Some(v)).collect(),
        segments,
    }
}

/// A full-tensor chart's points in its vertex order (row by row), `at(s, t)` each.
fn grid_points(def: &crate::tspline::ChartDef, at: impl Fn(f64, f64) -> HPoint) -> Vec<HPoint> {
    let mut out = Vec::new();
    for t in def.t.iter().flatten() {
        for s in def.s.iter().flatten() {
            out.push(at(*s, *t));
        }
    }
    out
}

/// A run from a low side into a high side through a quarter-turned join: either part names it
/// (chart 0's `T0`); chart 1's part runs with its own `t`, from 50 at the join (u = 3); the cage
/// keeps the band; and fits at G1 and G2 to another such cage's jets meet them at every station,
/// on both charts, where chart 1's first derivative across is read the other way round (the fit's
/// flip, the `run` module notes).
#[test]
fn a_run_from_a_low_side_into_a_high_side_fits_its_jets() {
    let ts = turned(0.01);
    let target = turned(0.05);
    let run = ts.sheet_run(1, Side::S1).unwrap();
    assert_eq!((run.chart, run.side), (0, Side::T0));
    let parts: Vec<(usize, Side, bool)> = run
        .parts
        .iter()
        .map(|p| (p.chart, p.side, p.reversed))
        .collect();
    assert_eq!(parts, [(0, Side::T0, false), (1, Side::S1, false)]);
    assert_eq!(run.range(), [0.0, 5.0]);
    assert_eq!(run.joins(), [3.0]);
    let (ruled, _) = ts.attach_rule_report(&[(0, Side::T0, 2)]).unwrap();
    assert_eq!(ruled, ts);
    let stations = ts.side_stations_on(0, Side::T0).unwrap();
    let jets: Vec<[[f64; 3]; 3]> = stations
        .iter()
        .map(|&u| run_jet(&target, &run, u).map(Into::into))
        .collect();
    for order in [1, 2] {
        let fit = ts.fit_sides_on(&[(0, Side::T0, order, &jets)]).unwrap();
        for (&u, want) in stations.iter().zip(&jets) {
            let got = run_jet(&fit, &run, u);
            for (j, (g, w)) in got.iter().zip(want).enumerate().take(order + 1) {
                let off = g.dist(Vec3::from(*w));
                assert!(off < 1e-8, "G{order} at {u}: derivative {j} is {off} off");
            }
        }
    }
}

/// The spacing of attached sides through a join: two charts stacked, the lower one a single square
/// deep, its
/// side `T0` and the upper one's `T1` attached; one line (the join, `t = 1`) lies between their edge
/// rows (`t = 0` and `t = 2`). At G2 and G1 the locked rows are apart (`d_a + d_b = 1 ≤ 1`), and the
/// rule adds nothing. At G2 and G2 they would share the join's points (`2 > 1`): the rule walks
/// across from the lower edge row to the upper, finds the spans `[0, 1]` (lower chart) and `[1, 2]`
/// (upper), and adds the one missing line to the first of the two equally long, at its middle
/// `t = ½` of the lower chart, by knot insertion: the surface stays, and the locked rows are apart.
/// (This test expected a refusal before refinement across charts was built.)
#[test]
fn opposite_sides_of_two_charts_keep_their_locked_rows_apart_through_the_join() {
    let lines = [-1.0, 0.0, 1.0, 2.0, 3.0];
    let low = tensor_def(&lines, &[-1.0, 0.0, 1.0]);
    let high = tensor_def(&lines, &[1.0, 2.0, 3.0]);
    let at = |s: f64, t: f64| HPoint::weighted(Vec3::new(s, t, 0.1 * s * t), 1.0);
    let points = [grid_points(&low, at), grid_points(&high, at)];
    let join = crate::tspline::Join {
        a: (0, Side::T1),
        b: (1, Side::T0),
    };
    let ts = TSpline::from_chart_points([3, 3], &[low, high], &[join], &points).unwrap();
    let (one, _) = ts
        .attach_rule_report(&[(0, Side::T0, 2), (1, Side::T1, 1)])
        .unwrap();
    assert_eq!(one, ts);
    let (two, _) = ts
        .attach_rule_report(&[(0, Side::T0, 2), (1, Side::T1, 2)])
        .unwrap();
    assert_eq!(
        two.chart_mesh(0).unwrap().t_knots(),
        [-1.0, 0.0, 0.5, 1.0],
        "the spacing cut halves the lower chart's span"
    );
    same_surface(&ts, &two);
}

/// Two atlases' surfaces agree, chart by chart (their domains the same): on a 9 × 9 grid of each
/// chart's domain, on 31 points off that grid (the golden-ratio sequence, so no point falls on a
/// line), and inside every star square of either at `d/3` and `2d/3` from its corner, both ways
/// (after a ring split the grid alone meets the star squares only on their sides). Asserted below
/// 10⁻⁹, a test bound well above the rounding of the knot insertion and of the two evaluations at
/// these sizes.
fn same_surface(a: &TSpline, b: &TSpline) {
    let golden = 0.618_033_988_749_894_9_f64;
    for c in 0..a.chart_count() {
        let domain = a.chart_domain(c).unwrap();
        assert_eq!(b.chart_domain(c).unwrap(), domain, "chart {c}");
        let [[s0, s1], [t0, t1]] = domain;
        let mut at: Vec<(f64, f64)> = Vec::new();
        for i in 0..=8 {
            for j in 0..=8 {
                at.push((
                    s0 + (s1 - s0) * f64::from(i) / 8.0,
                    t0 + (t1 - t0) * f64::from(j) / 8.0,
                ));
            }
        }
        for k in 1..=31 {
            let (u, v) = (
                (f64::from(k) * golden).fract(),
                (f64::from(k) * golden * golden).fract(),
            );
            at.push((s0 + (s1 - s0) * u, t0 + (t1 - t0) * v));
        }
        for ts in [a, b] {
            for q in &ts.atlas.as_ref().unwrap().star.squares {
                if q.chart != c {
                    continue;
                }
                let [[x0, x1], [y0, y1]] = q.rect;
                for fx in [1.0 / 3.0, 2.0 / 3.0] {
                    for fy in [1.0 / 3.0, 2.0 / 3.0] {
                        at.push((x0 + (x1 - x0) * fx, y0 + (y1 - y0) * fy));
                    }
                }
            }
        }
        for (s, t) in at {
            let off = a
                .eval_in(c, s, t)
                .unwrap()
                .dist(b.eval_in(c, s, t).unwrap());
            assert!(off < 1e-9, "chart {c} at ({s}, {t}) moved by {off}");
        }
    }
}

/// [`TSpline::refine_report`] with what the tests check besides: the rounds it took and how far
/// the charts' copies differ on a point shared through a join (asserted below 10⁻⁹, the same test
/// bound as [`same_surface`]'s).
fn refine_traced(ts: &TSpline, cuts: &[(usize, Cut)]) -> (TSpline, Vec<usize>, usize) {
    let mut work = 0;
    let ((out, _, refs), trace) = ts.refine_traced(cuts, &mut work).unwrap();
    assert!(
        trace.spread < 1e-9,
        "two charts' copies give a shared point {} apart",
        trace.spread
    );
    let stars = refs
        .iter()
        .filter_map(|&(c, corner)| out.point_at_corner(c, corner))
        .collect();
    (out, stars, trace.rounds)
}

/// M3c: a pentagon of 4 spans with the square at its vertex 2 split (the corner of kite 1's sides
/// `S1` and `T1`). The split leaves short lines next to the side: the rule closes the cage, then
/// cuts the short rows across the whole run and the columns out to the frame by knot insertion,
/// carrying them across the join into kite 2, at G0, G1 and G2. Lines are added, no ring is split
/// (the split square is 3.5 squares from the star point, outside its rings), the surface is the
/// closed cage's at every chart and on the star squares, the rule then finds nothing more to do,
/// and the sheet's faces pair.
#[test]
fn the_rule_refines_a_polygon_side_across_its_join() {
    let split = polygon(5, 4, 43)
        .split_squares_in(&[(1, [3.5, 3.5])])
        .unwrap();
    let (closed, _) = split.closed_to_suitable().unwrap();
    for order in 0..=2 {
        let sides = [(1, Side::T1, order)];
        let (ruled, report) = split.attach_rule_report(&sides).unwrap();
        assert!(report.round_star.is_empty(), "G{order}: no ring split");
        assert!(
            ruled.homogeneous().len() > closed.homogeneous().len(),
            "G{order}: the rule adds lines"
        );
        same_surface(&closed, &ruled);
        assert_eq!(ruled.attach_rule_report(&sides).unwrap().0, ruled);
        let pieces = ruled.attached_pieces_on(&sides, &[]).unwrap();
        let mut faces = Vec::new();
        for cp in &pieces {
            for p in cp
                .core
                .iter()
                .chain(cp.strips.iter().flat_map(|(_, l)| l))
                .chain(cp.corners.iter().flat_map(|(_, l)| l))
            {
                let n = &p.surface;
                let surface =
                    NurbsSurface::from_homogeneous(n.degree, n.knots.clone(), n.ctrl.clone())
                        .unwrap();
                faces.push((
                    cp.chart,
                    Unkeyed {
                        surface,
                        sheet: p.rect,
                        cut: SideCut::Iso,
                        rounding: None,
                    },
                ));
            }
        }
        let keyed = ruled.keyed_chart_faces(faces).unwrap();
        let side: Vec<u32> = ruled
            .sheet_sides()
            .iter()
            .flat_map(|s| s.points.iter().map(|&p| p as u32))
            .collect();
        super::super::tests::assert_faces_pair(&keyed, ruled.homogeneous().len(), &side);
    }
}

/// Ring splits a refinement's cut asks for: a row at `t = 2.5` across kite 1 of a 4-span pentagon
/// crosses the squares round the star point (its rings reach 3 squares). The least `k ≥ 1` with
/// `2.5 ≥ 3/2^k` is 1, so the rings are split once first (an edit, reported once in `round_star`,
/// the star point as numbered in the result), and the cut then passes outside the new rings (which
/// reach 1.5): the result is the ring-split cage's surface with the line in.
#[test]
fn a_cut_across_a_cluster_splits_the_rings_first() {
    let ts = polygon(5, 4, 81);
    let (ringed, rings) = ts.split_squares_report(&[(1, [0.5, 0.5])]).unwrap();
    assert_eq!(rings.round_star.len(), 1);
    let cut = Cut::T {
        t: 2.5,
        s0: 0.0,
        s1: 5.0,
    };
    let (refined, round_star, _) = refine_traced(&ts, &[(1, cut)]);
    assert_eq!(round_star.len(), 1, "one ring split, reported");
    let star = refined.star_points()[0].point;
    assert_eq!(round_star, [star]);
    let (_, report) = ts.refine_report(&[(1, cut)]).unwrap();
    assert_eq!(report.round_star, [star]);
    assert!(refined.chart_mesh(1).unwrap().t_knots().contains(&2.5));
    same_surface(&ringed, &refined);
}

/// Close opposite sides: a hexagon's two opposite sides (kite 0's `T1` with kite 1's `S1`, and kite
/// 3's
/// `T1` with kite 4's `S1`) attached at G2 and G2 across its star point. The star point stands 2
/// squares from each side, so at least 4 lines lie between the two edge rows, more
/// than the 2 the locked rows need: no spacing cut is made, and the rule adds nothing.
#[test]
fn opposite_sides_round_a_star_point_need_no_spacing_cut() {
    let ts = polygon(6, 2, 91);
    let (ruled, report) = ts
        .attach_rule_report(&[(0, Side::T1, 2), (3, Side::T1, 2)])
        .unwrap();
    assert_eq!(ruled, ts);
    assert_eq!(report, crate::tspline::SplitReport::default());
}

/// Cuts a refinement does not take: a line in the frame band (it would move the sheet's side, as
/// [`TSpline::refine`] refuses on one chart), one outside the domain, and one of a chart that is not
/// there.
#[test]
fn a_cut_outside_a_chart_s_domain_is_refused() {
    let ts = turned(0.01);
    let frame = Cut::S {
        s: -0.5,
        t0: 0.0,
        t1: 2.0,
    };
    let outside = Cut::S {
        s: 10.0,
        t0: 0.0,
        t1: 2.0,
    };
    let inside = Cut::S {
        s: 1.5,
        t0: 0.0,
        t1: 2.0,
    };
    for (c, cut) in [(0, frame), (0, outside), (7, inside)] {
        let r = ts.refine_report(&[(c, cut)]);
        assert!(
            matches!(r, Err(SplineError::Invalid(_))),
            "{c} {cut:?}: {r:?}"
        );
    }
}

/// [`turned`] with chart 0's column `s = 1` only from `t = 1` up (a T-junction at `(1, 1)`), its
/// points in its mesh's vertex order.
fn turned_with_a_t_junction(bump: f64) -> TSpline {
    let lines = [-1.0, 0.0, 1.0, 2.0, 3.0];
    let mut a = tensor_def(&lines, &lines);
    for seg in &mut a.segments {
        if let crate::tspline::Segment::Column { i: 2, j0, .. } = seg {
            *j0 = 2;
        }
    }
    let b = tensor_def(&[10.0, 11.0, 12.0, 13.0, 14.0], &[50.0, 51.0, 52.0, 53.0]);
    let at = |x: f64, y: f64| HPoint::weighted(Vec3::new(x, y, bump * x * y), 1.0);
    let points = [
        mesh_points(&a, at),
        mesh_points(&b, |s, t| at(3.0 + (t - 50.0), 13.0 - s)),
    ];
    let join = crate::tspline::Join {
        a: (0, Side::S1),
        b: (1, Side::T0),
    };
    TSpline::from_chart_points([3, 3], &[a, b], &[join], &points).unwrap()
}

/// A chart's points, `at(s, t)` each, in its mesh's vertex order.
fn mesh_points(def: &crate::tspline::ChartDef, at: impl Fn(f64, f64) -> HPoint) -> Vec<HPoint> {
    let s: Vec<f64> = def.s.iter().flatten().copied().collect();
    let t: Vec<f64> = def.t.iter().flatten().copied().collect();
    let mesh = TMesh::from_segments(s, t, &def.segments).unwrap();
    (0..mesh.vertices().len())
        .map(|k| {
            let (s, t) = mesh.vertex_param(k).unwrap();
            at(s, t)
        })
        .collect()
}

/// The faces a refinement's records split besides its cuts (the `cage` module's `refine_atlas`
/// notes): chart 0's column `s = 1` ends at `t = 1`, its function there having the knots `(−1, 0, 1,
/// 2, 3)` down and up the column's line. A row cut at `t = ½` across chart 0 (carried on across the
/// turned join into chart 1 as its column `s = 12.5`) splits that function into one anchored at
/// `(1, ½)`, where the column is not: the records grow the copy by that face's split, the edge is
/// taken back to chart 0 as a cut, and a second round makes the surface's points. More than one
/// round runs, the surface stays in both charts, and the charts agree on their shared points.
#[test]
fn a_refinement_splits_the_faces_its_records_need() {
    let ts = turned_with_a_t_junction(0.02);
    assert!(ts.is_analysis_suitable());
    let cut = Cut::T {
        t: 0.5,
        s0: -1.0,
        s1: 3.0,
    };
    let (refined, round_star, rounds) = refine_traced(&ts, &[(0, cut)]);
    assert!(round_star.is_empty());
    assert!(
        rounds > 1,
        "the records asked for a face split: {rounds} rounds"
    );
    let mesh = refined.chart_mesh(0).unwrap();
    let column = mesh.s_knots().iter().position(|&v| v == 1.0).unwrap();
    let row = mesh.t_knots().iter().position(|&v| v == 0.5).unwrap();
    assert!(
        mesh.vertex_at(column, row).is_some(),
        "the face at (1, ½) is split"
    );
    assert!(refined.chart_mesh(1).unwrap().s_knots().contains(&12.5));
    same_surface(&ts, &refined);
}

/// A refinement whose closure must carry a line into a star point's rings (finding 3 of the M3c
/// review). A 4-span pentagon ring-split once: kite 1's spacing next to the star point is `d = ½`,
/// its rings are the squares whose middles lie within `3d = 1.5` of it, and its lines `s, t = ½, 1,
/// 1½` run across the whole split region `[0, 2]²`. Two cuts, each outside the rings:
/// - a row `t = 1¼` from `s = 1½` out to the frame: `cut_in` stops it at the column `s = 1½`, which
///   crosses it, so it ends in the T-junction `(1½, 1¼)`, its edge to the left missing;
/// - a column `s = 1¼` from `t = 1½` up: it ends in the T-junction `(1¼, 1½)`, its edge below
///   missing.
///
/// Neither cut's edges lie inside a ring square (their squares' middles are 1.75 from the star point
/// one way), so the cuts ask for no ring split. But for a cubic each T-junction's extension runs
/// 2 faces on in the missing edge's direction: the row's covers `s ∈ [½, 2]` at `t = 1¼` and the
/// column's `t ∈ [½, 2]` at `s = 1¼`, so they meet at `(1¼, 1¼)` and the cage is not
/// analysis-suitable. The closure closes it by carrying one of the two new T-junctions' lines
/// across its face, which is the square `[1, 1½]²` either way, whose middle `(1¼, 1¼)` lies within
/// 1.5 of the star point: a ring square. So the closure stops for a ring split: the line at `x =
/// 1¼` clears the
/// rings after the least `k ≥ 1` with `1¼ ≥ 1.5/2^k` (`k = 1`). That ring split is made on the cage
/// before the cuts and the round starts again; the rings then reach `0.75`, and no line at
/// `s = 1¼` or `t = 1¼` can enter them, so nothing further splits them. The report names the star
/// point once, its spacing halves to `¼`, and the result is the twice ring-split cage's surface with
/// the cuts in.
#[test]
fn a_refinement_whose_closure_reaches_the_rings_splits_them_first() {
    let ts = polygon(5, 4, 83);
    let (ringed, _) = ts.split_squares_report(&[(1, [0.5, 0.5])]).unwrap();
    let cuts = [
        (
            1,
            Cut::T {
                t: 1.25,
                s0: 1.5,
                s1: 5.0,
            },
        ),
        (
            1,
            Cut::S {
                s: 1.25,
                t0: 1.5,
                t1: 5.0,
            },
        ),
    ];
    let (refined, round_star, _) = refine_traced(&ringed, &cuts);
    let star = refined.star_points()[0];
    assert_eq!(
        round_star,
        [star.point],
        "one ring split, naming the star point"
    );
    let before = ringed.star_points()[0].spacing;
    assert_eq!(star.spacing, before / 2.0, "the spacing halves");
    let (twice, _) = ringed.split_squares_report(&[(1, [0.25, 0.25])]).unwrap();
    assert_eq!(twice.star_points()[0].spacing, star.spacing);
    same_surface(&twice, &refined);
    let mesh = refined.chart_mesh(1).unwrap();
    assert!(mesh.t_knots().contains(&1.25) && mesh.s_knots().contains(&1.25));
}

/// The work limit counts every ring split a refinement makes, not its rounds alone. A line at
/// t = 0.1 beside the star point of a pentagon whose squares are 1 wide lies inside its rings, two
/// squares deep, until the spacing has been halved to 1/32 (2/32 < 0.1 < 2/16), so one round makes
/// five splits. The count is at least the grid points of each of those cages; with less left than
/// that the refinement is refused, saying so, and with just enough it is made.
#[test]
fn every_ring_split_counts_against_the_work_limit() {
    let ts = polygon(5, 4, 83);
    let cuts = [(
        1,
        Cut::T {
            t: 0.1,
            s0: 1.5,
            s1: 4.0,
        },
    )];
    let mut work = 0;
    let (refined, _, refs) = ts.refine_counted(&cuts, &mut work).unwrap();
    assert_eq!(refs.len(), 5, "{refs:?}");
    // the cages those splits go through, one by one
    let (mut cage, mut least) = (ts.clone(), 0);
    for _ in 0..refs.len() {
        cage = cage.ring_split(&[0]).unwrap();
        least += cage.grid_points();
    }
    assert!(work >= least, "{work} counted, {least} rebuilt");
    let mut left = MAX_ATLAS_WORK - work;
    let again = ts.refine_counted(&cuts, &mut left).unwrap().0;
    assert_eq!(again.homogeneous(), refined.homogeneous());
    let mut left = MAX_ATLAS_WORK - least + 1;
    let refused = ts.refine_counted(&cuts, &mut left).unwrap_err();
    assert!(
        matches!(&refused, SplineError::TooLarge(m) if m.contains("grid points of work")),
        "{refused:?}"
    );
}

/// A line 1e-60 from a spoke of a triangle's star point, between two squares away from it: carried
/// to the rings, it needs about `log2(3 / 1e-60)`, some 200, ring splits. The work limit stops it,
/// by its count, long before.
#[test]
fn a_line_that_needs_hundreds_of_ring_splits_is_stopped_by_the_count() {
    let ts = TSpline::polygon_cage(3, [10.0, 10.0], 6, 3).unwrap();
    let cut = Cut::T {
        t: 1e-60,
        s0: 1.0,
        s1: 5.0,
    };
    let refused = ts.refine_counted(&[(0, cut)], &mut 0).unwrap_err();
    assert!(
        matches!(&refused, SplineError::TooLarge(m) if m.contains("grid points of work")),
        "{refused:?}"
    );
}
