//! The plug that runs a chamfer's cone on to its apex once the face it ran into is deleted.
//!
//! Not upstream. A chamfer on a hole's rim is a cone between the top and the hole's wall. When
//! the wall is deleted, nothing is left for the cone to stop at, so the cone runs on, narrowing,
//! to its apex: the hole becomes a conical countersink to a point, or a conical through hole
//! where the apex lies past the face the wall ended on. The region that changes from air to
//! material is the plug: the part of the hole's cylinder outside the cone, from the circle where
//! the cone met the wall down to the plane the wall ended on. [`plug`] gives it as a profile
//! turned about the cone's axis; the caller adds it to the body with a boolean, which trims it
//! against every other face of the part.
//!
//! A chamfer on a pin's top edge is a cone between the wall and the top. When the top is deleted
//! the cone runs on the other way, narrowing to its apex over the pin: the plug is then the cone
//! from the chamfer's narrow rim to the apex, air that becomes material, and the pin gets a
//! pointed tip.
//!
//! Every function checks its input and returns `None` for a shape that is not this one (a wall
//! not on the cone's axis or not of the cone's radius where they meet, an end plane not square to
//! the axis, a wall running away from the apex) or a number that is not finite; nothing here
//! panics on input.

use crate::eval::vec::VecExt as _;
use crate::math::det::tan;
use crate::math::Vec3;

/// A cone: its apex, its unit axis (into the cone, away from the apex), its half-angle, and
/// whether its face bulges outward (a chamfer on a pin) rather than in (a chamfer on a hole).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cone {
    /// The apex.
    pub v: Vec3,
    /// The unit axis, away from the apex.
    pub a: Vec3,
    /// The half-angle, in radians.
    pub half: f64,
    /// Whether the face is convex: its outward normal points away from the axis.
    pub convex: bool,
}

/// A cylinder: a point on its axis, the axis's unit direction and its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cylinder {
    /// A point on the axis.
    pub o: Vec3,
    /// The axis's unit direction.
    pub a: Vec3,
    /// The radius.
    pub r: f64,
}

/// A plane `n · p = d` of a face beside the deleted ones, or of a deleted face, and whether that
/// face stays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndPlane {
    /// The unit normal.
    pub n: Vec3,
    /// The offset along `n`.
    pub d: f64,
    /// Whether the face on this plane stays (the underside a through hole's wall ends on) rather
    /// than being deleted with the wall (a blind hole's floor).
    pub kept: bool,
}

/// The plug of a cone run on to its apex ([`plug`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Plug {
    /// The profile, a closed polygon of `(radius, height)` counter-clockwise, turned about the
    /// axis through [`Plug::origin`] along [`Plug::axis`]: the point `(ρ, h)` is
    /// `origin + x · ρ + axis · h`.
    pub profile: Vec<[f64; 2]>,
    /// The profile's origin: the cone's apex.
    pub origin: Vec3,
    /// The unit direction the profile's radius runs along, square to the axis.
    pub x: Vec3,
    /// The cone's unit axis, along which the profile's height runs.
    pub axis: Vec3,
    /// A point inside the plug, off its faces: the caller confirms the body holds it as air,
    /// since the plug is added.
    pub inside: Vec3,
    /// A point on the deleted faces (the hole's wall, or the pin's top): the caller confirms it
    /// lies on the body's boundary.
    pub middle: Vec3,
    /// Points just past the end plane, at the inner and outer edge of the footprint the plug's
    /// end closes: the caller confirms the body holds each as air past a kept underside, or as
    /// material past a deleted floor ([`Plug::beyond_air`]). A hole that steps down to a
    /// narrower bore there (a counterbore) holds one as air and one as material, and is no
    /// plain hole: the plug's end would close the bore. None for a pin's top.
    pub beyond: Vec<Vec3>,
    /// Whether the points [`Plug::beyond`] are air (a kept underside), not material.
    pub beyond_air: bool,
    /// The cone past a deleted floor its apex lies beyond, from the floor to the apex, as a
    /// profile like [`Plug::profile`]: material the caller takes away once the plug is added, so
    /// that the cone stops at whatever other faces of the body it meets. `None` where the cone
    /// needs nothing past the end plane.
    pub cut: Option<Vec<[f64; 2]>>,
}

/// The plug that runs the cone `cones` lie on (one surface: the faces beside the rim) on to its
/// apex where the deleted faces were: the cylinders `walls` (one surface, on the cone's axis, of
/// the cone's radius at the points `rims` where they met it) running toward the apex to the
/// planes `ends` (one plane, square to the axis; the faces on it all kept, or all deleted), whose
/// faces' other edges pass through the points `reach`. `tol` is the distance under which two
/// points are one.
///
/// The plug is the region inside the walls and outside the cone, from the rim down to the end
/// plane. With the apex short of the end plane it is the cylinder with a conical dent; with the
/// apex past the end plane it is a ring whose inside is the cone: past a kept underside the hole
/// goes through, and past a deleted floor the cone runs on into the material under it, which is
/// [`Plug::cut`]. The walls are a hole's: the cone is concave.
///
/// With no walls, the deleted faces are a pin's top: `ends` are deleted planes at the rim,
/// square to the axis and facing the apex, closing a convex cone's narrow end. The plug is the
/// cone from the rim to its apex.
///
/// `None` when the faces are not one of those shapes.
#[must_use]
pub fn plug(
    cones: &[Cone],
    rims: &[Vec3],
    walls: &[Cylinder],
    ends: &[EndPlane],
    reach: &[Vec3],
    tol: f64,
) -> Option<Plug> {
    let cone = *cones.first()?;
    if !tol.is_finite() || tol <= 0.0 {
        return None;
    }
    let Cone { v, half, .. } = cone;
    let a = cone.a.normalized()?;
    if !v.is_finite()
        || !half.is_finite()
        || half <= 1e-6
        || half >= std::f64::consts::FRAC_PI_2 - 1e-6
    {
        return None;
    }
    // Every face beside the rim lies on that one cone.
    for c in cones {
        let ca = c.a.normalized()?;
        if c.convex != cone.convex
            || !c.v.is_finite()
            || (c.v - v).len() > tol
            || ca.dot(a) <= 0.0
            || ca.cross(a).len() > 1e-9
            || !c.half.is_finite()
            || (c.half - half).abs() > 1e-9
        {
            return None;
        }
    }
    let slope = tan(half);
    // The rim: where the cone met the walls, every point at one height along the axis.
    let height = |p: Vec3| (p - v).dot(a);
    let off_axis = |p: Vec3| (p - v).cross(a).len();
    let h_rim = height(*rims.first()?);
    let r = h_rim * slope;
    if !r.is_finite() || r <= tol {
        return None;
    }
    for p in rims {
        if !p.is_finite() || (height(*p) - h_rim).abs() > tol || (off_axis(*p) - r).abs() > tol {
            return None;
        }
    }
    // A direction square to the axis, from the world axis least along it.
    let world = [
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    ];
    let least = world
        .into_iter()
        .min_by(|p, q| p.dot(a).abs().total_cmp(&q.dot(a).abs()))?;
    let x = a.cross(least).normalized()?;
    let point = |[rho, h]: [f64; 2]| v + x * rho + a * h;
    let finish = |profile: Vec<[f64; 2]>, middle: [f64; 2], beyond: Vec<[f64; 2]>, air: bool| {
        let n = profile.len() as f64;
        let centre = profile
            .iter()
            .fold([0.0, 0.0], |s, p| [s[0] + p[0] / n, s[1] + p[1] / n]);
        Plug {
            inside: point(centre),
            middle: point(middle),
            beyond: beyond.into_iter().map(point).collect(),
            beyond_air: air,
            cut: None,
            profile,
            origin: v,
            x,
            axis: a,
        }
    };
    // The end: the planes square to the axis, at one height along it.
    let (end, others) = ends.split_first()?;
    let at = |e: &EndPlane| {
        let n = e.n.normalized()?;
        let along = n.dot(a);
        if n.cross(a).len() > 1e-9 || along.abs() < 0.5 || !e.d.is_finite() {
            return None;
        }
        Some((e.d - n.dot(v)) / along)
    };
    let h_end = at(end)?;
    for e in others {
        if e.kept != end.kept || (at(e)? - h_end).abs() > tol {
            return None;
        }
    }
    if walls.is_empty() {
        // A pin's top: deleted flat faces closing the cone's narrow end at the rim, facing the
        // apex. The plug is the cone from the rim to its apex.
        let faces_apex = ends
            .iter()
            .all(|e| e.n.normalized().is_some_and(|n| n.dot(a) < 0.0));
        if !cone.convex || end.kept || (h_end - h_rim).abs() > tol || !faces_apex {
            return None;
        }
        return Some(finish(
            vec![[0.0, 0.0], [r, h_rim], [0.0, h_rim]],
            [r * 0.5, h_rim],
            Vec::new(),
            true,
        ));
    }
    if cone.convex {
        return None;
    }
    // The walls: on the cone's axis, of its radius at the rim.
    for w in walls {
        let wa = w.a.normalized()?;
        if !w.o.is_finite()
            || !w.r.is_finite()
            || wa.cross(a).len() > 1e-9
            || off_axis(w.o) > tol
            || (w.r - r).abs() > tol
        {
            return None;
        }
    }
    // The end on the apex's side of the rim.
    if h_end >= h_rim - tol {
        return None;
    }
    // The end faces reach nowhere inside the wall: their only edge there is the wall's own, so
    // the plug's end closes nothing but the hole (not a narrower bore under a counterbore).
    if reach
        .iter()
        .any(|p| !p.is_finite() || off_axis(*p) < r - tol)
    {
        return None;
    }
    let (profile, cut) = if h_end < -tol {
        // the apex inside the wall's run: the cylinder with a conical dent
        (vec![[0.0, h_end], [r, h_end], [r, h_rim], [0.0, 0.0]], None)
    } else if h_end > tol {
        // the apex past the end: a ring whose inside is the cone, which runs on past a floor
        let inner = h_end * slope;
        let cut = (!end.kept).then(|| vec![[0.0, 0.0], [inner, h_end], [0.0, h_end]]);
        (vec![[inner, h_end], [r, h_end], [r, h_rim]], cut)
    } else {
        return None;
    };
    let middle = [r, (h_rim + h_end) * 0.5];
    // Just past the end plane, across the footprint: from the axis (or just outside the cone
    // where it goes through) to just inside the wall.
    let inner = if h_end < -tol { 0.0 } else { h_end * slope };
    let step = (r - inner) * 0.05;
    let past = h_end - r * 0.02;
    let beyond = vec![[inner + step, past], [r - step, past]];
    Some(Plug {
        cut,
        ..finish(profile, middle, beyond, end.kept)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// Whether two profiles have the same points, within rounding.
    fn near(p: &[[f64; 2]], q: &[[f64; 2]]) -> bool {
        p.len() == q.len()
            && p.iter()
                .zip(q)
                .all(|(a, b)| (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12)
    }

    /// A hole of radius 3 through a plate from z 0 to 5, its rim chamfered by 1: the chamfer's
    /// cone has its apex on the axis at z 1 and a half-angle of 45 degrees.
    fn hole_chamfer() -> (Cone, Vec<Vec3>, Vec<Cylinder>) {
        let cone = Cone {
            v: Vec3::new(0.0, 0.0, 1.0),
            a: Z,
            half: std::f64::consts::FRAC_PI_4,
            convex: false,
        };
        let rims = vec![Vec3::new(3.0, 0.0, 4.0), Vec3::new(0.0, -3.0, 4.0)];
        let walls = vec![Cylinder {
            o: Vec3::new(0.0, 0.0, -2.0),
            a: -Z,
            r: 3.0,
        }];
        (cone, rims, walls)
    }

    fn underside(kept: bool) -> EndPlane {
        EndPlane {
            n: -Z,
            d: 0.0,
            kept,
        }
    }

    /// The apex inside the wall's run: the plug fills the hole outside the cone, down to the
    /// underside, and is air to be added.
    #[test]
    fn a_hole_wall_under_a_chamfer_is_a_plug_with_a_conical_dent() {
        let (cone, rims, walls) = hole_chamfer();
        let p = plug(&[cone], &rims, &walls, &[underside(true)], &[], 1e-9).unwrap();
        // just under the underside, from near the axis to near the wall: air below a through hole
        assert!(p.beyond_air);
        assert!(p
            .beyond
            .iter()
            .all(|q| q.z < 0.0 && q.x * q.x + q.y * q.y < 9.0));
        assert!(
            near(
                &p.profile,
                &[[0.0, -1.0], [3.0, -1.0], [3.0, 3.0], [0.0, 0.0]]
            ),
            "{:?}",
            p.profile
        );
        let world = |[rho, h]: [f64; 2]| p.origin + p.x * rho + p.axis * h;
        assert!(((world([3.0, 3.0]) - Vec3::new(0.0, 0.0, 4.0)).len() - 3.0).abs() < 1e-12);
        assert!((world([0.0, -1.0]) - Vec3::new(0.0, 0.0, 0.0)).len() < 1e-12);
        // inside the hole, outside the cone
        let q = p.inside;
        assert!(q.x * q.x + q.y * q.y < 9.0 && q.z > 0.0 && q.z < 4.0);
        assert!((q.x * q.x + q.y * q.y).sqrt() > q.z - 1.0);
        assert!(((p.middle.x * p.middle.x + p.middle.y * p.middle.y).sqrt() - 3.0).abs() < 1e-12);
    }

    /// The apex past the underside (a 3 mm chamfer on a hole of radius 3 in a 5 mm plate): a
    /// ring whose inside is the cone, so the hole goes through, 1 wide at the bottom.
    #[test]
    fn an_apex_past_the_underside_gives_a_ring() {
        let cone = Cone {
            v: Vec3::new(0.0, 0.0, -1.0),
            a: Z,
            half: std::f64::consts::FRAC_PI_4,
            convex: false,
        };
        let rims = [Vec3::new(3.0, 0.0, 2.0)];
        let walls = [Cylinder {
            o: Vec3::new(0.0, 0.0, 0.0),
            a: Z,
            r: 3.0,
        }];
        let p = plug(&[cone], &rims, &walls, &[underside(true)], &[], 1e-9).unwrap();
        assert!(
            near(&p.profile, &[[1.0, 1.0], [3.0, 1.0], [3.0, 3.0]]),
            "{:?}",
            p.profile
        );
        assert_eq!(p.cut, None);
        // a floor deleted under it lets the cone run on into the plate: the same ring, and the
        // cone from the floor (1 wide) to its apex to take away
        let p = plug(&[cone], &rims, &walls, &[underside(false)], &[], 1e-9).unwrap();
        assert!(near(&p.profile, &[[1.0, 1.0], [3.0, 1.0], [3.0, 3.0]]));
        assert!(!p.beyond_air);
        let cut = p.cut.unwrap();
        assert!(near(&cut, &[[0.0, 0.0], [1.0, 1.0], [0.0, 1.0]]), "{cut:?}");
    }

    /// A blind hole's floor deleted with its wall ends the plug the same way.
    #[test]
    fn a_deleted_floor_short_of_the_apex_ends_the_plug() {
        let (cone, rims, walls) = hole_chamfer();
        let p = plug(&[cone], &rims, &walls, &[underside(false)], &[], 1e-9).unwrap();
        assert_eq!(p.profile.len(), 4);
        assert_eq!(p.cut, None);
        // a floor and a kept face at the end together are not one end
        assert_eq!(
            plug(
                &[cone],
                &rims,
                &walls,
                &[underside(false), underside(true)],
                &[],
                1e-9
            ),
            None
        );
    }

    /// A pin of radius 5 whose top at z 10 is chamfered by 1: the cone from the rim (r 4 at
    /// z 10) to its apex at z 14 is the plug, air to be added over the deleted top.
    #[test]
    fn a_pins_top_under_a_chamfer_is_a_plug_to_the_apex() {
        let cone = Cone {
            v: Vec3::new(0.0, 0.0, 14.0),
            a: -Z,
            half: std::f64::consts::FRAC_PI_4,
            convex: true,
        };
        let rims = [Vec3::new(4.0, 0.0, 10.0), Vec3::new(0.0, 4.0, 10.0)];
        let top = EndPlane {
            n: Z,
            d: 10.0,
            kept: false,
        };
        let p = plug(&[cone], &rims, &[], &[top], &[], 1e-9).unwrap();
        assert!(p.beyond.is_empty());
        let world = |[rho, h]: [f64; 2]| p.origin + p.x * rho + p.axis * h;
        let [a, b, c] = p.profile[..] else {
            panic!("{:?}", p.profile)
        };
        assert!((world(a) - Vec3::new(0.0, 0.0, 14.0)).len() < 1e-12);
        assert!(((world(b) - Vec3::new(0.0, 0.0, 10.0)).len() - 4.0).abs() < 1e-12);
        assert!((world(c) - Vec3::new(0.0, 0.0, 10.0)).len() < 1e-12);
        assert!(p.inside.z > 10.0 && p.inside.z < 14.0);
        assert!((p.middle.z - 10.0).abs() < 1e-12);
        // a top kept, not at the rim, facing away from the apex, or under a hole's cone
        let kept = EndPlane { kept: true, ..top };
        assert_eq!(plug(&[cone], &rims, &[], &[kept], &[], 1e-9), None);
        let low = EndPlane { d: 9.0, ..top };
        assert_eq!(plug(&[cone], &rims, &[], &[low], &[], 1e-9), None);
        let down = EndPlane {
            n: -Z,
            d: -10.0,
            kept: false,
        };
        assert_eq!(plug(&[cone], &rims, &[], &[down], &[], 1e-9), None);
        let hole = Cone {
            convex: false,
            ..cone
        };
        assert_eq!(plug(&[hole], &rims, &[], &[top], &[], 1e-9), None);
    }

    /// An underside that reaches inside the wall (the step of a counterbore down to a narrower
    /// bore) is no end the plug can close against.
    #[test]
    fn an_end_reaching_inside_the_wall_gives_no_plug() {
        let (cone, rims, walls) = hole_chamfer();
        let end = [underside(true)];
        let bore = [Vec3::new(2.9, 0.0, 0.0)];
        assert_eq!(plug(&[cone], &rims, &walls, &end, &bore, 1e-9), None);
        let outside = [Vec3::new(20.0, 0.0, 0.0)];
        assert!(plug(&[cone], &rims, &walls, &end, &outside, 1e-9).is_some());
    }

    /// Shapes that are not a hole's wall under its chamfer give no plug.
    #[test]
    fn other_shapes_give_no_plug() {
        let (cone, rims, walls) = hole_chamfer();
        let end = [underside(true)];
        // a pin's chamfer (convex)
        assert_eq!(
            plug(
                &[Cone {
                    convex: true,
                    ..cone
                }],
                &rims,
                &walls,
                &end,
                &[],
                1e-9
            ),
            None
        );
        // a wall off the axis, or of another radius
        let off = [Cylinder {
            o: Vec3::new(0.5, 0.0, 0.0),
            ..walls[0]
        }];
        assert_eq!(plug(&[cone], &rims, &off, &end, &[], 1e-9), None);
        let wide = [Cylinder { r: 3.5, ..walls[0] }];
        assert_eq!(plug(&[cone], &rims, &wide, &end, &[], 1e-9), None);
        // a rim point off the circle
        assert_eq!(
            plug(
                &[cone],
                &[Vec3::new(3.2, 0.0, 4.0)],
                &walls,
                &end,
                &[],
                1e-9
            ),
            None
        );
        // an end plane leaning, or past the rim away from the apex
        let lean = EndPlane {
            n: Vec3::new(0.0, 0.6, -0.8),
            ..end[0]
        };
        assert_eq!(plug(&[cone], &rims, &walls, &[lean], &[], 1e-9), None);
        let above = EndPlane {
            n: Z,
            d: 6.0,
            kept: true,
        };
        assert_eq!(plug(&[cone], &rims, &walls, &[above], &[], 1e-9), None);
        // a second face beside the rim on another cone
        let other = Cone { half: 0.5, ..cone };
        assert_eq!(plug(&[cone, other], &rims, &walls, &end, &[], 1e-9), None);
        // no walls, no ends, or no tolerance
        assert_eq!(plug(&[cone], &rims, &[], &end, &[], 1e-9), None);
        assert_eq!(plug(&[cone], &rims, &walls, &[], &[], 1e-9), None);
        assert_eq!(plug(&[cone], &rims, &walls, &end, &[], f64::NAN), None);
    }
}
