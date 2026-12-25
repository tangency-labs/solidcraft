//! A dome over a planar loop: one smooth height field that is zero along the loop, leaves the
//! loop's plane there to a chosen order, and rises to one height inside.
//!
//! The shape is the loop's own, not the grid's: `h = H · (φ / max φ)^(k + 1)`, where `φ` solves
//! `Δφ = −1` inside the loop and is zero on it, and `k` is the order of contact with the plane.
//! `φ` is positive inside and grows from the loop at a finite slope, so `h` has exactly the
//! contact asked for and no waves of its own. Over a circle of radius `R`,
//! `φ = (R² − r²)/4`, so the dome is the surface of revolution `H · (1 − r²/R²)^(k + 1)`, a
//! polynomial the spline holds exactly.
//!
//! A corner of the loop that opens past 180°, to an angle `ω`, needs a higher power. There `φ`
//! grows from the corner only as `r^(π/ω)`, so the power above bends without bound beside it, and
//! a spline held to that ripples. A surface whose derivatives up to order `k + 1` are continuous,
//! and which touches the plane to order `k` along two lines that cross, has all of them zero at
//! the crossing, so it leaves it as `r^(k + 2)` at least: the power that does is
//! `(k + 2)·ω/π`, and the next whole number is taken ([`inward_corner`]).
//!
//! Both steps are linear least squares on one biquintic B-spline grid over the loop's box:
//! first `φ` (its Poisson residual at points inside the loop, its value along it), then `h` (the
//! power of `φ` inside, zero derivatives up to order `k` along the loop). Where the loop leaves a
//! control point without data, a small penalty on the jumps of the fifth derivative across the
//! knots continues the neighbouring polynomial (Eilers & Marx, *Flexible smoothing with B-splines
//! and penalties*, 1996); it is zero for every biquintic polynomial. That alone lets the surface
//! run away in the box's corners past the loop, where the trimmed face has none of it but the
//! operations that work on the whole surface (an offset, a box) do, so there the dome is asked,
//! lightly, to lie flat on the plane it touches along the loop, and to bend little.

use crate::basis::basis_derivatives_array;
use crate::fill::{check_projectable, inside_loop, loop_frame};
use crate::fill::{LoopFill, LoopFrame, MAX_CROWN, MAX_LOOP_POINTS, MIN_CROWN};
use crate::ordered_solve::Band;
use crate::spline::{invalid, HPoint, NurbsSurface, SplineError, SplineResult};
use cad_geom::det::DetMath as _;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;
use std::f64::consts::PI;

/// The highest order of contact with the loop's plane a dome is made for.
pub const MAX_CONTACT: usize = 3;

const DEGREE: usize = 5;
/// Basis functions alive in one cell, each way.
const ALIVE: usize = DEGREE + 1;
/// Rows of a basis table: the value and the derivatives up to the degree.
const ROWS: usize = DEGREE + 1;
/// Points inside the loop taken per cell, each way.
const PER_CELL: usize = 4;
/// Loop points per side the frame and the loop's size are read from.
const FRAME_POINTS: usize = 32;
/// A grid to try.
#[derive(Clone, Copy)]
struct Level {
    /// Spans across the box's shorter side.
    spans: usize,
    /// The weight that holds the dome to the loop's plane along the loop.
    hold: f64,
    /// The weight of the second derivatives past the loop, in cells, against the height inside.
    /// The dome is curved right up to the loop and flat past it asks for a break: with its height
    /// alone held, the surface rippled there more tightly than anywhere inside, and an offset of
    /// the whole surface folded.
    bend: f64,
    /// The power of `φ` where it is not the contact's own, for a loop with an inward corner.
    power: Option<usize>,
}

impl Level {
    /// The level with [`LIGHTER_BEND`].
    fn lighter(self) -> Level {
        Level {
            bend: LIGHTER_BEND,
            ..self
        }
    }
}

const fn level(spans: usize, hold: f64) -> Level {
    Level {
        spans,
        hold,
        bend: 1e-3,
        power: None,
    }
}

/// The grids tried, coarse to fine. The last one gives up some closeness to `φ`'s power inside,
/// where nothing is seen of it, for a loop held ten times closer. Beside an inward corner it is
/// seen, as ripples all over the dome, so a loop with one takes [`CORNER_SPANS`] instead.
const LEVELS: [Level; 5] = [
    level(8, 1e3),
    level(16, 1e3),
    level(32, 1e3),
    level(48, 1e3),
    level(48, 1e5),
];
/// [`Level::bend`] tried too where the finest grid does not keep the loop, or misses [`CLOSE`] by
/// no more than [`NEARLY`] times: the less is asked past the loop, the closer the dome is to all
/// that is asked on it and inside.
const LIGHTER_BEND: f64 = 1e-4;
const NEARLY: f64 = 3.0;
/// The spans of the grids tried with the power an inward corner needs.
const CORNER_SPANS: [usize; 3] = [48, 64, 96];
/// The weight of `φ`'s second derivatives past the loop against its Poisson residual inside, with
/// the power an inward corner needs. A loop with such a corner can leave much of its box empty,
/// and the penalty on the jumps alone leaves `φ` too loose there for its equations to be solved.
const PAST: f64 = 1e-4;
/// How far a corner has to open past 180° to count as an inward one: 1°. Under it `φ²` still
/// leaves the corner as `r^1.98`, which the grids hold as they hold a smooth side.
const INWARD: f64 = PI / 180.0;
/// How far from a corner, in parts of its sides, their directions there are read.
const CORNER_STEP: f64 = 1.0 / 1024.0;
/// Most spans along the box's longer side.
const MAX_SPANS: usize = 128;
/// The weight of `φ = 0` along the loop against its Poisson residual inside.
const EDGE_WEIGHT: f64 = 30.0;
/// The weights of the fifth derivative's jumps for `φ` and for the dome.
const JUMPS: [f64; 2] = [1e-6, 1e-10];
/// The weight of the points past the loop against those inside.
const OUTSIDE: f64 = 1e-5;
/// How far the dome may be from `φ`'s power inside the loop, in parts of its height, before a
/// finer grid is tried.
const CLOSE: f64 = 1e-4;
/// The cosine of the sharpest turn between two steps along the control net, 160°, before a finer
/// grid is tried: a net that turns back by 170° counts as folded, and an offset adds to a turn.
const SHARPEST: f64 = -0.94;

/// A dome over a loop ([`dome_loop`]).
#[derive(Clone, Debug, PartialEq)]
pub struct LoopDome {
    /// `S(u, v) = origin + u·axes[0] + v·axes[1] + h(u, v)·normal`.
    pub surface: NurbsSurface,
    /// The plane's origin.
    pub origin: Vec3,
    /// The surface's parameter directions, unit and square to each other.
    pub axes: [Vec3; 2],
    /// The plane's normal, its largest component positive.
    pub normal: Vec3,
    /// Whether the loop runs counter-clockwise about the normal.
    pub counter_clockwise: bool,
    /// The largest distance along the normal from a loop point to the surface.
    pub deviation: f64,
    /// The dome's highest point above the plane, with the crown's sign.
    pub height: f64,
}

/// The dome over the closed planar loop of `sides` curves (side `k` given by `point(k, t)`, as
/// [`crate::fill::fill_loop`] takes them). Its highest point is `crown` times the loop's size
/// above the plane, the size being the box's diagonal that function's crown is measured by; it
/// touches the plane along the loop to order `contact` (1 tangent, 2 with its curvature; clamped
/// to 1..=[`MAX_CONTACT`]).
///
/// The box is the smallest one with a side along the loop, so a rectangle's sides run along the
/// grid. Grids are tried from coarse to fine until every loop point is within `tol` of the
/// surface and the inside is close to the dome's own shape. A loop with a corner that opens past
/// 180° and no such grid takes the power of `φ` that corner needs, which leaves the plane more
/// slowly along the whole loop. A loop with no such corner ([`opens_inward`]) has nothing to gain
/// from it, and is refused.
///
/// # Errors
/// A crown outside [`MIN_CROWN`]..=[`MAX_CROWN`] or a tolerance that is not positive; a loop that
/// is not finite, encloses no area or crosses itself; a loop no grid follows within `tol`.
pub fn dome_loop(
    sides: usize,
    point: &mut dyn FnMut(usize, f64) -> Option<Vec3>,
    tol: f64,
    crown: f64,
    contact: usize,
) -> SplineResult<LoopDome> {
    check(sides, tol, crown)?;
    let seats = sample(&vec![FRAME_POINTS; sides], point)?;
    let plan = Plan::new(&seats)?;
    let height = crown * plan.size;
    let corner = inward_corner(&plan, sides, point);
    raise(&plan, &seats, point, tol, height, contact, None, corner)
}

/// The height field `fill` (of the loop of `sides` curves `point`, which need not be planar) with
/// the dome over the loop's outline on its plane added to its heights: the middle rises by `crown`
/// times the loop's size, and along the loop the surface leaves as the fill does, to order
/// `contact`. Both are fitted on one even biquintic grid over the loop's smallest box, the first
/// that keeps their sum within `tol` of the loop.
///
/// # Errors
/// As [`dome_loop`].
pub fn dome_on_fill(
    fill: &LoopFill,
    sides: usize,
    point: &mut dyn FnMut(usize, f64) -> Option<Vec3>,
    tol: f64,
    crown: f64,
    contact: usize,
) -> SplineResult<LoopDome> {
    check(sides, tol, crown)?;
    let seats = sample(&vec![FRAME_POINTS; sides], point)?;
    let [u, v] = fill.surface.domain();
    let [x, y] = fill.axes;
    let frame = LoopFrame {
        o: fill.origin,
        x,
        y,
        n: fill.normal,
        counter_clockwise: fill.counter_clockwise,
    };
    let plan = Plan {
        size: (u[1] - u[0]).det_hypot(v[1] - v[0]),
        ..Plan::on(frame, &seats)?
    };
    // Past the fill's own box its heights go on as at the box's side: nothing of the face is there.
    let below = |[a, b]: [f64; 2]| {
        let [across, along] = plan.axes;
        let at = across * (plan.lo[0] + a * plan.unit) + along * (plan.lo[1] + b * plan.unit);
        let (a, b) = (at.dot(x).max(u[0]), at.dot(y).max(v[0]));
        let p = fill.surface.eval(a.min(u[1]), b.min(v[1])).ok()?;
        Some((p - fill.origin).dot(fill.normal))
    };
    raise(
        &plan,
        &seats,
        point,
        tol,
        crown * plan.size,
        contact,
        Some(&below),
        None,
    )
}

/// Refuses hostile input.
fn check(sides: usize, tol: f64, crown: f64) -> SplineResult<()> {
    if sides == 0 || sides.saturating_mul(FRAME_POINTS) > MAX_LOOP_POINTS / 2 {
        return Err(SplineError::TooLarge(format!("a loop of {sides} sides")));
    }
    if !(tol.is_finite() && tol > 0.0) {
        return invalid("the dome's tolerance must be positive");
    }
    if !(MIN_CROWN..=MAX_CROWN).contains(&crown) {
        return invalid("the crown must be between -0.9 and 3");
    }
    Ok(())
}

/// The dome `height` high over the plan's plane, on the first grid that keeps it within `tol` of
/// the loop; with the heights `below` (at a place in the box's unit), standing on them. Where no
/// grid does and the loop has an inward corner of the angle `corner`, the power of `φ` that
/// corner needs is tried.
fn raise(
    plan: &Plan,
    seats: &[Vec3],
    point: &mut dyn FnMut(usize, f64) -> Option<Vec3>,
    tol: f64,
    height: f64,
    contact: usize,
    below: Below,
    corner: Option<f64>,
) -> SplineResult<LoopDome> {
    let contact = contact.clamp(1, MAX_CONTACT);
    let mut fit = |level: &Level| fit(plan, seats, point, height, contact, level, below);
    let mut off = f64::INFINITY;
    // The finest dome so far that keeps the loop without folding: what is left when no grid is as
    // close as asked inside, or the finer ones cannot be solved.
    let mut kept = None;
    // The last grid only ripples beside an inward corner.
    let levels = LEVELS.len() - usize::from(corner.is_some());
    for (index, level) in LEVELS.iter().take(levels).enumerate() {
        let Some(made) = fit(level)? else { continue };
        off = off.min(made.dome.deviation);
        let keeps = made.dome.deviation <= tol;
        if index + 2 < LEVELS.len() {
            if keeps && !made.folds {
                if made.miss <= CLOSE {
                    return Ok(made.dome);
                }
                kept = Some(made.dome);
            }
            continue;
        }
        if !keeps || (made.miss > CLOSE && made.miss <= NEARLY * CLOSE) {
            if let Some(lighter) = fit(&level.lighter())? {
                off = off.min(lighter.dome.deviation);
                if lighter.dome.deviation <= tol && (!keeps || lighter.miss <= CLOSE) {
                    return Ok(lighter.dome);
                }
            }
        }
        if keeps {
            return Ok(made.dome);
        }
    }
    // The finest grids can be too large to solve: then the one before them, with less asked too.
    if kept.is_none() {
        if let Some(made) = fit(&level(32, 1e3).lighter())? {
            off = off.min(made.dome.deviation);
            if made.dome.deviation <= tol && !made.folds {
                kept = Some(made.dome);
            }
        }
    }
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let Some(corner) = corner else {
        return Err(SplineError::Unsupported(format!(
            "a dome over this loop (it stays {off:e} off the loop, tolerance {tol:e})"
        )));
    };
    let power = corner_power(contact, corner);
    for spans in CORNER_SPANS {
        let level = Level {
            power: Some(power),
            ..level(spans, 1e3)
        };
        if let Some(made) = fit(&level)? {
            off = off.min(made.dome.deviation);
            if made.dome.deviation <= tol && !made.folds {
                return Ok(made.dome);
            }
        }
    }
    Err(SplineError::Unsupported(format!(
        "a smooth crown on this loop; a lower crown, or a loop whose corners point inward less, \
         may work (the closest dome stays {off:e} off the loop, tolerance {tol:e})"
    )))
}

/// Whether the closed planar loop of `sides` curves ([`dome_loop`]) has a corner between two of its
/// sides that opens past 180° inside, by more than 1°. Never so for a convex loop, nor for a loop
/// no plane is found for.
pub fn opens_inward(sides: usize, point: &mut dyn FnMut(usize, f64) -> Option<Vec3>) -> bool {
    if sides == 0 || sides.saturating_mul(FRAME_POINTS) > MAX_LOOP_POINTS / 2 {
        return false;
    }
    sample(&vec![FRAME_POINTS; sides], point)
        .and_then(|seats| Plan::new(&seats))
        .is_ok_and(|plan| inward_corner(&plan, sides, point).is_some())
}

/// The widest angle the loop opens to inside at a corner between two of its sides, where that is
/// past 180° by [`INWARD`]; `None` for a loop with no such corner.
///
/// The directions are chords of the sides, whose ends are three points of the loop in its order. On
/// a convex loop such points never turn away from the inside, however long the chords, so it has
/// none, whatever its sides.
fn inward_corner(
    plan: &Plan,
    sides: usize,
    point: &mut dyn FnMut(usize, f64) -> Option<Vec3>,
) -> Option<f64> {
    let mut at = |k: usize, t: f64| {
        let p = point(k, t).filter(|p| p.is_finite());
        p.map(|p| plan.project(p).0)
    };
    let mut widest = PI + INWARD;
    let mut found = None;
    for k in 0..sides {
        let before = at((k + sides - 1) % sides, 1.0 - CORNER_STEP)?;
        let corner = at(k, 0.0)?;
        let after = at(k, CORNER_STEP)?;
        let a = [corner[0] - before[0], corner[1] - before[1]];
        let b = [after[0] - corner[0], after[1] - corner[1]];
        // How far the loop turns towards its inside.
        let left = (a[0] * b[1] - a[1] * b[0]).det_atan2(a[0] * b[0] + a[1] * b[1]);
        let turn = if plan.counter_clockwise { left } else { -left };
        if PI - turn > widest {
            widest = PI - turn;
            found = Some(widest);
        }
    }
    found
}

/// The power of `φ` that leaves every corner of a loop as a surface smooth enough does, `corner`
/// being its widest inward one's angle `ω`: at least `(contact + 2)·ω/π`.
fn corner_power(contact: usize, corner: f64) -> usize {
    let least = contact + 2;
    // An angle is under a full turn, so the power is at most twice that.
    (least..2 * least)
        .find(|power| *power as f64 * PI >= least as f64 * corner)
        .unwrap_or(2 * least)
}

/// Heights a dome stands on, at a place in the box's unit.
type Below<'a> = Option<&'a dyn Fn([f64; 2]) -> Option<f64>>;

/// A dome one grid makes.
struct Fit {
    dome: LoopDome,
    /// How far it is from `φ`'s power inside, in parts of its height.
    miss: f64,
    /// Whether its control net turns back on itself ([`SHARPEST`]).
    folds: bool,
}

/// The dome `level`'s grid makes over the loop; `None` where the loop is too long for the grid or
/// its equations cannot be solved.
fn fit(
    plan: &Plan,
    seats: &[Vec3],
    point: &mut dyn FnMut(usize, f64) -> Option<Vec3>,
    height: f64,
    contact: usize,
    level: &Level,
    below: Below,
) -> SplineResult<Option<Fit>> {
    let grid = Grid::new(plan, level.spans);
    let counts = grid.loop_counts(plan, seats);
    if counts.iter().sum::<usize>() > MAX_LOOP_POINTS / 2 {
        return Ok(None);
    }
    // Twice as many points as are fitted: the ones between are only checked.
    let doubled: Vec<usize> = counts.iter().map(|c| 2 * c).collect();
    let all = sample(&doubled, point)?;
    let checked: Vec<([f64; 2], f64)> = all.iter().map(|p| plan.project(*p)).collect();
    let seen: Vec<([f64; 2], f64)> = checked.iter().step_by(2).copied().collect();
    let rim: Vec<[f64; 2]> = seen.iter().map(|(q, _)| *q).collect();
    let Ok((net, miss)) = grid.dome(&rim, contact, level) else {
        return Ok(None);
    };
    // What stands on other heights is one net of both, at its own size.
    let (net, scale) = match below {
        None => (net, height),
        Some(below) => {
            let Ok(base) = grid.follow(below, &seen, level) else {
                return Ok(None);
            };
            let sum = net.iter().zip(&base).map(|(h, b)| h * height + b);
            (sum.collect(), 1.0)
        }
    };
    let deviation = checked
        .iter()
        .map(|(q, z)| (scale * grid.value(&net, *q) - z).abs());
    let deviation = deviation.fold(0.0f64, f64::max);
    if !deviation.is_finite() {
        return Ok(None);
    }
    Ok(Some(Fit {
        folds: grid.folds(&net, scale / plan.unit),
        dome: LoopDome {
            surface: grid.surface(plan, &net, scale)?,
            origin: plan.origin,
            axes: plan.axes,
            normal: plan.normal,
            counter_clockwise: plan.counter_clockwise,
            deviation,
            height,
        },
        miss,
    }))
}

/// The loop's points, `counts[k]` along side `k` from its start, side by side.
fn sample(
    counts: &[usize],
    point: &mut dyn FnMut(usize, f64) -> Option<Vec3>,
) -> SplineResult<Vec<Vec3>> {
    let mut out = Vec::with_capacity(counts.iter().sum());
    for (k, &count) in counts.iter().enumerate() {
        for i in 0..count {
            let t = i as f64 / count as f64;
            let p = point(k, t).filter(|p| p.is_finite());
            out.push(p.ok_or_else(|| {
                SplineError::Invalid(format!("side {k} has no finite point at {t}"))
            })?);
        }
    }
    Ok(out)
}

/// The least and greatest coordinates of `points`.
fn extent(points: impl Iterator<Item = [f64; 2]>) -> [[f64; 2]; 2] {
    points.fold(
        [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]],
        |[lo, hi], q| {
            [
                [lo[0].min(q[0]), lo[1].min(q[1])],
                [hi[0].max(q[0]), hi[1].max(q[1])],
            ]
        },
    )
}

/// The plane the dome stands on, its axes along the loop's smallest box, and that box.
struct Plan {
    origin: Vec3,
    axes: [Vec3; 2],
    normal: Vec3,
    counter_clockwise: bool,
    lo: [f64; 2],
    hi: [f64; 2],
    /// The longer side of the box: the unit lengths are fitted in.
    unit: f64,
    size: f64,
}

impl Plan {
    fn new(points: &[Vec3]) -> SplineResult<Plan> {
        // The frame and the box `fill_loop` measures the loop's size by.
        let every_other: Vec<Vec3> = points.iter().step_by(2).copied().collect();
        Plan::on(loop_frame(&every_other)?, points)
    }

    /// The loop's box on the plane of `frame`.
    fn on(frame: LoopFrame, points: &[Vec3]) -> SplineResult<Plan> {
        let LoopFrame {
            o,
            x,
            y,
            n,
            counter_clockwise,
        } = frame;
        let flat: Vec<[f64; 2]> = points
            .iter()
            .map(|p| [(*p - o).dot(x), (*p - o).dot(y)])
            .collect();
        check_projectable(points, &flat)?;
        let [lo, hi] = extent(flat.iter().copied());
        let size = 1.02 * (hi[0] - lo[0]).det_hypot(hi[1] - lo[1]);
        // The smallest box with a side along a step of the loop; the frame's own unless another
        // is certainly smaller.
        let turned = |[c, s]: [f64; 2]| {
            extent(
                flat.iter()
                    .map(|q| [q[0] * c + q[1] * s, q[1] * c - q[0] * s]),
            )
        };
        let area = |[lo, hi]: [[f64; 2]; 2]| (hi[0] - lo[0]) * (hi[1] - lo[1]);
        let mut along = [1.0, 0.0];
        let mut least = area([lo, hi]);
        for (a, b) in flat.iter().zip(flat.iter().cycle().skip(1)) {
            let step = [b[0] - a[0], b[1] - a[1]];
            let length = step[0].det_hypot(step[1]);
            if !(length > 0.0) {
                continue;
            }
            let turn = [step[0] / length, step[1] / length];
            let this = area(turned(turn));
            if this < least * (1.0 - 1e-6) {
                (along, least) = (turn, this);
            }
        }
        let [lo, hi] = turned(along);
        // `u` runs across the shorter side: the equations are then the most narrowly banded.
        if hi[0] - lo[0] > hi[1] - lo[1] {
            along = [along[1], -along[0]];
        }
        let [lo, hi] = turned(along);
        let pad = [0.01 * (hi[0] - lo[0]), 0.01 * (hi[1] - lo[1])];
        let lo = [lo[0] - pad[0], lo[1] - pad[1]];
        let hi = [hi[0] + pad[0], hi[1] + pad[1]];
        let unit = hi[1] - lo[1];
        if !(hi[0] - lo[0] > 0.0 && unit.is_finite() && size.is_finite()) {
            return invalid("the loop's extent is not finite");
        }
        let axes = [x * along[0] + y * along[1], y * along[0] - x * along[1]];
        Ok(Plan {
            origin: o,
            axes,
            normal: n,
            counter_clockwise,
            lo,
            hi,
            unit,
            size,
        })
    }

    /// A point's place in the box, in the box's unit, and its height above the plane.
    fn project(&self, p: Vec3) -> ([f64; 2], f64) {
        let d = p - self.origin;
        let [x, y] = self.axes;
        let at = [
            (d.dot(x) - self.lo[0]) / self.unit,
            (d.dot(y) - self.lo[1]) / self.unit,
        ];
        (at, d.dot(self.normal))
    }
}

/// One direction's basis at a parameter: the first function alive there, and the derivatives of
/// the ones alive, `rows[order][function]`.
#[derive(Clone, Copy)]
struct Basis {
    first: usize,
    rows: [[f64; ALIVE]; ROWS],
}

/// The products of two directions' basis derivatives at a point, `u`'s function fastest.
struct Row {
    first: [usize; 2],
    values: [f64; ALIVE * ALIVE],
}

impl Row {
    fn new(u: &Basis, v: &Basis, orders: &[[usize; 2]]) -> Row {
        let mut values = [0.0; ALIVE * ALIVE];
        for &[du, dv] in orders {
            let (Some(a), Some(b)) = (u.rows.get(du), v.rows.get(dv)) else {
                continue;
            };
            for (chunk, wv) in values.chunks_exact_mut(ALIVE).zip(b) {
                for (slot, wu) in chunk.iter_mut().zip(a) {
                    *slot += wu * wv;
                }
            }
        }
        Row {
            first: [u.first, v.first],
            values,
        }
    }

    /// The row's entries as `(control point, factor)`, control points ascending.
    fn terms(&self, across: usize) -> [(usize, f64); ALIVE * ALIVE] {
        let mut out = [(0, 0.0); ALIVE * ALIVE];
        for (t, (slot, value)) in out.iter_mut().zip(self.values).enumerate() {
            let at = (self.first[1] + t / ALIVE) * across + self.first[0] + t % ALIVE;
            *slot = (at, value);
        }
        out
    }
}

/// A least-squares problem on the grid's control heights, as banded normal equations.
struct Equations {
    band: Band,
    right: Vec<f64>,
    across: usize,
}

impl Equations {
    /// Add `weight · (row · c − target)²`.
    fn add(&mut self, row: &Row, target: f64, weight: f64) {
        let terms = row.terms(self.across);
        for (t, &(r, a)) in terms.iter().enumerate() {
            let scaled = weight * a;
            if let Some(slot) = self.right.get_mut(r) {
                *slot += scaled * target;
            }
            for &(s, b) in terms.iter().skip(t) {
                self.band.add(r, s, scaled * b);
            }
        }
    }

    /// Add what is asked at a point past the loop that stands for the area `share`: lightly to be
    /// `height` high, and with the weight `bend` not to curve.
    fn add_past(&mut self, [u, v]: [&Basis; 2], height: f64, share: f64, bend: f64) {
        self.add(&Row::new(u, v, &[[0, 0]]), height, OUTSIDE * share);
        for order in [[2, 0], [1, 1], [0, 2]] {
            self.add(&Row::new(u, v, &[order]), 0.0, bend * share);
        }
    }

    fn solve(self) -> SplineResult<Vec<f64>> {
        Ok(self.band.solve(self.right)?)
    }
}

/// One direction of a biquintic height field's grid: clamped uniform knots over `[0, side]`.
struct Axis {
    spans: usize,
    side: f64,
    knots: Vec<f64>,
}

/// Clamped uniform knots of [`DEGREE`] over `[lo, hi]`.
fn knots(spans: usize, lo: f64, hi: f64) -> Vec<f64> {
    let mut out = vec![lo; DEGREE + 1];
    out.extend((1..spans).map(|i| lo + (hi - lo) * i as f64 / spans as f64));
    out.extend([hi; DEGREE + 1]);
    out
}

impl Axis {
    fn new(spans: usize, side: f64) -> Axis {
        Axis {
            spans,
            side,
            knots: knots(spans, 0.0, side),
        }
    }

    /// The length of a span.
    fn step(&self) -> f64 {
        self.side / self.spans as f64
    }

    /// Its control points.
    fn count(&self) -> usize {
        self.spans + DEGREE
    }

    fn basis(&self, x: f64, order: usize) -> SplineResult<Basis> {
        let x = x.clamp(0.0, self.side);
        let table = basis_derivatives_array::<ROWS>(&self.knots, DEGREE, self.count(), x, order);
        let Some((first, table)) = table else {
            return invalid("a point is off the dome's grid");
        };
        let mut rows = [[0.0; ALIVE]; ROWS];
        for (row, from) in rows.iter_mut().zip(table) {
            for (slot, value) in row.iter_mut().zip(from) {
                *slot = value;
            }
        }
        Ok(Basis { first, rows })
    }

    /// An even lattice of [`PER_CELL`] points a span, with the basis up to the second derivative.
    fn lattice(&self) -> SplineResult<Vec<(f64, Basis)>> {
        (0..self.spans * PER_CELL)
            .map(|i| {
                let x = (i as f64 + 0.5) * self.step() / PER_CELL as f64;
                Ok((x, self.basis(x, 2)?))
            })
            .collect()
    }

    /// At each inner knot, the first control point beside it and the jump of the fifth derivative
    /// across it, taken in spans, as factors on that control point and the ones after it.
    fn jumps(&self) -> SplineResult<Vec<(usize, [f64; ALIVE + 1])>> {
        let scale = crate::powi(self.step(), DEGREE as i32);
        let fifth = |s: usize| self.basis((s as f64 + 0.5) * self.step(), DEGREE);
        (1..self.spans)
            .map(|s| {
                let (before, after) = (fifth(s - 1)?, fifth(s)?);
                let ([.., old], [.., new]) = (before.rows, after.rows);
                let mut jump = [0.0; ALIVE + 1];
                for (slot, value) in jump.iter_mut().zip(old) {
                    *slot -= value * scale;
                }
                for (slot, value) in jump.iter_mut().skip(1).zip(new) {
                    *slot += value * scale;
                }
                Ok((before.first, jump))
            })
            .collect()
    }

    /// The mean of each control point's knots, for the knots `knots`.
    fn averages(&self, knots: &[f64]) -> Vec<f64> {
        let inner = knots.get(1..).unwrap_or_default();
        let means = inner
            .windows(DEGREE)
            .map(|w| w.iter().sum::<f64>() / DEGREE as f64);
        means.take(self.count()).collect()
    }
}

/// The grid over the plan's box, in the box's unit.
struct Grid {
    u: Axis,
    v: Axis,
}

impl Grid {
    /// `level` spans across the box's shorter side, and as many along the longer as keep the
    /// cells about square.
    fn new(plan: &Plan, level: usize) -> Grid {
        let side = (plan.hi[0] - plan.lo[0]) / plan.unit;
        let along = (level as f64 / side).round().min(MAX_SPANS as f64) as usize;
        Grid {
            u: Axis::new(level, side),
            v: Axis::new(along.max(level), 1.0),
        }
    }

    /// How many points to fit along each side: about four a cell where the side runs fastest.
    fn loop_counts(&self, plan: &Plan, seats: &[Vec3]) -> Vec<usize> {
        let (du, dv) = (self.u.step(), self.v.step());
        let at: Vec<[f64; 2]> = seats.iter().map(|p| plan.project(*p).0).collect();
        let steps: Vec<f64> = at
            .iter()
            .zip(at.iter().cycle().skip(1))
            .map(|(a, b)| ((b[0] - a[0]).abs() / du).max((b[1] - a[1]).abs() / dv))
            .collect();
        steps
            .chunks(FRAME_POINTS)
            .map(|side| {
                let fastest = side.iter().copied().fold(0.0f64, f64::max) * FRAME_POINTS as f64;
                (4.0 * fastest).ceil().clamp(16.0, MAX_LOOP_POINTS as f64) as usize
            })
            .collect()
    }

    fn at(&self, q: [f64; 2], order: usize) -> SplineResult<[Basis; 2]> {
        Ok([self.u.basis(q[0], order)?, self.v.basis(q[1], order)?])
    }

    /// The derivatives `orders` (summed) of the net's height at a point with those bases.
    fn read(&self, net: &[f64], u: &Basis, v: &Basis, orders: &[[usize; 2]]) -> f64 {
        let terms = Row::new(u, v, orders).terms(self.u.count());
        terms
            .iter()
            .map(|&(k, a)| a * net.get(k).copied().unwrap_or(f64::NAN))
            .sum()
    }

    fn value(&self, net: &[f64], q: [f64; 2]) -> f64 {
        self.at(q, 0)
            .map_or(f64::NAN, |[u, v]| self.read(net, &u, &v, &[[0, 0]]))
    }

    /// Equations holding only the penalty on the fifth derivative's jumps across the knots, each
    /// squared jump weighed by `weight` times a cell's area.
    fn equations(&self, weight: f64) -> SplineResult<Equations> {
        let (across, along) = (self.u.count(), self.v.count());
        let mut band = Band::new(across * along, (DEGREE + 1) * across)?;
        let weight = weight * self.u.step() * self.v.step();
        // Along u in every row of the net, then along v in every column.
        for (axis, stride, other, lines) in
            [(&self.u, 1, across, along), (&self.v, across, 1, across)]
        {
            for (first, jump) in axis.jumps()? {
                for line in 0..lines {
                    let start = line * other + first * stride;
                    for (k, a) in jump.iter().enumerate() {
                        for (l, b) in jump.iter().enumerate().skip(k) {
                            band.add(start + k * stride, start + l * stride, weight * a * b);
                        }
                    }
                }
            }
        }
        Ok(Equations {
            band,
            right: vec![0.0; across * along],
            across,
        })
    }

    /// The control heights of the dome of height 1 over the loop `rim`, and how far it is from
    /// `φ`'s power inside. `level` weighs the contact along the loop and what is asked past it,
    /// and gives the power where it is not `contact + 1`.
    fn dome(
        &self,
        rim: &[[f64; 2]],
        contact: usize,
        level: &Level,
    ) -> SplineResult<(Vec<f64>, f64)> {
        let area = self.u.step() * self.v.step();
        let step = area.sqrt();
        let share = area / (PER_CELL * PER_CELL) as f64;
        // An even lattice of points, inside the loop and past it.
        let (us, vs) = (self.u.lattice()?, self.v.lattice()?);
        let (mut inside, mut outside) = (Vec::new(), Vec::new());
        for (v, bv) in &vs {
            for (u, bu) in &us {
                if inside_loop([*u, *v], rim) {
                    inside.push(([*u, *v], bu, bv));
                } else {
                    outside.push((bu, bv));
                }
            }
        }
        // Each loop point with its basis and the length of loop it stands for.
        let gap = |a: &[f64; 2], b: &[f64; 2]| (b[0] - a[0]).det_hypot(b[1] - a[1]);
        let m = rim.len();
        let mut edge = Vec::with_capacity(m);
        for (k, q) in rim.iter().enumerate() {
            let (Some(before), Some(after)) = (rim.get((k + m - 1) % m), rim.get((k + 1) % m))
            else {
                continue;
            };
            edge.push((
                self.at(*q, contact)?,
                0.5 * (gap(before, q) + gap(q, after)),
            ));
        }
        // φ: its Poisson residual inside, zero along the loop.
        let mut poisson = self.equations(JUMPS[0] / (area * area))?;
        for (_, u, v) in &inside {
            poisson.add(&Row::new(u, v, &[[2, 0], [0, 2]]), -1.0, share);
        }
        for ([u, v], length) in &edge {
            let weight = EDGE_WEIGHT * length / (area * step);
            poisson.add(&Row::new(u, v, &[[0, 0]]), 0.0, weight);
        }
        if level.power.is_some() {
            for (u, v) in &outside {
                for order in [[2, 0], [1, 1], [0, 2]] {
                    poisson.add(&Row::new(u, v, &[order]), 0.0, PAST * share);
                }
            }
        }
        let phi = poisson.solve()?;
        let depth: Vec<f64> = inside
            .iter()
            .map(|(_, u, v)| self.read(&phi, u, v, &[[0, 0]]).max(0.0))
            .collect();
        let deepest = depth.iter().copied().fold(0.0f64, f64::max);
        if !(deepest > 0.0 && deepest.is_finite()) {
            return invalid("the loop has no inside for a dome");
        }
        // The dome: φ's power inside, every derivative up to the contact zero along the loop.
        let exponent = level.power.unwrap_or(contact + 1) as i32;
        let power = |phi: f64| crate::powi(phi / deepest, exponent);
        let shape: Vec<f64> = depth.iter().map(|p| power(*p)).collect();
        let mut dome = self.equations(JUMPS[1])?;
        for ((_, u, v), target) in inside.iter().zip(&shape) {
            dome.add(&Row::new(u, v, &[[0, 0]]), *target, share);
        }
        for (u, v) in &outside {
            dome.add_past([u, v], 0.0, share, level.bend * area * area);
        }
        for ([u, v], length) in &edge {
            for order in 0..=contact {
                let weight = level.hold * step * length * crate::powi(step, 2 * order as i32);
                for du in 0..=order {
                    dome.add(&Row::new(u, v, &[[du, order - du]]), 0.0, weight);
                }
            }
        }
        let mut net = dome.solve()?;
        let mut miss = 0.0f64;
        let mut top = (f64::NEG_INFINITY, [0.0; 2]);
        for ((q, u, v), target) in inside.iter().zip(&shape) {
            let h = self.read(&net, u, v, &[[0, 0]]);
            miss = miss.max((h - target).abs());
            if h > top.0 {
                top = (h, *q);
            }
        }
        let peak = self.peak(&net, top);
        if !(peak > 0.5 && peak.is_finite() && miss.is_finite()) {
            return invalid("the dome is not finite");
        }
        for h in &mut net {
            *h /= peak;
        }
        Ok((net, miss))
    }

    /// The control heights of the surface that follows the heights `f` inside the loop `rim` and,
    /// with `level`'s weights, past it. Along it, it is held to the loop's own heights, given with
    /// its places: `f` may use up the tolerance there itself.
    fn follow(
        &self,
        f: &dyn Fn([f64; 2]) -> Option<f64>,
        rim: &[([f64; 2], f64)],
        level: &Level,
    ) -> SplineResult<Vec<f64>> {
        let step = (self.u.step() * self.v.step()).sqrt();
        let share = step * step / (PER_CELL * PER_CELL) as f64;
        let height = |q: [f64; 2]| {
            let h = f(q).filter(|h| h.is_finite());
            h.ok_or_else(|| SplineError::Invalid("no height below a dome".into()))
        };
        let loop_only: Vec<[f64; 2]> = rim.iter().map(|(q, _)| *q).collect();
        let mut net = self.equations(JUMPS[1])?;
        let (us, vs) = (self.u.lattice()?, self.v.lattice()?);
        for (v, bv) in &vs {
            for (u, bu) in &us {
                let q = [*u, *v];
                if inside_loop(q, &loop_only) {
                    net.add(&Row::new(bu, bv, &[[0, 0]]), height(q)?, share);
                } else {
                    let bend = level.bend * crate::powi(step, 4);
                    net.add_past([bu, bv], height(q)?, share, bend);
                }
            }
        }
        for ((q, z), (next, _)) in rim.iter().zip(rim.iter().cycle().skip(1)) {
            let length = (next[0] - q[0]).det_hypot(next[1] - q[1]);
            let [u, v] = self.at(*q, 0)?;
            net.add(&Row::new(&u, &v, &[[0, 0]]), *z, level.hold * step * length);
        }
        net.solve()
    }

    /// The net's greatest height near its highest sample `(height, place)`: Newton's method on the
    /// gradient, kept only while it climbs.
    fn peak(&self, net: &[f64], (mut height, mut q): (f64, [f64; 2])) -> f64 {
        for _ in 0..12 {
            let Ok([u, v]) = self.at(q, 2) else { break };
            let read = |du: usize, dv: usize| self.read(net, &u, &v, &[[du, dv]]);
            let (gu, gv) = (read(1, 0), read(0, 1));
            let (uu, uv, vv) = (read(2, 0), read(1, 1), read(0, 2));
            let det = uu * vv - uv * uv;
            if !(det > 0.0 && uu < 0.0) {
                break;
            }
            let next = [
                q[0] - (vv * gu - uv * gv) / det,
                q[1] - (uu * gv - uv * gu) / det,
            ];
            let there = self.value(net, next);
            if !(there > height) {
                break;
            }
            (height, q) = (there, next);
        }
        height
    }

    /// Whether the control net, `height` box sides high, turns more sharply than [`SHARPEST`]
    /// between two steps along a row or a column.
    fn folds(&self, net: &[f64], height: f64) -> bool {
        let across = self.u.count();
        let sharp = |places: &[f64], line: &mut dyn Iterator<Item = f64>| {
            let mut before: Option<[f64; 2]> = None;
            let mut from: Option<[f64; 2]> = None;
            for (x, h) in places.iter().zip(line) {
                let here = [*x, h * height];
                if let Some([x0, h0]) = from.replace(here) {
                    let step = [here[0] - x0, here[1] - h0];
                    let length = step[0].det_hypot(step[1]);
                    let turn = [step[0] / length, step[1] / length];
                    let last = before.replace(turn);
                    if last.is_some_and(|l| l[0] * turn[0] + l[1] * turn[1] < SHARPEST) {
                        return true;
                    }
                }
            }
            false
        };
        let (us, vs) = (
            self.u.averages(&self.u.knots),
            self.v.averages(&self.v.knots),
        );
        net.chunks(across)
            .any(|row| sharp(&us, &mut row.iter().copied()))
            || (0..across).any(|i| sharp(&vs, &mut net.iter().skip(i).step_by(across).copied()))
    }

    /// The surface of the net, `height` times as high, on the plan's plane.
    fn surface(&self, plan: &Plan, net: &[f64], height: f64) -> SplineResult<NurbsSurface> {
        let knots = [
            knots(self.u.spans, plan.lo[0], plan.hi[0]),
            knots(self.v.spans, plan.lo[1], plan.hi[1]),
        ];
        let (us, vs) = (self.u.averages(&knots[0]), self.v.averages(&knots[1]));
        let [x, y] = plan.axes;
        let mut heights = net.iter();
        let mut ctrl = Vec::with_capacity(net.len());
        for v in &vs {
            for u in &us {
                let h = height * heights.next().copied().unwrap_or(f64::NAN);
                let p = plan.origin + x * *u + y * *v + plan.normal * h;
                ctrl.push(HPoint::weighted(p, 1.0));
            }
        }
        NurbsSurface::from_homogeneous([DEGREE, DEGREE], knots, ctrl)
    }
}

#[cfg(test)]
#[path = "loop_dome_tests.rs"]
mod tests;
