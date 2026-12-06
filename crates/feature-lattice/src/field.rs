//! The exact solid a lattice body stands for, and the two questions the mesher asks of it: which
//! side of its surface a grid point is on, and whether a box of the grid lies wholly inside it,
//! wholly outside it, or neither.
//!
//! A strut lattice is the set of points `p` with `β(p) <= ρ(p)`, where `β` is the distance to the
//! nearest strut and `ρ` the radius at `p`. A network gyroid of period `a` is the set with
//! `g(p) <= c(p)`, where `g = sin X cos Y + sin Y cos Z + sin Z cos X`, `X = 2π (x - x0) / a` and so
//! on, and `c` is the level. Either is cut to the region, a box.
//!
//! # Boxes
//! A box is decided from its centre `m` and half-diagonal `h`, with `L` a Lipschitz bound of the
//! field: every value in the box is within `L h` of the value at `m`. For a lattice `β` changes
//! by at most 1 per millimetre and the radius by at most its grade's slope `K`, so `L = 1 + K`. A
//! gyroid's gradient is not near its bound everywhere on the surface, and a Lipschitz bound would
//! leave a band of undecided boxes as many cells wide at every grid size. So a gyroid box uses the
//! mean value form instead: the value at `m`, plus the gradient enclosed over the whole box
//! (`∂g/∂x = w (cos X cos Y - sin Z sin X)` with `w = 2π / a`, and the same up to names for `y`
//! and `z`) times the box's half-widths, plus the level's change `K h`. Its error shrinks with the
//! square of the box. Values are rounded intervals, so a box is called inside or outside only when
//! the whole enclosure has one strict sign: such a box holds no point of the surface.
//!
//! # Points
//! A grid point's side is decided by rounded intervals first. When the enclosure holds zero, a
//! lattice decides it in exact rationals: grid points and the given numbers are doubles, so
//! rationals, and `β² <= ρ²` needs only products, sums and one division. A gyroid decides it
//! exactly when each of `X`, `Y` and `Z` is a whole number of quarter turns, where sines and
//! cosines are 0 or ±1, or of eighth turns, where they are `±sqrt(2)/2` and the sign of `a + b sqrt 2`
//! is exact; anywhere else its surface passes through no point the intervals cannot separate except
//! by coincidence, which is refused as [`LatticeError::Undecided`].

use num_rational::BigRational;
use std::cmp::Ordering;

use num_traits::{ToPrimitive, Zero};
use solidcraft_math::interval::Ivl;

use crate::LatticeError;
use crate::cell::{CellKind, HalfStrut};
use crate::exact::{q, qp};
use crate::grade::Grade;
use crate::trig::Series;

/// Where a box of the grid lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoxState {
    /// Every point of the closed box is inside the solid, none on its surface.
    Inside,
    /// No point of the closed box is in the solid.
    Outside,
    /// Not decided.
    Unknown,
}

type P3 = [Ivl; 3];
type Q3 = [BigRational; 3];

fn point(p: [f64; 3]) -> P3 {
    p.map(Ivl::from)
}

fn dot(a: &P3, b: &P3) -> Ivl {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A point `m` of the box `lo` to `hi` near its centre, upper bounds on how far the box reaches
/// from `m` along each axis, and on its half-diagonal from `m`. The midpoint may round, so the
/// reaches are taken from `m` as computed, to both ends.
fn centre(lo: [f64; 3], hi: [f64; 3]) -> ([f64; 3], [f64; 3], f64) {
    let m: [f64; 3] = std::array::from_fn(|i| (0.5 * (lo[i] + hi[i])).clamp(lo[i], hi[i]));
    let half: [f64; 3] = std::array::from_fn(|i| (Ivl::from(m[i]) - Ivl::from(lo[i])).hi.max((Ivl::from(hi[i]) - Ivl::from(m[i])).hi).max(0.0));
    let h = point(half);
    (m, half, dot(&h, &h).sqrt().hi)
}

/// The squared distance from `p` to the segment `a` to `b`, exactly.
fn segment_sq_exact(p: &Q3, a: &Q3, b: &Q3) -> BigRational {
    let diff = |x: &Q3, y: &Q3| -> Q3 { std::array::from_fn(|i| &x[i] - &y[i]) };
    let dotq = |x: &Q3, y: &Q3| -> BigRational { x.iter().zip(y).map(|(u, v)| u * v).sum() };
    let (w, d) = (diff(p, a), diff(b, a));
    let (wd, dd) = (dotq(&w, &d), dotq(&d, &d));
    if wd <= BigRational::zero() || dd.is_zero() {
        dotq(&w, &w)
    } else if wd >= dd {
        let e = diff(p, b);
        dotq(&e, &e)
    } else {
        dotq(&w, &w) - &wd * &wd / dd
    }
}

/// A strut lattice anchored at a point.
///
/// Distances are taken in the coordinates of a cell: the query point less the cell's lower corner,
/// enclosed once per cell, against strut ends that are exact there (half cell multiples of the
/// size, a double times 0, 1/2 or 1).
#[derive(Clone, Debug)]
pub(crate) struct Lattice {
    size: f64,
    anchor: [f64; 3],
    struts: Vec<HalfStrut>,
    /// Each strut's ends and direction in cell coordinates, and its squared length.
    local: Vec<([f64; 3], [f64; 3], [f64; 3], Ivl)>,
    /// Each strut's bounding box in cell coordinates.
    bounds: Vec<([f64; 3], [f64; 3])>,
    radius: Grade,
    rmax: f64,
    lipschitz: f64,
}

/// A margin past the rounding of a cell coordinate (a few units in the last place of numbers below
/// [`crate::MAX_COORD`] cells), so a cell is skipped only when it is surely farther than asked.
const SKIP_MARGIN: f64 = 1e-6;

impl Lattice {
    pub(crate) fn new(cell: CellKind, size: f64, anchor: [f64; 3], radius: Grade) -> Self {
        let lipschitz = (Ivl::from(1.0) + Ivl::from(radius.slope())).hi;
        let struts = cell.struts();
        let half = 0.5 * size;
        let local: Vec<([f64; 3], [f64; 3], [f64; 3], Ivl)> = struts
            .iter()
            .map(|[a, b]| {
                let a = a.map(|h| half * f64::from(h));
                let b = b.map(|h| half * f64::from(h));
                let d: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
                (a, b, d, dot(&point(d), &point(d)))
            })
            .collect();
        let bounds = local.iter().map(|(a, b, _, _)| (std::array::from_fn(|i| a[i].min(b[i])), std::array::from_fn(|i| a[i].max(b[i])))).collect();
        Self { size, anchor, struts, local, bounds, radius, rmax: radius.range().1, lipschitz }
    }

    fn node_exact(&self, m: [i64; 3], h: [i32; 3]) -> Result<Q3, LatticeError> {
        let (anchor, size) = (qp(self.anchor)?, q(self.size)?);
        let mut out = anchor;
        for (i, o) in out.iter_mut().enumerate() {
            let halves = BigRational::new((2 * m[i] + i64::from(h[i])).into(), 2.into());
            *o += &size * halves;
        }
        Ok(out)
    }

    /// The cells that may hold a strut within `cap` of `p`, with `p` in each one's coordinates:
    /// the point's own cell and those of its 26 neighbours not farther than `cap` along an axis.
    /// Also a lower bound on the distance from `p` to every cell left out, so to every strut in
    /// one. `None` when `p` is too far out to index.
    fn nearby(&self, p: [f64; 3], cap: f64) -> Option<(Vec<([i64; 3], P3)>, f64)> {
        let size = Ivl::from(self.size);
        let mut own = [0i64; 3];
        let mut local = [Ivl::from(0.0); 3];
        let mut offsets = [(0i64, 0i64); 3];
        let reach = cap * (1.0 + SKIP_MARGIN) + SKIP_MARGIN * self.size;
        let mut gap = f64::INFINITY;
        for i in 0..3 {
            let t = (Ivl::from(p[i]) - Ivl::from(self.anchor[i])) / size;
            if !(t.is_finite() && t.mag() < 4.0e15) {
                return None;
            }
            let k = t.mid().floor();
            #[allow(clippy::cast_possible_truncation)]
            {
                own[i] = k as i64;
            }
            // p less the cell's lower corner. The cell is the one `t.mid()` falls in, so the
            // point is in it or within rounding of it; the neighbours on both sides are offered.
            #[allow(clippy::cast_precision_loss)]
            let x = Ivl::from(p[i]) - (Ivl::from(self.anchor[i]) + size * Ivl::from(k));
            local[i] = x;
            let below = if x.lo <= reach { -1 } else { 0 };
            let above = if self.size - x.hi <= reach { 1 } else { 0 };
            offsets[i] = (below, above);
            // A cell left out on this axis lies beyond the plane below the lowest cell kept, or
            // above the highest: at least this far.
            #[allow(clippy::cast_precision_loss)]
            let under = (x - size * Ivl::from(below as f64)).lo;
            #[allow(clippy::cast_precision_loss)]
            let over = (size * Ivl::from((above + 1) as f64) - x).lo;
            gap = gap.min(under).min(over);
        }
        let mut cells = Vec::with_capacity(8);
        for dx in offsets[0].0..=offsets[0].1 {
            for dy in offsets[1].0..=offsets[1].1 {
                for dz in offsets[2].0..=offsets[2].1 {
                    let d = [dx, dy, dz];
                    #[allow(clippy::cast_precision_loss)]
                    let q: P3 = std::array::from_fn(|i| local[i] - Ivl::from(self.size * d[i] as f64));
                    cells.push(([own[0] + dx, own[1] + dy, own[2] + dz], q));
                }
            }
        }
        Some((cells, gap.max(0.0)))
    }

    /// An enclosure of the squared distance from `q` (cell coordinates) to the strut `s`.
    fn strut_sq(&self, q: &P3, s: &([f64; 3], [f64; 3], [f64; 3], Ivl)) -> Ivl {
        let (a, _, d, dd) = s;
        let w: P3 = std::array::from_fn(|i| q[i] - Ivl::from(a[i]));
        let wd = w[0] * Ivl::from(d[0]) + w[1] * Ivl::from(d[1]) + w[2] * Ivl::from(d[2]);
        let ww = dot(&w, &w);
        if wd.hi <= 0.0 {
            return ww;
        }
        // |q - b|² = |w|² - 2 w.d + |d|²
        let ee = ww - Ivl::from(2.0) * wd + *dd;
        if wd.lo >= dd.hi {
            return Ivl::new(ee.lo.max(0.0), ee.hi.max(0.0));
        }
        let perp = ww - wd * wd / *dd;
        if wd.lo > 0.0 && wd.hi < dd.lo {
            return Ivl::new(perp.lo.max(0.0), perp.hi.max(0.0));
        }
        // The foot may be past either end: the distance to the line is below, the nearer end above.
        Ivl::new(perp.lo.max(0.0), ww.hi.min(ee.hi))
    }

    /// Whether the strut `s`'s bounding box is surely farther than `cap` from `q` (cell
    /// coordinates). The box's corners are exact; the gaps are rounded, so a margin far past their
    /// rounding is taken off first.
    fn beyond(&self, q: &P3, s: usize, cap: f64) -> bool {
        let Some((lo, hi)) = self.bounds.get(s) else { return false };
        let margin = SKIP_MARGIN * (self.size + cap);
        let gap2: f64 = (0..3)
            .map(|i| {
                let g = (lo[i] - q[i].hi).max(q[i].lo - hi[i]) - margin;
                if g > 0.0 { g * g } else { 0.0 }
            })
            .sum();
        gap2 > cap * cap
    }

    /// An enclosure of the distance to the nearest strut of `cells` that may lie within `cap`, or
    /// `None` when none may. The struts left out are farther than `cap`.
    fn nearest(&self, cells: &[([i64; 3], P3)], cap: f64) -> Option<Ivl> {
        let mut best: Option<Ivl> = None;
        for (_, q) in cells {
            for (k, s) in self.local.iter().enumerate() {
                if self.beyond(q, k, cap) {
                    continue;
                }
                let d = self.strut_sq(q, s);
                best = Some(match best {
                    Some(v) => Ivl::new(v.lo.min(d.lo), v.hi.min(d.hi)),
                    None => d,
                });
            }
        }
        best.map(Ivl::sqrt)
    }

    fn box_state(&self, lo: [f64; 3], hi: [f64; 3]) -> BoxState {
        let (m, _, h) = centre(lo, hi);
        let lh = (Ivl::from(self.lipschitz) * Ivl::from(h)).hi;
        let cap = (Ivl::from(self.rmax) + Ivl::from(2.0) * Ivl::from(lh)).hi;
        let rho = self.radius.at(&point(m));
        if !(rho.is_finite() && cap.is_finite()) {
            return BoxState::Unknown;
        }
        let Some((cells, gap)) = self.nearby(m, cap) else {
            return BoxState::Unknown;
        };
        // Every strut not in `cells` is at least `gap` from the centre, and every strut skipped in
        // them farther than `cap`, so the nearest strut of all is at least the smallest of those and
        // the nearest found. With none found, every point of the box is more than
        // `cap - L h = rmax + L h` from struts whose radius is at most `rmax`.
        let floor = gap.min(cap);
        let beta = self.nearest(&cells, cap).unwrap_or(Ivl::new(floor, f64::INFINITY));
        let low = (Ivl::from(beta.lo.min(floor)) - Ivl::from(rho.hi) - Ivl::from(lh)).lo;
        let high = (Ivl::from(beta.hi) - Ivl::from(rho.lo) + Ivl::from(lh)).hi;
        if low > 0.0 {
            BoxState::Outside
        } else if high < 0.0 {
            BoxState::Inside
        } else {
            BoxState::Unknown
        }
    }

    fn estimate(&self, p: [f64; 3]) -> f64 {
        let rho = self.radius.at(&point(p)).mid();
        let cap = self.rmax + 0.5 * self.size;
        match self.nearby(p, cap).and_then(|(cells, _)| self.nearest(&cells, cap)) {
            Some(beta) => beta.mid() - rho,
            None => self.size,
        }
    }

    fn inside(&self, p: [f64; 3]) -> Result<bool, LatticeError> {
        let rho = self.radius.at(&point(p));
        let rho2 = rho * rho;
        let (cells, gap) = self.nearby(p, self.rmax).ok_or(LatticeError::GridRange { edge: self.size })?;
        // The radius is below half a cell, so every cell left out is farther than any radius.
        if !(gap > self.rmax) {
            return Err(LatticeError::GridRange { edge: self.size });
        }
        let mut undecided = Vec::new();
        for (m, q) in &cells {
            for (k, (s, strut)) in self.local.iter().zip(&self.struts).enumerate() {
                // A strut surely farther than the largest radius cannot hold the point.
                if self.beyond(q, k, self.rmax) {
                    continue;
                }
                let d = self.strut_sq(q, s);
                if d.hi <= rho2.lo {
                    return Ok(true);
                }
                if !(d.lo > rho2.hi) {
                    undecided.push((*m, *strut));
                }
            }
        }
        if undecided.is_empty() {
            return Ok(false);
        }
        let pq = qp(p)?;
        let r = self.radius.exact_at(&pq)?;
        let r2 = &r * &r;
        for (m, [a, b]) in undecided {
            if segment_sq_exact(&pq, &self.node_exact(m, a)?, &self.node_exact(m, b)?) <= r2 {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A network gyroid anchored at a point.
#[derive(Clone, Debug)]
pub(crate) struct Gyroid {
    period: f64,
    anchor: [f64; 3],
    level: Grade,
    /// `2π / a`, enclosed.
    wave: Ivl,
    /// The level's slope bound `K`.
    slope: f64,
    series: Series,
}

impl Gyroid {
    pub(crate) fn new(period: f64, anchor: [f64; 3], level: Grade) -> Self {
        let tau = Ivl::new(solidcraft_math::interval::round_down(std::f64::consts::TAU), solidcraft_math::interval::round_up(std::f64::consts::TAU));
        Self { period, anchor, level, wave: tau / Ivl::from(period), slope: level.slope(), series: Series::new() }
    }

    /// `4 (p - anchor) / period` on one axis: the angle in quarter turns.
    fn turns(&self, p: Ivl, axis: usize) -> Ivl {
        Ivl::from(4.0) * (p - Ivl::from(self.anchor[axis])) / Ivl::from(self.period)
    }

    fn g(sc: &[(Ivl, Ivl); 3]) -> Ivl {
        let [(sx, cx), (sy, cy), (sz, cz)] = *sc;
        sx * cy + sy * cz + sz * cx
    }

    /// Mean value form: `g(x) = g(m) + ∇g(ξ) · (x - m)` for some `ξ` in the box, so the box's values
    /// lie in `g(m)` plus the box's gradient enclosure times its half-widths. The level changes by at
    /// most `K h` across it.
    fn box_state(&self, lo: [f64; 3], hi: [f64; 3]) -> BoxState {
        let (m, reach, h) = centre(lo, hi);
        let mut at_m = [(Ivl::whole(), Ivl::whole()); 3];
        let mut over = [(Ivl::whole(), Ivl::whole()); 3];
        for i in 0..3 {
            let Some((s, c)) = self.series.sin_cos(self.turns(Ivl::from(m[i]), i)) else {
                return BoxState::Unknown;
            };
            at_m[i] = (s, c);
            // Over the box the angle is within d of the centre's. By Taylor with Lagrange's
            // remainder, sin(x + t) = sin x + t cos x - t² sin(ξ) / 2 for some ξ, and the same for
            // the cosine with signs changed, and both are in [-1, 1].
            let d = (self.wave * Ivl::from(reach[i])).hi;
            let t = Ivl::new(-d, d);
            let rest = (Ivl::from(0.5) * Ivl::from(d) * Ivl::from(d)).hi;
            let rest = Ivl::new(-rest, rest);
            let clip = |v: Ivl| Ivl::new(v.lo.max(-1.0), v.hi.min(1.0));
            over[i] = (clip(s + t * c + rest), clip(c - t * s + rest));
        }
        let [(sx, cx), (sy, cy), (sz, cz)] = over;
        let grad = [cx * cy - sz * sx, cy * cz - sx * sy, cz * cx - sy * sz];
        let mut spread = Ivl::from(0.0);
        for (gi, r) in grad.iter().zip(reach) {
            spread = spread + *gi * self.wave * Ivl::new(-r, r);
        }
        let kh = (Ivl::from(self.slope) * Ivl::from(h)).hi;
        let f = Self::g(&at_m) + spread - self.level.at(&point(m)) + Ivl::new(-kh, kh);
        if f.lo > 0.0 {
            BoxState::Outside
        } else if f.hi < 0.0 {
            BoxState::Inside
        } else {
            BoxState::Unknown
        }
    }

    fn estimate(&self, p: [f64; 3]) -> f64 {
        let mut sc = [(Ivl::from(0.0), Ivl::from(0.0)); 3];
        for (i, s) in sc.iter_mut().enumerate() {
            match self.series.sin_cos(self.turns(Ivl::from(p[i]), i)) {
                Some(v) => *s = v,
                None => return 0.0,
            }
        }
        (Self::g(&sc) - self.level.at(&point(p))).mid()
    }

    /// The exact number of eighth turns on one axis, when it is a whole number.
    fn eighth_turns(&self, p: f64, axis: usize) -> Result<Option<i64>, LatticeError> {
        let t = 8.0 * (p - self.anchor[axis]) / self.period;
        if !t.is_finite() || (t - t.round()).abs() > 1e-6 * t.abs().max(1.0) {
            return Ok(None);
        }
        let exact = BigRational::from_integer(8.into()) * (q(p)? - q(self.anchor[axis])?) / q(self.period)?;
        Ok(if exact.is_integer() { exact.to_integer().to_i64() } else { None })
    }

    fn inside(&self, p: [f64; 3]) -> Result<bool, LatticeError> {
        let eighths = [self.eighth_turns(p[0], 0)?, self.eighth_turns(p[1], 1)?, self.eighth_turns(p[2], 2)?];
        if eighths.iter().flatten().count() >= 2 {
            let [x, y, z] = eighths.map(|e| e.map(Surd::eighth));
            let product = |a: Option<&(Surd, Surd)>, b: Option<&(Surd, Surd)>| match (a, b) {
                (Some((sin, _)), Some((_, cos))) => Some(sin.mul(cos)),
                (Some((sin, _)), None) if sin.sign() == Ordering::Equal => Some(sin.clone()),
                (None, Some((_, cos))) if cos.sign() == Ordering::Equal => Some(cos.clone()),
                _ => None,
            };
            if let (Some(xy), Some(yz), Some(zx)) =
                (product(x.as_ref(), y.as_ref()), product(y.as_ref(), z.as_ref()), product(z.as_ref(), x.as_ref()))
            {
                let mut g = xy.add(&yz).add(&zx);
                g.a -= self.level.exact_at(&qp(p)?)?;
                return Ok(g.sign() != Ordering::Greater);
            }
        }
        let mut sc = [(Ivl::whole(), Ivl::whole()); 3];
        for (i, s) in sc.iter_mut().enumerate() {
            *s = match eighths[i] {
                Some(e) if e % 2 == 0 => {
                    let (sin, cos) = Series::quarter(e / 2);
                    (Ivl::from(sin), Ivl::from(cos))
                }
                #[allow(clippy::cast_precision_loss)]
                Some(e) => self.series.sin_cos(Ivl::from(0.5 * e as f64)).ok_or(LatticeError::GridRange { edge: self.period })?,
                None => self.series.sin_cos(self.turns(Ivl::from(p[i]), i)).ok_or(LatticeError::GridRange { edge: self.period })?,
            };
        }
        let f = Self::g(&sc) - self.level.at(&point(p));
        if f.hi <= 0.0 {
            Ok(true)
        } else if f.lo > 0.0 {
            Ok(false)
        } else {
            Err(LatticeError::Undecided { x: p[0], y: p[1], z: p[2] })
        }
    }
}

/// `a + b sqrt 2`, with `a` and `b` rational: the sines and cosines of whole eighth turns, and the
/// gyroid's value where all three angles are such.
#[derive(Clone, Debug)]
struct Surd {
    a: BigRational,
    b: BigRational,
}

impl Surd {
    fn new(a: (i64, i64), b: (i64, i64)) -> Self {
        Self { a: BigRational::new(a.0.into(), a.1.into()), b: BigRational::new(b.0.into(), b.1.into()) }
    }

    /// The sine and cosine of `e` eighth turns.
    fn eighth(e: i64) -> (Self, Self) {
        let zero = (0, 1);
        let one = (1, 1);
        let minus = (-1, 1);
        let h = (1, 2);
        let mh = (-1, 2);
        let (s, c) = match e.rem_euclid(8) {
            0 => ((zero, zero), (one, zero)),
            1 => ((zero, h), (zero, h)),
            2 => ((one, zero), (zero, zero)),
            3 => ((zero, h), (zero, mh)),
            4 => ((zero, zero), (minus, zero)),
            5 => ((zero, mh), (zero, mh)),
            6 => ((minus, zero), (zero, zero)),
            _ => ((zero, mh), (zero, h)),
        };
        (Self::new(s.0, s.1), Self::new(c.0, c.1))
    }

    fn mul(&self, o: &Self) -> Self {
        let two = BigRational::from_integer(2.into());
        Self { a: &self.a * &o.a + two * &self.b * &o.b, b: &self.a * &o.b + &self.b * &o.a }
    }

    fn add(&self, o: &Self) -> Self {
        Self { a: &self.a + &o.a, b: &self.b + &o.b }
    }

    /// The sign of `a + b sqrt 2`. With signs that differ, the larger of `a²` and `2 b²` wins; they
    /// are never equal unless both are 0, as sqrt 2 is irrational.
    fn sign(&self) -> Ordering {
        let zero = BigRational::zero();
        let (sa, sb) = (self.a.cmp(&zero), self.b.cmp(&zero));
        if sb == Ordering::Equal || sa == sb {
            return if sa == Ordering::Equal { sb } else { sa };
        }
        if sa == Ordering::Equal {
            return sb;
        }
        let two = BigRational::from_integer(2.into());
        if &self.a * &self.a > two * &self.b * &self.b { sa } else { sb }
    }
}

/// The box a lattice fills, closed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Region {
    pub(crate) min: [f64; 3],
    pub(crate) max: [f64; 3],
}

impl Region {
    fn state(&self, lo: [f64; 3], hi: [f64; 3]) -> BoxState {
        if (0..3).any(|i| hi[i] < self.min[i] || lo[i] > self.max[i]) {
            BoxState::Outside
        } else if (0..3).all(|i| lo[i] > self.min[i] && hi[i] < self.max[i]) {
            BoxState::Inside
        } else {
            BoxState::Unknown
        }
    }

    fn contains(&self, p: [f64; 3]) -> bool {
        (0..3).all(|i| self.min[i] <= p[i] && p[i] <= self.max[i])
    }
}

/// What fills the region.
#[derive(Clone, Debug)]
pub(crate) enum Field {
    Struts(Lattice),
    Gyroid(Box<Gyroid>),
}

/// The solid: the field cut to the region.
#[derive(Clone, Debug)]
pub(crate) struct Solid {
    pub(crate) field: Field,
    pub(crate) region: Region,
}

impl Solid {
    /// Where the closed box `lo` to `hi` lies. The field is asked only about the part of the box in
    /// the region: a box that meets the region along a face or an edge, where the surface meets the
    /// region's own edge, is then decided on that face or edge alone.
    pub(crate) fn box_state(&self, lo: [f64; 3], hi: [f64; 3]) -> BoxState {
        let region = self.region.state(lo, hi);
        if region == BoxState::Outside {
            return BoxState::Outside;
        }
        let clo: [f64; 3] = std::array::from_fn(|i| lo[i].max(self.region.min[i]));
        let chi: [f64; 3] = std::array::from_fn(|i| hi[i].min(self.region.max[i]));
        let field = match &self.field {
            Field::Struts(l) => l.box_state(clo, chi),
            Field::Gyroid(g) => g.box_state(clo, chi),
        };
        match (region, field) {
            (_, BoxState::Outside) => BoxState::Outside,
            (BoxState::Inside, BoxState::Inside) => BoxState::Inside,
            _ => BoxState::Unknown,
        }
    }

    /// An estimate of the field at `p`, negative inside: the field less its level, or the distance
    /// outside the region where that is larger. It decides nothing: it places mesh vertices along
    /// edges whose ends [`Solid::inside`] has already put on opposite sides.
    pub(crate) fn estimate(&self, p: [f64; 3]) -> f64 {
        let field = match &self.field {
            Field::Struts(l) => l.estimate(p),
            Field::Gyroid(g) => g.estimate(p),
        };
        (0..3).map(|i| (self.region.min[i] - p[i]).max(p[i] - self.region.max[i])).fold(field, f64::max)
    }

    /// Whether the point `p` is in the closed solid.
    pub(crate) fn inside(&self, p: [f64; 3]) -> Result<bool, LatticeError> {
        if !self.region.contains(p) {
            return Ok(false);
        }
        match &self.field {
            Field::Struts(l) => l.inside(p),
            Field::Gyroid(g) => g.inside(p),
        }
    }
}
