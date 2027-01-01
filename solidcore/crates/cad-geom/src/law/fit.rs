//! Multi-span Hermite interpolation, with one topological face per chart sector.

use super::{Chart, Error, Patch, Recipe, control, cube};
use std::f64::consts::TAU;

/// A clamped bicubic B-spline. The first control index runs along u.
pub struct SplineFace {
    /// Corner identities in positive boundary order, starting at (0,0).
    /// Equal keys denote one vertex, independently of fit resolution.
    pub corners: [[i8; 3]; 4],
    /// Full knot sequence in the first direction.
    pub u_knots: Vec<f64>,
    /// Full knot sequence in the second direction.
    pub v_knots: Vec<f64>,
    /// Euclidean controls, with unit weights.
    pub points: Vec<Vec<[f64; 3]>>,
}

// At a double interior cubic knot the Bézier endpoint is the average
// of its two adjacent controls for equal spans. The opposite derivative
// offsets cancel there, so we can omit that endpoint in each direction.
// This also recovers the mixed partial when both knots are inserted.
fn axis(lo: f64, hi: f64, spans: u16, periodic: bool) -> (Vec<f64>, Vec<(f64, f64)>) {
    let mut knots = vec![0., 0.];
    let mut samples = Vec::new();
    let third = (hi - lo) / (3. * f64::from(spans));
    for i in 0..=spans {
        let t = f64::from(i) / f64::from(spans);
        knots.extend([t, t]);
        let q = if i == spans { hi } else { lo + (hi - lo) * t };
        let p = if periodic && q == TAU { 0. } else { q };
        samples.push((p, if i == 0 { 0. } else { -third }));
        samples.push((p, if i == spans { 0. } else { third }));
    }
    knots.extend([1., 1.]);
    (knots, samples)
}

fn sector(
    chart: Chart,
    corners: [[i8; 3]; 4],
    [[a, b], [c, d]]: [[f64; 2]; 2],
    [nu, nv]: [u16; 2],
) -> Result<SplineFace, Error> {
    spline(&chart, corners, [[a, b], [c, d]], [nu, nv], true)
}

pub(super) fn spline(
    chart: &impl Patch,
    corners: [[i8; 3]; 4],
    [[a, b], [c, d]]: [[f64; 2]; 2],
    [nu, nv]: [u16; 2],
    periodic: bool,
) -> Result<SplineFace, Error> {
    let (u_knots, us) = axis(a, b, nu, periodic);
    let (v_knots, vs) = axis(c, d, nv, periodic);
    let mut points = Vec::with_capacity(us.len());
    for (u, du) in us {
        let mut row = Vec::with_capacity(vs.len());
        for &(v, dv) in &vs {
            let p = control(chart.derivatives(u, v)?, du, dv);
            if !p.into_iter().all(f64::is_finite) {
                return Err(Error::NonFinite);
            }
            row.push(p);
        }
        points.push(row);
    }
    Ok(SplineFace {
        corners,
        u_knots,
        v_knots,
        points,
    })
}

/// Interpolate the same uniform grid as `visit_grid`. A torus uses four
/// sectors on each axis, with counts divisible by four. Each sphere chart
/// is one square face. The requested span counts are not an error bound.
pub fn fit(recipe: Recipe, [nu, nv]: [u16; 2]) -> Result<Vec<SplineFace>, Error> {
    let chart = recipe.chart(0)?;
    let mut faces = Vec::new();
    let ring = matches!(recipe, Recipe::Torus { .. });
    let count = u64::from(nu) * u64::from(nv);
    if count == 0 || count * if ring { 1 } else { 6 } > 65536 {
        return Err(Error::Budget);
    }
    if ring {
        if !nu.is_multiple_of(4) || !nv.is_multiple_of(4) {
            return Err(Error::Parameters);
        }
        let quarter = |i: i8| [i, i + 1].map(|x| f64::from(x) * (TAU / 4.));
        let key = |i: i8, j: i8| [i & 3, j & 3, 0];
        for i in 0..4 {
            for j in 0..4 {
                let corners = [key(i, j), key(i + 1, j), key(i + 1, j + 1), key(i, j + 1)];
                faces.push(sector(
                    chart,
                    corners,
                    [quarter(i), quarter(j)],
                    [nu / 4, nv / 4],
                )?);
            }
        }
    } else {
        if nu != nv {
            return Err(Error::Parameters);
        }
        for id in 0..6 {
            let corners = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(s, t)| cube(id, s, t, 1, 0));
            faces.push(sector(
                recipe.chart(id)?,
                corners,
                chart.domain(),
                [nu, nv],
            )?);
        }
    }
    Ok(faces)
}
