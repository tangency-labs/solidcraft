//! Not upstream: a plane strip between two plane faces (a chamfer) whose inset is empty,
//! taken out of the offset with its two neighbours' offsets mated across it.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`rails`] | none |
//!
//! **The event.** A plane face P of one loop of four edges, each shared with one other face,
//! has two opposite edges (its rails) on plane faces N1 and N2, both convex, the three planes
//! parallel to one direction: a chamfer between N1 and N2. Inset by d, P' is bounded by the lines L1 = P' ∩ N1' and
//! L2 = P' ∩ N2', parallel to the rails, and holds the points of its plane between them.
//! Each line moves towards the other at a constant rate, so at one distance they meet and
//! past it they have changed sides: no point of P' lies between them, whatever the strip's
//! ends do, and P' is empty. In the section across the strip this is the edge event of the
//! straight skeleton's wavefront (Aichholzer et al. 1995: "an edge shrinks to zero, making
//! its neighboring edges adjacent now"), an edge of a polyhedron's wavefront between two
//! face planes shrinking to nothing (Barequet et al. 2008): past it N1' and N2' meet each
//! other directly along N1' ∩ N2', as they would had the edge between N1 and N2 never been
//! chamfered.
//!
//! **How it is decided**, from the three planes alone, before anything is built. The planes
//! are parallel to the rail, so with unit outward normals n = a n1 + b n2, and the strip is
//! a chamfer of the wedge of N1 and N2 only where a > 0 and b > 0: n between n1 and n2, the
//! ridge N1 ∩ N2 outside P. (A base between two flanks that lean towards each other has
//! a < 0 and b < 0: the flanks' ridge is on the far side of the body, the base's inset is
//! not what closes, and it is no such strip.) Only with a and b positive does the half-space
//! of P' hold the wedge of N1' and N2' once their ridge is in it. Every point r of
//! the ridge N1' ∩ N2' then has n · r = a (n1 · o1 - d) + b (n2 · o2 - d) (o1, o2 points of
//! N1 and N2), and the ridge stands
//! `h(d) = a n1 · (o1 - o) + b n2 · (o2 - o) - d (a + b - 1)` outside P' (o a point of P):
//! linear in d, and the same all along the ridge. Where h(d) <= 0 the ridge is on P' or on
//! its material side, L1 and L2 have met or changed sides, and P' is empty. The strip is
//! eliminated where h(d) is at most the body's tolerance: left out up to there, the cavity
//! passes P' by at most the tolerance, at the ridge. (The distance of L1 from N2' does not
//! bound that: between neighbours nearly parallel to each other the ridge is far from P'
//! while L1 is still close to N2'.) The rails are convex where each lies inside the other
//! neighbour's material half-space at d = 0: a point x of P ∩ N1 has `n2 · (x - o2) < 0`,
//! and the same with N1 and N2 exchanged.
//!
//! N1 and N2 must not be parallel within the tangency tolerance: between parallel walls
//! (a rib's top) N1' ∩ N2' does not exist, and that event is the walls meeting across the
//! rib, not this one.
//!
//! **What is built.** The face joins the executive's collapsed faces: it gets no offset
//! face, its rails' offsets on N1' and N2' are mated across it and its end edges squeezed
//! out, as for a round inset by its radius or more.
//!
//! Deviations: none (no upstream counterpart). No recursion.
//!
//! References: O. Aichholzer, F. Aurenhammer, D. Alberts, B. Gärtner, "A novel type of
//! skeleton for polygons", J. UCS 1(12) (1995) 752–761; G. Barequet, D. Eppstein,
//! M. T. Goodrich, A. Vaxman, "Straight skeletons of three-dimensional polyhedra",
//! Proc. ESA 2008, LNCS 5193, 148–160.

use super::consumed::{plane, Plane};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::math::gamma;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::face::p2 as face2;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId};

/// Where the rail of `p` on `near` stands from `far`: the signed distance of the line
/// P ∩ `near` from `far`'s plane, negative on its material side. `None` where P and `near`
/// are parallel or the value is not finite.
fn rail_from(p: Plane, near: Plane, far: Plane) -> Option<f64> {
    let c = p.normal.dot(near.normal);
    let along = near.normal - p.normal * c;
    let across = 1.0 - c * c;
    if across.is_nan() || across <= 0.0 {
        return None;
    }
    // a point of P ∩ `near`: P's origin moved within P onto `near`
    let x = p.origin + along * (near.normal.dot(near.origin - p.origin) / across);
    let value = far.normal.dot(x - far.origin);
    value.is_finite().then_some(value)
}

/// `h(d)` of the module notes: how far the ridge N1' ∩ N2' of the insets by `d` of `n1` and
/// `n2` stands outside the inset of `p`, negative on its material side. `None` where N1 and
/// N2 are parallel, where the normal of `p` is not strictly between theirs (a or b not
/// positive: `p` is no chamfer of their wedge), or the value is not finite.
fn ridge_outside(p: Plane, n1: Plane, n2: Plane, d: f64) -> Option<f64> {
    let g = n1.normal.dot(n2.normal);
    let across = 1.0 - g * g;
    if across.is_nan() || across <= 0.0 {
        return None;
    }
    let (c1, c2) = (p.normal.dot(n1.normal), p.normal.dot(n2.normal));
    // n = a n1 + b n2
    let a = (c1 - g * c2) / across;
    let b = (c2 - g * c1) / across;
    if a.is_nan() || b.is_nan() || a <= 0.0 || b <= 0.0 {
        return None;
    }
    let value = a * n1.normal.dot(n1.origin - p.origin) + b * n2.normal.dot(n2.origin - p.origin)
        - d * (a + b - 1.0);
    value.is_finite().then_some(value)
}

/// The face beyond edge use `u` of face `p`, where its edge lies on `p` and that one other
/// face only.
fn neighbour(b: &Brep, p: FaceId, u: EdgeuseId) -> Result<Option<(EdgeId, FaceId)>> {
    let Some(e) = eu::edge(b, u)? else {
        return Ok(None);
    };
    let faces = edge::faces(b, e, None)?;
    let [f, g] = faces.as_slice() else {
        return Ok(None);
    };
    let n = if *f == p { *g } else { *f };
    Ok((n != p && (*f == p || *g == p)).then_some((e, n)))
}

/// The two rails of original face `p` where its inset by `d` is empty between them (the
/// module notes), `tan_tol_deg` the tangency tolerance and `unmoved` the faces the offset
/// leaves in place. `None` for any other face.
///
/// # Errors
///
/// Those of the topology queries and the tangency test.
pub(super) fn rails(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
) -> Result<Option<[EdgeId; 2]>> {
    let Some(strip) = plane(b, p)? else {
        return Ok(None);
    };
    // the face is on the body's outside: `plane` gives its normal out of the material
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(None);
    };
    let outside = match (b.faceuse(fu)?.shell, b.infinite_region()) {
        (Some(shell), Some(infinite)) => b.shell(shell)?.region == Some(infinite),
        _ => false,
    };
    if !outside {
        return Ok(None);
    }
    let loopuses = b.faceuse(fu)?.loopuses.clone();
    let [lu] = loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(b, *lu)?;
    let [u0, u1, u2, u3] = uses.as_slice() else {
        return Ok(None);
    };
    // every edge is shared with one other face: no open edge to leave the offset open at
    for &u in &uses {
        if neighbour(b, p, u)?.is_none() {
            return Ok(None);
        }
    }
    let tolerance = b.tolerance();
    let parallel = det::sin(tan_tol_deg.to_radians());
    for (ua, ub) in [(*u0, *u2), (*u1, *u3)] {
        let (Some((e1, f1)), Some((e2, f2))) = (neighbour(b, p, ua)?, neighbour(b, p, ub)?) else {
            continue;
        };
        if e1 == e2 || f1 == f2 || unmoved.contains(&f1) || unmoved.contains(&f2) {
            continue;
        }
        let (Some(n1), Some(n2)) = (plane(b, f1)?, plane(b, f2)?) else {
            continue;
        };
        // the three planes are parallel to one direction, and N1' and N2' meet
        if strip.normal.dot(n1.normal.cross(n2.normal)).abs() > gamma(64)
            || n1.normal.cross(n2.normal).length() <= parallel
        {
            continue;
        }
        if eu2::is_tangent_sector(k, b, ua, tan_tol_deg, false, true)?
            || eu2::is_tangent_sector(k, b, ub, tan_tol_deg, false, true)?
        {
            continue;
        }
        let (Some(rail_1), Some(rail_2), Some(ridge)) = (
            rail_from(strip, n1, n2),
            rail_from(strip, n2, n1),
            ridge_outside(strip, n1, n2, d),
        ) else {
            continue;
        };
        // both rails convex, and the neighbours' ridge on the strip's inset or inside it
        if rail_1 < -tolerance && rail_2 < -tolerance && ridge <= tolerance {
            return Ok(Some([e1, e2]));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{rail_from, ridge_outside, Plane};
    use crate::math::{Point3, Vec3};

    /// A 0.5 chamfer between the wall x = 0 (material at x > 0) and the top z = 0
    /// (material below): its plane through (0, 0, -0.5) and (0.5, 0, 0). Each rail is 0.5
    /// inside the other face. The faces meet in the line x = z = 0, 0.5 / √2 outside the
    /// chamfer; inset by d that ridge is at (d, -d) and the chamfer's plane has moved d, so
    /// the ridge stands 0.5 / √2 - d (√2 - 1) outside it: on it at d = 0.5 / (2 - √2), the
    /// distance at which the chamfer, 0.5 √2 wide and narrowing by 2 d tan 22.5°, closes.
    #[test]
    fn a_chamfers_ridge_reaches_its_inset_where_the_strip_closes() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let strip = Plane {
            origin: Point3::new(0.25, 3.0, -0.25),
            normal: Vec3::new(-s, 0.0, s),
        };
        let wall = Plane {
            origin: Point3::new(0.0, 1.0, -4.0),
            normal: Vec3::new(-1.0, 0.0, 0.0),
        };
        let top = Plane {
            origin: Point3::new(7.0, -2.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        for (near, far) in [(wall, top), (top, wall)] {
            let got = rail_from(strip, near, far).unwrap();
            assert!((got + 0.5).abs() < 1e-14, "{got}");
        }
        let closes = 0.5 / (2.0 - std::f64::consts::SQRT_2);
        for d in [0.0, 0.5, closes, 1.0, 2.0] {
            let want = 0.5 * s - d * (std::f64::consts::SQRT_2 - 1.0);
            for (n1, n2) in [(wall, top), (top, wall)] {
                let got = ridge_outside(strip, n1, n2, d).unwrap();
                assert!((got - want).abs() < 1e-14, "{d}: {got} {want}");
            }
        }
    }

    /// Between neighbours nearly parallel to each other the ridge is far outside the
    /// strip's inset while the rails' insets are still close: the strip z = 0 between the
    /// planes through (-1, 0, 0) and (1, 0, 0) with normals (-c, 0, s) and (c, 0, s),
    /// c = 9999 / 10001, s = 200 / 10001 (c² + s² = 1). Inset by d the neighbours are
    /// ∓c x + s z = c - d and meet at x = 0, z = (c - d) / s, which is
    /// (c - d (1 - s)) / s outside the strip's inset z = -d. At d = (c - τ / 4) / (1 - s)
    /// that is τ / (4 s) = 12.5025 τ, though each rail's inset is only τ / 2 from the other
    /// neighbour's: the strip is not eliminated there.
    #[test]
    fn a_ridge_far_outside_a_strip_between_nearly_parallel_faces_is_measured_as_such() {
        let (c, s) = (9999.0 / 10001.0, 200.0 / 10001.0);
        let strip = Plane {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let left = Plane {
            origin: Point3::new(-1.0, 0.0, 0.0),
            normal: Vec3::new(-c, 0.0, s),
        };
        let right = Plane {
            origin: Point3::new(1.0, 0.0, 0.0),
            normal: Vec3::new(c, 0.0, s),
        };
        let tau = 1e-6;
        let d = (c - tau / 4.0) / (1.0 - s);
        let got = ridge_outside(strip, left, right, d).unwrap();
        let want = tau / (4.0 * s);
        assert!((got - want).abs() < 1e-12, "{got} {want}");
        assert!(got > 12.0 * tau);
        // and it reaches the inset at d = c / (1 - s)
        let closed = ridge_outside(strip, left, right, c / (1.0 - s)).unwrap();
        assert!(closed.abs() < 1e-12, "{closed}");
    }

    /// A base between two flanks that lean towards each other is no chamfer of their wedge:
    /// the base y = 0 (material above, normal (0, -1, 0)) of a section 20 wide whose flanks
    /// rise through (∓10, 0) to (∓1, 10), normals (∓10, 9, 0) / √181. Then
    /// n = a n1 + b n2 needs 9 (a + b) / √181 = -1 with a = b: a = b = -√181 / 18, both
    /// negative, at every distance.
    #[test]
    fn a_base_between_flanks_leaning_together_is_no_strip_of_their_wedge() {
        let r = 181f64.sqrt();
        let base = Plane {
            origin: Point3::new(0.0, 0.0, 15.0),
            normal: Vec3::new(0.0, -1.0, 0.0),
        };
        let left = Plane {
            origin: Point3::new(-10.0, 0.0, 0.0),
            normal: Vec3::new(-10.0 / r, 9.0 / r, 0.0),
        };
        let right = Plane {
            origin: Point3::new(10.0, 0.0, 0.0),
            normal: Vec3::new(10.0 / r, 9.0 / r, 0.0),
        };
        for d in [0.0, 1.5, 3.0, 50.0] {
            assert!(ridge_outside(base, left, right, d).is_none(), "{d}");
            assert!(ridge_outside(base, right, left, d).is_none(), "{d}");
        }
        // each rail is 200 / √181 inside the other flank: both convex
        let inside = rail_from(base, left, right).unwrap();
        assert!((inside + 200.0 / r).abs() < 1e-12, "{inside}");
    }
}
