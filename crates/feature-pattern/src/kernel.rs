//! What Pattern on Face's maths takes from the kernel, all through the kernel adapter
//! (`solidcraft-kernel`, over `kernel-api`): a face's surface evaluated by its parameters, which
//! way a shell uses a face, and the few plain helpers the maths needs besides (a seeded random
//! sequence, a turn about an axis, the frame of a sphere, an edge's distance from a point).

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Frame, Shell};
use solidcraft_kernel::probe::{self, SurfaceEval};
use solidcraft_kernel::query::Query;
use solidcraft_math::Vec3Geom as _;

/// Most Newton steps [`edge_distance_from`] takes along an edge.
const MAX_NEWTON: usize = 32;

/// A face's surface, ready to evaluate at its parameters: the surface its (u, v) are on (its
/// NURBS form where it has one).
pub(crate) struct FaceSurface {
    eval: SurfaceEval,
    periods: [Option<f64>; 2],
}

impl FaceSurface {
    /// Face `face` of `record`'s surface; `None` for a face the record lacks or a surface the
    /// kernel cannot evaluate.
    pub(crate) fn of(record: &Brep, face: usize) -> Option<FaceSurface> {
        let eval = probe::surface_eval(record.faces.get(face)?.parameters())?;
        let periods = probe::surface_periods(&eval);
        Some(FaceSurface { eval, periods })
    }

    /// The point at `(u, v)` and the surface's first derivatives along u and v there.
    pub(crate) fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        let (p, su, sv) = probe::surface_derivs(&self.eval, u, v)?;
        Some((Vec3::from(p), Vec3::from(su), Vec3::from(sv)))
    }

    /// The point at `uv`.
    pub(crate) fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        self.derivs(uv[0], uv[1]).map(|(p, _, _)| p)
    }

    /// The surface's periods in u and v (`None` in a parameter it does not turn round in).
    pub(crate) fn periods(&self) -> [Option<f64>; 2] {
        self.periods
    }
}

/// Whether a shell of `record` uses face `face` along its natural normal (`None` for a face no
/// shell lists).
pub(crate) fn forward(record: &Brep, face: usize) -> Option<bool> {
    record.shells.iter().find_map(|shell| match shell {
        Shell::Faces { faces, .. } => faces.iter().find(|of| of.face as usize == face).map(|of| of.forward),
        _ => None,
    })
}

/// How far `p` is from edge `e` of `query`'s record: from the nearest of `points` (the edge's
/// points with their parameters, taken once for any number of `p`), Newton's method on the curve
/// itself, held to the edge's interval.
pub(crate) fn edge_distance_from(query: &Query<'_>, e: usize, p: Vec3, points: &[(f64, Vec3)]) -> Option<f64> {
    let [t0, t1] = query.edge_interval(e)?;
    let (mut t, mut best) = points.iter().map(|(t, q)| (*t, q.dist(p))).min_by(|x, y| x.1.total_cmp(&y.1))?;
    for _ in 0..MAX_NEWTON {
        let Some((q, d)) = query.edge_at(e, t) else {
            break;
        };
        best = best.min(q.dist(p));
        let dd = d.dot(d);
        if !(dd > 1e-300) {
            break;
        }
        // Held to the interval (a step that is not a number stays one, and ends the walk).
        let next = t - (q - p).dot(d) / dd;
        let next = if next < t0 {
            t0
        } else if next > t1 {
            t1
        } else {
            next
        };
        if (next - t).abs() <= 1e-15 * (1.0 + t.abs()) {
            break;
        }
        t = next;
    }
    Some(best)
}

/// `v` turned by `angle` (radians) about the unit vector `axis` (Rodrigues' formula).
pub(crate) fn rodrigues(v: Vec3, axis: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.sin_cos();
    v * c + axis.cross(v) * s + axis * (axis.dot(v) * (1.0 - c))
}

/// A frame's origin and axes, its z axis `x × y`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Axes {
    pub(crate) o: Vec3,
    pub(crate) x: Vec3,
    pub(crate) y: Vec3,
    pub(crate) z: Vec3,
}

impl Axes {
    pub(crate) fn new(f: &Frame) -> Axes {
        let (x, y) = (Vec3::from(f.x_axis), Vec3::from(f.y_axis));
        Axes { o: Vec3::from(f.origin), x, y, z: x.cross(y) }
    }
}

/// A seeded sequence of random numbers (SplitMix64): the same seed gives the same sequence on
/// any machine, as a saved design's random placement needs.
pub(crate) struct Rng {
    state: u64,
}

impl Rng {
    pub(crate) const fn new(seed: u64) -> Rng {
        Rng { state: seed }
    }

    /// The next 64 random bits.
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `[0, 1)`, from the top 53 bits.
    pub(crate) fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }
}
