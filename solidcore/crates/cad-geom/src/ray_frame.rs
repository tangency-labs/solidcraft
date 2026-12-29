//! A ray in the frame of a watertight ray-triangle test, for picking on a display mesh.
//!
//! Moved from solidcore's `eval::forms_view_queries` (and `solidcore-ops`' wrapper of it), which
//! re-export it, so the kernel and an application that picks a mesh without a kernel run one
//! implementation. The arithmetic is the kernel's, operation for operation.

/// A ray in the frame of a watertight triangle test: its dominant axis becomes z; x and
/// y follow it cyclically, swapped to keep the frame right-handed when the ray runs towards −z.
pub struct RayFrame {
    o: [f64; 3],
    kx: usize,
    ky: usize,
    kz: usize,
    s: [f64; 3],
}

fn comp(v: [f64; 3], k: usize) -> f64 {
    match k {
        0 => v[0],
        1 => v[1],
        _ => v[2],
    }
}

impl RayFrame {
    /// Prepare a ray with a finite nonzero dominant direction; `None` for a direction that is
    /// zero or not finite.
    pub fn new(origin: impl Into<[f64; 3]>, direction: impl Into<[f64; 3]>) -> Option<Self> {
        let (o, dir) = (origin.into(), direction.into());
        let a = [dir[0].abs(), dir[1].abs(), dir[2].abs()];
        let kz = if a[0] >= a[1] && a[0] >= a[2] {
            0
        } else if a[1] >= a[2] {
            1
        } else {
            2
        };
        let dz = comp(dir, kz);
        if !(dz.is_finite() && dz != 0.0) {
            return None;
        }
        let (mut kx, mut ky) = ((kz + 1) % 3, (kz + 2) % 3);
        if dz < 0.0 {
            std::mem::swap(&mut kx, &mut ky);
        }
        Some(Self {
            o,
            kx,
            ky,
            kz,
            s: [comp(dir, kx) / dz, comp(dir, ky) / dz, 1.0 / dz],
        })
    }

    /// A vertex in the ray's frame: (x, y) across the ray, z scaled along it.
    fn frame(&self, p: [f64; 3]) -> (f64, f64, f64) {
        let q = crate::vector::sub(p, self.o);
        let z = comp(q, self.kz);
        (
            comp(q, self.kx) - self.s[0] * z,
            comp(q, self.ky) - self.s[1] * z,
            self.s[2] * z,
        )
    }

    /// The distance along the ray to triangle `[pa, pb, pc]` (`None`: missed, or not in front).
    pub fn hit<P: Into<[f64; 3]>>(&self, [pa, pb, pc]: [P; 3]) -> Option<f64> {
        let ((ax, ay, az), (bx, by, bz), (cx, cy, cz)) = (
            self.frame(pa.into()),
            self.frame(pb.into()),
            self.frame(pc.into()),
        );
        let u = cx * by - cy * bx;
        let v = ax * cy - ay * cx;
        let w = bx * ay - by * ax;
        if (u < 0.0 || v < 0.0 || w < 0.0) && (u > 0.0 || v > 0.0 || w > 0.0) {
            return None;
        }
        let det = u + v + w;
        if det == 0.0 {
            return None;
        }
        let t = (u * az + v * bz + w * cz) / det;
        (t.is_finite() && t > 1e-9).then_some(t)
    }

    /// The foremost hit in buffer order, ignoring absent triangles. The first wins a tie.
    pub fn nearest<P: Into<[f64; 3]>>(
        &self,
        triangles: impl Iterator<Item = Option<[P; 3]>>,
    ) -> Option<(f64, usize)> {
        triangles
            .enumerate()
            .filter_map(|(i, triangle)| Some((self.hit(triangle?)?, i)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

/// Successive nearest crossings, including the first beyond `limit`. Advance by `tol`
/// after each hit so the same surface is not returned again. `maximum` bounds work for
/// hostile or open triangle soups. The caller supplies its existing nearest-hit index.
pub fn crossing_distances(
    origin: cad_values::Vec3,
    direction: cad_values::Vec3,
    limit: f64,
    tol: f64,
    maximum: usize,
    nearest: impl Fn(cad_values::Vec3, cad_values::Vec3) -> Option<f64>,
) -> Vec<f64> {
    let mut out = Vec::new();
    let mut from = 0.0;
    for _ in 0..maximum.min(4096) {
        let Some(distance) = nearest(origin + direction * from, direction) else {
            break;
        };
        from += distance;
        out.push(from);
        // (a number that is none ends it too)
        let within = from <= limit;
        if !within {
            break;
        }
        from += tol;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::RayFrame;

    #[test]
    fn indexed_crossings_keep_the_first_beyond_the_limit_and_bound_work() {
        // Planes at x=1 and x=3: after advancing from the first by tolerance,
        // the next nearest distance is 2-tolerance, so its global distance is 3.
        let nearest = |o: cad_values::Vec3, _: cad_values::Vec3| {
            [1.0, 3.0].into_iter().find(|x| *x > o.x).map(|x| x - o.x)
        };
        let hits = super::crossing_distances(
            cad_values::Vec3::ZERO,
            cad_values::Vec3::X,
            2.0,
            1e-7,
            4096,
            nearest,
        );
        assert_eq!(hits, vec![1.0, 3.0]);
        let hits = super::crossing_distances(
            cad_values::Vec3::ZERO,
            cad_values::Vec3::X,
            4.0,
            1e-7,
            1,
            nearest,
        );
        assert_eq!(hits, vec![1.0]);
    }

    #[test]
    fn a_ray_down_z_hits_the_triangle_under_it_at_its_height_and_misses_beside_it() {
        let frame = RayFrame::new([0.2, 0.2, 5.0], [0.0, 0.0, -1.0]).unwrap();
        let triangle = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]];
        assert_eq!(frame.hit(triangle), Some(4.0));
        let beside = triangle.map(|[x, y, z]| [x + 2.0, y, z]);
        assert_eq!(frame.hit(beside), None);
        assert_eq!(
            frame.nearest([None, Some(beside), Some(triangle)].into_iter()),
            Some((4.0, 2))
        );
    }

    #[test]
    fn a_zero_or_non_finite_direction_has_no_frame() {
        assert!(RayFrame::new([0.0; 3], [0.0; 3]).is_none());
        assert!(RayFrame::new([0.0; 3], [f64::NAN, 0.0, 0.0]).is_none());
    }
}
