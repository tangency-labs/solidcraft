//! Exact rigid placement from like pairs of points, oriented lines and oriented planes.
//! A direction fixes two turns. A second independent one fixes the remaining roll.
//! After that, the incidence conditions are linear in the translation. A fit must
//! satisfy every condition, including the dependent ones, within the supplied tolerance.
//! A direction that is parallel to earlier ones, or follows from them, but for noise (an imported
//! face written with few digits) fixes no roll, sends the part to no far-off place where they all
//! meet, and may miss by the supplied lean.

use crate::affine::{self, IDENTITY, Matrix, apply_point};
use crate::vector::{add, cross, dot, length, length_and_unit, scaled, sub, unit_ortho_vectors};

type V = [f64; 3];

/// Infinite line or plane through the picked point, or the point alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reference {
    /// A position.
    Point(V),
    /// An origin and a direction along the line.
    Line(V, V),
    /// An origin and the plane normal.
    Plane(V, V),
}

/// A single rigid placement and its remaining independent motions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Rigid transform in the same frame as the picks.
    pub matrix: Matrix,
    /// Unconstrained rotations.
    pub turns: usize,
    /// Unconstrained translations.
    pub slides: usize,
}

impl Reference {
    fn origin(self) -> V {
        match self {
            Self::Point(p) | Self::Line(p, _) | Self::Plane(p, _) => p,
        }
    }

    fn direction(self) -> Option<V> {
        match self {
            Self::Point(_) => None,
            Self::Line(_, d) | Self::Plane(_, d) => Some(d),
        }
    }

    fn checked(self) -> Option<Self> {
        if !self.origin().iter().all(|n| n.is_finite()) {
            return None;
        }
        Some(match self {
            Self::Point(_) => self,
            Self::Line(p, d) => Self::Line(p, length_and_unit(d)?.1),
            Self::Plane(p, d) => Self::Plane(p, length_and_unit(d)?.1),
        })
    }

    /// The other sense of a direction. A point has no direction.
    #[must_use]
    pub fn reversed(self) -> Self {
        match self {
            Self::Point(_) => self,
            Self::Line(p, d) => Self::Line(p, scaled(d, -1.0)),
            Self::Plane(p, d) => Self::Plane(p, scaled(d, -1.0)),
        }
    }

    // The vector between points, or the shortest vector from one parallel
    // axis to another (also from an axis to a point). These can fix roll.
    fn separation(self, other: Self) -> Option<V> {
        let v = sub(other.origin(), self.origin());
        match (self, other) {
            (Self::Point(_), Self::Point(_)) => Some(v),
            (Self::Line(_, d), Self::Line(_, e)) if length(cross(d, e)) <= ROLL => {
                Some(reject(v, d))
            }
            (Self::Line(_, d), Self::Point(_)) | (Self::Point(_), Self::Line(_, d)) => {
                Some(reject(v, d))
            }
            _ => None,
        }
    }
}

// Use unit-vector chord length for the angular residual, independent of model units.
const ANGLE: f64 = 1.0e-9;

/// A picked direction fixes the roll only when it leans more than this from the first one, about
/// 0.06 degrees. Below, it is taken as parallel: the roll it would give is noise, or at best a
/// guess, and a refusal is better than a part turned by any angle.
const ROLL: f64 = 1.0e-3;

fn reject(v: V, n: V) -> V {
    sub(v, scaled(n, dot(n, v)))
}

/// Fix the first direction with a shortest turn. Fix roll using a second
/// direction projected perpendicular to it. Collinear conditions are checked
/// again on the final result, so their order cannot hide an incompatibility.
#[derive(Default)]
struct Turn {
    first: Option<(V, V)>,
    fixed: Option<Matrix>,
}

impl Turn {
    /// `apart`: how far both directions must lean from the first ones to fix the roll.
    fn add(&mut self, a: V, b: V, apart: f64) -> Option<()> {
        let Some((x, u)) = self.first else {
            self.first = Some((a, b));
            return Some(());
        };
        if self.fixed.is_none() && length(cross(x, a)) > apart && length(cross(u, b)) > apart {
            let [x, y, z] = unit_ortho_vectors(x, Some(a)).ok()?;
            let [u, v, w] = unit_ortho_vectors(u, Some(b)).ok()?;
            let image = |e| {
                let direction = add(
                    add(scaled(u, dot(e, x)), scaled(v, dot(e, y))),
                    scaled(w, dot(e, z)),
                );
                length_and_unit(direction).map(|(_, unit)| unit)
            };
            self.fixed = Some(affine::about([0.; 3], image(X)?, image(Y)?, image(Z)?));
        }
        Some(())
    }

    fn matrix(self) -> Option<(Matrix, usize)> {
        if let Some(m) = self.fixed {
            return Some((m, 0));
        }
        let Some((a, b)) = self.first else {
            return Some((IDENTITY, 3));
        };
        // The axis is made unit here: `rotation` takes one as short as a tiny lean's for none.
        let turn = match length_and_unit(cross(a, b)) {
            Some((sin, axis)) if sin > affine::FRAME_LEAN => {
                affine::rotation([0.; 3], axis, crate::det::atan2(sin, dot(a, b))).ok()?
            }
            _ if dot(a, b) > 0. => IDENTITY,
            _ => {
                let [_, normal, _] = unit_ortho_vectors(a, None).ok()?;
                affine::rotation([0.; 3], normal, std::f64::consts::PI).ok()?
            }
        };
        Some((turn, 1))
    }
}

const X: V = [1., 0., 0.];
const Y: V = [0., 1., 0.];
const Z: V = [0., 0., 1.];

/// What the target of a pair asks of the translation, given the targets before it.
#[derive(Default)]
struct Asked {
    /// The slides it fixes: the normal to measure along, and what the slides fixed before leave of
    /// that normal, made unit, to move along.
    fixes: Vec<(V, V)>,
    /// How far its direction misses the earlier ones it depends on, when that is only noise.
    noise: f64,
}

/// What each target asks, in pick order. The directions must be unit.
///
/// Planes and axes that lean apart by noise do meet, but far away. What the slides fixed before
/// leave of a normal therefore fixes a slide only when it is longer than `lean`. The check of the
/// placement tells whether such a pair fits where the part is.
fn ask(pairs: &[(Reference, Reference)], lean: f64) -> Option<Vec<Asked>> {
    let mut directions: Vec<V> = Vec::new();
    let mut fixed: Vec<V> = Vec::new();
    let mut all = Vec::new();
    for &(_, target) in pairs {
        let mut asked = Asked::default();
        if let Some(d) = target.direction() {
            asked.noise = directions
                .iter()
                .map(|&u| length(cross(u, d)))
                .find(|off| *off <= lean)
                .unwrap_or(0.);
            directions.push(d);
        }
        let normals = match target {
            Reference::Point(_) => vec![X, Y, Z],
            Reference::Plane(_, n) => vec![n],
            Reference::Line(_, d) => {
                let [_, x, y] = unit_ortho_vectors(d, None).ok()?;
                vec![x, y]
            }
        };
        for _ in &normals {
            // Take the normal with the most left first (of equals, the first). A slide fixed by one
            // with little left would magnify the noise in it.
            let most = normals
                .iter()
                .rev()
                .filter_map(|&n| {
                    // Twice, as rounding shows when little is left.
                    let left = fixed.iter().chain(&fixed).fold(n, |n, &v| reject(n, v));
                    length_and_unit(left).map(|(size, unit)| (size, n, unit))
                })
                .max_by(|(a, ..), (b, ..)| a.total_cmp(b));
            let Some((size, n, unit)) = most else { break };
            if size <= lean || fixed.len() == 3 {
                asked.noise = asked.noise.max(size);
                break;
            }
            fixed.push(unit);
            asked.fixes.push((n, unit));
        }
        all.push(asked);
    }
    Some(all)
}

/// Fit in pick order. The first point stays as close as possible to its initial
/// position in free directions. `None` if a pair is incompatible, a direction is
/// degenerate, an input is non-finite, or the final residual exceeds `tolerance`.
///
/// `lean` is the angle in radians by which matched directions may miss each other, such as the
/// length that may be lost over the size of the part. Where directions do lean, a position may
/// be off by as much as that lean makes over the distance between the picks.
#[must_use]
pub fn fit(matches: &[(Reference, Reference)], tolerance: f64, lean: f64) -> Option<Placement> {
    if !tolerance.is_finite() || tolerance <= 0. || lean.is_nan() {
        return None;
    }
    let lean = lean.clamp(ANGLE, ROLL);
    let mut turn = Turn::default();
    let mut pairs: Vec<(Reference, Reference)> = Vec::new();
    for &(a, b) in matches {
        let (a, b) = (a.checked()?, b.checked()?);
        if std::mem::discriminant(&a) != std::mem::discriminant(&b) {
            return None;
        }
        if let Some(d) = a.direction() {
            turn.add(d, b.direction()?, ROLL)?;
        }
        pairs.push((a, b));
    }

    // A short baseline magnifies subtraction error into a turn that can miss
    // distant points. Use the longest baseline, then the greatest perpendicular
    // separation for roll. A picked direction takes precedence over either.
    for _ in 0..2 {
        if turn.fixed.is_some() {
            break;
        }
        let mut best = None;
        let mut longest = tolerance;
        for (i, &(a, b)) in pairs.iter().enumerate() {
            for &(s, t) in pairs.iter().take(i) {
                let (Some(d), Some(e)) = (s.separation(a), t.separation(b)) else {
                    continue;
                };
                let lever = match turn.first {
                    Some((x, u)) => length(cross(x, d)).min(length(cross(u, e))),
                    None => length(d).min(length(e)),
                };
                if lever > longest {
                    longest = lever;
                    best = Some((d, e));
                }
            }
        }
        let Some((d, e)) = best else { break };
        turn.add(length_and_unit(d)?.1, length_and_unit(e)?.1, ANGLE)?;
    }

    let (rotation, turns) = turn.matrix()?;
    let &(start, end) = pairs.first()?;
    let anchor = start.origin();
    let mut shift = sub(anchor, apply_point(&rotation, anchor));
    let asked = ask(&pairs, lean)?;
    for (&(a, b), asked) in pairs.iter().zip(&asked) {
        let need = sub(b.origin(), apply_point(&rotation, a.origin()));
        for &(n, unit) in &asked.fixes {
            shift = add(shift, scaled(unit, dot(n, sub(need, shift)) / dot(n, unit)));
        }
    }

    let matrix = affine::then(&rotation, &affine::translation_of(shift)).ok()?;
    let reach = pairs.iter().fold(0_f64, |far, &(a, b)| {
        far.max(length(sub(a.origin(), start.origin())))
            .max(length(sub(b.origin(), end.origin())))
    });
    for (&(a, b), asked) in pairs.iter().zip(&asked) {
        let delta = sub(apply_point(&matrix, a.origin()), b.origin());
        let mut tolerance = tolerance;
        if let (Some(d), Some(e)) = (a.direction(), b.direction()) {
            let error = length(sub(apply_point(&rotation, d), e));
            if !error.is_finite() || error > lean {
                return None;
            }
            // The picks of both sides stand that far along directions that lean.
            tolerance += (error + 2. * asked.noise) * (reach + length(delta));
        }
        let error = match b {
            Reference::Point(_) => length(delta),
            Reference::Line(_, d) => length(reject(delta, d)),
            Reference::Plane(_, n) => dot(delta, n).abs(),
        };
        if !error.is_finite() || error > tolerance {
            return None;
        }
    }
    Some(Placement {
        matrix,
        turns,
        slides: 3 - asked.iter().map(|asked| asked.fixes.len()).sum::<usize>(),
    })
}
