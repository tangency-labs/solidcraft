//! The topology events a rigid move of planar faces causes, and when, before anything is
//! built: step L2 of the local operation design (solidcore #3608, §3.2 to §3.4).
//!
//! Upstream: none (solidcore's own; the design is on solidcore #3608).
//!
//! | Rust | Literature |
//! |------|------------|
//! | [`vertex_track`] | a vertex of three planes as a ratio of determinants (Cramer) |
//! | `Wave` | a coefficient held exactly: Shewchuk, "Adaptive Precision Floating-Point Arithmetic and Fast Robust Geometric Predicates" (1997), through [`crate::geom::expansion`] |
//!
//! A motion is taken at a fraction `t` of itself: a turn by `t` times its angle about its axis,
//! or a move by `t` times its translation. Every quantity of a vertex of three planes is then
//! `c0 + c1 g1 + c2 g2`, with `(g1, g2) = (t, 0)` for a translation and
//! `(cos(t angle), sin(t angle))` for a turn, and the coefficients are held exactly.
//!
//! Deviations: none.

use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};
use crate::geom::expansion as ex;
use crate::math::Vec3;
use crate::surface::plane::Plane;
use crate::topology::brep::local_operation::FaceMotion;
use crate::Result;

/// How a motion's fraction `t` enters a quantity: the basis `(g1, g2)` of its waves.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Basis {
    /// `(t, 0)`.
    Translation,
    /// `(cos(t angle), sin(t angle))`.
    Turn { angle: f64 },
}

/// A motion of the faces at a fraction of itself, with the parts each basis needs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Path {
    basis: Basis,
    translate: Vec3,
    origin: Vec3,
    axis: Vec3,
}

impl Path {
    /// The path of `motion`, or `None` for a turn and a move together (their vertex paths
    /// are not of the closed form here).
    pub(crate) fn of(motion: &FaceMotion) -> Option<Self> {
        let (translate, origin, axis, angle) = motion.parts();
        let basis = if angle == 0.0 {
            Basis::Translation
        } else if translate == Vec3::ZERO {
            Basis::Turn { angle }
        } else {
            return None;
        };
        Some(Self {
            basis,
            translate,
            origin,
            axis,
        })
    }
}

/// An exact value: a non-overlapping expansion of doubles ([`crate::geom::expansion`]).
type Exp = Vec<f64>;

/// The exact product of two expansions; `None` where a product leaves the range in which it
/// is exact.
fn mul(a: &[f64], b: &[f64]) -> Option<Exp> {
    let mut out = Exp::new();
    for &bi in b {
        out = ex::add(&out, &ex::scale(a, bi)?);
    }
    Some(out)
}

/// A certified enclosure of an expansion's value.
fn enclose(e: &[f64]) -> Ivl {
    e.iter().fold(Ivl::from(0.0), |sum, &c| sum + Ivl::from(c))
}

/// `c0 + c1 g1 + c2 g2`, every coefficient exact.
#[derive(Debug, Clone, Default, PartialEq)]
struct Wave([Exp; 3]);

impl Wave {
    fn constant(c: Exp) -> Self {
        Self([c, Exp::new(), Exp::new()])
    }

    fn is_constant(&self) -> bool {
        ex::is_zero(&self.0[1]) && ex::is_zero(&self.0[2])
    }

    fn add(&self, o: &Self) -> Self {
        Self(std::array::from_fn(|i| ex::add(&self.0[i], &o.0[i])))
    }

    fn sub(&self, o: &Self) -> Self {
        Self(std::array::from_fn(|i| ex::sub(&self.0[i], &o.0[i])))
    }

    /// The product, where one factor is constant: `None` otherwise (the product leaves the
    /// basis) or where an exact product leaves its range.
    fn mul(&self, o: &Self) -> Option<Self> {
        let (c, w) = if self.is_constant() {
            (&self.0[0], o)
        } else if o.is_constant() {
            (&o.0[0], self)
        } else {
            return None;
        };
        Some(Self([mul(c, &w.0[0])?, mul(c, &w.0[1])?, mul(c, &w.0[2])?]))
    }

    /// The three coefficients enclosed.
    fn coefficients(&self) -> [Ivl; 3] {
        std::array::from_fn(|i| enclose(&self.0[i]))
    }

    /// The value at fraction `t` of `basis`, enclosed.
    fn at(&self, basis: Basis, t: Ivl) -> Ivl {
        let [c0, c1, c2] = self.coefficients();
        match basis {
            Basis::Translation => c0 + c1 * t,
            Basis::Turn { angle } => {
                let (s, c) = sin_cos_certified(t.mul_f64(angle));
                c0 + c1 * c + c2 * s
            }
        }
    }
}

/// A vector of waves.
type WVec = [Wave; 3];

fn constant_vec(v: Vec3) -> WVec {
    [v.x, v.y, v.z].map(|c| Wave::constant(vec![c]))
}

fn dot(a: &WVec, b: &WVec) -> Option<Wave> {
    Some(a[0].mul(&b[0])?.add(&a[1].mul(&b[1])?).add(&a[2].mul(&b[2])?))
}

fn cross(a: &WVec, b: &WVec) -> Option<WVec> {
    let c = |i: usize, j: usize| -> Option<Wave> { Some(a[i].mul(&b[j])?.sub(&a[j].mul(&b[i])?)) };
    Some([c(1, 2)?, c(2, 0)?, c(0, 1)?])
}

fn scaled(v: &WVec, s: &Wave) -> Option<WVec> {
    Some([v[0].mul(s)?, v[1].mul(s)?, v[2].mul(s)?])
}

fn sum(a: &WVec, b: &WVec) -> WVec {
    std::array::from_fn(|i| a[i].add(&b[i]))
}

/// A plane along a path: `normal(t) . x = offset(t)`.
#[derive(Debug, Clone)]
struct PlaneWave {
    normal: WVec,
    offset: Wave,
}

impl PlaneWave {
    /// A plane that stays.
    fn fixed(n: Vec3, q: Vec3) -> Option<Self> {
        Some(Self {
            normal: constant_vec(n),
            offset: Wave::constant(ex::dot(n, q)?),
        })
    }

    /// The plane with unit normal `n` through `q`, moved along `path`.
    fn moved(n: Vec3, q: Vec3, path: &Path) -> Option<Self> {
        match path.basis {
            Basis::Translation => Some(Self {
                normal: constant_vec(n),
                offset: Wave([ex::dot(n, q)?, ex::dot(n, path.translate)?, Exp::new()]),
            }),
            Basis::Turn { .. } => {
                // n(phi) = a (a.n) + (n - a (a.n)) cos phi + (a x n) sin phi
                let a = path.axis;
                let an = ex::dot(a, n)?;
                let along: [Exp; 3] = [ex::scale(&an, a.x)?, ex::scale(&an, a.y)?, ex::scale(&an, a.z)?];
                let across: [Exp; 3] = [
                    ex::sub(&[n.x], &along[0]),
                    ex::sub(&[n.y], &along[1]),
                    ex::sub(&[n.z], &along[2]),
                ];
                let turn = ex::cross(a, n)?;
                let normal: WVec = std::array::from_fn(|i| {
                    Wave([along[i].clone(), across[i].clone(), turn[i].clone()])
                });
                // offset(phi) = n.q - n.o + n(phi).o: the plane turns about the axis through o
                let o = constant_vec(path.origin);
                let at_origin = dot(&normal, &o)?;
                let rest = ex::sub(&ex::dot(n, q)?, &ex::dot(n, path.origin)?);
                Some(Self {
                    normal,
                    offset: at_origin.add(&Wave::constant(rest)),
                })
            }
        }
    }
}

/// The point where three planes meet along a path: `numerator(t) / denominator(t)`, Cramer's
/// rule with the coefficients kept exact.
#[derive(Debug, Clone)]
pub(crate) struct PlaneTrack {
    basis: Basis,
    numerator: WVec,
    denominator: Wave,
}

impl PlaneTrack {
    /// The meeting point of three plane waves; `None` where it is not of this form (two
    /// planes turning at one vertex) or an exact product leaves its range.
    fn of(planes: [&PlaneWave; 3], basis: Basis) -> Option<Self> {
        let [p1, p2, p3] = planes;
        let n23 = cross(&p2.normal, &p3.normal)?;
        let n31 = cross(&p3.normal, &p1.normal)?;
        let n12 = cross(&p1.normal, &p2.normal)?;
        let numerator = sum(
            &sum(&scaled(&n23, &p1.offset)?, &scaled(&n31, &p2.offset)?),
            &scaled(&n12, &p3.offset)?,
        );
        let denominator = dot(&p1.normal, &n23)?;
        Some(Self {
            basis,
            numerator,
            denominator,
        })
    }

    /// The point at fraction `t`, enclosed; `None` where the denominator's enclosure holds 0.
    pub(crate) fn at(&self, t: Ivl) -> Option<[Ivl; 3]> {
        let d = self.denominator.at(self.basis, t);
        if !(d.lo > 0.0 || d.hi < 0.0) {
            return None;
        }
        Some(std::array::from_fn(|i| self.numerator[i].at(self.basis, t) / d))
    }
}

/// The unit normal and the origin of a plane.
fn plane_parts(p: &Plane) -> (Vec3, Vec3) {
    (p.evaluate_normal(), p.position().origin())
}

/// The vertex where the moved plane `moved` meets the two planes `fixed`, as a function of the
/// fraction of `motion`; `None` for a turn and a move together, or where an exact product
/// leaves its range.
///
/// # Errors
///
/// None yet: the signature leaves room for the face reads of the classifier.
pub(crate) fn vertex_track(moved: &Plane, fixed: [&Plane; 2], motion: &FaceMotion) -> Result<Option<PlaneTrack>> {
    let Some(path) = Path::of(motion) else {
        return Ok(None);
    };
    let (n, q) = plane_parts(moved);
    let Some(m) = PlaneWave::moved(n, q, &path) else {
        return Ok(None);
    };
    let [a, b] = fixed.map(plane_parts);
    let (Some(a), Some(b)) = (PlaneWave::fixed(a.0, a.1), PlaneWave::fixed(b.0, b.1)) else {
        return Ok(None);
    };
    Ok(PlaneTrack::of([&m, &a, &b], path.basis))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::Kernel;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_primitives::create_box;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::brep::p1 as bp1;
    use crate::topology::face::p2 as face_ops;
    use crate::topology::{Brep, FaceId};

    /// The face of `b` whose plane holds `at`, and that plane.
    fn face_plane_at(b: &Brep, at: Point3) -> (FaceId, Plane) {
        bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .find_map(|f| {
                let s = face_ops::surface(b, f).unwrap()?;
                let SurfaceKind::Plane(p) = s.kind() else {
                    return None;
                };
                let (n, q) = plane_parts(p);
                (n.dot(at - q).abs() < 1e-9 && on_face(b, f, at)).then(|| (f, p.clone()))
            })
            .unwrap()
    }

    /// Whether `at` is inside the box of the face's vertices (enough for boxes).
    fn on_face(b: &Brep, f: FaceId, at: Point3) -> bool {
        let vs = crate::topology::face::p4::vertices(b, f, None, false, None).unwrap();
        let ps: Vec<Point3> = vs.into_iter().map(|v| crate::topology::vertex::point(b, v).unwrap()).collect();
        let lo = |g: fn(&Point3) -> f64| ps.iter().map(g).fold(f64::INFINITY, f64::min) - 1e-9;
        let hi = |g: fn(&Point3) -> f64| ps.iter().map(g).fold(f64::NEG_INFINITY, f64::max) + 1e-9;
        [(lo(|p| p.x), hi(|p| p.x), at.x), (lo(|p| p.y), hi(|p| p.y), at.y), (lo(|p| p.z), hi(|p| p.z), at.z)]
            .iter()
            .all(|&(l, h, v)| l <= v && v <= h)
    }

    fn plane_at(b: &Brep, at: Point3) -> Plane {
        face_plane_at(b, at).1
    }

    #[test]
    fn a_box_corner_follows_its_moved_top() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 15.0).unwrap();
        let top = plane_at(&b, Point3::new(5.0, 5.0, 15.0));
        let east = plane_at(&b, Point3::new(10.0, 5.0, 7.5));
        let north = plane_at(&b, Point3::new(5.0, 10.0, 7.5));
        let motion = FaceMotion::new(Vec3::new(0.0, 0.0, -20.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let track = vertex_track(&top, [&east, &north], &motion).unwrap().unwrap();
        for t in [0.0, 0.25, 0.75, 1.0] {
            let p = track.at(Ivl::from(t)).unwrap();
            for (got, want) in p.iter().zip([10.0, 10.0, 15.0 - 20.0 * t]) {
                assert!(got.lo <= want && want <= got.hi, "t = {t}: {got:?} misses {want}");
                assert!(got.hi - got.lo <= 1e-12, "t = {t}: {got:?} is too wide");
            }
        }
    }
}
