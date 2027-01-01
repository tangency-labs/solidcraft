//! A network's boundary curve in a mirror plane: the surface leaves the plane square, so the
//! surface and its mirror image meet along the curve with one tangent plane (solidcraft#40202).
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! The condition is a G1 [`Condition`] against a face there need not be: one that runs from the
//! curve straight out of the plane, on the side the surface's image is on ([`MirrorFace`]). With
//! `m` the plane's unit normal and `t` the curve's direction, that face has the tangent plane of
//! `t` and `m`, and so has the surface, along the whole curve.
//!
//! Nothing more is asked for the curvature. The surface and its image share the curve, so their
//! normal curvatures along `t` agree; along `m` they agree because the image of a curve leaving
//! square to the plane bends the same way; and the mixed term `II(t, m) = -n'·m` is zero for
//! both, as `n` stays in the plane along the whole curve. The two halves therefore meet G2. The
//! rate at which the curvature changes across the plane turns its sign in the image, so G3 would
//! ask for it to be zero, which is not done here.

use super::{
    gt, unit, Condition, Continuity, CrossFace, CurveId, FaceFrame, Family, NetCurve, NetworkCurve,
    NetworkSurfaceRefusal,
};
use crate::math::Vec3;

/// The stations a curve is read at for the plane it lies in. Whether it lies in one, and on which
/// side of one, its own bounds say ([`NetCurve::heights`]): between two stations it may leave it.
const STATIONS: u32 = 256;

/// How far past a height a curve has its bound may be, as a share of the tolerance.
const HEIGHT_SLACK: f64 = 1e-3;

/// How closely a curve must fix the plane it lies in, as how far it strays from that plane over
/// how far it strays from a straight line: the plane's normal is as uncertain as that (radians).
/// A thousandth of a degree; the surfaces' seam turns by twice the normal's error.
const PLANE_FIXED: f64 = 1.75e-5;

/// A mirror plane: a point of it and its normal (any length, either way).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorPlane {
    /// A point of the plane.
    pub origin: Vec3,
    /// The plane's normal.
    pub normal: Vec3,
}

/// A curve of a network that lies in a mirror plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mirrored {
    /// The curve.
    pub curve: CurveId,
    /// Its mirror plane; `None` for the plane the curve lies in itself.
    pub plane: Option<MirrorPlane>,
    /// The tangent strength ([`Condition::strength`]).
    pub strength: f64,
}

/// Why a curve has no mirror condition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MirrorRefusal {
    /// The curve is a point: it has no edge to leave.
    Point,
    /// The plane's normal has no direction, or a number is not finite.
    NoPlane,
    /// The curve is straight (or so nearly that it does not fix a plane): many planes hold it.
    Straight,
    /// The curve lies in no plane.
    NotPlanar {
        /// How far it strays from the plane that fits it best of those through its first point.
        off: f64,
    },
    /// The curve does not lie in the plane given.
    OffPlane {
        /// The farthest it strays from it.
        off: f64,
    },
    /// The other curves lie on both sides of the plane: the surface would cross its own image.
    BothSides {
        /// How far they reach on the side they reach least.
        reach: f64,
    },
    /// Every curve lies in the plane: no surface through them leaves it.
    AllInPlane,
}

/// The face a surface leaves a mirror plane against: it runs from the curve straight out of the
/// plane, on the image's side.
struct MirrorFace {
    /// The plane's unit normal, to the side the surface is on: out of this face across its edge.
    outward: Vec3,
}

impl CrossFace for MirrorFace {
    /// The frame of the tangent and the plane's normal. Its second fundamental form is not that of
    /// a surface and is read by no G1 condition.
    fn frame(&mut self, _: Vec3, tangent: Vec3) -> Option<FaceFrame> {
        let t = unit(tangent - self.outward * tangent.dot(self.outward))?;
        Some(FaceFrame {
            normal: unit(t.cross(self.outward))?,
            outward: self.outward,
            form: [0.0; 3],
        })
    }
}

/// The curve's points at [`STATIONS`], evenly by its parameter, or `None` where one cannot be evaluated.
fn stations(c: &mut dyn NetCurve) -> Option<Vec<Vec3>> {
    if c.is_point() {
        return c.point(0.0).map(|p| vec![p]);
    }
    (0..=STATIONS)
        .map(|i| c.point(f64::from(i) / f64::from(STATIONS)))
        .collect()
}

/// A curve as its side of a plane is read: points along it and, where it has bounds, the curve.
pub struct Read<'a> {
    /// Points along it.
    pub points: Vec<Vec3>,
    /// The curve they are on; `None` where only the points are known.
    pub curve: Option<&'a dyn NetCurve>,
}

impl Read<'_> {
    /// The least and the greatest height over the plane through `origin` with unit normal `m`.
    fn heights(&self, origin: Vec3, m: Vec3, tol: f64) -> [f64; 2] {
        let bounds = self
            .curve
            .and_then(|c| c.heights(origin, m, tol * HEIGHT_SLACK));
        bounds.unwrap_or_else(|| {
            let of = self.points.iter().map(|p| (*p - origin).dot(m));
            of.fold([f64::INFINITY, f64::NEG_INFINITY], |[l, h], d| {
                [l.min(d), h.max(d)]
            })
        })
    }

    /// How far the curve strays from the plane, either way.
    fn off(&self, origin: Vec3, m: Vec3, tol: f64) -> f64 {
        let [low, high] = self.heights(origin, m, tol);
        high.max(-low)
    }
}

/// The plane the curve lies in within `tol`, where it fixes one ([`PLANE_FIXED`]): the one through
/// the first point, the farthest from it and the farthest from the line of those two.
fn plane_through(own: &Read, tol: f64) -> Result<MirrorPlane, MirrorRefusal> {
    let pts = own.points.as_slice();
    let farthest = |of: &dyn Fn(Vec3) -> f64| {
        pts.iter()
            .copied()
            .map(|p| (p, of(p)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
    };
    let first = *pts.first().ok_or(MirrorRefusal::Point)?;
    let (far, _) = farthest(&|p| p.distance(first)).ok_or(MirrorRefusal::Point)?;
    let along = unit(far - first).ok_or(MirrorRefusal::Straight)?;
    let (beside, bow) =
        farthest(&|p| along.cross(p - first).length()).ok_or(MirrorRefusal::Point)?;
    if !gt(bow, tol) {
        return Err(MirrorRefusal::Straight);
    }
    let normal = unit(along.cross(beside - first)).ok_or(MirrorRefusal::Straight)?;
    let off = own.off(first, normal, tol);
    if gt(off, tol) {
        return Err(MirrorRefusal::NotPlanar { off });
    }
    if gt(off, PLANE_FIXED * bow) {
        return Err(MirrorRefusal::Straight);
    }
    Ok(MirrorPlane {
        origin: first,
        normal,
    })
}

/// Puts the mirror condition on the curves `mirrors` names. A curve lies in a plane within `tol`
/// (mm). The surface is on the side of the plane where the curve across from it is ([`toward`]).
///
/// # Errors
///
/// A curve that has no such condition is [`NetworkSurfaceRefusal::Mirror`], naming it; one that
/// cannot be evaluated [`NetworkSurfaceRefusal::NotEvaluated`].
pub fn set_conditions<'a>(
    us: &mut [NetworkCurve<'a>],
    vs: &mut [NetworkCurve<'a>],
    mirrors: &[Mirrored],
    tol: f64,
) -> Result<(), NetworkSurfaceRefusal> {
    if mirrors.is_empty() {
        return Ok(());
    }
    let mut points: Vec<(CurveId, Vec<Vec3>)> = Vec::new();
    for (family, list) in [(Family::U, &mut *us), (Family::V, &mut *vs)] {
        for (index, c) in list.iter_mut().enumerate() {
            let curve = CurveId { family, index };
            match stations(c.curve.as_mut()) {
                Some(pts) => points.push((curve, pts)),
                None => return Err(NetworkSurfaceRefusal::NotEvaluated { curve }),
            }
        }
    }
    let mut outwards = Vec::new();
    {
        let curves = us.iter().chain(&*vs).map(|c| c.curve.as_ref());
        let read: Vec<(CurveId, Read)> = points
            .into_iter()
            .zip(curves)
            .map(|((id, points), curve)| {
                let curve = Some(curve as &dyn NetCurve);
                (id, Read { points, curve })
            })
            .collect();
        for m in mirrors {
            let refused = |problem| NetworkSurfaceRefusal::Mirror {
                curve: m.curve,
                problem,
            };
            let own = read.iter().find(|(id, _)| *id == m.curve);
            let (_, own) = own.ok_or_else(|| refused(MirrorRefusal::Point))?;
            let beside = beside(&read, m.curve);
            outwards.push(toward(own, &beside, m.plane, tol).map_err(refused)?);
        }
    }
    for (m, outward) in mirrors.iter().zip(outwards) {
        let list = if m.curve.family == Family::U {
            &mut *us
        } else {
            &mut *vs
        };
        if let Some(c) = list.get_mut(m.curve.index) {
            c.condition = Some(Condition {
                continuity: Continuity::G1,
                face: Box::new(MirrorFace { outward }),
                strength: m.strength,
            });
        }
    }
    Ok(())
}

/// The curves that say which side of the plane of `curve` the surface is on: the others of its own
/// direction, which the surface runs to, or with none of those off the plane, the ones across. A
/// curve across may run on past the plane, as one does that is drawn over both halves.
fn beside<'r, 'a>(read: &'r [(CurveId, Read<'a>)], curve: CurveId) -> [Vec<&'r Read<'a>>; 2] {
    [true, false].map(|same| {
        read.iter()
            .filter(|(id, _)| *id != curve && (id.family == curve.family) == same)
            .map(|(_, r)| r)
            .collect()
    })
}

/// The unit normal of the mirror plane `given` of the edge `own`, to the side of it where the rest
/// of the surface's boundary is. With no plane given it is the one the edge lies in. The first of
/// `beside` that has a curve more than `tol` off the plane says the side.
///
/// # Errors
///
/// Why the edge has no such direction: a point that is not finite is [`MirrorRefusal::NoPlane`].
pub fn toward(
    own: &Read,
    beside: &[Vec<&Read>],
    given: Option<MirrorPlane>,
    tol: f64,
) -> Result<Vec3, MirrorRefusal> {
    if own.points.len() < 2 {
        return Err(MirrorRefusal::Point);
    }
    let finite = |p: &Vec3| p.dot(*p).is_finite();
    let mut read = std::iter::once(own).chain(beside.iter().flatten().copied());
    if !read.all(|r| r.points.iter().all(finite)) {
        return Err(MirrorRefusal::NoPlane);
    }
    let plane = given.map_or_else(|| plane_through(own, tol), Ok)?;
    let Some(m) = unit(plane.normal).filter(|_| finite(&plane.origin)) else {
        return Err(MirrorRefusal::NoPlane);
    };
    let off = own.off(plane.origin, m, tol);
    if gt(off, tol) {
        return Err(MirrorRefusal::OffPlane { off });
    }
    for curves in beside {
        let (low, high) = curves
            .iter()
            .map(|c| c.heights(plane.origin, m, tol))
            .fold((0.0_f64, 0.0_f64), |(l, h), [a, z]| (l.min(a), h.max(z)));
        match (gt(-low, tol), gt(high, tol)) {
            (true, true) => {
                let reach = high.min(-low);
                return Err(MirrorRefusal::BothSides { reach });
            }
            (false, true) => return Ok(m),
            (true, false) => return Ok(-m),
            (false, false) => {}
        }
    }
    Err(MirrorRefusal::AllInPlane)
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use crate::kernel::Kernel;
    use crate::nurbs::knots::Side;
    use crate::nurbs::network::{network_surface, Tolerances};

    struct F<G: FnMut(f64) -> Vec3>(G);
    impl<G: FnMut(f64) -> Vec3> NetCurve for F<G> {
        fn point(&mut self, t: f64) -> Option<Vec3> {
            Some((self.0)(t))
        }
    }

    fn curve<'a>(f: impl FnMut(f64) -> Vec3 + 'a) -> NetworkCurve<'a> {
        NetworkCurve {
            curve: Box::new(F(f)),
            condition: None,
        }
    }

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    const U0: CurveId = CurveId {
        family: Family::U,
        index: 0,
    };

    fn on(plane: Option<(Vec3, Vec3)>) -> [Mirrored; 1] {
        [Mirrored {
            curve: U0,
            plane: plane.map(|(origin, normal)| MirrorPlane { origin, normal }),
            strength: 1.0,
        }]
    }

    const TOL: f64 = 1e-4;

    fn refusal(us: &mut [NetworkCurve], mirror: &[Mirrored]) -> MirrorRefusal {
        match set_conditions(us, &mut [], mirror, TOL) {
            Err(NetworkSurfaceRefusal::Mirror { curve: U0, problem }) => problem,
            other => panic!("{other:?}"),
        }
    }

    /// A loft from a wave in the plane x = 0 to a line beside it, on either side of the plane:
    /// the surface's normal along the wave lies in the plane, so its image joins it with no
    /// crease. The plane is found from the wave, and the same given with its normal either way.
    #[test]
    fn a_surface_leaves_its_mirror_plane_square() {
        let wave = |t: f64| v(0.0, 30.0 * t, 3.0 * (4.0 * t).sin());
        for side in [1.0, -1.0] {
            for plane in [
                None,
                Some((v(0.0, 7.0, 1.0), v(1.0, 0.0, 0.0))),
                Some((v(0.0, 7.0, 1.0), v(-2.0, 0.0, 0.0))),
            ] {
                let mut us = vec![
                    curve(wave),
                    curve(move |t| v(side * 15.0, 30.0 * t, -8.0 + 4.0 * t)),
                ];
                set_conditions(&mut us, &mut [], &on(plane), TOL).unwrap();
                let tol = Tolerances {
                    cross: 1e-2,
                    fit: TOL,
                };
                let s = network_surface(&Kernel::default(), us, vec![], tol)
                    .unwrap()
                    .unwrap();
                let s = s.nurb.as_ref().unwrap();
                let r = s.parameter_bounds();
                let at = |a: f64, b: f64| s.eval(a, b, Side::Left, Side::Left).unwrap();
                let h = 1e-5 * (r.vt - r.vb);
                let e = 1e-5 * (r.ur - r.ul);
                for i in 1..40 {
                    let a = r.ul + (r.ur - r.ul) * f64::from(i) / 40.0;
                    let p = at(a, r.vb);
                    assert!(p.x.abs() < TOL, "the wave is the first side: {p:?}");
                    let along = at(a + e, r.vb) - at(a - e, r.vb);
                    // the one-sided second-order difference across the edge
                    let across = at(a, r.vb + h) * 4.0 - at(a, r.vb + 2.0 * h) - p * 3.0;
                    assert!(across.x * side > 0.0, "leaves toward the other curve");
                    let n = unit(along.cross(across)).unwrap();
                    let off = n.x.abs().asin().to_degrees();
                    assert!(off < 0.005, "{off} degrees off the plane at {p:?}");
                }
            }
        }
    }

    /// Curves with no mirror condition, each with the distance that says why: a line in no plane
    /// given, a helix turn, a wave 0.25 off the plane given, a plane between the other curves,
    /// all curves in the plane, a plane without a direction.
    #[test]
    fn curves_without_a_mirror_plane_are_refused() {
        let line = |x: f64, z: f64| curve(move |t| v(x, 30.0 * t, z));
        let wave = |x: f64| curve(move |t| v(x, 30.0 * t, 3.0 * (4.0 * t).sin()));
        let yz = Some((Vec3::ZERO, v(1.0, 0.0, 0.0)));
        assert_eq!(
            refusal(&mut [line(0.0, 0.0), line(9.0, 0.0)], &on(None)),
            MirrorRefusal::Straight
        );
        let helix = curve(|t| {
            let a = std::f64::consts::TAU * t;
            v(5.0 * a.cos(), 5.0 * a.sin(), 8.0 * t)
        });
        match refusal(&mut [helix, line(20.0, 0.0)], &on(None)) {
            MirrorRefusal::NotPlanar { off } => assert!(off > 0.5 && off < 8.0, "{off}"),
            other => panic!("{other:?}"),
        }
        match refusal(&mut [wave(0.25), line(9.0, 0.0)], &on(yz)) {
            MirrorRefusal::OffPlane { off } => assert!((off - 0.25).abs() < 1e-12, "{off}"),
            other => panic!("{other:?}"),
        }
        match refusal(&mut [wave(0.0), line(9.0, 0.0), line(-4.0, 0.0)], &on(yz)) {
            MirrorRefusal::BothSides { reach } => assert!((reach - 4.0).abs() < 1e-12, "{reach}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            refusal(&mut [wave(0.0), line(0.0, 9.0)], &on(yz)),
            MirrorRefusal::AllInPlane
        );
        for normal in [Vec3::ZERO, v(f64::NAN, 0.0, 0.0)] {
            assert_eq!(
                refusal(
                    &mut [wave(0.0), line(9.0, 0.0)],
                    &on(Some((Vec3::ZERO, normal)))
                ),
                MirrorRefusal::NoPlane
            );
        }
        let point = NetworkCurve {
            curve: Box::new(super::super::PointCurve(Vec3::ZERO)),
            condition: None,
        };
        assert_eq!(
            refusal(&mut [point, line(9.0, 0.0)], &on(yz)),
            MirrorRefusal::Point
        );
    }
}
