//! Cubic patches of a subdivision cage's quads whose seams are tangent plane continuous along
//! their whole length, also where they run into a star point: an interior vertex where other than
//! four quads meet.
//!
//! Each patch interpolates its limit samples on the same symmetric stations, with the first and
//! last inner knot doubled (the patch is C1 there). With `h` the first station and `n` the
//! valence of the star point at the start of a seam `C`, the cross derivatives of its two patches
//! meet
//!
//! `A(t) + B(t) = γ(t) C'(t)`, `γ(t) = 2 cos(2π/n) (1 - t/h)²` up to `h` and 0 from there.
//!
//! At `t = 0` that is the relation of the star's limit tangents, the first angular harmonic
//! ([`star_tangents`]). `C` is a parabola up to `h`, so the right side is a cubic there, and it is
//! C1 at `h`: the relation is one between the control points of the two patches, met exactly.
//! From `h` on the limit surface's own parameters are smooth across the seam, and the cross
//! derivatives are opposite. The one control both seams of a corner have, its twist, is solved
//! around the vertex.
use crate::form_subdivision::star_tangents;
use solidcore_kernel::geom::spline_interpolation::cubic_tensor;
use solidcore_kernel::geom::spline_space::{contract, embed, tensor_fit, Cond, Interpolant, Space};
use solidcore_kernel::math::det;
use solidcore_kernel::{Result, SolidError, Vec3};

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input("Form seams", reason)
}

/// A corner of a patch: the patch and which of its corners, `(u, v)` = (0, 0), (1, 0), (1, 1),
/// (0, 1) in that order.
pub type PatchCorner = (usize, usize);

/// What is known about the surface at a vertex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Vertex {
    /// A smooth star point.
    Star,
    /// Four quads and no crease: the surface is one bicubic spline there. The cage points at the
    /// far end of each corner's edge to its next corner, and across each corner's quad.
    Regular {
        /// Neighbours, in the ring's order.
        edges: [Vec3; 4],
        /// Points across the quads, in the ring's order.
        across: [Vec3; 4],
    },
}

/// The patch corners around an interior vertex, in cyclic order: the edge to one's previous
/// corner is the edge to the following one's next corner.
#[derive(Clone, Debug)]
pub struct Ring {
    /// The corners.
    pub corners: Vec<PatchCorner>,
    /// The kind of vertex.
    pub vertex: Vertex,
}

/// A seam to tie, from a vertex: `next` runs along it to its next corner, `previous` to its
/// previous one.
#[derive(Clone, Copy, Debug)]
pub struct Seam {
    /// The patch corner whose next corner is at the seam's other end.
    pub next: PatchCorner,
    /// The patch corner whose previous corner is at the seam's other end.
    pub previous: PatchCorner,
}

/// The patches of [`tied_patches`].
#[derive(Clone, Debug)]
pub struct Tied {
    /// The clamped cubic knots of both directions of every patch.
    pub knots: Vec<f64>,
    /// Each patch's controls, U-fast.
    pub controls: Vec<Vec<Vec3>>,
}

/// A square net seen from its corners.
struct Net {
    width: usize,
    points: Vec<Vec3>,
}
impl Net {
    /// The entry `along` the side to the corner's next corner and `off` it, both from the corner.
    fn index(&self, corner: usize, along: usize, off: usize) -> Result<usize> {
        let last = self.width.wrapping_sub(1);
        if along > last || off > last {
            return Err(bad("a net entry outside its patch"));
        }
        let (u, v) = match corner {
            0 => (along, off),
            1 => (last - off, along),
            2 => (last - along, last - off),
            3 => (off, last - along),
            _ => return Err(bad("a patch has four corners")),
        };
        Ok(u * self.width + v)
    }
    fn get(&self, corner: usize, along: usize, off: usize) -> Result<Vec3> {
        let index = self.index(corner, along, off)?;
        self.points
            .get(index)
            .copied()
            .ok_or_else(|| bad("an incomplete net"))
    }
    fn set(&mut self, corner: usize, along: usize, off: usize, point: Vec3) -> Result<()> {
        let index = self.index(corner, along, off)?;
        *self
            .points
            .get_mut(index)
            .ok_or_else(|| bad("an incomplete net"))? = point;
        Ok(())
    }
}

fn net(nets: &[Net], patch: usize) -> Result<&Net> {
    nets.get(patch).ok_or_else(|| bad("an unknown patch"))
}
fn net_mut(nets: &mut [Net], patch: usize) -> Result<&mut Net> {
    nets.get_mut(patch).ok_or_else(|| bad("an unknown patch"))
}
fn around<T: Copy>(values: &[T], i: usize) -> Result<T> {
    values
        .get(i % values.len().max(1))
        .copied()
        .ok_or_else(|| bad("an empty ring"))
}

/// The changes `δ`, the smallest where there is a choice, with `δ[i - 1] + δ[i] = sums[i]` around
/// a ring. An odd ring has one answer. An even one has one where the sums' alternating total is
/// 0, up to an alternating part, which is left out.
fn cyclic(sums: &[Vec3]) -> Vec<Vec3> {
    let n = sums.len();
    let sign = |i: usize| if i.is_multiple_of(2) { 1.0 } else { -1.0 };
    let from = |k: usize| sums.iter().cycle().skip(k + 1).take(n).enumerate();
    if n % 2 == 1 {
        let half = |k| from(k).fold(Vec3::ZERO, |sum, (j, s)| sum + *s * (0.5 * sign(j)));
        return (0..n).map(half).collect();
    }
    let mut out = Vec::with_capacity(n);
    let mut last = Vec3::ZERO;
    for (i, s) in sums.iter().enumerate() {
        last = if i == 0 { Vec3::ZERO } else { *s - last };
        out.push(last);
    }
    let alternating = out
        .iter()
        .enumerate()
        .fold(Vec3::ZERO, |sum, (i, d)| sum + *d * sign(i))
        * (1.0 / n.max(1) as f64);
    for (i, d) in out.iter_mut().enumerate() {
        *d = *d - alternating * sign(i);
    }
    out
}

/// The tangents towards each corner's next corner and the twists of the corners at a regular
/// vertex: the derivatives of the uniform bicubic B-spline, with parameters growing away from it.
fn regular_jet(edges: [Vec3; 4], across: [Vec3; 4]) -> ([Vec3; 4], [Vec3; 4]) {
    let [e0, e1, e2, e3] = edges;
    let [d0, d1, d2, d3] = across;
    let one = ((e0 - e2) * 4.0 + d0 + d3 - d1 - d2) * (1.0 / 12.0);
    let two = ((e1 - e3) * 4.0 + d0 + d1 - d2 - d3) * (1.0 / 12.0);
    let twist = (d0 - d1 + d2 - d3) * 0.25;
    ([one, two, -one, -two], [twist, -twist, twist, -twist])
}

/// The patches through `samples` (V-fast grids on `parameters`, one for each patch) with the
/// tangent planes of the two patches along each of `seams` made one. `rings` are the vertices the
/// surface is smooth at; a seam from a vertex without a ring is tied up to its last span there. A
/// patch that is `fixed` is a single bicubic: its neighbours take its derivatives. The controls
/// returned for it are its own up to rounding.
///
/// The parameters go from 0 to 1 and are symmetric, so a seam is one curve for both patches
/// whichever way each runs along it.
///
/// # Errors
/// Samples, rings or seams that don't belong together, and a failed interpolation.
pub fn tied_patches(
    parameters: &[f64],
    samples: &[Vec<Vec3>],
    fixed: &[bool],
    rings: &[Ring],
    seams: &[Seam],
) -> Result<Tied> {
    let count = parameters.len();
    let (&[first, h, t2, .., before_last, _], true) = (parameters, (5..=65).contains(&count))
    else {
        return Err(bad("tied patches need 5 to 65 stations"));
    };
    let mirrored = parameters.iter().zip(parameters.iter().rev());
    if first != 0.0
        || mirrored
            .into_iter()
            .any(|(a, b)| (a + b - 1.0).abs() > 1e-12)
    {
        return Err(bad("the stations are not symmetric"));
    }
    if samples.len() != fixed.len() || samples.iter().any(|s| s.len() != count * count) {
        return Err(bad("a tied patch needs a complete sample grid"));
    }

    // The conditions of an axis, seen the same from both ends: value, slope, values, slope, value.
    let space = Space::with_breaks(3, parameters)?;
    let width = space.count();
    let inner = parameters.iter().skip(1).take(count - 2);
    let mut conds = vec![Cond { t: 0.0, der: 0 }, Cond { t: 0.0, der: 1 }];
    conds.extend(inner.map(|&t| Cond { t, der: 0 }));
    conds.extend([Cond { t: 1.0, der: 1 }, Cond { t: 1.0, der: 0 }]);
    let hermite = Interpolant::new(space.clone(), conds)?;
    // The slopes are for parameters that grow away from the corner.
    let sign = |i: usize| if i + 2 == width { -1.0 } else { 1.0 };

    let mut data = Vec::with_capacity(samples.len());
    for grid in samples {
        let plain = cubic_tensor(grid, parameters)?;
        let plain_space = Space::new(3, plain.knots)?;
        let points: Vec<Vec3> = plain.controls.into_iter().map(Vec3::from).collect();
        // (U-fast controls: the rows are V's)
        let rows: Vec<Vec<Vec3>> = points
            .chunks(plain_space.count())
            .map(<[_]>::to_vec)
            .collect();
        let basis = hermite
            .conds()
            .iter()
            .map(|c| plain_space.basis(c.t, c.der))
            .collect::<Result<Vec<_>>>()?;
        let mut points = Vec::with_capacity(width * width);
        for (i, u) in basis.iter().enumerate() {
            for (j, v) in basis.iter().enumerate() {
                points.push(contract(&rows, v, u) * (sign(i) * sign(j)));
            }
        }
        data.push(Net { width, points });
    }

    for ring in rings {
        let n = ring.corners.len();
        let (tangents, twists) = match ring.vertex {
            Vertex::Star if n >= 3 => {
                let plain = ring
                    .corners
                    .iter()
                    .map(|&(patch, corner)| net(&data, patch)?.get(corner, 1, 0))
                    .collect::<Result<Vec<_>>>()?;
                (star_tangents(&plain), None)
            }
            Vertex::Regular { edges, across } if n == 4 => {
                let (tangents, twists) = regular_jet(edges, across);
                (tangents.to_vec(), Some(twists))
            }
            _ => return Err(bad("a ring does not fit its vertex")),
        };
        for (i, &(patch, corner)) in ring.corners.iter().enumerate() {
            let data = net_mut(&mut data, patch)?;
            data.set(corner, 1, 0, around(&tangents, i)?)?;
            data.set(corner, 0, 1, around(&tangents, i + 1)?)?;
            if let Some(twists) = twists {
                data.set(corner, 1, 1, around(&twists, i)?)?;
            }
        }
    }

    // The same splines with the first and last inner knot doubled.
    let mut knots = space.knots().to_vec();
    knots.extend([h, before_last]);
    knots.sort_by(f64::total_cmp);
    let doubled = Space::new(3, knots)?;
    let mut nets = Vec::with_capacity(data.len());
    for data in &data {
        let at = |i: usize, j: usize| {
            let point = data.points.get(i * width + j).copied();
            point.unwrap_or(Vec3::ZERO) * (sign(i) * sign(j))
        };
        let along = tensor_fit(&hermite, &hermite, at)?
            .iter()
            .map(|row| embed(&space, row, &doubled))
            .collect::<Result<Vec<_>>>()?;
        let width = doubled.count();
        let mut points = vec![Vec3::ZERO; width * width];
        for v in 0..width {
            let column = along
                .iter()
                .map(|row| row.get(v).copied().ok_or_else(|| bad("a short row")))
                .collect::<Result<Vec<_>>>()?;
            for (u, p) in embed(&space, &column, &doubled)?.into_iter().enumerate() {
                if let Some(slot) = points.get_mut(u * width + v) {
                    *slot = p;
                }
            }
        }
        nets.push(Net { width, points });
    }

    for ring in rings.iter().filter(|r| r.vertex == Vertex::Star) {
        tie_star(&mut nets, &ring.corners, h, t2)?;
    }

    for seam in seams {
        let ((a, along), (b, back)) = (seam.next, seam.previous);
        let (keep_a, keep_b) = match (fixed.get(a), fixed.get(b)) {
            (Some(true), Some(true)) => continue,
            (Some(true), Some(false)) => (0.0, 1.0),
            (Some(false), Some(true)) => (1.0, 0.0),
            (Some(false), Some(false)) => (0.5, 0.5),
            _ => return Err(bad("an unknown patch")),
        };
        // The two controls at each end belong to the vertices.
        for i in 2..doubled.count() - 2 {
            let on = net(&nets, a)?.get(along, i, 0)?;
            let (p, q) = (
                net(&nets, a)?.get(along, i, 1)?,
                net(&nets, b)?.get(back, 1, i)?,
            );
            let excess = p + q - on * 2.0;
            net_mut(&mut nets, a)?.set(along, i, 1, p - excess * keep_a)?;
            let q = q - excess * keep_b;
            net_mut(&mut nets, b)?.set(back, 1, i, q)?;
        }
    }

    let width = doubled.count();
    let u_fast = |net: Net| {
        let column = |v: usize| net.points.iter().skip(v).step_by(width).copied();
        (0..width).flat_map(column).collect()
    };
    Ok(Tied {
        knots: doubled.knots().to_vec(),
        controls: nets.into_iter().map(u_fast).collect(),
    })
}

/// Make the first span of each seam at a star point a parabola and solve the corners' twists.
fn tie_star(nets: &mut [Net], corners: &[PatchCorner], h: f64, t2: f64) -> Result<()> {
    let n = corners.len();
    let gamma = 2.0 * det::cos(std::f64::consts::TAU / n as f64);
    // The seams' points at `h`, from their controls beside the doubled knot.
    let mut ends = Vec::with_capacity(n);
    for &(patch, corner) in corners {
        let net = net(nets, patch)?;
        let (b2, b3) = (net.get(corner, 2, 0)?, net.get(corner, 3, 0)?);
        ends.push((b2 * (t2 - h) + b3 * h) * (1.0 / t2));
    }
    if n.is_multiple_of(2) {
        // The twists of an even ring exist only where the seams' second derivatives have no
        // alternating part.
        let sign = |i: usize| if i.is_multiple_of(2) { 1.0 } else { -1.0 };
        let terms = ends.iter().enumerate();
        let part = terms.fold(Vec3::ZERO, |sum, (i, p)| sum + *p * sign(i)) * (1.0 / n as f64);
        for (i, p) in ends.iter_mut().enumerate() {
            *p = *p - part * sign(i);
        }
    }
    let mut sums = Vec::with_capacity(n);
    for (i, (&(patch, corner), &end)) in corners.iter().zip(&ends).enumerate() {
        let (before, before_corner) = around(corners, i + n - 1)?;
        let own = net(nets, patch)?;
        let start = own.get(corner, 0, 0)?;
        let b1 = own.get(corner, 1, 0)?;
        let b2 = (end + b1 * 3.0 - start) * (1.0 / 3.0);
        let b3 = (end * t2 - b2 * (t2 - h)) * (1.0 / h);
        // C'(h) of the parabola; γ C' has the Bézier values γ T, γ C'(h) / 3, 0, 0 up to h.
        let slope = (end - start) * (2.0 / h) - (b1 - start) * (3.0 / h);
        let wanted = b1 * 2.0 + slope * (gamma * h / 9.0);
        sums.push(wanted - own.get(corner, 1, 1)? - net(nets, before)?.get(before_corner, 1, 1)?);
        for (k, b) in [(2, b2), (3, b3)] {
            net_mut(nets, patch)?.set(corner, k, 0, b)?;
            net_mut(nets, before)?.set(before_corner, 0, k, b)?;
        }
    }
    for (&(patch, corner), change) in corners.iter().zip(cyclic(&sums)) {
        let net = net_mut(nets, patch)?;
        let twist = net.get(corner, 1, 1)? + change;
        net.set(corner, 1, 1, twist)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` quads around a point of the surface z = -(x² + 0.4 xy) / 30: in the sector between the
    /// rays `i` and `i + 1`, (s, t) lies at `s r_i + t r_{i+1}`, so the patches' own parameters
    /// break across every ray, as a cage's do at a star point.
    fn fan(n: usize, stations: &[f64]) -> Vec<Vec<Vec3>> {
        let ray = |i: usize| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            Vec3::new(det::cos(a), det::sin(a), 0.0) * 10.0
        };
        let lifted = |p: Vec3| Vec3::new(p.x, p.y, -(p.x * p.x + 0.4 * p.x * p.y) / 30.0);
        let patch = |i: usize| {
            let on = |s: f64| stations.iter().map(move |&t| (s, t));
            let at = |(s, t)| lifted(ray(i) * s + ray(i + 1) * t);
            stations.iter().flat_map(|&s| on(s)).map(at).collect()
        };
        (0..n).map(patch).collect()
    }

    #[test]
    fn seams_at_a_star_point_share_their_tangent_planes_along_their_length() {
        let stations = [0.0, 0.125, 0.25, 0.5, 0.75, 0.875, 1.0];
        for n in [3_usize, 5, 6, 7, 8] {
            let samples = fan(n, &stations);
            let corners: Vec<PatchCorner> = (0..n).map(|i| (i, 0)).collect();
            let ring = Ring {
                corners,
                vertex: Vertex::Star,
            };
            let seams: Vec<Seam> = (0..n)
                .map(|i| Seam {
                    next: (i, 0),
                    previous: ((i + n - 1) % n, 0),
                })
                .collect();
            let fixed = vec![false; n];
            let tied = tied_patches(&stations, &samples, &fixed, &[ring], &seams).unwrap();
            let space = Space::new(3, tied.knots.clone()).unwrap();
            let jet = |patch: usize, u: (f64, usize), v: (f64, usize)| {
                let rows: Vec<Vec<Vec3>> = tied.controls[patch]
                    .chunks(space.count())
                    .map(<[_]>::to_vec)
                    .collect();
                let row = |(t, der)| space.basis(t, der).unwrap();
                contract(&rows, &row(v), &row(u))
            };
            for i in 0..n {
                let before = (i + n - 1) % n;
                // Up to the last span, whose outer end no ring holds.
                for k in 0..=70 {
                    let t = f64::from(k) / 80.0;
                    let (p, q) = (jet(i, (t, 0), (0.0, 0)), jet(before, (0.0, 0), (t, 0)));
                    assert!(p.distance(q) < 1e-13, "{n} {t}: the seam is one curve");
                    let along = jet(i, (t, 1), (0.0, 0));
                    let a = along.cross(jet(i, (t, 0), (0.0, 1)));
                    let b = jet(before, (0.0, 1), (t, 0)).cross(along);
                    let sine = a.cross(b).length() / (a.length() * b.length());
                    assert!(sine < 1e-13 && a.dot(b) > 0.0, "{n} {t}: {sine:e}");
                }
                // It stays on the surface: the samples lie on it, the seam between them near it.
                for t in [0.05, 0.125, 0.3, 0.6] {
                    let p = jet(i, (t, 0), (0.0, 0));
                    let z = -(p.x * p.x + 0.4 * p.x * p.y) / 30.0;
                    assert!((p.z - z).abs() < 0.05, "{n} {t}: {p:?} above {z}");
                }
            }
        }
    }

    #[test]
    fn a_ring_of_sums_is_solved_by_the_smallest_changes() {
        for n in [3_usize, 4, 5, 6, 8] {
            let changes: Vec<Vec3> = (0..n)
                .map(|i| Vec3::new(i as f64, (i * i) as f64, 1.0))
                .collect();
            let sums: Vec<Vec3> = (0..n)
                .map(|i| changes[(i + n - 1) % n] + changes[i])
                .collect();
            let found = cyclic(&sums);
            for i in 0..n {
                let sum = found[(i + n - 1) % n] + found[i];
                assert!(sum.distance(sums[i]) < 1e-12, "{n} {i}");
            }
            let sign = |i: usize| if i % 2 == 0 { 1.0 } else { -1.0 };
            let part = (0..n).fold(Vec3::ZERO, |sum, i| sum + found[i] * sign(i));
            assert!(n % 2 == 1 || part.length() < 1e-12, "{n}");
        }
    }

    #[test]
    fn stations_and_grids_that_do_not_belong_together_are_refused() {
        let stations = [0.0, 0.25, 0.5, 0.75, 1.0];
        let samples = fan(3, &stations);
        let fit = |stations: &[f64], samples: &[Vec<Vec3>], fixed: &[bool]| {
            tied_patches(stations, samples, fixed, &[], &[]).is_ok()
        };
        assert!(fit(&stations, &samples, &[false; 3]));
        assert!(!fit(&[0.0, 0.2, 0.5, 0.75, 1.0], &samples, &[false; 3]));
        assert!(!fit(&stations[..4], &samples, &[false; 3]));
        assert!(!fit(&stations, &samples, &[false; 2]));
        assert!(!fit(&stations, &[samples[0][1..].to_vec()], &[false]));
    }
}
