//! Polynomials on 0..1 by their Bernstein coefficients, each coefficient with a bound on how far
//! rounding has taken it from the one worked out exactly: sums, products and derivatives, and the
//! places where such a polynomial changes sign.
//!
//! A polynomial in Bernstein form is a weighted mean of its coefficients at every parameter of
//! 0..1, so where all of them have one sign beyond their rounding, so has the polynomial, all over
//! it. Halved by de Casteljau's steps, each half is in Bernstein form over its own half of the
//! parameter, its coefficients closer to the values there. Where the coefficients change sign
//! exactly once, the polynomial has exactly one root, a simple one, between the ends (the variation
//! diminishing property of the Bernstein basis: J. M. Lane, R. F. Riesenfeld, "Bounds on a
//! polynomial", BIT 21 (1981); the subdivision isolates the roots as in T. W. Sederberg,
//! T. Nishita, "Curve intersection using Bézier clipping", CAD 22 (1990)).
//!
//! Not upstream. Deviations: none. No recursion: at most [`MAX_PIECES`] halvings.

use cad_values::Vec2;

/// The unit rounding of a double.
const ROUND: f64 = f64::EPSILON;
/// How many times a polynomial is halved at most while its sign changes are looked for.
const MAX_PIECES: usize = 4096;
/// How finely its parameter is halved at most: a piece 2^-48 long is a point.
const MAX_DEPTH: u32 = 48;

/// A polynomial on 0..1 by its Bernstein coefficients, each with a bound on how far rounding has taken
/// it from the one worked out exactly.
#[derive(Clone)]
pub(crate) struct Bernstein {
    pub(crate) c: Vec<f64>,
    pub(crate) e: Vec<f64>,
}

/// `n` choose `k`, exactly for the degrees here.
fn choose(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |x, i| x * (n - i) as f64 / (i + 1) as f64)
}

impl Bernstein {
    /// The coordinate `pick` takes of the hodograph of control points that are exact.
    pub(crate) fn of(points: &[Vec2], pick: fn(Vec2) -> f64) -> Self {
        let c: Vec<f64> = points.iter().map(|p| pick(*p)).collect();
        // (A difference of two doubles, scaled by the degree: rounded once each.)
        let e = c.iter().map(|x| 2.0 * ROUND * x.abs()).collect();
        Self { c, e }
    }

    pub(crate) fn times(&self, o: &Self) -> Self {
        let (m, n) = (self.c.len() - 1, o.c.len() - 1);
        let (mut c, mut e) = (vec![0.0; m + n + 1], vec![0.0; m + n + 1]);
        let rounds = (m + n + 8) as f64 * ROUND;
        for (i, (a, ea)) in self.c.iter().zip(&self.e).enumerate() {
            for (j, (b, eb)) in o.c.iter().zip(&o.e).enumerate() {
                let w = choose(m, i) * choose(n, j) / choose(m + n, i + j);
                if let (Some(c), Some(e)) = (c.get_mut(i + j), e.get_mut(i + j)) {
                    *c += w * a * b;
                    *e += w * (a.abs() * eb + ea * b.abs() + ea * eb) + rounds * w * (a * b).abs();
                }
            }
        }
        Self { c, e }
    }

    /// `self` less `k` times `o`, of the same degree.
    pub(crate) fn less(&self, k: f64, o: &Self) -> Self {
        let c = self.c.iter().zip(&o.c).map(|(a, b)| a - k * b).collect();
        let e = self
            .c
            .iter()
            .zip(&o.c)
            .zip(self.e.iter().zip(&o.e))
            .map(|((a, b), (ea, eb))| ea + k.abs() * eb + 3.0 * ROUND * (a.abs() + (k * b).abs()))
            .collect();
        Self { c, e }
    }

    pub(crate) fn plus(&self, o: &Self) -> Self {
        self.less(-1.0, o)
    }

    pub(crate) fn derivative(&self) -> Self {
        let n = (self.c.len() - 1) as f64;
        let pairs = |v: &[f64]| {
            v.iter()
                .zip(v.iter().skip(1))
                .map(|(x, y)| (*x, *y))
                .collect::<Vec<_>>()
        };
        let c = pairs(&self.c)
            .into_iter()
            .map(|(x, y)| n * (y - x))
            .collect();
        let e = pairs(&self.c)
            .into_iter()
            .zip(pairs(&self.e))
            .map(|((x, y), (ex, ey))| n * (ex + ey) + 3.0 * ROUND * n * (x.abs() + y.abs()))
            .collect();
        Self { c, e }
    }

    /// 1 or -1 where every coefficient has that sign beyond its rounding, and so the polynomial has all
    /// over 0..1 (it is a weighted mean of them); 0 otherwise.
    pub(crate) fn sign(&self) -> f64 {
        let clear = |s: f64| self.c.iter().zip(&self.e).all(|(c, e)| s * c > *e);
        if clear(1.0) {
            1.0
        } else if clear(-1.0) {
            -1.0
        } else {
            0.0
        }
    }

    /// The sign of the coefficient `i` where it is clear of its rounding, else 0.
    fn sign_at(&self, i: usize) -> f64 {
        match (self.c.get(i), self.e.get(i)) {
            (Some(c), Some(e)) if c.abs() > *e => c.signum(),
            _ => 0.0,
        }
    }

    /// The polynomial over the two halves of the parameter, each in Bernstein form of its own half:
    /// the sides of de Casteljau's triangle at one half. The two share the value in the middle.
    fn halves(&self) -> (Self, Self) {
        let (mut c, mut e) = (self.c.clone(), self.e.clone());
        let (mut left, mut right) = (
            Self {
                c: Vec::new(),
                e: Vec::new(),
            },
            Self {
                c: Vec::new(),
                e: Vec::new(),
            },
        );
        while let (Some(&c0), Some(&e0), Some(&cn), Some(&en)) =
            (c.first(), e.first(), c.last(), e.last())
        {
            left.c.push(c0);
            left.e.push(e0);
            right.c.push(cn);
            right.e.push(en);
            // Each mean of two neighbours: their bounds halved, and one rounding of the sum.
            let next_c: Vec<f64> = c
                .iter()
                .zip(c.iter().skip(1))
                .map(|(a, b)| 0.5 * (a + b))
                .collect();
            let next_e: Vec<f64> = e
                .iter()
                .zip(e.iter().skip(1))
                .zip(&next_c)
                .map(|((ea, eb), m)| 0.5 * (ea + eb) + ROUND * m.abs())
                .collect();
            (c, e) = (next_c, next_e);
        }
        right.c.reverse();
        right.e.reverse();
        (left, right)
    }

    /// The parameters in 0..1, ascending, where the polynomial changes sign: between a parameter
    /// where its value is clear of rounding one way and the next where it is clear of it the other way.
    ///
    /// Each piece of the parameter is passed over where its coefficients all have one sign, and gives
    /// its one root where they change sign once, each clear of its rounding; any other piece is
    /// halved, unless all its coefficients are lost in rounding. A root of a piece of one sign change
    /// is halved down to where the value in its middle is lost in rounding. Where the value stays
    /// within its rounding of zero over a stretch, the sign change across it, if any, is the
    /// stretch's middle; a touch there, or two roots closer than rounding tells apart, changes no
    /// sign and gives none.
    pub(crate) fn sign_changes(&self) -> Vec<f64> {
        let mut roots = Vec::new();
        if self.c.len() < 2 || !self.c.iter().chain(&self.e).all(|v| v.is_finite()) {
            return roots;
        }
        // The last parameter, and the sign there, where the value was clear of rounding.
        let mut last = (self.sign_at(0) != 0.0).then_some((0.0, self.sign_at(0)));
        // Pieces still to look at, the leftmost last: each with its ends and how often it was halved.
        let mut stack: Vec<(Self, f64, f64, u32)> = vec![(self.clone(), 0.0, 1.0, 0)];
        let mut halved = 0;
        while let Some((piece, lo, hi, depth)) = stack.pop() {
            let n = piece.c.len() - 1;
            let signs: Vec<f64> = (0..=n).map(|i| piece.sign_at(i)).collect();
            let clear = signs.iter().all(|s| *s != 0.0);
            let changes = signs
                .iter()
                .zip(signs.iter().skip(1))
                .filter(|(a, b)| a != b)
                .count();
            let (first, end) = (
                signs.first().copied().unwrap_or(0.0),
                signs.last().copied().unwrap_or(0.0),
            );
            if clear && changes == 0 {
                // One sign all over: a change since the last clear value lies in the stretch before.
                if let Some((t, s)) = last
                    && s != first
                {
                    roots.push(0.5 * (t + lo));
                }
                last = Some((hi, end));
                continue;
            }
            if clear && changes == 1 {
                if let Some((t, s)) = last
                    && s != first
                {
                    roots.push(0.5 * (t + lo));
                }
                roots.push(piece.root(lo, hi));
                last = Some((hi, end));
                continue;
            }
            // A piece whose coefficients are all lost in rounding stays so however finely it is halved.
            let lost = signs.iter().all(|s| *s == 0.0);
            if !lost && depth < MAX_DEPTH && halved < MAX_PIECES {
                halved += 1;
                let mid = 0.5 * (lo + hi);
                let (left, right) = piece.halves();
                stack.push((right, mid, hi, depth + 1));
                stack.push((left, lo, mid, depth + 1));
                continue;
            }
            // Lost in rounding, or too short to halve: its end, where clear, is where the sign is known
            // again.
            if end != 0.0 {
                if let Some((t, s)) = last
                    && s != end
                {
                    roots.push(0.5 * (t + hi));
                }
                last = Some((hi, end));
            }
        }
        roots
    }

    /// The root of a piece from `lo` to `hi` whose coefficients change sign once, each clear of its
    /// rounding: halved towards it until the value in the middle is lost in rounding.
    fn root(&self, mut lo: f64, mut hi: f64) -> f64 {
        let mut piece = self.clone();
        for _ in 0..64 {
            let mid = 0.5 * (lo + hi);
            if mid <= lo || mid >= hi {
                break;
            }
            let (left, right) = piece.halves();
            let at_mid = right.sign_at(0);
            if at_mid == 0.0 {
                return mid;
            }
            if at_mid == piece.sign_at(0) {
                (piece, lo) = (right, mid);
            } else {
                (piece, hi) = (left, mid);
            }
        }
        0.5 * (lo + hi)
    }
}
