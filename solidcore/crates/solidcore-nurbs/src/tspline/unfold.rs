//! A flat start without folds: the free points of a cage whose sheet lies in a plane, moved in that
//! plane until the sheet nowhere doubles back over itself.
//!
//! # Why
//!
//! The start (`start` module) minimises the squared discrete Laplacian. That is smooth, but nothing
//! in it keeps a square from being turned over, and in an L or round a hole near a side the grid's
//! lines cross: the sheet runs back over itself inside its own plane. Its rim, its seams and the
//! volume behind it are all right, and only its area is too large.
//!
//! # When
//!
//! [`TSpline::unfolded`] takes the solved start, its sides' edge rows held. A sheet that is not
//! flat (a point further from its plane than the caller's tolerance) or that has no fold (the check
//! below) is left alone, so a start that is good stays the start, bit for bit. The plane goes
//! through the points' mean along the sheet's vector area, `∫ S_s × S_t`, which only the rim
//! decides, folded or not.
//!
//! # The energy
//!
//! In the plane, with `J = [S_s, S_t]` scaled so that the sheet's mean Jacobian determinant is 1,
//!
//! `F(P) = Σ_i w_i (|J|² + λ (D² + 1)) / χ_ε(D)`, `D = det J`, `χ_ε(D) = (D + √(ε² + D²)) / 2`,
//!
//! over `STATIONS²` Gauss–Lobatto points of every cage square, its sides included (`w_i` the
//! point's share of the parameters' area). At `ε = 0` the first term is the mean ratio, least where
//! the grid's squares are square and infinite where one is flat, and the second, weighed `λ`, keeps
//! their sizes even. With `ε > 0` it is finite on a folded sheet too, and falls as the fold opens
//! (the method of Garanzha, Kaporin, Kudryavtseva, Protais, Ray and Sokolov, *Foldover-free maps in
//! 50 lines of code*, 2021; no code of theirs is used). `ε` is taken down after every step, from the
//! least `D` and the step's gain, as their method does.
//!
//! The sheet alone does not settle the grid: points can stand off it on alternate sides, their lines
//! crossing, over a sheet that is even, and nobody could shape it by such a grid. So `F` also carries
//! the start's own energy `Σ_p |L p|²`, weighed `μ`: of the sheets without folds, the one whose
//! grid is smooth.
//!
//! The unknowns are the start's free points, two coordinates each; held points stay and following
//! points follow (`Role`), so what the start promises at the rim holds here. `J` is linear in them
//! (`correspondence`'s rows, differentiated).
//!
//! # Tries
//!
//! The kernel's body check refuses a face with a line of control points that steps straight back on
//! itself (by more than 170°), though the face may be sound. Beside a star point, where squares are
//! small, an opened grid can have such a step by a hair. Then the sheet is opened again, from where
//! it was left, with the next of [`TRIES`]: two that keep the squares more even, then one that hardly
//! smooths, whose grid is the least tidy. The first without a step back is given; with none, the
//! first opened.
//!
//! The weights hardly matter otherwise. Measured on 103 folded starts of flat openings (L's, round
//! and many-sided ones with one island or two): without the start's energy 59 of the opened grids
//! have such a line, with `μ` 10 19 of them, with 30 or 100 13; from 1000 on it holds some folds
//! closed.
//!
//! # The rim made exact
//!
//! The attachment does not leave the cage's own edge on the sheet. Along a side joined by position
//! it puts the rim itself in the edge's place and keeps the rows behind (the kernel's `exact_side`),
//! which adds `(1 − x)³ (C(v) − S(v))` over the first square across, `x` from 0 at the side to 1, `C`
//! the rim and `S` the cage's edge. The two differ where the rim turns a corner the cage's smooth edge
//! rounds, as at an L's inner corner, by enough to fold a square that is open in the cage. The caller
//! gives `C` ([`RimAt`]), and the term, which no unknown changes, is counted in the energy and the
//! check: so the sheet kept open is the finished one.
//!
//! # The step
//!
//! Newton with a matrix that is positive semidefinite by construction: `χ` and `D` are each taken to
//! first order inside the convex functions `|a|²/q` and `(d² + 1)/q` (`q > 0`), whose Hessians are
//! sums of squares:
//!
//! `(2/χ) Σ_k (dJ_k − J_k (χ'/χ) dD)² + (2λ/χ) ((1 − D χ'/χ)² + (χ'/χ)²) dD²`.
//!
//! It is solved by the start's own block solver, and the step halved until the energy falls.
//!
//! # The check
//!
//! A square is open where `D` is shown to be above [`FOLD`] of the mean all over it, by the Bernstein
//! coefficients of `D` on each piece where the square is one polynomial (the `flat_sign` module); one
//! that is not shown to be counts as folded. [`CHECKS`]² places are read first, which settles most
//! folds at once. **Beside an exact rim** the finished square is no polynomial (a rim can be an arc),
//! and only those places are read: a fold between them is not seen there. The attachment's own look
//! at the finished sheet comes after.
//!
//! Where the solved sheet has a folded square, that square is cut in two each way (then in four) for
//! its Gauss–Lobatto points and the solve goes on, [`ROUNDS`] times in all: in a long narrow arm a
//! square can fold in a spot between its points. The result is given only where the check finds no
//! fold; otherwise the caller keeps the start it had.
//!
//! # Work
//!
//! At most [`MAX_STEPS`] steps in all, each one factorisation of twice the start's unknowns, and at
//! most [`MAX_WORK`] multiplications, so a large grid gets fewer. A sheet that makes no progress,
//! fewer folded places or a deepest fold shallower by [`SHALLOWER`], for [`STALL`] steps is given up.
//! Measured on the starts of 211 flat openings: giving up at 40 steps loses one that 100 would open,
//! at 30 four; the work's limit loses six with four or five islands that five times as much opens, and
//! none with fewer. Both count operations, so a start gives one result everywhere. The
//! caller's `cancelled` is asked before each. A start with no fold costs the check alone.
//! Deterministic, as the start is.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::atlas_layout::interval_at;
use super::correspondence::{Rows, Station};
use super::flat_sign::above;
use super::star_atlas::StarSq;
use super::start::{Role, Unknowns};
use super::{Blend, Dir, Side, SplineError, SplineResult, TSpline};
use crate::basis::Side as Limit;
use crate::ordered_solve::{Normal, MAX_COORDINATES};
use crate::parameter_line::basis_bezier;
use cad_geom::bezier::HPoint;
use cad_geom::prelude::*;
use cad_values::Vec3;

/// How the energy weighs its parts (module notes, The energy and Tries).
#[derive(Clone, Copy)]
struct Balance {
    /// Even sizes, against square shapes: `λ`.
    area: f64,
    /// The start's own energy, on points in units of a mean square's side: `μ`.
    smooth: f64,
}
/// The balances tried in turn (module notes, Tries).
const TRIES: [Balance; 4] = [
    Balance {
        area: 0.05,
        smooth: 30.0,
    },
    Balance {
        area: 1.0,
        smooth: 3.0,
    },
    Balance {
        area: 10.0,
        smooth: 3.0,
    },
    Balance {
        area: 0.05,
        smooth: 0.3,
    },
];
/// The cosine of the turn between two steps of a face's control line past which it steps back: 165°,
/// 5° short of what the kernel's body check refuses.
const BACK: f64 = -0.965_925_826_289_068_3;
/// The most steps in all.
const MAX_STEPS: usize = 200;
/// The part by which the deepest fold must grow shallower to count as progress.
const SHALLOWER: f64 = 0.01;
/// The steps without progress, fewer folded places or a shallower fold, after which a sheet is given
/// up (module notes, Work).
const STALL: usize = 40;
/// The most multiplications in all, as [`Work::of`] counts a step's.
const MAX_WORK: f64 = 0.8e9;
/// The most rounds, each sampling a square still folded twice as finely as the last.
const ROUNDS: usize = 3;
/// The energy's relative gain below which a sheet without folds is done.
const SETTLED: f64 = 1e-6;
/// The determinant, over the mean one, at or below which a place counts as folded.
const FOLD: f64 = 1e-6;
/// The checked places along each side of a square, its ends included.
const CHECKS: usize = 9;
/// The Gauss–Lobatto points on `[0, 1]` with their weights, the ends among them: exact to degree 7.
const STATIONS: [(f64, f64); 5] = [
    (0.0, 0.05),
    (0.172_673_164_646_011_43, 0.272_222_222_222_222_2),
    (0.5, 0.355_555_555_555_555_55),
    (0.827_326_835_353_988_6, 0.272_222_222_222_222_2),
    (1.0, 0.05),
];

/// A cage square: its parameters along s and t, and its chart.
type Square = ([f64; 2], [f64; 2], usize);

/// `J` in the plane: `[S_s, S_t]`.
type Partials = [[f64; 2]; 2];
/// Each unknown's part in `S_s` and in `S_t`.
type Parts = BTreeMap<usize, [f64; 2]>;

/// A place on a side of the sheet, as [`RimAt`] is asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimPlace {
    /// The chart.
    pub chart: usize,
    /// Its side, a side of the sheet.
    pub side: Side,
    /// The place along the side, in the chart's parameter.
    pub at: f64,
    /// Whether the rim is read from below `at`: at a corner of the rim its direction differs.
    pub below: bool,
}

/// The rim at a place of the sheet's sides, and its derivative along the chart's parameter there;
/// `None` where the attachment does not put the rim in the edge's place alone (module notes, The rim
/// made exact).
pub type RimAt<'a> = dyn Fn(RimPlace) -> Option<[Vec3; 2]> + 'a;

/// A cage square, or a part of one: the unknowns that move it and its places.
#[derive(Clone)]
struct Patch {
    unknowns: Vec<usize>,
    places: Vec<Place>,
}

/// A place of the sheet: its share of the energy, `J` with every unknown at zero, and the part of
/// each of its square's unknowns in `S_s` and `S_t`.
#[derive(Clone)]
struct Place {
    weight: f64,
    base: [[f64; 2]; 2],
    parts: Vec<[f64; 2]>,
}

impl Patch {
    /// Its unknowns' places.
    fn at(&self, x: &[[f64; 2]]) -> Vec<[f64; 2]> {
        self.unknowns
            .iter()
            .map(|&k| x.get(k).copied().unwrap_or_default())
            .collect()
    }
}

impl Place {
    /// `J` with the square's unknowns at `x`: `[S_s, S_t]`.
    fn jacobian(&self, x: &[[f64; 2]]) -> [[f64; 2]; 2] {
        let mut j = self.base;
        for ([gs, gt], [px, py]) in self.parts.iter().zip(x) {
            j[0][0] += gs * px;
            j[0][1] += gs * py;
            j[1][0] += gt * px;
            j[1][1] += gt * py;
        }
        j
    }

    /// The energy's gradient on `J` and its matrix (module notes, The step), the square's unknowns
    /// at `x`; `J` in the order `S_s`, `S_t`.
    fn expanded(&self, x: &[[f64; 2]], eps: f64, area: f64) -> ([f64; 4], [[f64; 4]; 4]) {
        let [[ax, ay], [bx, by]] = self.jacobian(x);
        let d = det([[ax, ay], [bx, by]]);
        let (c, dc) = chi(eps, d);
        let j = [ax, ay, bx, by];
        // dD on dJ
        let on = [by, -bx, -ay, ax];
        let size: f64 = j.iter().map(|v| v * v).sum();
        let slope = dc / c;
        let first = 2.0 * area * d / c - (size + area * (d * d + 1.0)) * slope / c;
        let even = 1.0 - d * slope;
        let bend = 2.0 * area / c * (even * even + slope * slope);
        let mut grad = [0.0; 4];
        let mut matrix = [[0.0; 4]; 4];
        for (a, (((g, row), ja), oa)) in grad.iter_mut().zip(&mut matrix).zip(j).zip(on).enumerate()
        {
            *g = self.weight * (2.0 * ja / c + first * oa);
            for (b, ((v, jb), ob)) in row.iter_mut().zip(j).zip(on).enumerate() {
                let same = f64::from(u8::from(a == b));
                let shape = same - slope * (ja * ob + oa * jb) + size * slope * slope * oa * ob;
                *v = self.weight * (2.0 / c * shape + bend * oa * ob);
            }
        }
        (grad, matrix)
    }
}

/// A linear row in the plane: its coefficients on the unknowns and its constant.
type Row = (Vec<(usize, f64)>, [f64; 2]);

/// The start's own energy on the unknowns (module notes, The energy): each row its coefficients and
/// its constant.
struct Smooth {
    balance: Balance,
    rows: Vec<Row>,
}

impl Smooth {
    /// The row's value at `x`.
    fn value(row: &Row, x: &[[f64; 2]]) -> [f64; 2] {
        row.0.iter().fold(row.1, |[u, v], &(k, a)| {
            let [px, py] = x.get(k).copied().unwrap_or_default();
            [u + a * px, v + a * py]
        })
    }

    fn energy(&self, x: &[[f64; 2]]) -> f64 {
        let squares = self.rows.iter().map(|r| {
            let [u, v] = Smooth::value(r, x);
            u * u + v * v
        });
        self.balance.smooth * squares.sum::<f64>()
    }

    /// Its gradient taken from a step's right-hand side.
    fn descend(&self, x: &[[f64; 2]], rhs: &mut [f64]) {
        for row in &self.rows {
            let value = Smooth::value(row, x);
            for &(k, a) in &row.0 {
                for (i, v) in value.into_iter().enumerate() {
                    if let Some(r) = rhs.get_mut(2 * k + i) {
                        *r -= 2.0 * self.balance.smooth * a * v;
                    }
                }
            }
        }
    }
}

/// Where a step's matrix has entries, which no step changes: each pair of unknowns that meet in a
/// patch or a row, in order, with its 2 × 2 block of the start's own energy.
struct Pattern {
    pairs: Vec<((usize, usize), [f64; 4])>,
    /// Per patch, the place in `pairs` of each pair of its unknowns, row by row.
    slots: Vec<Vec<usize>>,
}

impl Pattern {
    fn of(patches: &[&Patch], smooth: &Smooth) -> Pattern {
        let mut blocks: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        for (row, _) in &smooth.rows {
            for &(k, a) in row {
                for &(l, b) in row {
                    *blocks.entry((k, l)).or_default() += 2.0 * smooth.balance.smooth * a * b;
                }
            }
        }
        let pairs_of = |p: &Patch| -> Vec<(usize, usize)> {
            let with = |&k: &usize| p.unknowns.iter().map(move |&l| (k, l));
            p.unknowns.iter().flat_map(with).collect()
        };
        for patch in patches {
            for pair in pairs_of(patch) {
                blocks.entry(pair).or_default();
            }
        }
        let place: BTreeMap<(usize, usize), usize> = blocks
            .keys()
            .enumerate()
            .map(|(n, &pair)| (pair, n))
            .collect();
        let slot = |pair: (usize, usize)| place.get(&pair).copied();
        Pattern {
            slots: patches
                .iter()
                .map(|p| pairs_of(p).into_iter().filter_map(slot).collect())
                .collect(),
            pairs: blocks
                .into_iter()
                .map(|(pair, v)| (pair, [v, 0.0, 0.0, v]))
                .collect(),
        }
    }
}

/// What is left of the work a sheet may take (module notes, Work).
struct Work {
    steps: usize,
    products: f64,
}

impl Work {
    /// The multiplications of one step: each patch's matrix at its places, and the dense solve of
    /// the unknowns that no chart holds alone, both coordinates.
    fn of(patches: &[&Patch], owners: &[Option<usize>]) -> f64 {
        let own = |p: &&Patch| (4 * p.places.len() * p.unknowns.len() * p.unknowns.len()) as f64;
        let shared = owners.iter().filter(|o| o.is_none()).count() as f64;
        patches.iter().map(own).sum::<f64>() + shared * shared * shared / 3.0
    }

    /// Whether there is a step left at `products`, which it takes.
    fn take(&mut self, products: f64) -> bool {
        let enough = self.steps > 0 && self.products >= products;
        if enough {
            self.steps -= 1;
            self.products -= products;
        }
        enough
    }
}

fn det(j: [[f64; 2]; 2]) -> f64 {
    j[0][0] * j[1][1] - j[0][1] * j[1][0]
}

/// `χ_ε(D)` and its derivative; above zero for `ε > 0` or `D > 0`, `D` far below zero included.
fn chi(eps: f64, d: f64) -> (f64, f64) {
    let r = (eps * eps + d * d).sqrt();
    let c = if d > 0.0 {
        0.5 * (d + r)
    } else {
        0.5 * eps * eps / (r - d)
    };
    (c, c / r)
}

/// The energy at `x` (module notes), the least determinant and the places folded.
fn energy(patches: &[&Patch], smooth: &Smooth, x: &[[f64; 2]], eps: f64) -> (f64, f64, usize) {
    let (mut sum, mut least, mut folded) = (smooth.energy(x), f64::INFINITY, 0);
    for patch in patches {
        let x = patch.at(x);
        for p in &patch.places {
            let j = p.jacobian(&x);
            let d = det(j);
            least = least.min(d);
            folded += usize::from(d <= 0.0);
            let size: f64 = j.iter().flatten().map(|v| v * v).sum();
            sum += p.weight * (size + smooth.balance.area * (d * d + 1.0)) / chi(eps, d).0;
        }
    }
    (sum, least, folded)
}

/// The Newton step from `x` (module notes, The step).
fn step(
    patches: &[&Patch],
    smooth: &Smooth,
    pattern: &Pattern,
    x: &[[f64; 2]],
    eps: f64,
    owners: Vec<Option<usize>>,
) -> Option<Vec<f64>> {
    let mut normal = Normal::blocks(owners).ok()?;
    let mut rhs = vec![0.0; 2 * x.len()];
    smooth.descend(x, &mut rhs);
    let mut blocks: Vec<[f64; 4]> = pattern.pairs.iter().map(|p| p.1).collect();
    for (patch, slots) in patches.iter().zip(&pattern.slots) {
        let x = patch.at(x);
        let n = 2 * x.len();
        // the square's own matrix, gathered before it goes into the sheet's
        let mut own = vec![0.0; n * n];
        for p in &patch.places {
            let ([g0, g1, g2, g3], [m0, m1, m2, m3]) = p.expanded(&x, eps, smooth.balance.area);
            // x, then y: the gradient and the matrix rows on `S_s` and on `S_t`
            let axes = [(g0, g2, m0, m2), (g1, g3, m1, m3)];
            for (k, gk) in p.parts.iter().enumerate() {
                for (i, (on_s, on_t, row_s, row_t)) in axes.into_iter().enumerate() {
                    if let Some(r) = patch.unknowns.get(k).and_then(|u| rhs.get_mut(2 * u + i)) {
                        *r -= gk[0] * on_s + gk[1] * on_t;
                    }
                    let mut left = [0.0; 4];
                    for ((l, a), b) in left.iter_mut().zip(row_s).zip(row_t) {
                        *l = gk[0] * a + gk[1] * b;
                    }
                    let [l0, l1, l2, l3] = left;
                    let Some(row) = own.get_mut((2 * k + i) * n..(2 * k + i + 1) * n) else {
                        continue;
                    };
                    for (pair, gl) in row.chunks_exact_mut(2).zip(&p.parts) {
                        for (v, (a, b)) in pair.iter_mut().zip([(l0, l2), (l1, l3)]) {
                            *v += a * gl[0] + b * gl[1];
                        }
                    }
                }
            }
        }
        // two rows at a time, an unknown's x and y, and in them its pairs' blocks
        for (rows, slots) in own
            .chunks_exact(2 * n.max(1))
            .zip(slots.chunks_exact(x.len().max(1)))
        {
            let (on_x, on_y) = rows.split_at(n);
            let pairs = on_x.chunks_exact(2).zip(on_y.chunks_exact(2));
            for ((a, b), &slot) in pairs.zip(slots) {
                if let (Some(block), [xx, xy], [yx, yy]) = (blocks.get_mut(slot), a, b) {
                    for (v, d) in block.iter_mut().zip([xx, xy, yx, yy]) {
                        *v += d;
                    }
                }
            }
        }
    }
    for (((k, l), _), [xx, xy, yx, yy]) in pattern.pairs.iter().zip(blocks) {
        normal.add(2 * k, 2 * l, xx);
        normal.add(2 * k, 2 * l + 1, xy);
        normal.add(2 * k + 1, 2 * l, yx);
        normal.add(2 * k + 1, 2 * l + 1, yy);
    }
    normal.solve(rhs).ok()
}

/// The places' unknowns moved until nothing is folded and the energy settles; `None` where that
/// does not happen (module notes). `owners` as [`Normal::blocks`] takes them.
fn opened(
    patches: &[&Patch],
    smooth: &Smooth,
    mut x: Vec<[f64; 2]>,
    owners: &[Option<usize>],
    left: &mut Work,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<[f64; 2]>> {
    let (_, mut least, mut fewest) = energy(patches, smooth, &x, 1.0);
    let mut shallowest = least.min(0.0);
    let (products, mut stalled) = (Work::of(patches, owners), 0);
    // the method's rule, at a gain of at least a tenth
    let lowered = |least: f64, eps: f64, gain: f64| {
        let mu = (1.0 - gain.max(0.1)) * chi(eps, least).0;
        if least < mu {
            2.0 * (mu * (mu - least)).sqrt()
        } else {
            1e-10
        }
    };
    // from χ at ε = 1, or for a sheet opened before at the size of what is left: a large ε would let
    // it fold up again
    let from = if left.steps < MAX_STEPS {
        (2.0 * least.abs()).clamp(1e-6, 1.0)
    } else {
        1.0
    };
    let mut eps = lowered(least, from, 0.0);
    let pattern = Pattern::of(patches, smooth);
    while left.take(products) {
        if cancelled() {
            return None;
        }
        let (now, _, _) = energy(patches, smooth, &x, eps);
        let Some(dx) = step(patches, smooth, &pattern, &x, eps, owners.to_vec()) else {
            break;
        };
        let mut scale = 1.0;
        let mut next = None;
        for _ in 0..40 {
            let to: Vec<[f64; 2]> = x
                .iter()
                .zip(dx.chunks_exact(2))
                .map(|(p, d)| match d {
                    [dx, dy] => [p[0] + scale * dx, p[1] + scale * dy],
                    _ => *p,
                })
                .collect();
            let (e, l, n) = energy(patches, smooth, &to, eps);
            if e < now {
                next = Some((to, e, l, n));
                break;
            }
            scale *= 0.5;
        }
        let Some((to, e, l, folded)) = next else {
            break;
        };
        (x, least) = (to, l);
        if folded < fewest || least > shallowest * (1.0 - SHALLOWER) {
            fewest = fewest.min(folded);
            shallowest = shallowest.max(least);
            stalled = 0;
        } else if folded > 0 {
            stalled += 1;
            if stalled >= STALL {
                return None;
            }
        }
        let gain = 1.0 - e / now;
        if least > 0.0 && gain < SETTLED {
            break;
        }
        eps = lowered(least, eps, gain);
    }
    (least > 0.0).then_some(x)
}

/// The sheet's plane (module notes, When): its point, its two directions and the mean determinant.
struct Plane {
    at: Vec3,
    axes: [Vec3; 2],
    mean: f64,
}

impl Plane {
    fn of(&self, p: Vec3) -> [f64; 2] {
        self.axes.map(|a| a.dot(p))
    }
}

/// A cage square with the cage's functions that reach it, so that its many places are read without
/// going through the whole cage's at each.
struct SquareNet<'a> {
    cage: &'a TSpline,
    square: Square,
    /// Its chart's domain.
    domain: [[f64; 2]; 2],
    /// Its chart's sides that are sides of the sheet: those no join glues.
    open: Vec<Side>,
    /// The functions with their points; none beside a star point, where the sheet is its star face.
    blends: Option<Vec<(&'a Blend, HPoint)>>,
}

impl SquareNet<'_> {
    /// The point and the partial derivatives at `(s, t)` of the square, its far sides read from
    /// inside it.
    fn derivs(&self, s: f64, t: f64) -> SplineResult<[Vec3; 3]> {
        let (across, up, chart) = self.square;
        let Some(blends) = &self.blends else {
            return self.cage.derivs_in(chart, s, t);
        };
        let side = |x: f64, hi: f64| if x >= hi { Limit::Left } else { Limit::Right };
        let sides = [side(s, across[1]), side(t, up[1])];
        let mut sums = [HPoint::ZERO; 3];
        for (b, c) in blends {
            for (sum, v) in sums.iter_mut().zip(TSpline::blend_at(b, s, t, sides, 1)) {
                *sum += *c * v;
            }
        }
        let [a, on_s, on_t] = sums;
        let p = a.project().ok_or_else(|| {
            SplineError::Invalid(format!("the blending functions vanish at ({s}, {t})"))
        })?;
        let d = |h: HPoint| (h.xyz() - p * h.w) / a.w;
        Ok([p, d(on_s), d(on_t)])
    }

    /// Whether `rim` puts an exact rim on one of its sides.
    fn trimmed(&self, rim: &RimAt<'_>) -> bool {
        let (s, t, chart) = self.square;
        self.open.iter().any(|&side| {
            let (over, beside) = side.across().pick((s, t), (t, s));
            let [lo, hi] = side.across().pick(self.domain[0], self.domain[1]);
            let touches = if side.is_high() {
                over[1] == hi
            } else {
                over[0] == lo
            };
            let place = RimPlace {
                chart,
                side,
                at: beside[0],
                below: false,
            };
            touches && rim(place).is_some()
        })
    }

    /// Whether the cage's sheet is shown to be open all over the square (module notes, The check).
    fn open_over(&self, plane: &Plane) -> SplineResult<bool> {
        let (s, t, chart) = self.square;
        if let Some(blends) = &self.blends {
            let own: Vec<_> = blends
                .iter()
                .map(|(b, c)| (b.sv.as_slice(), b.tv.as_slice(), *c))
                .collect();
            return open_pieces(&own, [s, t], plane, 1.0);
        }
        let Some(atlas) = self.cage.atlas.as_deref() else {
            return Ok(false);
        };
        let here = |q: &StarSq| q.chart == chart && q.rect == [s, t];
        let Some(k) = atlas.star.squares.iter().position(here) else {
            return Ok(false);
        };
        let Some(face) = atlas.star.faces.get(k) else {
            return Ok(false);
        };
        // the star face, on [0, 9]² whatever the square's size
        let [pu, pv] = face.degree;
        let [ku, kv] = &face.knots;
        let nu = ku.len().saturating_sub(pu + 1).max(1);
        let own: Vec<_> = face
            .ctrl
            .iter()
            .enumerate()
            .filter_map(|(n, c)| {
                let (i, j) = (n % nu, n / nu);
                Some((ku.get(i..i + pu + 2)?, kv.get(j..j + pv + 2)?, *c))
            })
            .collect();
        let speed = 81.0 / ((s[1] - s[0]) * (t[1] - t[0]));
        open_pieces(&own, [[0.0, 9.0]; 2], plane, speed)
    }

    /// What the exact rim adds to `S_s` and `S_t` at `at` (module notes, The rim made
    /// exact): zero where no side of the sheet is a side of the square.
    fn rim_term(&self, at: [f64; 2], rim: &RimAt<'_>) -> SplineResult<[Vec3; 2]> {
        let (s, t, chart) = self.square;
        let domain = self.domain;
        let mut out = [Vec3::ZERO; 2];
        for &side in &self.open {
            // the square across the side and along it, and the place in both
            let (over, beside, x, w) = match side.across() {
                Dir::S => (s, t, at[0], at[1]),
                Dir::T => (t, s, at[1], at[0]),
            };
            let [lo, hi] = side.across().pick(domain[0], domain[1]);
            let (edge, touches) = if side.is_high() {
                (hi, over[1] == hi)
            } else {
                (lo, over[0] == lo)
            };
            if !touches {
                continue;
            }
            let place = RimPlace {
                chart,
                side,
                at: w,
                below: w == beside[1],
            };
            let Some([c, dc]) = rim(place) else { continue };
            let [p, ds, dt] = match side.across() {
                Dir::S => self.derivs(edge, w)?,
                Dir::T => self.derivs(w, edge)?,
            };
            let width = over[1] - over[0];
            let left = 1.0 - (x - edge).abs() / width;
            let into = if side.is_high() { 1.0 } else { -1.0 };
            let across = (c - p) * (3.0 * left * left * into / width);
            let cube = left * left * left;
            let [on_s, on_t] = match side.across() {
                Dir::S => [across, (dc - dt) * cube],
                Dir::T => [(dc - ds) * cube, across],
            };
            out = [out[0] + on_s, out[1] + on_t];
        }
        Ok(out)
    }
}

/// Per interval between the lines `cuts`, its length and each function's Bernstein coefficients on
/// it, `knots` theirs; functions with the same knots, as a grid's are, share one.
#[allow(clippy::type_complexity)]
fn pieces_of<'a>(
    cuts: &[f64],
    knots: &(impl Iterator<Item = &'a [f64]> + Clone),
) -> SplineResult<Vec<(f64, Vec<Rc<Vec<f64>>>)>> {
    let mut out = Vec::new();
    for w in cuts.windows(2) {
        let &[a, b] = w else { continue };
        let mut known: Vec<(&[f64], Rc<Vec<f64>>)> = Vec::new();
        let mut each = Vec::new();
        for k in knots.clone() {
            let found = known.iter().find(|(own, _)| *own == k).map(|f| f.1.clone());
            each.push(if let Some(c) = found {
                c
            } else {
                let c = Rc::new(basis_bezier(k, a, b)?);
                known.push((k, c.clone()));
                c
            });
        }
        out.push((b - a, each));
    }
    Ok(out)
}

/// Whether the sheet of the functions `own` (their knots along s and t, their points) is open all
/// over `rect`, cut where a function has a knot; its determinant times `speed` is the sheet's.
fn open_pieces(
    own: &[(&[f64], &[f64], HPoint)],
    rect: [[f64; 2]; 2],
    plane: &Plane,
    speed: f64,
) -> SplineResult<bool> {
    let Some((sv, tv, _)) = own.first() else {
        return Ok(false);
    };
    let degree = [sv, tv].map(|k| k.len().saturating_sub(2));
    let cuts = |[a, b]: [f64; 2], knots: &mut dyn Iterator<Item = f64>| {
        let mut at: Vec<f64> = knots.filter(|&k| a < k && k < b).collect();
        at.extend([a, b]);
        at.sort_by(f64::total_cmp);
        at.dedup();
        at
    };
    let across = cuts(rect[0], &mut own.iter().flat_map(|f| f.0.iter().copied()));
    let up = cuts(rect[1], &mut own.iter().flat_map(|f| f.1.iter().copied()));
    let on_s = pieces_of(&across, &own.iter().map(|f| f.0))?;
    let on_t = pieces_of(&up, &own.iter().map(|f| f.1))?;
    let places: Vec<[f64; 2]> = own
        .iter()
        .map(|(_, _, c)| plane.of(c.xyz() - plane.at * c.w))
        .collect();
    for (ds, bs) in &on_s {
        for (dt, bt) in &on_t {
            let mut points = vec![[0.0; 2]; (degree[0] + 1) * (degree[1] + 1)];
            for ((c, bs), bt) in places.iter().zip(bs).zip(bt) {
                for (row, b) in points.chunks_exact_mut(degree[0] + 1).zip(bt.iter()) {
                    for (p, a) in row.iter_mut().zip(bs.iter()) {
                        *p = [p[0] + c[0] * a * b, p[1] + c[1] * a * b];
                    }
                }
            }
            if !above(&points, degree, FOLD * plane.mean * ds * dt / speed) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// What a square's places are read from.
struct Net<'a> {
    rows: &'a Rows<'a>,
    roles: &'a [Role],
    index: &'a [Option<usize>],
    plane: &'a Plane,
    start: &'a TSpline,
    rim: &'a RimAt<'a>,
}

impl Net<'_> {
    /// `square` cut in `parts` each way, each part with its own places.
    fn patches(&self, square: Square, parts: usize) -> SplineResult<Vec<Patch>> {
        let (s, t, _) = square;
        let part = |range: [f64; 2], k: usize| {
            [k, k + 1].map(|e| interval_at(range, e as f64 / parts as f64, true))
        };
        let net = self.start.square_net(square)?;
        let mut out = Vec::new();
        for n in 0..parts * parts {
            out.push(self.patch(&net, part(s, n % parts), part(t, n / parts))?);
        }
        Ok(out)
    }

    /// The part `s` by `t` of the square of `net`, the start's there.
    fn patch(&self, net: &SquareNet<'_>, s: [f64; 2], t: [f64; 2]) -> SplineResult<Patch> {
        let unit = self.plane.mean.sqrt();
        let mut read = Vec::new();
        for (a, wa) in STATIONS {
            for (b, wb) in STATIONS {
                let at = [interval_at(s, a, true), interval_at(t, b, true)];
                let chart = net.square.2;
                let (mut base, terms) = self.at(Station { chart, at })?;
                // the start's edge is the solved one's: its points are held
                let exact = net.rim_term(at, self.rim)?;
                for (row, d) in base.iter_mut().zip(exact) {
                    let [x, y] = self.plane.of(d);
                    *row = [row[0] + x / unit, row[1] + y / unit];
                }
                read.push((wa * wb * (s[1] - s[0]) * (t[1] - t[0]), base, terms));
            }
        }
        let all: BTreeSet<usize> = read.iter().flat_map(|r| r.2.keys().copied()).collect();
        let unknowns: Vec<usize> = all.into_iter().collect();
        let places = read
            .into_iter()
            .map(|(weight, base, terms)| Place {
                weight,
                base,
                parts: unknowns
                    .iter()
                    .map(|k| terms.get(k).copied().unwrap_or_default())
                    .collect(),
            })
            .collect();
        Ok(Patch { unknowns, places })
    }

    /// `J` at `st` with every unknown at zero, and each unknown's part in it.
    fn at(&self, st: Station) -> SplineResult<(Partials, Parts)> {
        let unit = self.plane.mean.sqrt();
        let mut base = [[0.0; 2]; 2];
        let mut terms = Parts::new();
        for (p, g) in self.rows.partials(st)? {
            // each point from the plane's own, so its place along the normal and its size drop out
            let (held, moves) = match self.roles.get(p) {
                Some(Role::Free) => (Vec3::ZERO, Some((p, 1.0))),
                Some(Role::Fixed(v)) => (*v - self.plane.at, None),
                Some(Role::Follows { base, coef, of }) => {
                    (*base - self.plane.at * (1.0 - coef), Some((*of, *coef)))
                }
                None => (Vec3::ZERO, None),
            };
            let held = self.plane.of(held).map(|c| c / unit);
            for (row, gd) in base.iter_mut().zip(g) {
                row[0] += gd * held[0];
                row[1] += gd * held[1];
            }
            let free = moves.and_then(|(of, c)| Some((self.index.get(of).copied().flatten()?, c)));
            if let Some((k, coef)) = free {
                let part = terms.entry(k).or_default();
                *part = [part[0] + g[0] * coef, part[1] + g[1] * coef];
            }
        }
        Ok((base, terms))
    }
}

impl TSpline {
    /// This start with its free points moved so that the sheet has no fold (module notes), or
    /// `None` where there is nothing to do or nothing that can be done: the sheet is not flat
    /// within `tolerance`, has no fold, cannot be opened with the points `roles` leaves free, or
    /// `cancelled` said so. `rim` gives the rim the sides are joined to by position (module notes,
    /// The rim made exact).
    ///
    /// # Errors
    /// `Unsupported` for a weight other than 1; `Invalid` for roles that do not fit the cage.
    pub fn unfolded(
        &self,
        roles: &[Role],
        tolerance: f64,
        rim: &RimAt<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> SplineResult<Option<TSpline>> {
        self.weights_one()?;
        let unknowns = self.unknowns(roles)?;
        let Some(plane) = self.plane(tolerance)? else {
            return Ok(None);
        };
        if self.folded_in(&plane, rim)?.is_empty() || 2 * unknowns.free.len() > MAX_COORDINATES {
            return Ok(None);
        }
        let points = self.points();
        let unit = plane.mean.sqrt();
        let rows = Rows::new(self)?;
        let squares = self.squares()?;
        let net = Net {
            rows: &rows,
            roles,
            index: &unknowns.index,
            plane: &plane,
            start: self,
            rim,
        };
        let place = |p: usize| points.get(p).copied().unwrap_or(Vec3::ZERO);
        let from: Vec<[f64; 2]> = unknowns
            .free
            .iter()
            .map(|&p| plane.of(place(p) - plane.at).map(|c| c / unit))
            .collect();
        let mut patches = Vec::new();
        for &sq in &squares {
            if cancelled() {
                return Ok(None);
            }
            patches.push(net.patches(sq, 1)?);
        }
        // the rows' weights sum to zero, so a row on the points from the plane's own point has the
        // constant its unknowns leave
        let smoothing: Vec<_> = self
            .energy_rows(roles, &unknowns.index)
            .into_iter()
            .map(|(a, c)| {
                let sum: f64 = a.values().sum();
                let c = plane.of(c + plane.at * sum).map(|v| v / unit);
                (a.into_iter().collect(), c)
            })
            .collect();
        let mut left = Work {
            steps: MAX_STEPS,
            products: MAX_WORK,
        };
        let mut to = from.clone();
        let mut first = None;
        for balance in TRIES {
            let smooth = Smooth {
                balance,
                rows: smoothing.clone(),
            };
            let parts = patches.clone();
            let made = self.opened_with(
                &net,
                &unknowns,
                &smooth,
                (&from, to),
                parts,
                &mut left,
                cancelled,
            )?;
            // what one balance cannot open, the others have not either
            let Some((sheet, x)) = made else { break };
            if !sheet.steps_back()? {
                return Ok(Some(sheet));
            }
            (first, to) = (first.or(Some(sheet)), x);
        }
        Ok(first)
    }

    /// The start of `net`, its unknowns at `from`, opened from their places `to` under `smooth`, its
    /// squares sampled by `patches` and more finely where they stay folded (module notes, The check),
    /// within the work `left`, which it counts down; with the unknowns' places.
    #[allow(clippy::too_many_arguments)]
    fn opened_with(
        &self,
        net: &Net<'_>,
        unknowns: &Unknowns,
        smooth: &Smooth,
        (from, mut to): (&[[f64; 2]], Vec<[f64; 2]>),
        mut patches: Vec<Vec<Patch>>,
        left: &mut Work,
        cancelled: &dyn Fn() -> bool,
    ) -> SplineResult<Option<(TSpline, Vec<[f64; 2]>)>> {
        let (plane, roles) = (net.plane, net.roles);
        let unit = plane.mean.sqrt();
        let points = self.points();
        let place = |p: usize| points.get(p).copied().unwrap_or(Vec3::ZERO);
        let squares = self.squares()?;
        let owners: Vec<Option<usize>> = self
            .owners(&unknowns.free)
            .into_iter()
            .flat_map(|o| [o, o])
            .collect();
        for round in 0..ROUNDS {
            let all: Vec<&Patch> = patches.iter().flatten().collect();
            let Some(x) = opened(&all, smooth, to, &owners, left, cancelled) else {
                return Ok(None);
            };
            to = x;
            let mut solved = [Vec::new(), Vec::new(), Vec::new()];
            for ((&p, a), b) in unknowns.free.iter().zip(from).zip(&to) {
                let x = place(p)
                    + plane.axes[0] * ((b[0] - a[0]) * unit)
                    + plane.axes[1] * ((b[1] - a[1]) * unit);
                for (list, c) in solved.iter_mut().zip([x.x, x.y, x.z]) {
                    list.push(c);
                }
            }
            let [xs, ys, zs] = &solved;
            let sheet = self.placed(roles, &unknowns.index, [xs, ys, zs])?;
            let folds = sheet.folded_in(plane, net.rim)?;
            if folds.is_empty() {
                return Ok(Some((sheet, to)));
            }
            for k in folds {
                if let (Some(slot), Some(&sq)) = (patches.get_mut(k), squares.get(k)) {
                    *slot = net.patches(sq, 2 << round)?;
                }
            }
        }
        Ok(None)
    }

    /// Whether a face has a line of control points that steps back on itself ([`BACK`]).
    fn steps_back(&self) -> SplineResult<bool> {
        for f in self.sheet_faces()? {
            let points: Option<Vec<Vec3>> = f
                .surface
                .homogeneous()
                .iter()
                .map(|h| h.project())
                .collect();
            let points = points.unwrap_or_default();
            let [nu, _] = f.surface.count();
            let rows = points.chunks_exact(nu.max(1)).map(<[Vec3]>::to_vec);
            let columns =
                (0..nu).map(|i| points.iter().skip(i).step_by(nu.max(1)).copied().collect());
            for line in rows.chain(columns) {
                let line: Vec<Vec3> = line;
                let steps: Vec<Vec3> = line
                    .windows(2)
                    .filter_map(|w| match w {
                        [a, b] => (*b - *a).normalized(),
                        _ => None,
                    })
                    .collect();
                if steps
                    .windows(2)
                    .any(|w| matches!(w, [a, b] if a.dot(*b) < BACK))
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether every cage point is within `tolerance` of one plane (module notes, When).
    ///
    /// # Errors
    /// The evaluation's.
    pub fn is_flat(&self, tolerance: f64) -> SplineResult<bool> {
        Ok(self.plane(tolerance)?.is_some())
    }

    /// Whether the sheet lies in a plane within `tolerance` and is folded there (module notes, When
    /// and The check), its sides as the cage has them.
    ///
    /// # Errors
    /// The evaluation's.
    pub fn folds_flat(&self, tolerance: f64) -> SplineResult<bool> {
        Ok(match self.plane(tolerance)? {
            Some(plane) => !self.folded_in(&plane, &|_| None)?.is_empty(),
            None => false,
        })
    }

    /// `square` with what reaches it ([`SquareNet`]).
    fn square_net(&self, square: Square) -> SplineResult<SquareNet<'_>> {
        let (s, t, chart) = square;
        let domain = self
            .chart_domain(chart)
            .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
        let glued = |side: Side| {
            self.joins()
                .iter()
                .any(|j| j.a == (chart, side) || j.b == (chart, side))
        };
        let meets =
            |[[a0, a1], [b0, b1]]: [[f64; 2]; 2]| a0 < s[1] && s[0] < a1 && b0 < t[1] && t[0] < b1;
        let near = |spline: &'_ TSpline| -> Vec<usize> {
            let reach = |(k, b): (usize, &Blend)| meets(b.support()).then_some(k);
            spline.blends.iter().enumerate().filter_map(reach).collect()
        };
        let (spline, star) = match self.atlas.as_deref() {
            None => (self, false),
            Some(atlas) => {
                let on_star = |q: &StarSq| q.chart == chart && meets(q.rect);
                let star = atlas.star.squares.iter().any(on_star);
                (&atlas.chart(chart)?.1.spline, star)
            }
        };
        let read = |k: usize| Some((spline.blends.get(k)?, *spline.ctrl.get(k)?));
        Ok(SquareNet {
            cage: self,
            square,
            domain,
            open: Side::ALL.into_iter().filter(|&x| !glued(x)).collect(),
            blends: (!star).then(|| near(spline).into_iter().filter_map(read).collect()),
        })
    }

    /// Each cage square's parameters and chart.
    fn squares(&self) -> SplineResult<Vec<Square>> {
        let mut out = Vec::new();
        for chart in 0..self.chart_count() {
            let (Some(mesh), Some([ds, dt])) = (self.chart_mesh(chart), self.chart_domain(chart))
            else {
                return Err(SplineError::Invalid(format!("no chart {chart}")));
            };
            let (ks, kt) = (mesh.s_knots(), mesh.t_knots());
            for f in mesh.faces() {
                let (Some(&s0), Some(&s1), Some(&t0), Some(&t1)) =
                    (ks.get(f.i0), ks.get(f.i1), kt.get(f.j0), kt.get(f.j1))
                else {
                    continue;
                };
                if s0 < s1 && t0 < t1 && ds[0] <= s0 && s1 <= ds[1] && dt[0] <= t0 && t1 <= dt[1] {
                    out.push(([s0, s1], [t0, t1], chart));
                }
            }
        }
        Ok(out)
    }

    /// The plane every cage point is within `tolerance` of; `None` where there is none.
    fn plane(&self, tolerance: f64) -> SplineResult<Option<Plane>> {
        let points = self.points();
        let count = points.len().max(1) as f64;
        let at = points.iter().fold(Vec3::ZERO, |s, &p| s + p) * (1.0 / count);
        let (mut area, mut size) = (Vec3::ZERO, 0.0);
        for square in self.squares()? {
            let net = self.square_net(square)?;
            let (s, t, _) = square;
            for (a, wa) in STATIONS {
                for (b, wb) in STATIONS {
                    let [_, ds, dt] =
                        net.derivs(interval_at(s, a, true), interval_at(t, b, true))?;
                    let w = wa * wb * (s[1] - s[0]) * (t[1] - t[0]);
                    area += ds.cross(dt) * w;
                    size += w;
                }
            }
        }
        let Some(n) = area.normalized() else {
            return Ok(None);
        };
        if points.iter().any(|&p| (p - at).dot(n).abs() > tolerance) {
            return Ok(None);
        }
        // the model's own axis least along the normal, so a sheet in x and y keeps them
        let axis = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
            Vec3::new(1.0, 0.0, 0.0)
        } else if n.y.abs() <= n.z.abs() {
            Vec3::new(0.0, 1.0, 0.0)
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let Some(u) = (axis - n * axis.dot(n)).normalized() else {
            return Ok(None);
        };
        Ok(Some(Plane {
            at,
            axes: [u, n.cross(u)],
            mean: area.len() / size,
        }))
    }

    /// The squares (their places in [`TSpline::squares`]) folded in `plane` (module notes, The
    /// check), its sides put on `rim`.
    fn folded_in(&self, plane: &Plane, rim: &RimAt<'_>) -> SplineResult<Vec<usize>> {
        let mut out = Vec::new();
        for (k, square) in self.squares()?.into_iter().enumerate() {
            let net = self.square_net(square)?;
            let mut folded = false;
            for n in 0..CHECKS * CHECKS {
                let at = |range: [f64; 2], k: usize| {
                    interval_at(range, k as f64 / (CHECKS - 1) as f64, true)
                };
                let (s, t) = (at(square.0, n / CHECKS), at(square.1, n % CHECKS));
                let [_, ds, dt] = net.derivs(s, t)?;
                let [es, et] = net.rim_term([s, t], rim)?;
                let d = det([plane.of(ds + es), plane.of(dt + et)]);
                if d.is_nan() || d <= FOLD * plane.mean {
                    folded = true;
                    break;
                }
            }
            if folded || !(net.trimmed(rim) || net.open_over(plane)?) {
                out.push(k);
            }
        }
        Ok(out)
    }
}
