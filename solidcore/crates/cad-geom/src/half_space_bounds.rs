//! What a set of half-spaces keeps of a shape, and how far that part reaches: a view cut by
//! section planes is framed on it.
//!
//! A half-space is its bounding plane's unit normal and offset. It keeps the points where
//! `normal·p <= offset`, and a set of them keeps what every one of them keeps.

use cad_values::Vec3;

use crate::values::Aabb3;
use crate::vec_geom::Vec3Geom as _;

/// A half-space: its plane's unit normal, pointing out of it, and the plane's offset along it.
pub type HalfSpace = (Vec3, f64);

/// Three planes closer to parallel than this meet in no point worth having.
const PARALLEL: f64 = 1e-9;

/// A box's corners: number `k` at the greatest x where bit 0 of `k` is set, y where bit 1 is and z
/// where bit 2 is.
fn corners(b: &Aabb3) -> [Vec3; 8] {
    let pick = |bit: bool, lo: f64, hi: f64| if bit { hi } else { lo };
    std::array::from_fn(|k| {
        Vec3::new(
            pick(k & 1 != 0, b.min.x, b.max.x),
            pick(k & 2 != 0, b.min.y, b.max.y),
            pick(k & 4 != 0, b.min.z, b.max.z),
        )
    })
}

/// The half-spaces of `cuts` whose planes cross `b`: none when they keep all of it. `None` when
/// one of them keeps nothing of it, or it is empty. Contact within a billionth of the box's scale is no crossing,
/// and a box lying flat on a plane is kept.
#[must_use]
pub fn crossing(cuts: &[HalfSpace], b: &Aabb3) -> Option<Vec<HalfSpace>> {
    if b.is_empty() {
        return None;
    }
    let tol = 1e-9 * (1.0 + b.diagonal());
    let mut across = Vec::new();
    for &(n, d) in cuts {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for h in corners(b).map(|p| n.dot(p) - d) {
            (lo, hi) = (lo.min(h), hi.max(h));
        }
        if hi <= tol {
            continue;
        }
        if lo >= -tol {
            return None;
        }
        across.push((n, d));
    }
    Some(across)
}

/// The box of what `cuts` keep of `polygons`: points, segments and flat convex polygons, by their
/// corners in order.
pub fn kept_bounds<P: AsRef<[Vec3]>>(
    cuts: &[HalfSpace],
    polygons: impl IntoIterator<Item = P>,
) -> Aabb3 {
    let mut out = Aabb3::EMPTY;
    let (mut now, mut next) = (Vec::new(), Vec::new());
    for polygon in polygons {
        now.clear();
        now.extend_from_slice(polygon.as_ref());
        for cut in cuts {
            clip(&now, *cut, &mut next);
            std::mem::swap(&mut now, &mut next);
        }
        for p in &now {
            out.add(*p);
        }
    }
    out
}

/// The part of `polygon` that one half-space keeps, into `out`.
fn clip(polygon: &[Vec3], (n, d): HalfSpace, out: &mut Vec<Vec3>) {
    out.clear();
    for (&p, &q) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        let (hp, hq) = (n.dot(p) - d, n.dot(q) - d);
        if hp <= 0.0 {
            out.push(p);
        }
        if (hp < 0.0 && hq > 0.0) || (hp > 0.0 && hq < 0.0) {
            out.push(p + (q - p) * (hp / (hp - hq)));
        }
    }
}

/// The points in `b` where three of the planes meet and every other half-space keeps them: the
/// corners the cuts can make inside a solid, which lie on none of its faces.
#[must_use]
pub fn kept_corners(cuts: &[HalfSpace], b: &Aabb3) -> Vec<Vec3> {
    let mut out = Vec::new();
    // Where four or more planes meet, rounding puts the point of three a hair outside the others.
    let tol = 1e-9 * (1.0 + b.diagonal());
    for (i, &(n1, d1)) in cuts.iter().enumerate() {
        for (j, &(n2, d2)) in cuts.iter().enumerate().skip(i + 1) {
            for (k, &(n3, d3)) in cuts.iter().enumerate().skip(j + 1) {
                let det = n1.dot(n2.cross(n3));
                if det.abs() < PARALLEL {
                    continue;
                }
                let p = (n2.cross(n3) * d1 + n3.cross(n1) * d2 + n1.cross(n2) * d3) / det;
                let others = cuts.iter().enumerate();
                let kept = others
                    .filter(|(at, _)| ![i, j, k].contains(at))
                    .all(|(_, (n, d))| n.dot(p) <= *d + tol);
                if kept && b.contains(p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// The box of what `cuts` keep of the solid box `b`.
#[must_use]
pub fn kept_box(cuts: &[HalfSpace], b: &Aabb3) -> Aabb3 {
    let Some(across) = crossing(cuts, b) else {
        return Aabb3::EMPTY;
    };
    if across.is_empty() {
        return *b;
    }
    let [c0, c1, c2, c3, c4, c5, c6, c7] = corners(b);
    let sides = [
        [c0, c2, c6, c4],
        [c1, c3, c7, c5],
        [c0, c1, c5, c4],
        [c2, c3, c7, c6],
        [c0, c1, c3, c2],
        [c4, c5, c7, c6],
    ];
    let mut out = kept_bounds(&across, sides);
    for p in kept_corners(&across, b) {
        out.add(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn cube() -> Aabb3 {
        Aabb3 {
            min: at(0.0, 0.0, 0.0),
            max: at(10.0, 10.0, 10.0),
        }
    }

    fn close(b: Aabb3, min: Vec3, max: Vec3) {
        let off = (b.min - min).len().max((b.max - max).len());
        assert!(off < 1e-9, "{b:?}, not {min:?} to {max:?}");
    }

    #[test]
    fn a_box_is_kept_whole_in_part_or_not_at_all() {
        let x = Vec3::X;
        assert_eq!(crossing(&[(x, 10.0)], &cube()), Some(vec![]));
        assert_eq!(crossing(&[(x, 0.0)], &cube()), None);
        assert_eq!(
            crossing(&[(x, 20.0), (x, 4.0)], &cube()),
            Some(vec![(x, 4.0)])
        );
        // a sheet lying on the plane stays
        let sheet = Aabb3 {
            max: at(0.0, 10.0, 10.0),
            ..cube()
        };
        assert_eq!(crossing(&[(x, 0.0)], &sheet), Some(vec![]));
        assert_eq!(kept_box(&[(x, 10.0)], &cube()), cube());
        assert!(kept_box(&[(x, -1.0)], &cube()).is_empty());
        assert!(kept_box(&[(x, 4.0), (-x, -6.0)], &cube()).is_empty());
        assert!(kept_box(&[(x, 4.0)], &Aabb3::EMPTY).is_empty());
    }

    #[test]
    fn several_cuts_keep_what_every_one_keeps() {
        let cuts = [(Vec3::X, 4.0), (-Vec3::Y, -7.0), (Vec3::Z, 3.0)];
        close(
            kept_box(&cuts, &cube()),
            at(0.0, 7.0, 0.0),
            at(4.0, 10.0, 3.0),
        );
        // three slabs crossing in the middle: what is left touches no side of the cube
        let slabs = [Vec3::X, Vec3::Y, Vec3::Z].map(|n| [(n, 6.0), (-n, -5.0)]);
        close(
            kept_box(slabs.as_flattened(), &cube()),
            at(5.0, 5.0, 5.0),
            at(6.0, 6.0, 6.0),
        );
        // a slanted plane keeps the corner at the origin, up to 5 mm along each edge
        let n = at(1.0, 1.0, 1.0) / 3f64.sqrt();
        let cut = [(n, 5.0 / 3f64.sqrt())];
        close(
            kept_box(&cut, &cube()),
            at(0.0, 0.0, 0.0),
            at(5.0, 5.0, 5.0),
        );
        // four planes meet in one point, up to rounding: the tip of a pyramid inside the cube
        let (tip, s) = (at(4.4, 3.8, 8.5), 0.5f64.sqrt());
        let roof = [(s, 0.0), (-s, 0.0), (0.0, s), (0.0, -s)].map(|(x, y)| {
            let n = at(x, y, s);
            (n, n.dot(tip))
        });
        close(
            kept_box(&roof, &cube()),
            at(0.0, 0.0, 0.0),
            at(10.0, 10.0, 8.5),
        );
    }

    #[test]
    fn points_segments_and_triangles_are_cut_at_the_plane() {
        let cut = [(Vec3::X, 4.0)];
        let (a, b, c) = (at(0.0, 0.0, 0.0), at(8.0, 0.0, 0.0), at(0.0, 6.0, 0.0));
        close(kept_bounds(&cut, [[a, b, c]]), a, at(4.0, 6.0, 0.0));
        close(
            kept_bounds(&cut, [[b, c]]),
            at(0.0, 3.0, 0.0),
            at(4.0, 6.0, 0.0),
        );
        close(kept_bounds(&cut, [[a], [b]]), a, a);
        assert!(kept_bounds(&cut, [[b]]).is_empty());
    }
}
