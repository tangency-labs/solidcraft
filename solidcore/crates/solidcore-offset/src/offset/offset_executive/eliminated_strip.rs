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
//! **How it is decided**, from the three planes alone, before anything is built. With unit
//! outward normals n, n1, n2, a point x of P ∩ N1 moves to x - d (n + n1) / (1 + n · n1), the
//! point of P' ∩ N1' in the plane square to the rail. L1 is outside the material side of N2'
//! where `n2 · (x' - o2) + d >= 0` (o2 a point of N2), a value that is linear in d and the
//! same all along L1 since the planes are parallel to the rail. The same holds with N1 and
//! N2 exchanged. The rails are convex where each lies inside the other neighbour's material
//! half-space at d = 0. The strip is eliminated where both values are at least minus the
//! body's tolerance: a strip narrower than that has its two rails within the distance the
//! body tells two points apart by.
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

/// The value of the module notes for the rail on `near`, against `far`: where the offset
/// by `d` of the line P ∩ `near` stands from the offset of `far`, positive outside its
/// material. `None` where P and `near` are parallel or the value is not finite.
fn beyond(p: Plane, near: Plane, far: Plane, d: f64) -> Option<f64> {
    let c = p.normal.dot(near.normal);
    let along = near.normal - p.normal * c;
    let across = 1.0 - c * c;
    if !(across > 0.0 && 1.0 + c > 0.0) {
        return None;
    }
    // a point of P ∩ `near`: P's origin moved within P onto `near`
    let x = p.origin + along * (near.normal.dot(near.origin - p.origin) / across);
    let moved = x + (p.normal + near.normal) * (-d / (1.0 + c));
    let value = far.normal.dot(moved - far.origin) + d;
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
        let (Some(at_rest_1), Some(at_rest_2), Some(moved_1), Some(moved_2)) = (
            beyond(strip, n1, n2, 0.0),
            beyond(strip, n2, n1, 0.0),
            beyond(strip, n1, n2, d),
            beyond(strip, n2, n1, d),
        ) else {
            continue;
        };
        // both rails convex, and each one's offset at the other neighbour's or past it
        if at_rest_1 < -tolerance
            && at_rest_2 < -tolerance
            && moved_1 >= -tolerance
            && moved_2 >= -tolerance
        {
            return Ok(Some([e1, e2]));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{beyond, Plane};
    use crate::math::{Point3, Vec3};

    /// A 0.5 chamfer between the wall x = 0 (material at x > 0) and the top z = 0
    /// (material below): its plane through (0, 0, -0.5) and (0.5, 0, 0). Its rail on the
    /// wall moves to (d, 0, -0.5 - d (√2 - 1)) and stands 0.5 - d (2 - √2) inside the
    /// top's offset z = -d, so it reaches it at d = 0.5 / (2 - √2) = 0.5 √2 / (2 tan 22.5°).
    #[test]
    fn a_chamfers_rail_reaches_the_other_face_where_the_strip_closes() {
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
        let closes = 0.5 / (2.0 - std::f64::consts::SQRT_2);
        for d in [0.0, 0.5, closes, 1.0, 2.0] {
            let want = d * (2.0 - std::f64::consts::SQRT_2) - 0.5;
            for (near, far) in [(wall, top), (top, wall)] {
                let got = beyond(strip, near, far, d).unwrap();
                assert!((got - want).abs() < 1e-14, "{d}: {got} {want}");
            }
        }
    }
}
