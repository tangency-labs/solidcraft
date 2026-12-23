//! Exact rigid placement from like pairs of points, oriented lines and oriented planes.
//! A direction fixes two turns. A second independent one fixes the remaining roll.
//! After that, the incidence conditions are linear in the translation. A fit must
//! satisfy every condition, including the dependent ones, within the supplied tolerance.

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
            (Self::Line(_, d), Self::Line(_, e)) if length(cross(d, e)) < ANGLE => {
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
    fn add(&mut self, a: V, b: V) -> Option<()> {
        let Some((x, u)) = self.first else {
            self.first = Some((a, b));
            return Some(());
        };
        if self.fixed.is_none() && length(cross(x, a)) > ANGLE && length(cross(u, b)) > ANGLE {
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
        let axis = cross(a, b);
        let turn = if length(axis) <= affine::FRAME_LEAN {
            if dot(a, b) > 0. {
                IDENTITY
            } else {
                let [_, normal, _] = unit_ortho_vectors(a, None).ok()?;
                affine::rotation([0.; 3], normal, std::f64::consts::PI).ok()?
            }
        } else {
            affine::rotation([0.; 3], axis, crate::det::atan2(length(axis), dot(a, b))).ok()?
        };
        Some((turn, 1))
    }
}

const X: V = [1., 0., 0.];
const Y: V = [0., 1., 0.];
const Z: V = [0., 0., 1.];

/// Fit in pick order. The first point stays as close as possible to its initial
/// position in free directions. `None` if a pair is incompatible, a direction is
/// degenerate, an input is non-finite, or the final residual exceeds `tolerance`.
#[must_use]
pub fn fit(matches: &[(Reference, Reference)], tolerance: f64) -> Option<Placement> {
    if !tolerance.is_finite() || tolerance <= 0. {
        return None;
    }
    let mut turn = Turn::default();
    let mut pairs: Vec<(Reference, Reference)> = Vec::new();
    for &(a, b) in matches {
        let (a, b) = (a.checked()?, b.checked()?);
        if std::mem::discriminant(&a) != std::mem::discriminant(&b) {
            return None;
        }
        if let Some(d) = a.direction() {
            turn.add(d, b.direction()?)?;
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
        turn.add(length_and_unit(d)?.1, length_and_unit(e)?.1)?;
    }

    let (rotation, turns) = turn.matrix()?;
    let anchor = pairs.first()?.0.origin();
    let mut shift = sub(anchor, apply_point(&rotation, anchor));
    let mut basis = Vec::new();
    for &(a, b) in &pairs {
        let need = sub(b.origin(), apply_point(&rotation, a.origin()));
        // Project onto the new condition inside the free subspace. Re-orthogonalise
        // before normalising, particularly for nearly parallel planes.
        let mut constrain = |n: V| {
            let mut free = n;
            for _ in 0..2 {
                for &v in &basis {
                    free = reject(free, v);
                }
            }
            if basis.len() < 3
                // A tiny independent normal component can fix a long slide.
                && length(free) > affine::FRAME_LEAN
                && let Some((_, unit)) = length_and_unit(free)
            {
                shift = add(shift, scaled(unit, dot(n, sub(need, shift)) / dot(n, unit)));
                basis.push(unit);
            }
        };
        match b {
            Reference::Point(_) => [X, Y, Z].into_iter().for_each(constrain),
            Reference::Plane(_, n) => constrain(n),
            Reference::Line(_, d) => {
                let [_, x, y] = unit_ortho_vectors(d, None).ok()?;
                constrain(x);
                constrain(y);
            }
        }
    }

    let matrix = affine::then(&rotation, &affine::translation_of(shift)).ok()?;
    for (a, b) in pairs {
        if let Some(d) = a.direction() {
            let error = length(sub(apply_point(&rotation, d), b.direction()?));
            if !error.is_finite() || error > ANGLE {
                return None;
            }
        }
        let delta = sub(apply_point(&matrix, a.origin()), b.origin());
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
        slides: 3 - basis.len(),
    })
}
