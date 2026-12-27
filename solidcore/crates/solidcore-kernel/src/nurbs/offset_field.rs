//! An offset field: a displacement over a B-spline surface's normalised parameter box, kept apart
//! from the surface it was made on, so an edit made once can be applied again to that surface
//! after it changed upstream (refined, re-fitted, moved): "edit in place" for any spline face.
//!
//! The field is itself a B-spline over `[0, 1] x [0, 1]`, its control points displacement vectors.
//! Made from control points moved on a surface ([`OffsetField::from_moves`]), it is that surface's
//! own basis with the moves as its points, so applying it to the same surface gives exactly the
//! moved net. Applied to another surface ([`OffsetField::apply`]), the field is mapped onto that
//! surface's parameter box, both are raised to one degree and refined to one knot vector each way
//! (exact operations), and the points are added: the result is exactly `S(u, v) + D(u, v)`.
//!
//! Sides can be locked ([`Locks`]): the field's rows along a locked side are zero to the order
//! asked (1 row for G0, 2 for G1, 3 for G2), so the field and its cross derivatives up to that
//! order vanish on that side, and the surface keeps its boundary curve and its continuity with the
//! faces beyond it. A move of a locked point is refused, never silently dropped.
//!
//! A rational surface (a plane, cylinder, cone, sphere or torus face on its exact NURBS form, as
//! Edit Face puts one when asked) takes the field on the net it was made on: each vector moves
//! its control point, the weight kept, which is exactly the control-point edit the field was made
//! of. The sum `S(u, v) + D(u, v)` is not one rational B-spline on the same weights, so a field
//! is not carried onto a rational surface whose net is another (its counts, degrees or knots
//! changed): that is refused.

use crate::error::{Result, SolidError};
use crate::math::Vec3;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_tool::{p1::insert_knots, p2::elevate_degree};

const OP_FROM_MOVES: &str = "nurbs::offset_field::from_moves";
const OP_PLUS: &str = "nurbs::offset_field::plus";
const OP_APPLY: &str = "nurbs::offset_field::apply";
const OP_MOVED_SIDES: &str = "nurbs::offset_field::moved_sides";

/// How far, relative to the coordinates, a point of a still side may read off where it was: the
/// rounding of the knot insertion and degree raising the field's sum is made with.
const SIDE_ROUNDING: f64 = 1e-12;

/// Relative tolerance under which two knots, mapped onto one parameter box, are one knot.
const KNOT_TOL: f64 = 1e-12;

fn invalid(operation: &'static str, reason: &'static str) -> SolidError {
    SolidError::InvalidInput { operation, reason }
}

/// The continuity an edit keeps along one side of the surface's box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lock {
    /// The side moves with the edit.
    #[default]
    Free,
    /// The side's curve stays (G0): its row of points does not move.
    G0,
    /// The side's curve and tangent plane stay (G1): two rows do not move.
    G1,
    /// The side's curve, tangent plane and curvature stay (G2): three rows do not move.
    G2,
}

impl Lock {
    /// How many rows along the side are held still.
    #[must_use]
    pub const fn rows(self) -> usize {
        match self {
            Lock::Free => 0,
            Lock::G0 => 1,
            Lock::G1 => 2,
            Lock::G2 => 3,
        }
    }
}

/// The locks on the four sides of the box: `u_min` is the side at the first u knot (net row 0),
/// `u_max` the last row, `v_min` the first column, `v_max` the last column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Locks {
    /// The side at the first u knot.
    pub u_min: Lock,
    /// The side at the last u knot.
    pub u_max: Lock,
    /// The side at the first v knot.
    pub v_min: Lock,
    /// The side at the last v knot.
    pub v_max: Lock,
}

impl Locks {
    /// Every side held to `lock`.
    #[must_use]
    pub const fn all(lock: Lock) -> Self {
        Self {
            u_min: lock,
            u_max: lock,
            v_min: lock,
            v_max: lock,
        }
    }

    /// Whether net point `(i, j)` of a net `(rows, cols)` lies in a held row or column.
    #[must_use]
    pub const fn holds(&self, (i, j): (usize, usize), (rows, cols): (usize, usize)) -> bool {
        i < self.u_min.rows()
            || i + self.u_max.rows() >= rows
            || j < self.v_min.rows()
            || j + self.v_max.rows() >= cols
    }
}

/// A displacement over a surface's normalised `[0, 1] x [0, 1]` parameter box (see the module).
#[derive(Debug, Clone, PartialEq)]
pub struct OffsetField {
    /// Degrees in u and v.
    pub degrees: (usize, usize),
    /// The u knots on `[0, 1]`.
    pub u_knots: Vec<f64>,
    /// The v knots on `[0, 1]`.
    pub v_knots: Vec<f64>,
    /// The displacement vectors, `vectors[i][j]` for net point `(i, j)`.
    pub vectors: Vec<Vec<Vec3>>,
}

/// `knots` mapped from `[a, b]` onto `[0, 1]`, the ends exactly 0 and 1.
fn normalised(knots: &[f64]) -> Option<Vec<f64>> {
    let (a, b) = (*knots.first()?, *knots.last()?);
    let span = b - a;
    if !(span.is_finite() && span > 0.0) {
        return None;
    }
    Some(
        knots
            .iter()
            .map(|k| {
                if *k <= a {
                    0.0
                } else if *k >= b {
                    1.0
                } else {
                    (k - a) / span
                }
            })
            .collect(),
    )
}

/// `knots` mapped from `[0, 1]` onto `[a, b]`, the ends exactly `a` and `b`.
fn mapped(knots: &[f64], [a, b]: [f64; 2]) -> Vec<f64> {
    knots
        .iter()
        .map(|k| {
            if *k <= 0.0 {
                a
            } else if *k >= 1.0 {
                b
            } else {
                a + k * (b - a)
            }
        })
        .collect()
}

/// The distinct values of a non-decreasing knot vector with their multiplicities, values within
/// `tol` of the one before counted as that one.
fn multiplicities(knots: &[f64], tol: f64) -> Vec<(f64, usize)> {
    let mut out: Vec<(f64, usize)> = Vec::new();
    for &k in knots {
        match out.last_mut() {
            Some((value, count)) if (k - *value).abs() <= tol => *count += 1,
            _ => out.push((k, 1)),
        }
    }
    out
}

/// The knots `a` lacks to hold every knot of `b` at its multiplicity in `b` (values within `tol`
/// taken as `a`'s own), in order, inner knots only.
fn missing(a: &[f64], b: &[f64], tol: f64) -> Vec<f64> {
    let have = multiplicities(a, tol);
    let (Some(first), Some(last)) = (a.first(), a.last()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (value, need) in multiplicities(b, tol) {
        if (value - first).abs() <= tol || (value - last).abs() <= tol {
            continue;
        }
        let own = have.iter().find(|(v, _)| (v - value).abs() <= tol);
        let at = own.map_or(value, |(v, _)| *v);
        let count = own.map_or(0, |(_, c)| *c);
        out.extend(std::iter::repeat_n(at, need.saturating_sub(count)));
    }
    cad_geom::sort::f64_total(&mut out);
    out
}

/// The knots `sur` uses in `dir`.
fn knots_of(sur: &Surface, dir: Direction) -> Result<Vec<f64>> {
    let knots = if dir == Direction::U {
        sur.u_knots().get(..=sur.r())
    } else {
        sur.v_knots().get(..=sur.s())
    };
    knots
        .map(<[f64]>::to_vec)
        .ok_or_else(|| invalid(OP_APPLY, "a knot vector is shorter than its index"))
}

/// The stations along `dir` of `sur` that decide whether two of its curves are one: `degree + 1`
/// evenly spread parameters on each span of its box, ends included. Two polynomials of that
/// degree that agree there agree all along the span.
fn stations(sur: &Surface, dir: Direction) -> Result<Vec<f64>> {
    let knots = knots_of(sur, dir)?;
    let degree = if dir == Direction::U {
        sur.p()
    } else {
        sur.q()
    };
    let count = if dir == Direction::U {
        sur.n()
    } else {
        sur.m()
    } + 1;
    let inner = knots
        .get(degree..=count)
        .ok_or_else(|| invalid(OP_MOVED_SIDES, "a knot vector is shorter than its net"))?;
    let steps = u32::try_from(degree.max(1))
        .map_err(|_| invalid(OP_MOVED_SIDES, "a degree past the kernel's"))?;
    let mut out = Vec::new();
    for w in inner.windows(2) {
        if let [a, b] = *w {
            if b > a {
                for k in 0..=steps {
                    out.push(a + (b - a) * f64::from(k) / f64::from(steps));
                }
            }
        }
    }
    Ok(out)
}

/// Which sides of the box of `base` moved in `displaced`, the surface [`OffsetField::apply`]
/// made of it (`[u_min, u_max, v_min, v_max]`, as [`Locks`] names them): each side's boundary
/// curve read on both at the stations of `displaced`'s knots (which hold `base`'s, at least at
/// its degrees), and a side still where every station lies within a rounding of where it was.
/// The field's own rows are not read: a field whose knots are not clamped moves a side whose
/// row is zero.
///
/// # Errors
/// The surfaces on different boxes, or an evaluation the kernel refuses.
pub fn moved_sides(base: &Surface, displaced: &Surface) -> Result<[bool; 4]> {
    let (bb, db) = (base.parameter_bounds(), displaced.parameter_bounds());
    if bb != db {
        return Err(invalid(OP_MOVED_SIDES, "the surfaces are not on one box"));
    }
    let (su, sv) = (
        stations(displaced, Direction::U)?,
        stations(displaced, Direction::V)?,
    );
    let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) =
        (su.first(), su.last(), sv.first(), sv.last())
    else {
        return Err(invalid(OP_MOVED_SIDES, "a surface with an empty box"));
    };
    // the high end is read from its own span
    let side_of = |t: f64, end: f64| if t >= end { Side::Right } else { Side::Left };
    let moved = |uvs: &mut dyn Iterator<Item = (f64, f64)>| -> Result<bool> {
        for (u, v) in uvs {
            let (fu, fv) = (side_of(u, u1), side_of(v, v1));
            let (p, q) = (base.eval(u, v, fu, fv)?, displaced.eval(u, v, fu, fv)?);
            let scale = [p.x, p.y, p.z, q.x, q.y, q.z]
                .iter()
                .fold(1.0_f64, |m, c| m.max(c.abs()));
            let off = (p.x - q.x)
                .abs()
                .max((p.y - q.y).abs())
                .max((p.z - q.z).abs());
            if off > SIDE_ROUNDING * scale {
                return Ok(true);
            }
        }
        Ok(false)
    };
    Ok([
        moved(&mut sv.iter().map(|&v| (u0, v)))?,
        moved(&mut sv.iter().map(|&v| (u1, v)))?,
        moved(&mut su.iter().map(|&u| (u, v0)))?,
        moved(&mut su.iter().map(|&u| (u, v1)))?,
    ])
}

/// `sur` refined in `dir` with `knots`, unchanged when there are none.
fn refined(sur: Surface, knots: &[f64], dir: Direction) -> Result<Surface> {
    if knots.is_empty() {
        Ok(sur)
    } else {
        insert_knots(&sur, knots, dir)
    }
}

/// `sur` raised in `dir` to `degree`, unchanged when it is there already.
fn raised(sur: Surface, degree: usize, dir: Direction) -> Result<Surface> {
    let have = if dir == Direction::U {
        sur.p()
    } else {
        sur.q()
    };
    if degree > have {
        elevate_degree(&sur, degree - have, dir)
    } else {
        Ok(sur)
    }
}

impl OffsetField {
    /// The field of control points of `base` moved by `moves` (net index, displacement), every
    /// other point still: on `base`'s own basis, so [`OffsetField::apply`] to `base` gives exactly
    /// the moved net (a rational `base` its points moved, their weights kept). Refused for a
    /// point outside the net, a move that is not finite, or a move of a point a lock holds.
    pub fn from_moves(
        base: &Surface,
        moves: &[((usize, usize), Vec3)],
        locks: Locks,
    ) -> Result<Self> {
        let (rows, cols) = (base.n() + 1, base.m() + 1);
        let mut vectors = vec![vec![Vec3::new(0.0, 0.0, 0.0); cols]; rows];
        for &((i, j), by) in moves {
            if !(by.x.is_finite() && by.y.is_finite() && by.z.is_finite()) {
                return Err(invalid(OP_FROM_MOVES, "a move is not finite"));
            }
            let cell = vectors
                .get_mut(i)
                .and_then(|row| row.get_mut(j))
                .ok_or_else(|| invalid(OP_FROM_MOVES, "a moved point is outside the net"))?;
            if locks.holds((i, j), (rows, cols)) {
                return Err(invalid(
                    OP_FROM_MOVES,
                    "a moved point is held by a locked side",
                ));
            }
            *cell += by;
        }
        let u_knots = base
            .u_knots()
            .get(..=base.r())
            .and_then(normalised)
            .ok_or_else(|| invalid(OP_FROM_MOVES, "the u knots span nothing"))?;
        let v_knots = base
            .v_knots()
            .get(..=base.s())
            .and_then(normalised)
            .ok_or_else(|| invalid(OP_FROM_MOVES, "the v knots span nothing"))?;
        Ok(Self {
            degrees: base.degrees(),
            u_knots,
            v_knots,
            vectors,
        })
    }

    /// The field with the points `moves` names (net index, weight) displaced by `by` more, each by
    /// its weight of it: the part of an edit whose displacement is worked out again each time it is
    /// applied, added to the part that is kept. A point named twice moves by both weights. Refused
    /// for a point outside the field's net, or a weight or displacement that is not finite.
    pub fn plus(&self, moves: &[((usize, usize), f64)], by: Vec3) -> Result<Self> {
        let mut out = self.clone();
        for &((i, j), weight) in moves {
            let cell = out
                .vectors
                .get_mut(i)
                .and_then(|row| row.get_mut(j))
                .ok_or_else(|| invalid(OP_PLUS, "a moved point is outside the net"))?;
            *cell += by * weight;
            if !(cell.x.is_finite() && cell.y.is_finite() && cell.z.is_finite()) {
                return Err(invalid(OP_PLUS, "a move is not finite"));
            }
        }
        Ok(out)
    }

    /// Whether the field moves nothing.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.vectors
            .iter()
            .flatten()
            .all(|v| v.x == 0.0 && v.y == 0.0 && v.z == 0.0)
    }

    /// Whether the field is on `base`'s own net: the same degrees, the same counts and the same
    /// knots, mapped onto `[0, 1]` (within a rounding of the box).
    #[must_use]
    pub fn on_net(&self, base: &Surface) -> bool {
        let same = |a: &[f64], b: Option<Vec<f64>>| {
            b.is_some_and(|b| {
                a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= KNOT_TOL)
            })
        };
        self.degrees == base.degrees()
            && self.vectors.len() == base.n() + 1
            && self.vectors.iter().all(|row| row.len() == base.m() + 1)
            && same(
                &self.u_knots,
                base.u_knots().get(..=base.r()).and_then(normalised),
            )
            && same(
                &self.v_knots,
                base.v_knots().get(..=base.s()).and_then(normalised),
            )
    }

    /// `base`'s control points each moved by the field's vector at its index, the weights kept:
    /// [`Self::apply`] on a rational surface. Refused unless the field is on `base`'s net.
    fn moved_points(&self, base: &Surface) -> Result<Surface> {
        if !self.on_net(base) {
            return Err(invalid(
                OP_APPLY,
                "a rational surface takes the field only on the net it was made on",
            ));
        }
        let mut out = base.clone();
        for (i, row) in self.vectors.iter().enumerate() {
            for (j, d) in row.iter().enumerate() {
                let c = out.cpt_mut(i, j)?;
                let w = c.w;
                let at = if w == NOW {
                    Vec3::new(c.x, c.y, c.z)
                } else {
                    Vec3::new(c.x / w, c.y / w, c.z / w)
                };
                *c = CPoint::weighted(at + *d, w);
            }
        }
        Ok(out)
    }

    /// The field as a non-rational surface over `[a, b] x [c, d]`: its points the displacements.
    fn surface_over(&self, u: [f64; 2], v: [f64; 2]) -> Result<Surface> {
        let net = self
            .vectors
            .iter()
            .map(|row| {
                row.iter()
                    .map(|d| CPoint::new(d.x, d.y, d.z, NOW))
                    .collect()
            })
            .collect();
        Surface::new(
            net,
            self.degrees.0,
            self.degrees.1,
            mapped(&self.u_knots, u),
            mapped(&self.v_knots, v),
        )
    }

    /// `base` displaced by the field over its own parameter box: exactly `S(u, v) + D(u, v)`, as
    /// one B-spline surface on the union of both knot vectors at the higher of both degrees. A
    /// rational `base` takes the field only on the net it was made on ([`Self::on_net`]): each
    /// control point moved by its vector, its weight kept. Refused for a field whose net does not
    /// match its own knots, or a rational `base` on another net.
    pub fn apply(&self, base: &Surface) -> Result<Surface> {
        if base.is_rational() {
            return self.moved_points(base);
        }
        let (rows, cols) = (self.vectors.len(), self.vectors.first().map_or(0, Vec::len));
        if rows == 0
            || cols == 0
            || self.vectors.iter().any(|row| row.len() != cols)
            || self.u_knots.len() != rows + self.degrees.0 + 1
            || self.v_knots.len() != cols + self.degrees.1 + 1
        {
            return Err(invalid(
                OP_APPLY,
                "the field's net does not match its knots",
            ));
        }
        let bu = base
            .u_knots()
            .get(..=base.r())
            .ok_or_else(|| invalid(OP_APPLY, "the surface's u knots are short"))?;
        let bv = base
            .v_knots()
            .get(..=base.s())
            .ok_or_else(|| invalid(OP_APPLY, "the surface's v knots are short"))?;
        let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) =
            (bu.first(), bu.last(), bv.first(), bv.last())
        else {
            return Err(invalid(OP_APPLY, "the surface has no knots"));
        };
        let field = self.surface_over([u0, u1], [v0, v1])?;
        // One degree each way, then one knot vector each way: both exact.
        let (p, q) = (base.p().max(field.p()), base.q().max(field.q()));
        let mut a = raised(raised(base.clone(), p, Direction::U)?, q, Direction::V)?;
        let mut b = raised(raised(field, p, Direction::U)?, q, Direction::V)?;
        let tol_u = KNOT_TOL * (u1 - u0).abs().max(1.0);
        let tol_v = KNOT_TOL * (v1 - v0).abs().max(1.0);
        for (dir, tol) in [(Direction::U, tol_u), (Direction::V, tol_v)] {
            let (ka, kb) = (knots_of(&a, dir)?, knots_of(&b, dir)?);
            let into_a = missing(&ka, &kb, tol);
            // The field takes the surface's own values for knots they share, so both end on one
            // knot vector, bit for bit.
            let into_b = missing(&kb, &ka, tol);
            a = refined(a, &into_a, dir)?;
            b = refined(b, &into_b, dir)?;
            let (ka, kb) = (knots_of(&a, dir)?, knots_of(&b, dir)?);
            if ka.len() != kb.len() || ka.iter().zip(&kb).any(|(x, y)| (x - y).abs() > tol) {
                return Err(invalid(
                    OP_APPLY,
                    "the field's knots could not be merged with the surface's",
                ));
            }
        }
        if (a.n(), a.m()) != (b.n(), b.m()) {
            return Err(invalid(OP_APPLY, "the merged nets differ in size"));
        }
        let net: Vec<Vec<CPoint>> = (0..=a.n())
            .map(|i| {
                (0..=a.m())
                    .map(|j| {
                        let (s, d) = (a.cpt(i, j)?, b.cpt(i, j)?);
                        Ok(CPoint::new(s.x + d.x, s.y + d.y, s.z + d.z, NOW))
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<_>>()?;
        Surface::new(
            net,
            a.p(),
            a.q(),
            knots_of(&a, Direction::U)?,
            knots_of(&a, Direction::V)?,
        )
    }
}

#[cfg(test)]
#[path = "offset_field_tests.rs"]
mod tests;
