//! A relief: a height given at points of a surface, raised along the surface's normal as a smooth
//! spline surface, so what carries it stays an exact solid.
//!
//! The heights become an [`OffsetField`] on uniform cubic knots, its vectors along the surface's
//! unit normal. The coefficients are the cubic quasi-interpolant's (de Boor, *A Practical Guide to
//! Splines*, ch. XII; Lyche and Schumaker 1975): on uniform knots the coefficient at a node is
//! `(8 f0 - f-1 - f+1) / 6` of the values at the node and beside it, taken along u and then along
//! v. It reproduces cubics, so its error falls as the fourth power of the knot step, and it is
//! local: where the height is level the field is level, two spans from any detail, with no ripple.
//!
//! The three outer rows and columns of the field are zero (a [`Lock::G2`] on every side), so the
//! relief meets its surroundings with the surface's own boundary, tangent plane and curvature, and
//! the height falls to nothing over the outer three spans.
//!
//! A picture turned on a cylinder lies aslant in the box cut for it ([`outline`]), so its own sides
//! run across the spans. It falls to nothing there too ([`Laid`]): each coefficient counts by how
//! far inside the picture its node is, not at all up to one span from the side and whole from two.
//! On a side that runs along the knots those are the coefficients the lock leaves, so a picture is
//! raised alike at every angle, and nothing past it is raised but the foot of that slope.
//!
//! How close the field is to the heights is measured, at nine points in each span where every
//! coefficient counts whole (inside the outer three, and clear of a turned picture's slope); the spans are made finer until it is within the tolerance asked, or the most spans
//! allowed do not reach it ([`Relief::TooFine`]).
//!
//! The surface raised is a polynomial one ([`ReliefBase::Surface`]) or a patch of a cylinder
//! ([`ReliefBase::Cylinder`]), whose points and normals are the cylinder's own. A cylinder's exact
//! form is rational, which does not take a field exactly ([`crate::nurbs::offset_field`]), and its
//! parameter does not run evenly round it: the patch is made as the cubic spline that meets the arc
//! at every knot of a uniform division of its angle, the relief's own knots, so a span is the same
//! length everywhere. With `d` the angle of a span, that spline is farthest from the cylinder in the
//! middle of a span, where its radius is `r (46 cos(d/2) + 2 cos(3d/2)) / (8 (4 + 2 cos d))`, about
//! `r d^4 / 384` short ([`arc_off`]), and spans are divided until that is within an eighth of
//! `base_tolerance`. The arcs of the patch's outline are cut out as the same kind of spline
//! ([`OutlineSide::spline`]), so they run along the relief's sides at the surface's own pace.

use std::f64::consts::TAU;

use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{det, Vec3};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::offset_field::{Lock, Locks, OffsetField};
use crate::nurbs::srf_basic::Surface;
use crate::nurbs::srf_rebuild::uniform_on;
use crate::surface::cylinder_circle::Cylinder;

const OP: &str = "surface::relief_field";

/// The field's degree each way.
const DEGREE: usize = 3;

/// The fewest spans a relief has each way: the three locked at each side and two between.
pub const MIN_SPANS: usize = 8;

/// What a relief is fitted to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReliefFit {
    /// The longest span asked at first (a length on the surface).
    pub cell: f64,
    /// How far from the heights the field may be.
    pub tolerance: f64,
    /// The most spans either way.
    pub max_spans: usize,
    /// How far a cylinder's polynomial form may be from it.
    pub base_tolerance: f64,
    /// The way heights rise, along the normal in the middle of the surface.
    pub outward: Vec3,
    /// The rectangle the heights are of, where the surface is a cylinder's patch: its box when it
    /// is turned ([`outline`]). `None` for the whole surface, as a flat one always is.
    pub laid: Option<Laid>,
}

/// A rectangle laid on a surface, lengths kept ([`outline`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Laid {
    /// Its centre, on the surface.
    pub centre: Vec3,
    /// The way its width runs there, along the surface.
    pub x: Vec3,
    /// Its width and height.
    pub size: [f64; 2],
}

/// A relief made ([`relief`]), or why not.
#[derive(Debug, Clone, PartialEq)]
pub enum Relief {
    /// The raised surface, on the box of the surface it was raised from.
    Made {
        /// The surface raised, before it was: a cylinder's patch as its polynomial form.
        base: Surface,
        /// The surface.
        surface: Surface,
        /// The spans of its field each way.
        spans: [usize; 2],
        /// The largest difference found between the field and the heights.
        deviation: f64,
    },
    /// At the most spans allowed, the field was still `deviation` from the heights.
    TooFine {
        /// The largest difference found.
        deviation: f64,
    },
    /// The raised surface turns over: the heights are more than the surface's curvature lets
    /// through.
    Folds,
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn number(n: usize) -> Result<f64> {
    u32::try_from(n)
        .map(f64::from)
        .map_err(|_| invalid("a count past the kernel's"))
}

/// How far the uniform cubic spline that meets an arc of `radius` at every `step` of its angle is
/// from it ([the module](self)).
fn arc_off(radius: f64, step: f64) -> f64 {
    let middle = 46.0 * det::cos(step * 0.5) + 2.0 * det::cos(step * 1.5);
    (1.0 - middle / (8.0 * (4.0 + 2.0 * det::cos(step)))).abs() * radius
}

/// The control points, from the centre, of the uniform cubic spline along the arc of `radius` that
/// `way` gives the unit direction of at each angle from 0 to `sweep`, on `spans` spans each divided
/// evenly into as many as put it within an eighth of `tolerance` of the arc.
fn arc_points(
    radius: f64,
    sweep: f64,
    spans: usize,
    tolerance: f64,
    way: &dyn Fn(f64) -> Vec3,
) -> Result<Vec<Vec3>> {
    /// The most pieces of a span: past any radius a tolerance is told apart on.
    const PIECES: usize = 256;
    let span = sweep / number(spans)?;
    let mut found = None;
    for pieces in 1..=PIECES {
        let step = span / number(pieces)?;
        if arc_off(radius, step) <= tolerance * 0.125 {
            found = Some((spans * pieces, step));
            break;
        }
    }
    let (n, step) = found.ok_or_else(|| invalid("an arc no spline is this close to"))?;
    // the unclamped spline's points: over 6 their weights 1, 4, 1 meet the arc at each knot
    let out = radius * 6.0 / (4.0 + 2.0 * det::cos(step));
    let free = |j: f64| way(step * j) * out;
    let end = |a: Vec3, b: Vec3| (a * 2.0 + b) * (1.0 / 3.0);
    let last = number(n)?;
    let mut points = vec![way(0.0) * radius, end(free(0.0), free(1.0))];
    for j in 1..n {
        points.push(free(number(j)?));
    }
    points.push(end(free(last), free(last - 1.0)));
    points.push(way(sweep) * radius);
    Ok(points)
}

/// A patch of a cylinder between two of its circles and two of its rulings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CylinderPatch {
    /// The cylinder.
    pub on: Cylinder,
    /// The corner at the start of both parameters.
    pub corner: Vec3,
    /// The angle it goes round the axis, counter-clockwise about it above 0.
    pub sweep: f64,
    /// The length it goes along the axis, against it below 0.
    pub rise: f64,
    /// Whether the first parameter goes round the axis (and the second along it).
    pub round_first: bool,
}

/// What a relief is raised from.
#[derive(Debug, Clone, PartialEq)]
pub enum ReliefBase {
    /// A polynomial surface.
    Surface(Surface),
    /// A patch of a cylinder.
    Cylinder(CylinderPatch),
}

/// The point and the unit natural normal of `s` at fractions `(a, b)` of its box.
fn surface_frame(s: &Surface, a: f64, b: f64) -> Result<(Vec3, Vec3)> {
    let at = s.parameter_bounds();
    let side = |t: f64| if t >= 1.0 { Side::Right } else { Side::Left };
    let (u, v) = (at.ul + (at.ur - at.ul) * a, at.vb + (at.vt - at.vb) * b);
    let d = s.derivs(u, v, side(a), side(b), false, 1, 1)?;
    let get = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
    let (Some(p), Some(su), Some(sv)) = (get(0, 0), get(1, 0), get(0, 1)) else {
        return Err(invalid("a surface without derivatives"));
    };
    let n = su.cross(sv);
    let len = n.length();
    if !(len.is_finite() && len > 0.0) {
        return Err(invalid("a surface with no normal at a point of the relief"));
    }
    Ok((p, n * (1.0 / len)))
}

impl CylinderPatch {
    /// The unit direction out of the axis at `angle` from the corner's.
    fn way(&self, angle: f64) -> Vec3 {
        let (out, round) = self.on.frame_at(self.corner);
        out * det::cos(angle) + round * det::sin(angle)
    }

    /// The point and the unit natural normal at fractions `(a, b)`.
    fn frame(&self, a: f64, b: f64) -> (Vec3, Vec3) {
        let (round, along) = if self.round_first { (a, b) } else { (b, a) };
        let way = self.way(self.sweep * round);
        let centre = self.on.centre_at(self.corner) + self.on.axis * (self.rise * along);
        // (axis x way) x axis = way, turned over by either way running backwards or the two swapped
        let turned = (self.sweep < 0.0) ^ (self.rise < 0.0) ^ !self.round_first;
        (
            centre + way * self.on.radius,
            way * if turned { -1.0 } else { 1.0 },
        )
    }

    /// How far inside `laid`'s nearest side the node `(i, j)` of a grid of `spans` on the patch is,
    /// counted in spans: along a side's own normal a span is as long as that way crosses the grid.
    fn inside(&self, laid: &Laid, spans: [usize; 2]) -> Result<impl Fn(f64, f64) -> f64> {
        let (out, round) = self.on.frame_at(laid.centre);
        let x = unit(laid.x - out * laid.x.dot(out))
            .ok_or_else(|| invalid("a rectangle with no direction along the surface"))?;
        let (c, s) = (x.dot(round), x.dot(self.on.axis));
        let [w, h] = laid.size;
        let (from, across) = self.on.frame_at(self.corner);
        let start = det::atan2(out.dot(across), out.dot(from));
        let low = self.on.height(laid.centre) - self.on.height(self.corner);
        let (fu, fv) = (number(spans[0])?, number(spans[1])?);
        let (around, along) = if self.round_first { (fu, fv) } else { (fv, fu) };
        let (turn, rise) = (self.sweep / around, self.rise / along);
        let (a, b) = (turn * self.on.radius, rise);
        let (cell_w, cell_h) = (det::hypot(a * c, b * s), det::hypot(a * s, b * c));
        let (radius, round_first) = (self.on.radius, self.round_first);
        Ok(move |i: f64, j: f64| {
            let (i, j) = if round_first { (i, j) } else { (j, i) };
            let angle = turn * i - start;
            // the box is under a turn, so the nearer way round is the one it goes
            let p = radius * (angle - TAU * (angle / TAU).round());
            let q = rise * j - low;
            let (along_w, along_h) = (p * c + q * s, q * c - p * s);
            let from_w = (w * 0.5 - along_w.abs()) / cell_w;
            from_w.min((h * 0.5 - along_h.abs()) / cell_h)
        })
    }

    /// The patch as a polynomial surface within `tolerance` of the cylinder ([the module](self)),
    /// on `spans` uniform spans round it, each divided evenly into as many as that takes.
    fn polynomial(&self, spans: usize, tolerance: f64) -> Result<Surface> {
        let arc = arc_points(self.on.radius, self.sweep, spans, tolerance, &|t| {
            self.way(t)
        })?;
        let centre = self.on.centre_at(self.corner);
        let far = centre + self.on.axis * self.rise;
        let point = |c: Vec3, p: &Vec3| {
            let q = c + *p;
            CPoint::new(q.x, q.y, q.z, NOW)
        };
        let knots = uniform_on(arc.len(), DEGREE, [0.0, 1.0])?;
        let line = vec![0.0, 0.0, 1.0, 1.0];
        if self.round_first {
            let net = arc.iter().map(|p| vec![point(centre, p), point(far, p)]);
            Surface::new(net.collect(), DEGREE, 1, knots, line)
        } else {
            let row = |c: Vec3| arc.iter().map(|p| point(c, p)).collect();
            Surface::new(vec![row(centre), row(far)], 1, DEGREE, line, knots)
        }
    }
}

impl ReliefBase {
    /// The point and the unit natural normal (`dS/du x dS/dv`) at fractions `(a, b)` of its box.
    ///
    /// # Errors
    /// As the evaluation; `InvalidInput` for a surface with no normal there.
    pub fn frame(&self, a: f64, b: f64) -> Result<(Vec3, Vec3)> {
        match self {
            ReliefBase::Surface(s) => surface_frame(s, a, b),
            ReliefBase::Cylinder(c) => Ok(c.frame(a, b)),
        }
    }

    /// The point and the unit normal turned by `sense`.
    fn facing(&self, a: f64, b: f64, sense: f64) -> Result<(Vec3, Vec3)> {
        self.frame(a, b).map(|(p, n)| (p, n * sense))
    }

    /// Itself as a polynomial surface for a relief of `spans`, within `tolerance`.
    fn polynomial(&self, spans: [usize; 2], tolerance: f64) -> Result<Surface> {
        match self {
            ReliefBase::Surface(s) if s.is_rational() => Err(invalid("a rational surface")),
            ReliefBase::Surface(s) => Ok(s.clone()),
            ReliefBase::Cylinder(c) => {
                let [u, v] = spans;
                c.polynomial(if c.round_first { u } else { v }, tolerance)
            }
        }
    }

    /// The length along each parameter through the middle: a surface's as a chain of chords.
    fn lengths(&self) -> Result<[f64; 2]> {
        const STEPS: u32 = 32;
        if let ReliefBase::Cylinder(c) = self {
            let (round, along) = (c.sweep.abs() * c.on.radius, c.rise.abs());
            return Ok(if c.round_first {
                [round, along]
            } else {
                [along, round]
            });
        }
        let mut out = [0.0; 2];
        for (way, total) in out.iter_mut().enumerate() {
            let mut last: Option<Vec3> = None;
            for k in 0..=STEPS {
                let t = f64::from(k) / f64::from(STEPS);
                let (a, b) = if way == 0 { (t, 0.5) } else { (0.5, t) };
                let (p, _) = self.frame(a, b)?;
                if let Some(q) = last {
                    *total += (p - q).length();
                }
                last = Some(p);
            }
        }
        Ok(out)
    }
}

/// The uniform cubic B-spline's four weights at `t` in `[0, 1]` of a span.
fn weights(t: f64) -> [f64; 4] {
    let r = 1.0 - t;
    [
        r * r * r / 6.0,
        (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
        (3.0 * r * r * r - 6.0 * r * r + 4.0) / 6.0,
        t * t * t / 6.0,
    ]
}

/// How much each coefficient of a field of `spans` counts, by its row and column: 0 where the lock
/// holds it, and where `laid` is turned on a cylinder by how far inside it the coefficient's node is
/// ([the module](self)).
fn shares(s: &ReliefBase, spans: [usize; 2], laid: Option<&Laid>) -> Result<Vec<Vec<f64>>> {
    /// A node this share of a span from a place is there: a box's corners are cut to a tolerance.
    const THERE: f64 = 1e-6;
    let [su, sv] = spans;
    let (rows, cols) = (su + DEGREE, sv + DEGREE);
    let locks = Locks::all(Lock::G2);
    let inside = match (s, laid) {
        (ReliefBase::Cylinder(c), Some(laid)) => Some(c.inside(laid, spans)?),
        _ => None,
    };
    let share = |i: usize, j: usize| -> Result<f64> {
        if locks.holds((i, j), (rows, cols)) {
            return Ok(0.0);
        }
        let Some(inside) = &inside else {
            return Ok(1.0);
        };
        // the coefficient at index i is at node i - 1, and the lock holds the first
        let past = inside(number(i - 1)?, number(j - 1)?) - 1.0;
        Ok(if past < THERE {
            0.0
        } else if past > 1.0 - THERE {
            1.0
        } else {
            past
        })
    };
    (0..rows)
        .map(|i| (0..cols).map(|j| share(i, j)).collect())
        .collect()
}

/// The field of `height` on `s` with `spans` spans each way, its coefficients counted by `shares`
/// ([the module](self)).
fn field(
    k: &Kernel,
    s: &ReliefBase,
    spans: [usize; 2],
    shares: &[Vec<f64>],
    sense: f64,
    height: &dyn Fn(Vec3) -> f64,
) -> Result<OffsetField> {
    let [su, sv] = spans;
    let (fu, fv) = (number(su)?, number(sv)?);
    // the height times the normal at every node of the grid of spans
    let mut at: Vec<Vec<Vec3>> = Vec::new();
    for i in 0..=su {
        k.check_cancelled(OP)?;
        let a = number(i)? / fu;
        at.push(
            (0..=sv)
                .map(|j| {
                    let (p, n) = s.facing(a, number(j)? / fv, sense)?;
                    let h = height(p);
                    if h.is_finite() {
                        Ok(n * h)
                    } else {
                        Err(invalid("a height that is not finite"))
                    }
                })
                .collect::<Result<_>>()?,
        );
    }
    let node = |i: usize, j: usize| {
        at.get(i)
            .and_then(|row| row.get(j))
            .copied()
            .ok_or_else(|| invalid("a node outside the grid"))
    };
    let (rows, cols) = (su + DEGREE, sv + DEGREE);
    let vectors = shares
        .iter()
        .enumerate()
        .map(|(i, row)| {
            row.iter()
                .enumerate()
                .map(|(j, &share)| {
                    if share == 0.0 {
                        return Ok(Vec3::new(0.0, 0.0, 0.0));
                    }
                    // the point of the net at index i is at node i - 1
                    let across = |j: usize| -> Result<Vec3> {
                        Ok((node(i - 1, j)? * 8.0 - node(i - 2, j)? - node(i, j)?) * (1.0 / 6.0))
                    };
                    let whole = (across(j - 1)? * 8.0 - across(j - 2)? - across(j)?) * (1.0 / 6.0);
                    Ok(whole * share)
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(OffsetField {
        degrees: (DEGREE, DEGREE),
        u_knots: uniform_on(rows, DEGREE, [0.0, 1.0])?,
        v_knots: uniform_on(cols, DEGREE, [0.0, 1.0])?,
        vectors,
    })
}

/// The farthest `f` is from `height` along the normal, at three by three points in each span whose
/// coefficients all count whole in `shares`. Where there is no such span the picture is too narrow
/// for these spans to raise it to its height anywhere, and every span is looked at.
fn deviation(
    k: &Kernel,
    s: &ReliefBase,
    f: &OffsetField,
    spans: [usize; 2],
    shares: &[Vec<f64>],
    sense: f64,
    height: &dyn Fn(Vec3) -> f64,
) -> Result<f64> {
    const AT: [f64; 3] = [1.0 / 6.0, 0.5, 5.0 / 6.0];
    let [su, sv] = spans;
    let (fu, fv) = (number(su)?, number(sv)?);
    let whole = |i: usize, j: usize| {
        let mut rows = shares.iter().skip(i).take(DEGREE + 1);
        rows.all(|row| row.iter().skip(j).take(DEGREE + 1).all(|&s| s == 1.0))
    };
    let none = !(0..su).any(|i| (0..sv).any(|j| whole(i, j)));
    let mut worst = 0.0_f64;
    for i in 0..su {
        k.check_cancelled(OP)?;
        for j in 0..sv {
            if !(none || whole(i, j)) {
                continue;
            }
            for ta in AT {
                let wa = weights(ta);
                for tb in AT {
                    let wb = weights(tb);
                    let mut d = Vec3::new(0.0, 0.0, 0.0);
                    for (row, x) in f.vectors.iter().skip(i).zip(wa) {
                        for (v, y) in row.iter().skip(j).zip(wb) {
                            d += *v * (x * y);
                        }
                    }
                    let (p, n) = s.facing((number(i)? + ta) / fu, (number(j)? + tb) / fv, sense)?;
                    let h = height(p);
                    if !h.is_finite() {
                        return Err(invalid("a height that is not finite"));
                    }
                    worst = worst.max((d - n * h).length());
                }
            }
        }
    }
    Ok(worst)
}

/// Whether `raised` turns over anywhere against `s`, looked at the nodes and the middles of its
/// spans.
fn folds(k: &Kernel, s: &ReliefBase, raised: &Surface, spans: [usize; 2]) -> Result<bool> {
    let [su, sv] = [spans[0] * 2, spans[1] * 2];
    let (fu, fv) = (number(su)?, number(sv)?);
    for i in 0..=su {
        k.check_cancelled(OP)?;
        for j in 0..=sv {
            let (a, b) = (number(i)? / fu, number(j)? / fv);
            let (_, n) = s.frame(a, b)?;
            match surface_frame(raised, a, b) {
                Ok((_, m)) if m.dot(n) > 0.0 => {}
                Ok(_) | Err(SolidError::InvalidInput { .. }) => return Ok(true),
                Err(e) => return Err(e),
            }
        }
    }
    Ok(false)
}

/// `s` raised by `height` along its normal, as `fit` asks ([the module](self)). `height` is asked
/// at points of `s` and gives how far each rises, below 0 for one that sinks.
///
/// # Errors
/// `InvalidInput` for a cell or tolerance that is not a positive number, fewer than [`MIN_SPANS`]
/// spans allowed, a height that is not finite, a rational surface or one with no normal at a point (a
/// pole), a cylinder with no polynomial form within `base_tolerance`; `Cancelled` when `k` is cancelled; those of the
/// evaluation.
pub fn relief(
    k: &Kernel,
    s: &ReliefBase,
    fit: &ReliefFit,
    height: &dyn Fn(Vec3) -> f64,
) -> Result<Relief> {
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !(positive(fit.cell) && positive(fit.tolerance) && positive(fit.base_tolerance)) {
        return Err(invalid(
            "a cell or a tolerance that is not a length above 0",
        ));
    }
    if fit.max_spans < MIN_SPANS {
        return Err(invalid("fewer spans allowed than a relief has"));
    }
    let (_, natural) = s.frame(0.5, 0.5)?;
    let sense = if natural.dot(fit.outward) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let long = s.lengths()?;
    // the spans of this cell each way, none more than allowed, and whether any was cut down
    let of = |cell: f64| {
        let most = number(fit.max_spans)?;
        // a side a whole number of cells long to rounding is that many
        let asked = long.map(|l| (l / cell * (1.0 - 1e-9)).ceil());
        let cut = asked.iter().any(|&n| n > most);
        // at most `max_spans` and at least `MIN_SPANS`: found by counting, not by a cast
        let count = |n: f64| -> Result<usize> {
            let (mut lo, mut hi) = (MIN_SPANS, fit.max_spans);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if number(mid)? >= n {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            Ok(lo)
        };
        let [u, v] = asked;
        Ok::<_, SolidError>(([count(u)?, count(v)?], cut))
    };
    let mut cell = fit.cell;
    loop {
        let (spans, cut) = of(cell)?;
        let shares = shares(s, spans, fit.laid.as_ref())?;
        let f = field(k, s, spans, &shares, sense, height)?;
        let off = deviation(k, s, &f, spans, &shares, sense, height)?;
        if off <= fit.tolerance {
            let base = s.polynomial(spans, fit.base_tolerance)?;
            let raised = f.apply(&base)?;
            if folds(k, s, &raised, spans)? {
                return Ok(Relief::Folds);
            }
            return Ok(Relief::Made {
                base,
                surface: raised,
                spans,
                deviation: off,
            });
        }
        if cut || spans.iter().any(|&n| n >= fit.max_spans) {
            return Ok(Relief::TooFine { deviation: off });
        }
        cell /= 1.5;
    }
}

/// A surface a relief's rectangle is drawn on exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ground {
    /// A plane with this unit normal.
    Plane {
        /// The unit normal.
        normal: Vec3,
    },
    /// A cylinder.
    Cylinder {
        /// A point of the axis.
        origin: Vec3,
        /// The axis's unit direction.
        axis: Vec3,
        /// The radius.
        radius: f64,
    },
}

impl Ground {
    /// The plane two directions along it span; `None` for two that span none.
    #[must_use]
    pub fn plane(u: Vec3, v: Vec3) -> Option<Self> {
        Some(Ground::Plane {
            normal: unit(u.cross(v))?,
        })
    }

    /// The cylinder of `radius` round the axis through `origin` square to `x` and `y`; `None` for
    /// two that span no plane.
    #[must_use]
    pub fn cylinder(origin: Vec3, x: Vec3, y: Vec3, radius: f64) -> Option<Self> {
        Some(Ground::Cylinder {
            origin,
            axis: unit(x.cross(y))?,
            radius,
        })
    }
}

/// `v` made 1 long; `None` where it has no length.
fn unit(v: Vec3) -> Option<Vec3> {
    let l = v.length();
    (l.is_finite() && l > 0.0).then(|| v * (1.0 / l))
}

/// A side of an [`outline`].
#[derive(Debug, Clone, PartialEq)]
pub enum OutlineSide {
    /// A straight one, from its start to its end.
    Line([Vec3; 2]),
    /// An arc round a cylinder, counter-clockwise about `axis` by `sweep` from `reference`.
    Arc {
        /// Its centre, on the cylinder's axis.
        centre: Vec3,
        /// The unit axis it turns about: the cylinder's, or that reversed.
        axis: Vec3,
        /// The unit direction from the centre to its start.
        reference: Vec3,
        /// Its radius.
        radius: f64,
        /// Its angle, above 0.
        sweep: f64,
    },
}

impl OutlineSide {
    /// An arc as a cubic spline that runs evenly along it, within an eighth of `tolerance` of it:
    /// its control points and knots, over `[0, 1]`. `None` for a straight side.
    ///
    /// # Errors
    /// `InvalidInput` for an arc no spline is that close to; those of the knots.
    pub fn spline(&self, tolerance: f64) -> Result<Option<(Vec<Vec3>, Vec<f64>)>> {
        let OutlineSide::Arc {
            centre,
            axis,
            reference,
            radius,
            sweep,
        } = self
        else {
            return Ok(None);
        };
        let across = axis.cross(*reference);
        let way = |t: f64| *reference * det::cos(t) + across * det::sin(t);
        let points: Vec<Vec3> = arc_points(*radius, *sweep, MIN_SPANS, tolerance, &way)?
            .into_iter()
            .map(|p| *centre + p)
            .collect();
        let knots = uniform_on(points.len(), DEGREE, [0.0, 1.0])?;
        Ok(Some((points, knots)))
    }
}

/// The box a rectangle laid on a surface takes ([`outline`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    /// Its corners, in turn.
    pub corners: [Vec3; 4],
    /// Its sides, the k-th from corner k to the next.
    pub sides: [OutlineSide; 4],
}

impl Outline {
    /// Whether `p` is one of its corners within `tol`.
    #[must_use]
    pub fn has_corner(&self, p: Vec3, tol: f64) -> bool {
        self.corners.iter().any(|&c| (c - p).length() <= tol)
    }
}

/// The outline of the rectangle `size` (its width along `x`, a direction along the surface at
/// `centre`, and its height across it) laid on `ground` round `centre`, lengths kept. On a plane it
/// is the rectangle; on a cylinder the box of parameters that holds it (the rectangle itself when
/// `x` runs round the cylinder or along it), its sides along the axis and round it. `None` for
/// numbers that are not finite or not above 0, an `x` with no length along the surface, or a box
/// that goes all the way round.
#[must_use]
pub fn outline(ground: &Ground, centre: Vec3, x: Vec3, size: [f64; 2]) -> Option<Outline> {
    let [w, h] = size;
    if !(w.is_finite() && w > 0.0 && h.is_finite() && h > 0.0) {
        return None;
    }
    let square = |v: Vec3, n: Vec3| unit(v - n * v.dot(n));
    match *ground {
        Ground::Plane { normal } => {
            let x = square(x, normal)?;
            let y = normal.cross(x);
            let at = |a: f64, b: f64| centre + x * (a * w * 0.5) + y * (b * h * 0.5);
            let corners = [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)];
            let [a, b, c, d] = corners;
            let line = |p, q| OutlineSide::Line([p, q]);
            Some(Outline {
                corners,
                sides: [line(a, b), line(b, c), line(c, d), line(d, a)],
            })
        }
        Ground::Cylinder {
            origin,
            axis,
            radius,
        } => {
            if !(radius.is_finite() && radius > 0.0) {
                return None;
            }
            let out = square(centre - origin, axis)?;
            let round = axis.cross(out);
            let x = square(x, out)?;
            let (c, s) = (x.dot(round).abs(), x.dot(axis).abs());
            // half the box round the cylinder (an angle) and along it (a length)
            let half = (c * w + s * h) * 0.5 / radius;
            let up = (s * w + c * h) * 0.5;
            if half >= std::f64::consts::PI {
                return None;
            }
            let middle = origin + axis * (centre - origin).dot(axis);
            let way = |t: f64| out * det::cos(t) + round * det::sin(t);
            let at = |t: f64, z: f64| middle + axis * z + way(t) * radius;
            // from one end of the box to the other about the axis, or back about it reversed
            let arc = |z: f64, axis_way: f64| OutlineSide::Arc {
                centre: middle + axis * z,
                axis: axis * axis_way,
                reference: way(-half * axis_way),
                radius,
                sweep: 2.0 * half,
            };
            let corners = [at(-half, -up), at(half, -up), at(half, up), at(-half, up)];
            let [a, b, c, d] = corners;
            Some(Outline {
                corners,
                sides: [
                    arc(-up, 1.0),
                    OutlineSide::Line([b, c]),
                    arc(up, -1.0),
                    OutlineSide::Line([d, a]),
                ],
            })
        }
    }
}

#[cfg(test)]
#[path = "relief_field_tests.rs"]
mod tests;
