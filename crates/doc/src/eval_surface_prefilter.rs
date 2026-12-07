//! A cheap necessary condition for `kernel::same_surface`, so the search for a face of the old
//! body on a surface runs the exact predicate on few candidates. The predicate still decides: a
//! pair is skipped only when it provably cannot be one surface.

use solidcraft_geom::Aabb3;

use super::kernel::FaceSurface as S;

/// A surface as `same_surface` compares it. A cylinder is a cone of slope 0 and a torus whose major
/// radius is within `tol` of 0 is the sphere of its minor radius; surfaces of two kinds are never
/// one, and a surface the predicate refuses (a number that is not finite) is one with none.
enum Probe {
    /// A plane read at the box's middle; `None` when a number is not finite.
    Plane(Option<PlaneAt>),
    Cone,
    Ball,
    Torus,
}

struct PlaneAt {
    /// The unit normal.
    normal: [f64; 3],
    /// The signed distance from the plane to the box's middle, along `normal`.
    offset: f64,
    /// The size of the numbers `offset` is computed from, which its rounding scales with.
    scale: f64,
}

/// The surfaces of the old body, each with its probe, for one tolerance and box.
pub(super) struct Probes<'a> {
    tol: f64,
    mid: [f64; 3],
    /// The box's half sizes; `None` when the box is empty or a number of it or `tol` is not
    /// finite, and then planes are left to the predicate.
    half: Option<[f64; 3]>,
    /// The size of the box's numbers, which the rounding of `mid` and `half` scales with.
    size: f64,
    surfaces: Vec<(&'a S, Probe)>,
}

fn abs_sum(v: [f64; 3]) -> f64 {
    v.iter().map(|x| x.abs()).sum()
}

impl<'a> Probes<'a> {
    pub(super) fn new(surfaces: &'a [Option<S>], tol: f64, region: &Aabb3) -> Self {
        let (lo, hi) = (region.min, region.max);
        let mid = [0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y), 0.5 * (lo.z + hi.z)];
        let half = [0.5 * (hi.x - lo.x), 0.5 * (hi.y - lo.y), 0.5 * (hi.z - lo.z)];
        let size = abs_sum(mid) + abs_sum(half);
        let half = (size.is_finite() && half.iter().all(|h| *h >= 0.0) && tol.is_finite()).then_some(half);
        let surfaces = surfaces.iter().flatten().map(|s| (s, Probe::new(s, tol, mid))).collect();
        Self { tol, mid, half, size, surfaces }
    }

    /// Whether `candidate` is one surface by `same` with any of the surfaces, as the scan of them
    /// all by `same` answers.
    pub(super) fn any_same(&self, candidate: &S, same: impl Fn(&S, &S) -> bool) -> bool {
        let probe = Probe::new(candidate, self.tol, self.mid);
        self.surfaces.iter().any(|(s, p)| self.may_match(p, &probe) && same(s, candidate))
    }

    fn may_match(&self, a: &Probe, b: &Probe) -> bool {
        match (a, b) {
            (Probe::Plane(Some(pa)), Probe::Plane(Some(pb))) => self.planes_may_agree(pa, pb),
            (Probe::Plane(_), Probe::Plane(_)) | (Probe::Cone, Probe::Cone) | (Probe::Ball, Probe::Ball) | (Probe::Torus, Probe::Torus) => true,
            _ => false,
        }
    }

    /// In exact numbers, the farthest a corner of the box `mid ± half` lies from plane `a` once
    /// dropped onto plane `b` is `|offset_a - k offset_b| + Σ half_i |normal_a,i - k normal_b,i|`
    /// (`k` the normals' dot product), the largest of an affine function over a box. The
    /// predicate takes two planes as one surface only when that stays within `tol` at every
    /// corner, both ways round, after counting its own rounding. The slack covers the rounding
    /// of these numbers, the box `mid ± half` being the given box only up to the rounding of
    /// `mid` and `half`, and underflow: each a few units in the last place of the sizes in it.
    fn planes_may_agree(&self, a: &PlaneAt, b: &PlaneAt) -> bool {
        let Some(h) = self.half else { return true };
        let k: f64 = (0..3).map(|i| a.normal[i] * b.normal[i]).sum();
        let tilt = |a: &PlaneAt, b: &PlaneAt| (0..3).map(|i| h[i] * (a.normal[i] - k * b.normal[i]).abs()).sum::<f64>();
        let (ab, ba) = ((a.offset - k * b.offset).abs() + tilt(a, b), (b.offset - k * a.offset).abs() + tilt(b, a));
        let slack = self.tol + 1e-9 * (self.tol + self.size + a.scale + b.scale) + f64::MIN_POSITIVE;
        // a number that is not finite leaves the pair to the predicate
        !(ab.is_finite() && ba.is_finite()) || (ab <= slack && ba <= slack)
    }
}

impl Probe {
    fn new(s: &S, tol: f64, mid: [f64; 3]) -> Self {
        match *s {
            S::Plane { normal, point } => {
                let (n, to_mid) = (normal.vec(), [mid[0] - point.x, mid[1] - point.y, mid[2] - point.z]);
                let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
                let normal = [n.x / len, n.y / len, n.z / len];
                let offset = (0..3).map(|i| to_mid[i] * normal[i]).sum::<f64>();
                let scale = abs_sum(to_mid);
                let finite = normal.iter().all(|v| v.is_finite()) && offset.is_finite() && scale.is_finite();
                Probe::Plane(finite.then_some(PlaneAt { normal, offset, scale }))
            }
            S::Cylinder { .. } | S::Cone { .. } => Probe::Cone,
            S::Sphere { .. } => Probe::Ball,
            S::Torus { major, .. } if major.abs() <= tol => Probe::Ball,
            S::Torus { .. } => Probe::Torus,
        }
    }
}

#[cfg(test)]
#[path = "eval_surface_prefilter_tests.rs"]
mod tests;
