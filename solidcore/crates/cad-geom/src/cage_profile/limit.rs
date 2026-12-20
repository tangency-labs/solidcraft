//! The controls of a cage of quads whose surface passes through a given point at every vertex.
//!
//! A vertex's point on the surface, its limit point, is a weighted mean of the controls around
//! it. The weights are those of the Catmull-Clark surface Forms evaluate
//! ([`crate::cage_limit`], which `solidcore-forms` weighs with too), and so is the rule that
//! picks which of them a vertex takes ([`VertexRule`]). The cages built here have only fully
//! sharp edges; `feature-forms` tests that the Forms evaluator gives them the same surface.
use super::Refused;
use crate::cage_limit::{VertexRule, crease_limit, smooth_limit};
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;
use std::collections::{BTreeMap, BTreeSet};

/// Rounds of [`interpolate`] before it gives up. A round leaves at most eight ninths of the
/// error on a regular grid.
pub(super) const SOLVE_ROUNDS: usize = 800;

/// How the limit point of a vertex is weighed from the controls.
pub(super) enum Stencil {
    /// The vertex is its own limit point: a corner, or the end of three or more sharp edges.
    Fixed,
    /// On a crease or a boundary: four sixths of the vertex and a sixth of each of the two
    /// neighbours along it.
    Crease([usize; 2]),
    /// Inside a smooth fan of `n` quads: `n * n` of the vertex, 4 of each neighbour along an
    /// edge and 1 of each vertex opposite in a quad, over `n * (n + 5)`.
    Smooth {
        /// The vertices at the other ends of its edges.
        neighbours: Vec<usize>,
        /// The vertex opposite in each of its quads.
        opposite: Vec<usize>,
    },
}

/// The stencil of each of `count` vertices of the quads `faces`. An edge with one face and an
/// edge among `creases` is sharp, and a vertex among `corners` is fixed. `Err` for a face that
/// is no quad or names a vertex beyond `count`.
pub(super) fn stencils(
    count: usize,
    faces: &[Vec<usize>],
    creases: &[[usize; 2]],
    corners: &[usize],
) -> Result<Vec<Stencil>, Refused> {
    let key = |a: usize, b: usize| [a.min(b), a.max(b)];
    let mut uses = BTreeMap::<[usize; 2], usize>::new();
    let mut opposite = vec![Vec::new(); count];
    for face in faces {
        let &[a, b, c, d] = face.as_slice() else {
            return Err(Refused::Settle);
        };
        for (vertex, next, across) in [(a, b, c), (b, c, d), (c, d, a), (d, a, b)] {
            *uses.entry(key(vertex, next)).or_default() += 1;
            opposite
                .get_mut(vertex)
                .ok_or(Refused::Settle)?
                .push(across);
        }
    }
    let mut sharp: BTreeSet<[usize; 2]> = creases.iter().map(|&[a, b]| key(a, b)).collect();
    sharp.extend(uses.iter().filter(|(_, n)| **n == 1).map(|(edge, _)| *edge));
    let mut neighbours = vec![Vec::new(); count];
    let mut along = vec![Vec::new(); count];
    for edge in uses.keys() {
        let [a, b] = *edge;
        for (vertex, other) in [(a, b), (b, a)] {
            neighbours
                .get_mut(vertex)
                .ok_or(Refused::Settle)?
                .push(other);
            if sharp.contains(edge) {
                along.get_mut(vertex).ok_or(Refused::Settle)?.push(other);
            }
        }
    }
    let fixed: BTreeSet<usize> = corners.iter().copied().collect();
    let rows = neighbours.into_iter().zip(opposite).zip(along).enumerate();
    Ok(rows
        .map(|(vertex, ((neighbours, opposite), along))| {
            let corner = fixed.contains(&vertex) || neighbours.is_empty();
            match (VertexRule::of(corner, along.len()), along.as_slice()) {
                (VertexRule::Crease, &[a, b]) => Stencil::Crease([a, b]),
                (VertexRule::Smooth, _) => Stencil::Smooth {
                    neighbours,
                    opposite,
                },
                _ => Stencil::Fixed,
            }
        })
        .collect())
}

/// The limit point of every vertex of `points`.
pub(super) fn limits(points: &[Vec3], stencils: &[Stencil]) -> Vec<Vec3> {
    let at = |index: &usize| -> [f64; 3] {
        let point = points.get(*index).copied();
        point.unwrap_or(Vec3::ZERO).into()
    };
    let limit = |(point, stencil): (&Vec3, &Stencil)| match stencil {
        Stencil::Fixed => *point,
        Stencil::Crease([a, b]) => crease_limit((*point).into(), [at(a), at(b)]).into(),
        Stencil::Smooth {
            neighbours,
            opposite,
        } => {
            let around = (neighbours.iter().map(at), opposite.iter().map(at));
            smooth_limit((*point).into(), around.0, around.1, neighbours.len()).into()
        }
    };
    points.iter().zip(stencils).map(limit).collect()
}

/// Moves the controls `points` of the quads `faces` until the limit point of every vertex is
/// its one of `targets`, within a millionth of a millionth of `reach`, the size of the cage.
/// Each round adds to every control what its limit point lacks. Returns the rounds taken.
/// `Err` when the controls have not settled within a ten-millionth of `reach` after
/// [`SOLVE_ROUNDS`], or a face is no quad.
pub(super) fn interpolate(
    points: &mut [Vec3],
    faces: &[Vec<usize>],
    creases: &[[usize; 2]],
    corners: &[usize],
    targets: &[Vec3],
    reach: f64,
) -> Result<usize, Refused> {
    if targets.len() != points.len() {
        return Err(Refused::Settle);
    }
    let stencils = stencils(points.len(), faces, creases, corners)?;
    let mut worst = f64::INFINITY;
    for round in 0..SOLVE_ROUNDS {
        let limits = limits(points, &stencils);
        let lacking = targets
            .iter()
            .zip(limits)
            .map(|(target, limit)| *target - limit);
        let lacking: Vec<Vec3> = lacking.collect();
        if lacking.iter().any(|lack| !lack.is_finite()) {
            return Err(Refused::Settle);
        }
        worst = lacking.iter().map(|lack| lack.len()).fold(0.0, f64::max);
        if worst <= 1e-12 * (1.0 + reach) {
            return Ok(round);
        }
        for (point, lack) in points.iter_mut().zip(lacking) {
            *point += lack;
        }
    }
    if worst <= 1e-7 * (1.0 + reach) {
        return Ok(SOLVE_ROUNDS);
    }
    Err(Refused::Settle)
}
