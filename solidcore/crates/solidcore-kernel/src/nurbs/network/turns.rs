//! The length of a conditioned side's tangent where the full one turns the network surface back
//! over itself beside that side ([`settle`]).
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust         | Upstream |
//! |--------------|----------|
//! | [`SideNote`] | none     |
//!
//! Why it turns back. The tangent across a side is as long as the step to the neighbouring curve
//! (`EndCondition::natural`), whatever the side does. The rows of the control net beside the side
//! are the side moved along that tangent, so on a side that bends more tightly than that move is
//! long, they run backward round the bend, as a parallel curve does past the centre of curvature.
//!
//! The rows. Let `s_a = Q₀(a + 1) − Q₀(a)` be the steps of the side's own row, `T` and `C` the
//! control points of the first and second cross derivatives, `p` the degree across and `h₁`, `h₂`
//! the first two knots past the side across it, as distances from it. The end formulas of a clamped
//! spline (NURBS Book §3.3) give, at `τ` times the tangent's length (`T → τ T`; `C → τ² C`, as `C`
//! is the face's second fundamental form at `T`, so that the curvature is met at any `τ`):
//!
//! ```text
//! Q₁ = Q₀ + τ (h₁ / p) T                                           (G1 and G2)
//! Q₂ = Q₀ + τ ((h₁ + h₂) / p) T + τ² (h₁ h₂ / (p (p − 1))) C       (G2)
//! ```
//!
//! so the steps of row `j` are `r_a(τ) = s_a + τ e_a + τ² f_a`, with `e` the steps of `T`'s term and
//! `f` those of `C`'s (0 in row 1).
//!
//! The condition is the one Stitch checks (`SmBSplineSurface` test #5, [`FoldTests::net`]): no
//! two neighbouring steps of a line of the net turn by more than 170°. On the strip of a side that
//! is, for each of its rows `j`,
//!
//! ```text
//! (along)  angle(r_a(τ), r_(a+1)(τ)) ≤ 170°   for every a
//! (across) angle of the neighbouring steps of every column ≤ 170°
//! ```
//!
//! The test forgives a line that zigzags on a monotone curve only on the net's four sides, never on
//! a line inside, and the rows `j ≥ 1` are inside: for them the condition is exact, not only
//! sufficient.
//!
//! Short enough always serves along the side. A vector of length at most `|s| sin η` added to `s`
//! turns it by at most `η` (every ray at more than `η < 90°` from `s` is farther than `|s| sin η`
//! from its tip). So where `τ |e_a| + τ² |f_a| ≤ |s_a| sin η` at every step, each step is within `η`
//! of the side's own and each turn within `2η` of the side's: a side whose own turns are below
//! `170° − 2η` has a strip that passes. Every step also runs the side's own way,
//! `r_a(τ) · s_a > 0` ([`advances`]), from some length down; for G1 exactly while
//! `τ < |s_a|² / (−e_a · s_a)` at each step with `e_a · s_a < 0`, the product being linear in `τ`.
//!
//! Across it need not. With two curves and one condition the columns are `Q₀, Q₀ + τ T / 2, P₁`:
//! the steps are along `T` and `D − τ T / 2`, `D` the step to the other curve. Taking a multiple of
//! `T` from `D` never brings it nearer `T`, so the turn is at least the angle between `T` and `D`,
//! and tends to it as `τ → 0`. A side that has to leave its face at more than 170° from the way to
//! the other curve turns back at every length: such a surface is given as it is, and named
//! ([`SideNote::TurnsBack`]).
//!
//! What is done. A net that passes the test is not touched. Else the sides at strength 1, the
//! network's own length, are shortened together by steps of [`EASING`] down to [`MIN_STRENGTH`]
//! until the net passes, and each is then put back to its full length if the net still passes. A
//! strength is the factor `τ`, so the direction of the tangent, and with G2 the curvature, are met
//! as they were (the module documentation of [`super`]). A strength the caller chose is kept: it
//! was asked for, and one that overhangs is a surface callers build on purpose.
//!
//! Deviations: none (no upstream counterpart). Input is hostile: nothing here panics, the work is a
//! fixed number of nets, and a net that cannot be read leaves the surface as it was. No recursion.

use super::{
    at_strengths, check_folds, collapse_sides, gt, skinned, surface, Across, Coarse, Continuity,
    CurveId, Made, Network, Step, Stop, Tolerances, Track, MIN_STRENGTH, OP,
};
use crate::error::Result;
use crate::geom::spline_space::Linear;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::b_spline_surface::BSplineSurface;

/// Stitch's own readings of a control net that doubles back on itself. They belong to the surfaces,
/// a layer above the network, so whoever asks for the notes hands them in
/// (`NET_FOLD_TESTS` in `crate::surface::surface::assert_valid`).
#[derive(Clone, Copy, Debug)]
pub struct FoldTests {
    /// Whether the control net of a surface doubles back on itself.
    pub net: fn(&Kernel, &BSplineSurface) -> Result<bool>,
    /// Whether a line of a net's points turns back: the points, how many to a row, and whether
    /// its columns and its rows are closed.
    pub lines: fn(&[Vec3], usize, bool, bool) -> Result<bool>,
}

/// The factor between two lengths tried for a tangent. A choice: the length found is within a
/// quarter of the longest that passes, which also keeps the net off the 170° limit itself.
const EASING: f64 = 0.75;
/// The lengths tried between the full one and [`MIN_STRENGTH`]: `0.75^8 = 0.1001` is that strength.
const EASINGS: usize = 7;

/// What a caller may want to say about a conditioned side of a network surface that was built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SideNote {
    /// At its full length the tangent across this curve turns the surface's control net back on
    /// itself, so it was built at this tangent strength instead of 1.
    Eased {
        /// The curve.
        curve: CurveId,
        /// The tangent strength it was built with.
        strength: f64,
    },
    /// The surface's control net doubles back on itself beside this curve, and no shorter tangent
    /// tried cured it, or the tangent strength was the caller's own. The surface is as asked, but a
    /// check of the body it is stitched into refuses it.
    TurnsBack {
        /// The curve.
        curve: CurveId,
    },
}

/// A conditioned side: the net's rows beside it, and its curve.
struct Side {
    /// The curve runs along u (the side is a row of the net at an end of v); else along v.
    along_u: bool,
    /// The end of the other parameter it is at: 0 or 1.
    end: usize,
    /// How many rows beside the side's own its condition fixes: 1 for G1, 2 for G2.
    order: usize,
    curve: CurveId,
    strength: f64,
}

impl Side {
    /// Whether its tangent has the network's own length, which may be shortened.
    fn free(&self) -> bool {
        self.strength == 1.0
    }
}

/// The conditioned sides of a network whose curves are ordered: conditions sit on the first and
/// last curve of a direction only.
fn sides(us: &[Track], vs: &[Track]) -> Vec<Side> {
    let mut out = Vec::new();
    for (along_u, ts) in [(true, us), (false, vs)] {
        for (i, t) in ts.iter().enumerate() {
            if t.continuity() != Continuity::G0 {
                out.push(Side {
                    along_u,
                    end: usize::from(i != 0),
                    order: t.continuity().order(),
                    curve: t.id,
                    strength: t.strength(),
                });
            }
        }
    }
    out
}

/// Row `r` of the net beside `side` (0: the side itself), along the side; `None` past the net.
fn row(net: &[Vec<Vec3>], side: &Side, r: usize) -> Option<Vec<Vec3>> {
    let at = |n: usize| {
        if side.end == 0 {
            (r < n).then_some(r)
        } else {
            n.checked_sub(r.checked_add(1)?)
        }
    };
    if side.along_u {
        net.iter().map(|c| c.get(at(c.len())?).copied()).collect()
    } else {
        net.get(at(net.len())?).cloned()
    }
}

/// Whether every row the side's condition fixes runs the way the side does: each of its steps
/// within 90° of the side's own step beside it (a step of no length has no way).
fn advances(net: &[Vec<Vec3>], side: &Side) -> bool {
    let Some(own) = row(net, side, 0) else {
        return false;
    };
    (1..=side.order).all(|r| {
        row(net, side, r).is_some_and(|inner| {
            own.iter()
                .zip(own.iter().skip(1))
                .zip(inner.iter().zip(inner.iter().skip(1)))
                .all(|((a, b), (c, d))| {
                    let step = *b - *a;
                    !gt(step.length_squared(), 0.0) || gt(step.dot(*d - *c), 0.0)
                })
        })
    })
}

/// Whether the strip of the net of `rows` rows from `side` inward turns back, by the test's own
/// turn.
fn strip_turns(folds: &FoldTests, net: &[Vec<Vec3>], side: &Side, rows: usize) -> bool {
    let strip: Vec<Vec<Vec3>> = (0..rows).map_while(|r| row(net, side, r)).collect();
    let across = strip.first().map_or(0, Vec::len);
    let points: Vec<Vec3> = strip.into_iter().flatten().collect();
    (folds.lines)(&points, across, false, false).unwrap_or(false)
}

/// The side a net that doubles back does so beside: the first whose own strip turns back, else the
/// first that does with the next row in (a turn across, where the tangent ends), else the first.
fn at_fault(folds: &FoldTests, net: &[Vec<Vec3>], sides: &[Side]) -> Option<CurveId> {
    [1, 2]
        .into_iter()
        .find_map(|more| {
            sides
                .iter()
                .find(|s| strip_turns(folds, net, s, s.order + more))
                .map(|s| s.curve)
        })
        .or_else(|| sides.first().map(|s| s.curve))
}

/// Whether the control net of `s` doubles back on itself: Stitch's own test. A surface the test
/// cannot read is taken as one that does not, so that it is built as it always was; a cancel stops
/// the construction.
fn doubles_back(k: &Kernel, folds: &FoldTests, s: &BSplineSurface) -> Step<bool> {
    if let Ok(back) = (folds.net)(k, s) {
        Ok(back)
    } else {
        k.check_cancelled(OP)?;
        Ok(false)
    }
}

/// The fitted parts a loft's net is skinned from: another tangent length only scales them, with
/// no curve fitted again and no face asked again.
pub(super) struct Loft {
    pub(super) across_v: Across,
    pub(super) u_ctrl: Vec<Vec<Vec3>>,
    pub(super) der_index: [[Option<usize>; 2]; 2],
    pub(super) meet: [Option<Vec3>; 2],
}

impl Loft {
    /// The net with the tangent at each end of v `factors` times as long: the first derivatives
    /// times the factor, the second times its square. That is what the fields are at another
    /// strength: without curves across they are the natural ones, `a` and `c` proportional to the
    /// strength and the second derivative `II(T, T)` alone.
    fn net(&self, factors: [f64; 2], count: usize) -> Step<Vec<Vec<Vec3>>> {
        let mut ctrl = self.u_ctrl.clone();
        for (index, factor) in self.der_index.iter().zip(factors) {
            for (field, scale) in index.iter().zip([factor, factor * factor]) {
                let Some(f) = *field else {
                    continue;
                };
                if let Some(points) = ctrl.get_mut(f) {
                    for p in points {
                        *p = p.times(scale);
                    }
                }
            }
        }
        let mut net = skinned(
            &self.across_v,
            &ctrl,
            &self.der_index,
            &Coarse::default(),
            count,
        )?;
        collapse_sides(&mut net, &self.meet);
        Ok(net)
    }
}

/// How well a net tried serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fits {
    /// It doubles back.
    No,
    /// It passes the test, but a row beside a side that may be shortened still runs back.
    Passes,
    /// It passes, and every such row runs the way its side does.
    Advances,
}

/// The network at the tangent strengths `strengths` (one a side), and how well it serves; `None`
/// where there is none: a refusal, or a failure other than a cancel, only means that this length is
/// not the one, as the surface at the full length is there to be given.
#[allow(clippy::too_many_arguments)]
fn tried<'a>(
    k: &Kernel,
    folds: &FoldTests,
    made: &Made,
    us: &mut [Track<'a>],
    vs: &mut [Track<'a>],
    network: &Network,
    tol: Tolerances,
    extra: usize,
    sides: &[Side],
    strengths: &[f64],
) -> Step<Option<(BSplineSurface, Fits)>> {
    let mut attempt = || -> Step<(BSplineSurface, Fits)> {
        let other = if let Some(loft) = &made.loft {
            let mut factors = [1.0; 2];
            for (side, strength) in sides.iter().zip(strengths) {
                if side.free() {
                    if let Some(f) = factors.get_mut(side.end) {
                        *f = *strength;
                    }
                }
            }
            Made {
                su: made.su.clone(),
                sv: made.sv.clone(),
                net: loft.net(factors, made.su.count())?,
                // the strengths above 1 are the caller's, which are kept
                checks: made.checks.clone(),
                loft: None,
            }
        } else {
            let strength = |curve: CurveId, given: f64| {
                sides
                    .iter()
                    .zip(strengths)
                    .find(|(s, _)| s.curve == curve)
                    .map_or(given, |(_, x)| *x)
            };
            at_strengths(k, us, vs, network, tol, &strength)?
        };
        let s = surface(&other.su, &other.sv, &other.net)?;
        if doubles_back(k, folds, &s)? {
            return Ok((s, Fits::No));
        }
        if !other.checks.is_empty() {
            let mut at_one = || at_strengths(k, us, vs, network, tol, &|_, _| 1.0);
            check_folds(k, &other, &mut at_one, extra)?;
        }
        let forward = sides
            .iter()
            .filter(|s| s.free())
            .all(|s| advances(&other.net, s));
        Ok((
            s,
            if forward {
                Fits::Advances
            } else {
                Fits::Passes
            },
        ))
    };
    match attempt() {
        Ok(found) => Ok(Some(found)),
        Err(Stop::Refused(_)) => Ok(None),
        Err(Stop::Failed(_)) => {
            k.check_cancelled(OP)?;
            Ok(None)
        }
    }
}

/// The surface of `made`, with the tangents that turn it back over itself shortened (the module
/// documentation), and what was done: nothing to say, and `made`'s own net to the bit, where it
/// does not double back, or the caller hands in no tests to tell.
#[allow(clippy::too_many_arguments)]
pub(super) fn settle<'a>(
    k: &Kernel,
    folds: Option<&FoldTests>,
    made: &Made,
    us: &mut [Track<'a>],
    vs: &mut [Track<'a>],
    network: &Network,
    tol: Tolerances,
    extra: usize,
) -> Step<(BSplineSurface, Vec<SideNote>)> {
    let full = surface(&made.su, &made.sv, &made.net)?;
    let sides = sides(us, vs);
    let Some(folds) = folds.filter(|_| !sides.is_empty()) else {
        return Ok((full, Vec::new()));
    };
    if !doubles_back(k, folds, &full)? {
        return Ok((full, Vec::new()));
    }
    let turns = || -> Vec<SideNote> {
        at_fault(folds, &made.net, &sides)
            .map(|curve| SideNote::TurnsBack { curve })
            .into_iter()
            .collect()
    };
    if !sides.iter().any(Side::free) {
        return Ok((full, turns()));
    }
    let at = |length: f64| -> Vec<f64> {
        sides
            .iter()
            .map(|s| if s.free() { length } else { s.strength })
            .collect()
    };
    let mut attempt = |strengths: &[f64]| {
        tried(
            k, folds, made, us, vs, network, tol, extra, &sides, strengths,
        )
    };
    // The gentlest first: it says at once whether shorter tangents cure this net, and how well a
    // length can serve.
    let mut strengths = at(MIN_STRENGTH);
    let (mut best, goal) = match attempt(&strengths)? {
        Some((s, fits)) if fits > Fits::No => (s, fits),
        _ => return Ok((full, turns())),
    };
    let mut length = 1.0;
    for _ in 0..EASINGS {
        length *= EASING;
        let longer = at(length);
        if let Some((s, fits)) = attempt(&longer)? {
            if fits >= goal {
                (strengths, best) = (longer, s);
                break;
            }
        }
    }
    // Each side back to its full length where that serves as well: only the sides at fault are
    // shortened.
    if sides.iter().filter(|s| s.free()).count() > 1 {
        for (i, _) in sides.iter().enumerate().filter(|(_, s)| s.free()) {
            let mut back = strengths.clone();
            if let Some(x) = back.get_mut(i) {
                *x = 1.0;
            }
            if let Some((s, fits)) = attempt(&back)? {
                if fits >= goal {
                    (strengths, best) = (back, s);
                }
            }
        }
    }
    let notes = sides
        .iter()
        .zip(&strengths)
        .filter(|(s, strength)| **strength != s.strength)
        .map(|(s, strength)| SideNote::Eased {
            curve: s.curve,
            strength: *strength,
        })
        .collect();
    Ok((best, notes))
}
