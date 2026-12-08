//! The loads on a rigid body at one instant, on plain vectors and numbers (#24244): wrenches and
//! how they move between points, the wrench across a cut by Newton–Euler equilibrium of the body
//! on one side, how the points of a turning body move, an orthonormal frame and the components
//! of a vector in it, a spring's line, and the split of a wrench over a group of bolts by
//! rigid-group mechanics. `motion.load_case` reads a run with them.
//!
//! Units are the caller's: the cut works in the solver's (mm, kg, s, so forces in mN and moments
//! in mN·mm), the bolt split in whatever its numbers are in.

use solidcraft_math::det::DetMath;
use crate::Vec3;
use solidcraft_geom::prelude::*;

use crate::math::Mat3;

/// A force and a moment about a point (world).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wrench {
    pub point: Vec3,
    pub force: Vec3,
    /// About `point`.
    pub moment: Vec3,
}

impl Wrench {
    pub fn new(point: Vec3, force: Vec3, moment: Vec3) -> Wrench {
        Wrench { point, force, moment }
    }

    /// A pure force at its point.
    pub fn force_at(point: Vec3, force: Vec3) -> Wrench {
        Wrench::new(point, force, Vec3::ZERO)
    }

    /// The same wrench referred to point `to`: `M_to = M + (from − to) × F`.
    pub fn at(self, to: Vec3) -> Wrench {
        Wrench { point: to, force: self.force, moment: self.moment + (self.point - to).cross(self.force) }
    }

    /// The opposite wrench (action and reaction), at the same point.
    pub fn negated(self) -> Wrench {
        Wrench { point: self.point, force: -self.force, moment: -self.moment }
    }

    /// The sum of two wrenches, referred to this one's point.
    pub fn plus(self, other: Wrench) -> Wrench {
        let o = other.at(self.point);
        Wrench { point: self.point, force: self.force + o.force, moment: self.moment + o.moment }
    }
}

/// A rigid body at one instant: its mass, centre and inertia about the centre (world axes).
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub mass: f64,
    pub center: Vec3,
    pub inertia: Mat3,
}

/// How a rigid body moves at one instant (world): its centre's acceleration, its angular
/// velocity and its angular acceleration.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub acceleration: Vec3,
    pub omega: Vec3,
    pub alpha: Vec3,
}

/// The velocity of a point at `r` from a reference point of a rigid body that moves at `v` and
/// turns with `omega`: `v + ω × r`.
pub fn point_velocity(v: Vec3, omega: Vec3, r: Vec3) -> Vec3 {
    v + omega.cross(r)
}

/// The acceleration of a point at `r` from a reference point of a rigid body that accelerates at
/// `a` and turns with `omega` and `alpha`: `a + α × r + ω × (ω × r)`.
pub fn point_acceleration(a: Vec3, omega: Vec3, alpha: Vec3, r: Vec3) -> Vec3 {
    a + alpha.cross(r) + omega.cross(omega.cross(r))
}

/// The moment a body of `inertia` (about its centre, world axes) needs to turn as it does:
/// `I α + ω × (I ω)`.
pub fn euler_moment(inertia: &Mat3, omega: Vec3, alpha: Vec3) -> Vec3 {
    inertia.mul_vec(alpha) + omega.cross(inertia.mul_vec(omega))
}

/// The wrench the rest of the world puts on `body` across a cut, about its centre, when the
/// other loads on it are `loads` (every load except gravity, which is `gravity`, an acceleration):
///
/// `F_cut = m (a − g) − Σ F_other`, `M_cut = I α + ω × (I ω) − Σ M_other` (about the centre).
pub fn cut_wrench(body: &Body, motion: &Motion, gravity: Vec3, loads: &[Wrench]) -> Wrench {
    let mut force = (motion.acceleration - gravity) * body.mass;
    let mut moment = euler_moment(&body.inertia, motion.omega, motion.alpha);
    for load in loads {
        let about_center = load.at(body.center);
        force -= about_center.force;
        moment -= about_center.moment;
    }
    Wrench::new(body.center, force, moment)
}

/// `v` made a unit vector, or `v` as it is when it has no direction.
pub fn unit(v: Vec3) -> Vec3 {
    v.normalized().unwrap_or(v)
}

/// The right-handed orthonormal frame `[x, y, z]` with `z` along `z` and `x` the part of `x`
/// square to it. `None` when `z` is zero or `x` is along it.
pub fn orthonormal(z: Vec3, x: Vec3) -> Option<[Vec3; 3]> {
    let z = z.normalized()?;
    let x = (x - z * x.dot(z)).normalized()?;
    let y = z.cross(x).normalized()?;
    Some([x, y, z])
}

/// The components of `v` along each of `axes`.
pub fn components(v: Vec3, axes: [Vec3; 3]) -> [f64; 3] {
    axes.map(|a| v.dot(a))
}

/// A spring between points `a` and `b` moving at `va` and `vb`: the unit vector from `a` to
/// `b`, the length and the rate of stretch. `None` when the points (nearly) meet.
pub fn spring_line(a: Vec3, b: Vec3, va: Vec3, vb: Vec3) -> Option<(Vec3, f64, f64)> {
    let d = b - a;
    let len = d.len();
    let n = d.normalized().filter(|_| len > 1e-9)?;
    Some((n, len, n.dot(vb - va)))
}

/// What a bolt group carries at one instant.
#[derive(Clone, Debug, PartialEq)]
pub struct BoltForces {
    /// Per bolt, along the interface's z.
    pub axial: Vec<f64>,
    /// Per bolt, along the interface's x and y.
    pub shear: Vec<[f64; 2]>,
    /// Whether the bolts can carry all the bending moment.
    pub bending_carried: bool,
    /// Whether the bolts can carry all the torsion.
    pub torsion_carried: bool,
}

/// Below this fraction of the largest, a second moment of the group is taken as zero.
const GROUP_TOL: f64 = 1e-9;

/// `K u = rhs` for the symmetric `K = [[p, q], [q, r]]` by its pseudo-inverse (a null direction
/// carries nothing). Also tells whether the right-hand side has nothing in a null direction.
fn solve_symmetric(p: f64, q: f64, r: f64, rhs: [f64; 2]) -> ([f64; 2], bool) {
    let half = 0.5 * (p + r);
    let d = (0.25 * (p - r) * (p - r) + q * q).sqrt();
    let (big, small) = (half + d, half - d);
    // Unit eigenvectors for the large and the small eigenvalue.
    let (v_big, v_small) = if q.abs() <= 1e-15 * (p.abs() + r.abs()) {
        if p >= r { ([1.0, 0.0], [0.0, 1.0]) } else { ([0.0, 1.0], [1.0, 0.0]) }
    } else {
        let unit = |l: f64| {
            let (x, y) = (q, l - p);
            let n = x.det_hypot(y);
            [x / n, y / n]
        };
        (unit(big), unit(small))
    };
    let mut u = [0.0, 0.0];
    let mut carried = true;
    for (lambda, v) in [(big, v_big), (small, v_small)] {
        let load = v[0] * rhs[0] + v[1] * rhs[1];
        if lambda > GROUP_TOL * big.max(f64::MIN_POSITIVE) && big > 0.0 {
            u[0] += load / lambda * v[0];
            u[1] += load / lambda * v[1];
        } else if load.abs() > 1e-9 * (rhs[0].abs() + rhs[1].abs()) {
            carried = false;
        }
    }
    (u, carried)
}

/// Splits a wrench over a group of bolts by rigid-group mechanics.
///
/// `points` are the bolts' (x, y) in the interface frame (mm, from its origin), `force` is the
/// wrench's force along the interface's x, y, z (N) and `moment` about the interface's origin
/// (N·mm). Plates are rigid and plane, bolts have equal stiffness, there is no preload and no
/// prying. With the centroid `c`, `x`, `y` measured from it and `M_c` the moment about it
/// (`M − c × F`):
///
/// - axial: `N_i = F_z/n + a·y_i + b·x_i` with `[a, b] = K⁺ [M_cx, −M_cy]` and
///   `K = [[Σy², Σxy], [Σxy, Σx²]]` (`a = M_cx/Σy²` and `b = −M_cy/Σx²` on principal axes);
/// - shear: `(F_x, F_y)/n + T/Σr² · (−y_i, x_i)` with `T = M_cz` and `Σr² = Σ(x² + y²)`.
pub fn distribute(points: &[[f64; 2]], force: [f64; 3], moment: [f64; 3]) -> BoltForces {
    let n = points.len();
    if n == 0 {
        return BoltForces { axial: Vec::new(), shear: Vec::new(), bending_carried: true, torsion_carried: true };
    }
    let count = n as f64;
    // The centroid is found as offsets from the first bolt: bolts that coincide then have offsets
    // of exactly zero, where the mean of large coordinates is off by a rounding of its own and
    // would leave them a spread (`polar` > 0) that carries a torsion they cannot.
    let first = points.first().copied().unwrap_or([0.0; 2]);
    let offsets: Vec<[f64; 2]> = points.iter().map(|p| [p[0] - first[0], p[1] - first[1]]).collect();
    let mean = [offsets.iter().map(|p| p[0]).sum::<f64>() / count, offsets.iter().map(|p| p[1]).sum::<f64>() / count];
    let (cx, cy) = (first[0] + mean[0], first[1] + mean[1]);
    let rel: Vec<[f64; 2]> = offsets.iter().map(|p| [p[0] - mean[0], p[1] - mean[1]]).collect();
    // The moment about the centroid: M − c × F, with c = (cx, cy, 0).
    let mc = [moment[0] - cy * force[2], moment[1] + cx * force[2], moment[2] - (cx * force[1] - cy * force[0])];
    let sxx: f64 = rel.iter().map(|p| p[1] * p[1]).sum();
    let syy: f64 = rel.iter().map(|p| p[0] * p[0]).sum();
    let sxy: f64 = rel.iter().map(|p| p[0] * p[1]).sum();
    let (ab, bending_carried) = solve_symmetric(sxx, sxy, syy, [mc[0], -mc[1]]);
    let axial = rel.iter().map(|p| force[2] / count + ab[0] * p[1] + ab[1] * p[0]).collect();
    // The polar moment is a spread of lengths squared: bolts that differ by the rounding of their
    // coordinates (an ulp of the first bolt's, or of 1 mm for a group at the origin) have none.
    // The floor is `GROUP_TOL` of that length, squared, for each bolt.
    let scale = first[0].abs().max(first[1].abs()).max(1.0);
    let polar = sxx + syy;
    let spread = polar > (GROUP_TOL * scale) * (GROUP_TOL * scale) * count;
    let torsion_carried = spread || mc[2].abs() <= 1e-9 * (moment[2].abs() + 1e-30);
    let twist = if spread { mc[2] / polar } else { 0.0 };
    let shear = rel.iter().map(|p| [force[0] / count - twist * p[1], force[1] / count + twist * p[0]]).collect();
    BoltForces { axial, shear, bending_carried, torsion_carried }
}

/// The size of a bolt's shear `(x, y)`.
pub fn shear_size(shear: [f64; 2]) -> f64 {
    shear[0].det_hypot(shear[1])
}
