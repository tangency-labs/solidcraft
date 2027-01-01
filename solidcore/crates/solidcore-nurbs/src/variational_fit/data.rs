//! The points a patch is drawn towards ([`Datum`]), as the solver sees them: the control points
//! alive at each and their basis values, kept as the two factors they are products of.

use super::rows::Layout;
use super::solve::{triple, Stiffness};
use super::{Datum, Result};
use crate::spline_space::Space;

/// The points, each with what it is measured by.
pub(super) struct Data<'a> {
    points: &'a [Datum],
    /// The first control point alive at each, along u and v.
    first: Vec<[usize; 2]>,
    /// The basis values along u and v, `live` of them for each datum.
    values: [Vec<f64>; 2],
    live: [usize; 2],
}

impl<'a> Data<'a> {
    pub(super) fn new(points: &'a [Datum], [u, v]: [&Space; 2]) -> Result<Self> {
        let mut first = Vec::new();
        let mut values = [Vec::new(), Vec::new()];
        for datum in points {
            let ((i, along), (j, across)) = (u.basis(datum.uv[0], 0)?, v.basis(datum.uv[1], 0)?);
            first.push([i, j]);
            for (values, own) in values.iter_mut().zip([along, across]) {
                values.extend(own);
            }
        }
        Ok(Self {
            points,
            first,
            values,
            live: [u, v].map(|space| space.degree() + 1),
        })
    }

    /// Every datum, with the control points alive there and their values.
    fn each<'s>(
        &'s self,
        layout: &'s Layout,
    ) -> impl Iterator<Item = (&'s Datum, impl Iterator<Item = (usize, f64)> + Clone + 's)> {
        let [along, across] = &self.values;
        let [live_u, live_v] = self.live;
        let values = along.chunks_exact(live_u).zip(across.chunks_exact(live_v));
        let places = self.first.iter().zip(values);
        self.points
            .iter()
            .zip(places)
            .map(move |(datum, (&[i, j], (along, across)))| {
                let near = (j..).zip(across).flat_map(move |(j, y)| {
                    let row = (i..).zip(along);
                    row.map(move |(i, x)| (layout.point(i, j), x * y))
                });
                (datum, near)
            })
    }

    /// `weight·N·Nᵀ` of every datum, with its basis values `N`.
    pub(super) fn add_to(&self, stiffness: &mut Stiffness, layout: &Layout) {
        for (datum, near) in self.each(layout) {
            for (a, x) in near.clone() {
                for (b, y) in near.clone() {
                    stiffness.add(a, b, datum.weight * x * y);
                }
            }
        }
    }

    /// Add what the points, `share` of them, pull at each control point of the net `x`, taken from
    /// `centre`; the sum of `weight·distance²`.
    pub(super) fn pull(
        &self,
        layout: &Layout,
        x: &[f64],
        centre: [f64; 3],
        share: f64,
        forces: &mut [f64],
    ) -> f64 {
        let mut sum = 0.0;
        for (datum, near) in self.each(layout) {
            let mut wanted = datum.point;
            for (q, c) in wanted.iter_mut().zip(centre) {
                *q = share * (*q - c);
            }
            let miss = way(near.clone(), x, wanted);
            sum += datum.weight * squared(miss);
            for (a, n) in near {
                for (force, m) in forces.iter_mut().skip(3 * a).zip(miss) {
                    *force += datum.weight * n * m;
                }
            }
        }
        sum
    }

    /// The root mean square and the largest distance of the points from the net `x`.
    pub(super) fn distances(&self, layout: &Layout, x: &[f64]) -> [f64; 2] {
        let (mut sum, mut most) = (0.0, 0.0_f64);
        for (datum, near) in self.each(layout) {
            let far = squared(way(near, x, datum.point));
            sum += far;
            most = most.max(far);
        }
        [(sum / self.points.len().max(1) as f64).sqrt(), most.sqrt()]
    }
}

/// The way from the surface of the net `x` to a point.
fn way(near: impl Iterator<Item = (usize, f64)>, x: &[f64], point: [f64; 3]) -> [f64; 3] {
    let [mut a, mut b, mut c] = point;
    for (at, n) in near {
        if let Some([x, y, z]) = triple(x, at) {
            a -= n * x;
            b -= n * y;
            c -= n * z;
        }
    }
    [a, b, c]
}

fn squared(v: [f64; 3]) -> f64 {
    v.iter().map(|x| x * x).sum()
}
