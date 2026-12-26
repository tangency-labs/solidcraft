//! The nearest point of a triangle (main's `cad_geom::simplify`; display levels are scx's, through
//! `solidcraft_geom::simplify`).

use solidcraft_values::Vec3;

use crate::vec::Vec3Geom;

/// The point of triangle `abc` nearest `p` (Ericson, Real-Time Collision Detection, 5.1.5).
/// Two corners at one point leave a segment, and the answer is the nearest point of that segment.
///
/// Ericson takes the areas `va`, `vb` and `vc` as differences such as `d1 * d4 - d3 * d2`. On a
/// thin triangle those cancel and the point slides along it, so they are taken here as the triple
/// products they equal (Lagrange's identity), each with an edge in it: two vectors to a far `p`
/// are nearly parallel, and their cross product cancels. Where the triangle is so thin that its
/// normal is itself rounding, no area can be trusted, so the nearest point of the edges is
/// measured too: every candidate lies on the triangle, and the closest is the answer.
///
/// A `p` on the triangle is its own nearest point, bit for bit wherever its height over the plane
/// comes out as 0: a pick on a face has distance 0 to it, and rounding does not hand the pick to
/// another face that passes through the same point.
pub fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let (ab, ac, bc) = (b - a, c - a, c - b);
    let ap = p - a;
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let n = ab.cross(ac);
    let vc = n.dot(ab.cross(ap));
    let (height, n2) = (n.dot(ap), n.len2());
    // Within a millionth of the triangle's size of its plane, dropping `p` onto the plane moves it
    // least. Not where the triangle is so thin that `n` is only rounding.
    if height * height <= 1e-12 * n2 * ab.len2().max(ac.len2())
        && n2 > 1e-18 * ab.len2() * ac.len2()
        && vc >= 0.0
        && n.dot(ap.cross(ac)) >= 0.0
        && n.dot(bc.cross(bp)) >= 0.0
    {
        return p - n * (height / n2);
    }
    // `d1 - d3` is the squared length of `ab`: where a and b are one point, edge `ac` answers.
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 && d1 > d3 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = n.dot(ap.cross(ac));
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let den = d2 - d6;
        return if den > 0.0 { a + ac * (d2 / den) } else { a };
    }
    let va = n.dot(bc.cross(bp));
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let den = (d4 - d3) + (d5 - d6);
        return if den > 0.0 { b + bc * ((d4 - d3) / den) } else { b };
    }
    let on_edge = |from: Vec3, to: Vec3| {
        let along = to - from;
        let len2 = along.len2();
        if len2 > 0.0 { from + along * ((p - from).dot(along) / len2).clamp(0.0, 1.0) } else { from }
    };
    let mut best = on_edge(a, b);
    let mut try_point = |q: Vec3| {
        // Whether `q` is closer, as the difference of the two squared distances in factors: far
        // from the triangle the squares themselves round to one number.
        if (q - best).dot((q - p) + (best - p)) < 0.0 {
            best = q;
        }
    };
    try_point(on_edge(b, c));
    try_point(on_edge(c, a));
    // A negative area is rounding: weights of zero or more keep the point on the triangle.
    let (va, vb, vc) = (va.max(0.0), vb.max(0.0), vc.max(0.0));
    let den = va + vb + vc;
    if den > 0.0 {
        try_point(a + ab * (vb / den) + ac * (vc / den));
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two corners at one point leave a segment, whichever two they are: the nearest point is that
    /// segment's. The segment runs from the origin to (10, 0, 0), so over its middle the nearest
    /// point to (4, 3, 0) is (4, 0, 0), and past its ends it is the end.
    #[test]
    fn a_triangle_with_two_corners_at_one_point_is_measured_as_its_segment() {
        let (o, e) = (Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
        let near = [(Vec3::new(4.0, 3.0, 0.0), Vec3::new(4.0, 0.0, 0.0)), (Vec3::new(-2.0, 1.0, 0.0), o), (Vec3::new(13.0, 0.0, 4.0), e)];
        for [a, b, c] in [[o, o, e], [o, e, o], [e, o, o], [e, e, o], [e, o, e], [o, e, e]] {
            for (p, want) in near {
                let got = closest_on_triangle(p, a, b, c);
                assert!(got.dist(want) < 1e-12, "{a:?} {b:?} {c:?}, from {p:?}: {got:?}, not {want:?}");
            }
        }
        let q = closest_on_triangle(Vec3::new(4.0, 3.0, 0.0), e, e, e);
        assert_eq!(q, e, "three corners at one point are that point");
    }

    /// On a thin triangle the areas that weigh its corners cancel when taken as differences of
    /// products. `p` lies in the first triangle, so it is its own nearest point; the differences
    /// put the answer 0.0027 away, farther than a second triangle that passes 0.001 above `p`.
    #[test]
    fn a_point_in_a_thin_triangle_is_its_own_nearest_point() {
        let p = Vec3::new(0.7, 3e-8, 0.0);
        let thin = [Vec3::ZERO, Vec3::X, Vec3::new(1.5, 1e-7, 0.0)];
        let above = [(-1.0, -1.0), (2.0, -1.0), (0.5, 2.0)].map(|(x, y)| Vec3::new(x, y, 0.001));
        for k in 0..3 {
            let from = |t: [Vec3; 3]| closest_on_triangle(p, t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            assert!(from(thin).dist(p) < 1e-12, "{:?}", from(thin));
            assert!(from(thin).dist(p) < from(above).dist(p), "the face `p` lies on wins");
        }
    }

    /// Triangles from thin down to corners in one line but for rounding, in a direction whose
    /// coordinates do round, and points over them at height `h`, whose distance is therefore `h`.
    /// With length `l`, width `w` and rounding `e`, the point found inside is off by about `e l² / w`
    /// and the nearest edge by at most `w`. The smaller of the two is at most `l √e`, 1.5e-7 here.
    #[test]
    fn the_nearest_point_of_a_triangle_holds_as_it_thins_to_a_line() {
        let u = Vec3::new(3.0, 5.0, 7.0) * (1.0 / 83f64.sqrt());
        let v = Vec3::new(5.0, -3.0, 0.0) * (1.0 / 34f64.sqrt());
        let w = u.cross(v);
        let origin = Vec3::new(0.1, 0.2, 0.3);
        let at = |x: f64, y: f64, z: f64| origin + u * x + v * y + w * z;
        let bound = 10.0 * f64::EPSILON.sqrt();
        for width in [1.0, 1e-3, 1e-6, 1e-8, 1e-10, 1e-13, 0.0] {
            let [a, b, c] = [at(0.0, 0.0, 0.0), at(10.0, 0.0, 0.0), at(4.0, width, 0.0)];
            for h in [0.0, 1e-3, 1.0, 30.0] {
                for i in 1..100 {
                    let x = f64::from(i) * 0.1;
                    let top = width * (x / 4.0).min((10.0 - x) / 6.0);
                    let p = at(x, 0.5 * top, h);
                    for [a, b, c] in [[a, b, c], [b, c, a], [c, a, b], [a, c, b]] {
                        let q = closest_on_triangle(p, a, b, c);
                        let off = q.dist(p) - h;
                        assert!(off.abs() < bound, "width {width}, over {x} at {h}: {q:?} is {off} off");
                    }
                }
            }
        }
    }

    /// Far from a triangle, the distances to all its points nearly agree, so it is the point that
    /// shows a mistake. Each `want` is exact: `p` less its part along the triangle's normal.
    #[test]
    fn the_nearest_point_of_a_triangle_holds_for_a_point_far_away() {
        let v = Vec3::new;
        let oblique = [Vec3::ZERO, v(1.0, -1.0, 0.0), v(1.0, 0.0, -1.0)];
        let flat = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let far = v(67_108_864.5, 67_108_863.75, 67_108_863.75);
        for (t, p, want) in
            [(oblique, far, v(0.5, -0.25, -0.25)), (flat, v(0.25, 0.25, 1e8), v(0.25, 0.25, 0.0)), (flat, v(0.5, 0.25, -1e8), v(0.5, 0.25, 0.0))]
        {
            for [i, j, k] in [[0, 1, 2], [1, 2, 0], [2, 0, 1], [0, 2, 1], [2, 1, 0], [1, 0, 2]] {
                let q = closest_on_triangle(p, t[i], t[j], t[k]);
                assert!(q.dist(want) < 1e-7, "{t:?} from {p:?}: {q:?}, not {want:?}");
            }
        }
    }

    /// A pick on a face must be at distance 0 from it, or another face through the same point can win
    /// by a rounding error. The faces are level, so each point is exactly on its triangle: inside, on
    /// the diagonal two triangles share, on a side and at a corner.
    #[test]
    fn a_point_on_a_level_face_is_given_back_exactly() {
        let v = Vec3::new;
        let [a, b, c, d] = [(0.1, 0.2), (30.1, 0.2), (30.1, 20.3), (0.1, 20.3)].map(|(x, y)| v(x, y, 10.7));
        for p in [v(7.3, 4.1, 10.7), v(21.9, 13.7, 10.7), v(11.3, 0.2, 10.7), v(30.1, 7.7, 10.7), a, b, c] {
            let given_back = |t: [Vec3; 3]| (0..3).all(|k| closest_on_triangle(p, t[k], t[(k + 1) % 3], t[(k + 2) % 3]) == p);
            assert!(given_back([a, b, c]) || given_back([a, c, d]), "{p:?}");
        }
        let (p, wall) = (v(7.3, 4.1, 10.7), [v(4.3, 4.1, 10.7), v(17.9, 4.1, 10.7), v(17.9, 4.1, 19.1)]);
        let to = |t: [Vec3; 3]| closest_on_triangle(p, t[0], t[1], t[2]).dist(p);
        assert!(to([a, b, c]) <= to(wall), "a wall standing on the face does not take the pick");
    }
}
