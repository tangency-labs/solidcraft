//! Certified meetings of two quadrics and a plane, including a family of edge sections.
//!
//! Not upstream. Krawczyk's operator (Krawczyk 1969; Moore 1977) proves a displacement
//! `d` with `Q_a(p + d) = Q_b(p + d) = 0` and `n.d = h`. On an edge, `p` and `n` are
//! the old point and tangent over an entire parameter piece, and `h = 0`. At a corner
//! they are the vertex and the third face's normal, with `h = n.(origin - p)`; where the
//! third face is curved too, its equation `Q_c(p + d) = 0` takes the plane's place.
//! Newton supplies only the centre: acceptance is strict interval inclusion, for every
//! section in the piece, followed by both cones' nappe checks. A tangent, separated or
//! otherwise unproved meeting is refused. No recursion; the shared solvers have fixed caps.

use super::crossing::{crossing_near, Sense};
use super::{mean_value, round_up, Di, Dv, Implicit, Ivl, Kernel, Result, Vec3, LOCAL_OP};
use crate::geom::expansion as exact;
use crate::geom::krawczyk::{inverse_of_columns3, krawczyk, newton};

type I3 = [Ivl; 3];

fn values(x: Dv) -> I3 {
    [x.x.v, x.y.v, x.z.v]
}

fn enclosed(x: I3) -> Dv {
    let [x, y, z] = x.map(|v| Di {
        v,
        d: Ivl::from(0.0),
    });
    Dv { x, y, z }
}

/// `1 - axis.axis` (that is, `−δ` for `|axis|² = 1 + δ`), without losing its small value to the rounding of a unit norm.
/// Exact products are accumulated as an expansion; out-of-range products retain their
/// rounded enclosure. Zero is kept exact, including cardinal axes.
pub(super) fn norm_defect(axis: Vec3) -> Option<Ivl> {
    let mut expansion = vec![1.0];
    let mut remainder = None;
    for a in [axis.x, axis.y, axis.z] {
        if !a.is_finite() {
            return None;
        }
        if let Some(product) = exact::product(a, a) {
            expansion = exact::sub(&expansion, &product);
        } else {
            let squared = Ivl::from(a) * Ivl::from(a);
            remainder = Some(remainder.unwrap_or_else(|| Ivl::from(0.0)) - squared);
        }
    }
    let mut terms = expansion.into_iter().filter(|&v| v != 0.0);
    let first = terms.next().map_or_else(|| Ivl::from(0.0), Ivl::from);
    let defect = terms.fold(first, |sum, v| sum + Ivl::from(v));
    let defect = remainder.map_or(defect, |r| defect + r);
    defect.is_finite().then_some(defect)
}

/// The polynomial used by `implicit::lies_on`, its exact gradient, and the cone radius (1 for
/// a sphere or a torus, which have no nappe to keep).
/// The cone is `v.v - z² - (r + tz)²`: this does not assume that a stored unit axis has
/// exactly unit squared length. All arithmetic, including its parameter derivative, is
/// rounded outward.
fn evaluate(q: &Implicit, x: Dv) -> Option<(Di, Dv, Di)> {
    let two = Di::constant(2.0);
    match *q {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let v = x.sub(Dv::constant(origin));
            let a = Dv::constant(axis);
            let z = v.dot(a);
            let t = Di::constant(tan_angle);
            let r = Di::constant(radius) + t * z;
            let pv = v.sub(a.scale(z));
            // Algebraically v.v - z², even when axis.axis is only nearly 1.
            // The projected form avoids subtracting two large axial squares. For an
            // exactly unit axis these are the previous net solver's operations, bit for bit.
            let defect = norm_defect(axis)?;
            let base = pv.dot(pv) - r * r;
            let f = if defect.lo == 0.0 && defect.hi == 0.0 {
                base
            } else {
                base + Di {
                    v: defect,
                    d: Ivl::from(0.0),
                } * z
                    * z
            };
            Some((f, pv.scale(two).sub(a.scale(two * r * t)), r))
        }
        Implicit::Sphere { centre, radius } => {
            let v = x.sub(Dv::constant(centre));
            let r = Di::constant(radius);
            Some((v.dot(v) - r * r, v.scale(two), Di::constant(1.0)))
        }
        // `(|v|² + R² − r²)² − 4R² (|v|² − (v·a)²)`, as `implicit::lies_on` proves it
        Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            let v = x.sub(Dv::constant(centre));
            let a = Dv::constant(axis);
            let along = v.dot(a);
            // products of the radii round: taken as intervals, not as rounded points
            let (major, minor) = (Di::constant(major), Di::constant(minor));
            let g = v.dot(v) + (major * major - minor * minor);
            let rr4 = two * two * major * major;
            let radial = v.sub(a.scale(along));
            let f = g * g - rr4 * (v.dot(v) - along * along);
            let gradient = v.scale(two * two * g).sub(radial.scale(two * rr4));
            Some((f, gradient, Di::constant(1.0)))
        }
        Implicit::Plane { .. } => None,
    }
}

/// [`evaluate`], and for a plane its height `n.(x − o)` over it with its normal as stored
/// (not unit: the height is zero on the plane whatever its length), for [`meet`]'s
/// equations: a plane beside a torus, or with one at a corner, is met as a quadric is.
fn evaluate_or_plane(q: &Implicit, x: Dv) -> Option<(Di, Dv, Di)> {
    match *q {
        Implicit::Plane { origin, normal } => {
            let n = Dv::constant(normal);
            Some((x.sub(Dv::constant(origin)).dot(n), n, Di::constant(1.0)))
        }
        _ => evaluate(q, x),
    }
}

/// The shared interval value and gradient of a cone, cylinder or sphere.
pub(super) fn value_and_gradient(q: &Implicit, x: I3) -> Option<(Ivl, I3)> {
    evaluate(q, enclosed(x)).map(|(f, g, _)| (f.v, values(g)))
}

/// The gradient of the implicit function of a cone, cylinder or sphere at `x`, with its rate
/// (not unit); `None` for any other kind.
pub(super) fn gradient(q: &Implicit, x: Dv) -> Option<Dv> {
    evaluate(q, x).map(|(_, g, _)| g)
}

/// The value and the gradient (a plane's stored normal) of `q`'s implicit function at `p`, in
/// plain arithmetic: they choose a meeting, never prove one.
pub(super) fn value_and_normal(q: &Implicit, p: Vec3) -> Option<(f64, Vec3)> {
    let (f, g, _) = evaluate_or_plane(q, Dv::constant(p))?;
    Some((f.v.mid(), Vec3::new(g.x.v.mid(), g.y.v.mid(), g.z.v.mid())))
}

/// Whether every point of `x` is on the quadric's own nappe where it is on its implicit
/// equation: a cone's radius `r + t z` there proved non-negative (the equation holds the
/// other nappe too), as [`meet`] asks of its roots; a sphere's always.
pub(super) fn on_nappe(q: &Implicit, x: I3) -> bool {
    evaluate(q, enclosed(x)).is_some_and(|(_, _, r)| r.v.lo >= 0.0)
}

/// The radical plane of two cylinders on one axis direction: where their implicit
/// functions are equal. For the axis `a` (the second's the same, or its exact negation)
/// and `P v = v − a (a·v)`, each cylinder is `|P (x − o)|² − r² = 0`, and `|P v|² =
/// v·v − (2 − a·a)(a·v)²` has the same quadratic part for both, so their difference is
/// affine: `2 (x − o₁)·n − (r₁² − r₂² + |P w|²)` with `w = o₂ − o₁` and
/// `n = w − (2 − a·a) a (a·w)`. The cylinders meet exactly where the first meets this plane,
/// so their meeting with a third plane, or in an edge's normal section, is a plane's with a
/// quadric ([`super::line_with_quadric`], [`super::trace_quadric_piece`]): in closed form, a
/// tangent meeting (a round tangent to a bore) included, which Krawczyk's operator cannot
/// prove (the two gradients are parallel there). The normal and the height are enclosed
/// in rounded interval arithmetic, so the plane is the exact one.
///
/// A cone and a cylinder on one axis line (a countersink's cone and the hole or the well
/// beside it) meet on a plane too, square to the axis. With `v = x − o₁` from the cone's
/// origin and `z = a·v`, both functions are `v·v − z² − ρ(z)²` (the cone's `ρ = r₁ + t z`,
/// the cylinder's `ρ = r₂` about `o₂`), and their difference is
/// `−(r₁ + t z)² + r₂² + 2 v·n − w·n` with `w = o₂ − o₁` and `n = w − a (a·w)`. Where `n` is
/// zero exactly (the cylinder's origin on the cone's axis line, shown in error-free
/// arithmetic, [`on_one_line`]), it is
/// `r₂² − (r₁ + t z)²`, zero on the two planes `r₁ + t z = ±r₂`; the cone's own nappe
/// (`r₁ + t z ≥ 0`) is on `t a·(x − o₁) = r₂ − r₁` alone, a circle of radius `r₂` on the
/// cylinder, wherever the cone's apex lies. So the meeting is the cylinder's with that plane
/// ([`Radical::quadric`]), in closed form; Newton started at the old edge would converge on
/// the other nappe once the moved cone's apex passed the edge.
///
/// Two cones with equal absolute slopes also have the same quadratic part. Express
/// the second slope `s` along the first axis, set `w = o₂ − o₁`, `z = a·w`,
/// `R = r₂ − s z`. Subtracting their polynomials cancels the quadratic terms:
/// `n = w − a z + a (s R − t r₁)`, `h = (r₁² + w·w − z² − R²)/2`.
/// Every meeting is on this plane and the first cone. The latter can include points
/// on the second cone's other nappe; retaining them only enlarges the reach bound.
/// In particular this bounds tangent generators of opposite-slope drafted rounds,
/// where the two-equation Jacobian is singular.
///
/// Two cylinders whose stored axes differ, but only within the rounding of a unit vector
/// ([`within_rounding`]), have their plane built on the first axis: it holds the meeting
/// only with an allowance for the difference, bounded near the points it is used at
/// ([`Radical::allowance`]).
///
/// A cone and a cylinder whose axis lines are one only within rounding ([`near_one_line`]: a
/// countersink and its hole after a boolean, each axis computed on its own) have the plane of
/// the exact pair, with an allowance in the same way.
///
/// Not for cones with unequal absolute slopes, a cone and a cylinder whose axis lines are
/// farther from one, a cylinder's radius below zero (or a cone's cylinder at radius zero), two
/// cones whose axes differ in any bit, or two cylinders' axes that differ by more than
/// rounding: [`meet`] decides those.
#[derive(Clone, Copy)]
pub(super) struct Radical {
    origin: Vec3,
    normal: Dv,
    height: Di,
    /// The quadric the plane meets where the two do: the first of two cylinders, the
    /// cylinder of a cone and a cylinder.
    on: Implicit,
    /// Whether the two quadrics are proved to cross at an angle wherever they meet on the
    /// plane ([`Radical::crosses`]).
    crossing: bool,
    /// Axes (or a cone's and a cylinder's axis lines) that agree within rounding, not exactly.
    skew: Option<Skew>,
}

/// The axes of two cylinders whose radical plane was built on the first's
/// ([`Radical::allowance`]): the first axis, the second in the first's sense, and the
/// second cylinder's origin. For a cone and a cylinder the first is the cone's, and
/// `cylinder` the cylinder's radius.
#[derive(Clone, Copy)]
struct Skew {
    first: Vec3,
    second: Vec3,
    origin: Vec3,
    cylinder: Option<f64>,
}

/// `b` in the sense of `a` (`b` or `−b`, negated exactly) where the two stored axes agree
/// within the rounding of a unit vector: every component within `64 ε` (`ε` the machine
/// epsilon) of `a`'s. A unit axis computed in a few rounded operations is off by a few ulps
/// in each component (a face's and its offset's, or two faces' about one axis), one read off
/// a face's points by more: the rounded walls of a groove cut with a joined body were 15 `ε`
/// apart. `64 ε` (1.4e-14) is that rounding of the stored vectors, not a geometric tolerance:
/// an axis tilted by 1e-13 or 1e-9 is never taken, and the difference that is taken is carried
/// into the plane as a certified bound ([`Radical::allowance`]).
fn within_rounding(a: Vec3, b: Vec3) -> Option<Vec3> {
    const ROUNDING: f64 = 64.0 * f64::EPSILON;
    let close = |c: Vec3| {
        (a.x - c.x).abs() <= ROUNDING
            && (a.y - c.y).abs() <= ROUNDING
            && (a.z - c.z).abs() <= ROUNDING
    };
    [b, -b].into_iter().find(|&c| close(c))
}

impl Radical {
    /// The radical plane of `a` and `b` (`None` for any other pair, above).
    pub fn of(a: &Implicit, b: &Implicit) -> Option<Self> {
        let (
            Implicit::Cone {
                origin: oa,
                axis: aa,
                radius: ra,
                tan_angle: ta,
            },
            Implicit::Cone {
                origin: ob,
                axis: ab,
                radius: rb,
                tan_angle: tb,
            },
        ) = (*a, *b)
        else {
            return None;
        };
        // a cone and a cylinder: the plane is built on the cone's own axis, the cylinder's may
        // be the opposite sense
        match (ta == 0.0, tb == 0.0) {
            (false, true) => return Self::cone_and_cylinder(oa, aa, ra, ta, *b),
            (true, false) => return Self::cone_and_cylinder(ob, ab, rb, tb, *a),
            _ => {}
        }
        // the same stored axis line direction, exactly; or, for two cylinders, within the
        // rounding of a unit vector, the difference allowed for where the plane is used
        let skew = if ab == aa || ab == -aa {
            None
        } else {
            if ta != 0.0 {
                return None;
            }
            Some(Skew {
                first: aa,
                second: within_rounding(aa, ab)?,
                origin: ob,
                cylinder: None,
            })
        };
        let axis = Dv::constant(aa);
        let w = Dv::constant(ob).sub(Dv::constant(oa));
        let z = w.dot(axis);
        let pw = w.sub(axis.scale(z));
        if ta == 0.0 {
            // two cylinders
            if !(ra >= 0.0 && rb >= 0.0) {
                return None;
            }
            let k = Di::constant(2.0) - axis.dot(axis);
            let (ra, rb) = (Di::constant(ra), Di::constant(rb));
            Some(Self {
                origin: oa,
                normal: w.sub(axis.scale(k * z)),
                height: (ra * ra - rb * rb + pw.dot(pw)) * Di::constant(0.5),
                on: *a,
                crossing: false,
                skew,
            })
        } else {
            let tb = if ab == aa { tb } else { -tb };
            if !(ta == tb || ta == -tb) {
                return None;
            }
            let (ra, rb, ta, tb) = (
                Di::constant(ra),
                Di::constant(rb),
                Di::constant(ta),
                Di::constant(tb),
            );
            let r = rb - tb * z;
            Some(Self {
                origin: oa,
                normal: w.sub(axis.scale(z)).add(axis.scale(tb * r - ta * ra)),
                height: (ra * ra + w.dot(w) - z * z - r * r) * Di::constant(0.5),
                on: *a,
                crossing: false,
                skew: None,
            })
        }
    }

    /// [`Radical::of`] a cone `(o, a, r1, t)` and the cylinder `cylinder`, whose axis lines are
    /// one exactly ([`on_one_line`]) or within rounding ([`near_one_line`]).
    fn cone_and_cylinder(o: Vec3, a: Vec3, r1: f64, t: f64, cylinder: Implicit) -> Option<Self> {
        let Implicit::Cone {
            origin: o2,
            axis: b,
            radius: r2,
            ..
        } = cylinder
        else {
            return None;
        };
        if r2 <= 0.0 || r2.is_nan() {
            return None;
        }
        let skew = if (b == a || b == -a) && on_one_line(o, o2, a) {
            None
        } else {
            let second = near_one_line(o, a, o2, b, r2)?;
            Some(Skew {
                first: a,
                second,
                origin: o2,
                cylinder: Some(r2),
            })
        };
        Some(Self {
            origin: o,
            normal: Dv::constant(a).scale(Di::constant(t)),
            height: Di::constant(r2) - Di::constant(r1),
            on: cylinder,
            crossing: false,
            skew,
        })
    }

    /// The radical planes of `a` and `b`, on each of which they meet where its quadric
    /// ([`Radical::quadric`]) meets it: [`Radical::of`]'s one, or the two of a sphere and a
    /// cylinder whose axis line holds the sphere's centre ([`Radical::sphere_and_cylinder`]).
    /// `kept`: whether both surfaces stay, so that a tangent meeting is their own edge.
    /// `None` for any other pair, or where the meeting is not decided.
    pub fn planes(a: &Implicit, b: &Implicit, kept: bool) -> Option<Vec<Self>> {
        if let Some(one) = Self::of(a, b) {
            return Some(vec![one]);
        }
        match (a, b) {
            (Implicit::Cone { .. }, Implicit::Sphere { .. }) => {
                Self::sphere_and_cylinder(a, b, kept)
            }
            (Implicit::Sphere { .. }, Implicit::Cone { .. }) => {
                Self::sphere_and_cylinder(b, a, kept)
            }
            _ => None,
        }
    }

    /// Whether `a` and `b` are a sphere and a cylinder tangent along one circle exactly: equal
    /// radii, the centre on the axis line ([`Radical::sphere_and_cylinder`]'s one plane).
    pub fn touching(a: &Implicit, b: &Implicit) -> bool {
        let pair = match (a, b) {
            (Implicit::Cone { .. }, Implicit::Sphere { .. }) => {
                Self::sphere_and_cylinder(a, b, true)
            }
            (Implicit::Sphere { .. }, Implicit::Cone { .. }) => {
                Self::sphere_and_cylinder(b, a, true)
            }
            _ => None,
        };
        pair.is_some_and(|planes| planes.len() == 1)
    }

    /// The radical planes of the cylinder `cylinder` (origin `o`, an axis `a` of unit length
    /// exactly, radius `r_c`) and the sphere `sphere` (centre `c`, radius `r_s`) whose centre
    /// is on the cylinder's axis line, shown in error-free arithmetic ([`on_one_line`]): with
    /// `v = x − o`, `z = a·v` and `m = a·(c − o)`, so that `c − o = m a`, the sphere is
    /// `v·v − 2 m z + m² − r_s²` and the cylinder `v·v − z² − r_c²`; their difference
    /// `(z − m)² − (r_s² − r_c²)` is zero on the two planes `z = m ± √(r_s² − r_c²)` square to
    /// the axis, the two circles where they meet. In closed form, so a meeting near a
    /// tangent one (a ball end moved off the pin it is tangent to) is decided, which Krawczyk's
    /// operator cannot do (the two gradients are parallel there). `r_s² − r_c²` is zero
    /// exactly for equal radii, enclosed otherwise.
    ///
    /// Two planes where `r_s² − r_c²` is certified positive. Where it is zero (the sphere
    /// tangent to the cylinder along the circle `z = m`), the one plane `z = m` only if both
    /// surfaces stay (`kept`), the meeting their edge as it stands; a moved one tangent to a
    /// kept one is not decided here (`None`), nor are two surfaces with no common point or a
    /// difference not certified apart from zero. Nor is an axis not of unit length exactly:
    /// the cylinder's polynomial is then not the one [`super::along_line`] takes.
    fn sphere_and_cylinder(
        cylinder: &Implicit,
        sphere: &Implicit,
        kept: bool,
    ) -> Option<Vec<Self>> {
        let Implicit::Cone {
            origin,
            axis,
            radius: rc,
            tan_angle,
        } = *cylinder
        else {
            return None;
        };
        let Implicit::Sphere { centre, radius: rs } = *sphere else {
            return None;
        };
        let unit = norm_defect(axis).is_some_and(|d| d.lo == 0.0 && d.hi == 0.0);
        if !(tan_angle == 0.0 && rc > 0.0 && rs > 0.0 && unit && on_one_line(origin, centre, axis))
        {
            return None;
        }
        let normal = Dv::constant(axis);
        let m = Dv::constant(centre).sub(Dv::constant(origin)).dot(normal);
        let plane = |height: Di, crossing: bool| Self {
            origin,
            normal,
            height,
            on: *cylinder,
            crossing,
            skew: None,
        };
        if rs == rc {
            return kept.then(|| vec![plane(m, false)]);
        }
        let (rs, rc) = (Di::constant(rs), Di::constant(rc));
        let gap = (rs - rc) * (rs + rc);
        if gap.v.lo <= 0.0 || !gap.v.lo.is_finite() {
            return None;
        }
        let half = gap.sqrt();
        Some(vec![plane(m - half, true), plane(m + half, true)])
    }

    /// (solidcraft#35366: two ribs with round tops that cross) The two planes that hold the meeting
    /// of two cylinders of one radius whose axis lines meet, where the radii are equal and the
    /// lines meet only to rounding: each plane as a slab, its height an interval, so that every
    /// common point of the two cylinders is in one slab or the other. `None` for any other pair,
    /// and where the slabs come out thicker than `tolerance`.
    ///
    /// For exactly equal radii `r` and unit axes `a₁`, `a₂` through one point `c`, with
    /// `v = x − c`: `|v|² − (a₁·v)² = r² = |v|² − (a₂·v)²` gives
    /// `((a₁ − a₂)·v) ((a₁ + a₂)·v) = 0`, the two planes through `c` across `a₁ ∓ a₂`, each
    /// cutting either cylinder in the same ellipse. Two full rounds drafted apart are never
    /// that exactly: their radii come out a rounding apart, their axes pass a rounding from
    /// each other, and an axis is of unit length only to rounding, so no exact test finds
    /// them, and their true meeting is a quartic within a hair of the two ellipses that
    /// [`meet`] cannot follow (where a section holds no meeting it proves nothing, and at the
    /// ellipses' crossing the two gradients are parallel).
    ///
    /// The slabs are proved for the polynomial `evaluate` and [`super::along_line`] take for a
    /// cylinder, `Qᵢ = uᵢ·uᵢ − (aᵢ·uᵢ)² − rᵢ²` with `uᵢ = x − oᵢ`: the one the traces solve. For
    /// an axis off unit length it is not the projected form `|uᵢ − aᵢ (aᵢ·uᵢ)|² − rᵢ²`: the two
    /// differ by `δᵢ (aᵢ·uᵢ)²`, `δᵢ = 1 − aᵢ·aᵢ`, which grows with the square of the distance
    /// along the axis from the stored origin (a radius changed by `δ z² / 2r`).
    ///
    /// Take any point `c` (here the middle of the axis lines' nearest points, in floating
    /// point: the proof holds for any `c`, a poor one only widens the slabs), `dᵢ = c − oᵢ`,
    /// `eᵢ = dᵢ − aᵢ (aᵢ·dᵢ)` (how far `c` is off axis `i`, and `δᵢ (aᵢ·dᵢ)` along it) and
    /// `gᵢ = dᵢ·dᵢ − (aᵢ·dᵢ)² = |eᵢ|² + δᵢ (aᵢ·dᵢ)²`. With `v = x − c`, exactly,
    /// `Qᵢ = v·v − (aᵢ·v)² + 2 v·eᵢ + gᵢ − rᵢ²`, and at a common point (`Q₁ = Q₂ = 0`) the
    /// difference and the sum of the two are
    ///
    /// ```text
    /// (a₁·v)² − (a₂·v)² = E,    E = 2 v·(e₁ − e₂) + g₁ − g₂ − (r₁² − r₂²),
    /// 2 v·v − (a₁·v)² − (a₂·v)² = r₁² + r₂² − g₁ − g₂ − 2 v·(e₁ + e₂).
    /// ```
    ///
    /// The second keeps every common point near `c`. `(a₁·v)² + (a₂·v)² ≤ λ |v|²` for
    /// `λ = max(a₁·a₁, a₂·a₂) + |a₁·a₂|` (the largest row sum of the axes' Gram matrix, which
    /// bounds its largest eigenvalue), so with `μ = 2 − λ` proved positive (axes near parallel
    /// give none), `μ |v|² ≤ R + 2 ε |v|` for `R ≥ r₁² + r₂² − g₁ − g₂` and `ε ≥ |e₁ + e₂|`:
    /// `|v| ≤ L = (ε + √(ε² + μ R)) / μ`. Then `|E| ≤ 2 L |e₁ − e₂| + |g₁ − g₂ − (r₁² − r₂²)|
    /// = E⁺`. The left side of the first is `(n₋·v) (n₊·v)` with `n∓ = a₁ ∓ a₂`, and a product
    /// no larger than `E⁺` has a factor no larger than `s = √E⁺`: every common point has
    /// `|n₋·(x − c)| ≤ s` or `|n₊·(x − c)| ≤ s`. `L`, `E⁺`, `s` and the normals are enclosed in
    /// rounded interval arithmetic, `gᵢ` in its second form (the first cancels two squares of
    /// the origin's distance); the height of each plane over `c` is the interval `[−s, s]`, as
    /// a skewed plane's is widened by its allowance ([`Radical::widened`]).
    ///
    /// So the two cylinders meet only where the first meets one of the slabs, and the meeting
    /// in an edge's normal section is among those of the slab's traces with that cylinder:
    /// [`super::trace_quadric_piece`] takes an enclosed height as it stands, so its roots
    /// hold every common point of the section in that slab. The reading of two planes is
    /// [`super::radical_piece`]'s: either may hold the edge that is built, so the larger of
    /// the two nearest meetings bounds the reach; a section neither slab's trace meets the
    /// cylinder in holds no common point.
    ///
    /// The slabs are kept only where each is within `tolerance` of its middle plane
    /// (`s ≤ tolerance |n∓|`): cylinders of unequal radii, on axes that pass each other or
    /// near parallel (`|n₋|` or `|n₊|` small), or with an axis off unit length and its origin
    /// far from the crossing (`gᵢ` large) are not two planes' to that, and [`meet`] decides
    /// them as before.
    pub fn crossing_cylinders(a: &Implicit, b: &Implicit, tolerance: f64) -> Option<Vec<Self>> {
        let (
            Implicit::Cone {
                origin: oa,
                axis: aa,
                radius: ra,
                tan_angle: ta,
            },
            Implicit::Cone {
                origin: ob,
                axis: ab,
                radius: rb,
                tan_angle: tb,
            },
        ) = (*a, *b)
        else {
            return None;
        };
        let sized = |x: f64| x > 0.0 && x.is_finite();
        if !(ta == 0.0 && tb == 0.0 && sized(ra) && sized(rb) && sized(tolerance)) {
            return None;
        }
        let centre = between_lines(oa, aa, ob, ab)?;
        let (va, vb) = (Dv::constant(aa), Dv::constant(ab));
        // `e = d − a (a·d)` and `g = |e|² + δ (a·d)²` of one cylinder, `d = c − o`
        let off = |origin: Vec3, axis: Dv, defect: Ivl| {
            let from = Dv::constant(centre).sub(Dv::constant(origin));
            let along = from.dot(axis);
            let across = from.sub(axis.scale(along));
            let level = across.dot(across).v + defect * along.v.square();
            (values(across), level)
        };
        let (ea, ga) = off(oa, va, norm_defect(aa)?);
        let (eb, gb) = off(ob, vb, norm_defect(ab)?);
        let length = |v: I3| (v[0].square() + v[1].square() + v[2].square()).sqrt().hi;
        let sum = length([ea[0] + eb[0], ea[1] + eb[1], ea[2] + eb[2]]);
        let difference = length([ea[0] - eb[0], ea[1] - eb[1], ea[2] - eb[2]]);
        let (ra, rb) = (Ivl::from(ra), Ivl::from(rb));
        // every common point is within `far` of `c`: `μ |v|² ≤ R + 2 ε |v|`
        let longest = Ivl::from(va.dot(va).v.hi.max(vb.dot(vb).v.hi));
        let mu = Ivl::from(2.0) - (longest + Ivl::from(va.dot(vb).v.mag()));
        let room = (ra.square() + rb.square() - ga - gb).hi.max(0.0);
        if !(mu.is_positive() && sum.is_finite() && difference.is_finite() && room.is_finite()) {
            return None;
        }
        let (eps, room) = (Ivl::from(sum), Ivl::from(room));
        let far = ((eps + (eps.square() + mu * room).sqrt()) / mu).hi;
        if !far.is_finite() {
            return None;
        }
        let radii = (ra - rb) * (ra + rb);
        let most = Ivl::from(2.0) * Ivl::from(far) * Ivl::from(difference)
            + Ivl::from((ga - gb - radii).mag());
        if !(most.hi.is_finite() && most.hi >= 0.0) {
            return None;
        }
        let half = round_up(Ivl::from(most.hi).sqrt().hi);
        if !half.is_finite() {
            return None;
        }
        let height = Di {
            v: Ivl::new(-half, half),
            d: Ivl::from(0.0),
        };
        let within = Ivl::from(tolerance).square();
        let plane = |normal: Dv| {
            // no thicker than the tolerance: `s² ≤ tolerance² |n|²` (`s` is `half`), certified
            let thin = Ivl::from(half).square().hi <= (within * normal.dot(normal).v).lo;
            thin.then_some(Self {
                origin: centre,
                normal,
                height,
                on: *a,
                crossing: false,
                skew: None,
            })
        };
        Some(vec![plane(va.sub(vb))?, plane(va.add(vb))?])
    }

    /// Whether the two quadrics are proved to cross at an angle wherever they meet on this
    /// plane, whatever the enclosures of one edge piece decide: a sphere and a cylinder on
    /// two circles apart, where the sphere's normal leans `√(r_s² − r_c²) / r_s` along the
    /// axis off the cylinder's, which has none ([`Radical::sphere_and_cylinder`]). `false`
    /// where that is not shown here (the pieces decide). The reach marks such an edge
    /// crossing only where the two faces were tangent along their axis circle exactly
    /// ([`Radical::touching`]).
    pub fn crosses(&self) -> bool {
        self.crossing
    }

    /// The plane's normal, in plain arithmetic.
    pub fn normal(&self) -> Vec3 {
        let n = self.normal;
        Vec3::new(n.x.v.mid(), n.y.v.mid(), n.z.v.mid())
    }

    /// The plane's normal and its height `n·(x − p)` over `p`.
    pub fn over(&self, p: Dv) -> (Dv, Di) {
        let height = self.height - p.sub(Dv::constant(self.origin)).dot(self.normal);
        (self.normal, height)
    }

    /// Whether the two axes (or a cone's and a cylinder's axis lines) agree only within
    /// rounding: the plane holds their meeting only with [`Radical::allowance`].
    pub fn is_skewed(&self) -> bool {
        self.skew.is_some()
    }

    /// [`Radical::over`] with the height widened by `half` either way.
    pub fn widened(&self, p: Dv, half: f64) -> (Dv, Di) {
        let (normal, height) = self.over(p);
        if half == 0.0 {
            return (normal, height);
        }
        let allowance = Di {
            v: Ivl::new(-half, half),
            d: Ivl::from(0.0),
        };
        (normal, height + allowance)
    }

    /// How far the height of a skewed plane ([`Radical::is_skewed`]) must be widened either
    /// way ([`Radical::widened`]) to hold every meeting within `reach` of every point of `p`;
    /// zero for any other plane. The plane was built on the first axis `a` for both
    /// cylinders; the second's own function, on its axis `b`, differs from that by
    /// `e = k_a (a·v)² − k_b (b·v)² = k_a ((a − b)·v)((a + b)·v) + (b·b − a·a)(b·v)²`, with
    /// `v = x − o₂` and `k_q = 2 − q·q` (the projection's form, [`Radical`]). Where both
    /// cylinders vanish the plane's function is then `e`, so the meeting lies on
    /// `n·(x − o₁) = h + e/2`. `e` is enclosed in rounded interval arithmetic over the box
    /// `p ± reach` (the factored form keeps it of the size of the axes' difference), so the
    /// widened plane holds every meeting within `reach` of `p`; a meeting farther is not
    /// covered, and the caller keeps a bound only where it stays within `reach`. `None`
    /// where the allowance is not finite.
    ///
    /// For a cone `(o₁, a, r₁, t)` and a cylinder `(o₂, b, r₂)`, with `v = x − o₁`,
    /// `u = x − o₂`, a point of both on the cone's own nappe has `r₁ + t a·v = D₁` and
    /// `D₂ = r₂`, for `D₁² = v·v − (a·v)²` and `D₂² = u·u − (b·u)²`. So
    /// `t a·v = r₂ − r₁ + (D₁ − D₂)`: the plane's height is off by `D₁ − D₂ =
    /// (D₁² − D₂²)/(D₁ + D₂)`, at most `|D₁² − D₂²|/r₂` as `D₁ >= 0`. By Lagrange's identity
    /// `D₁² = |a × v|² + (1 − a·a) v·v`, and the same for `D₂`, so
    /// `D₁² − D₂² = (a × v − b × u)·(a × v + b × u) + (1 − a·a) v·v − (1 − b·b) u·u`, where
    /// `a × v − b × u = (a − b) × v + b × (o₂ − o₁)` keeps it of the size of the difference.
    pub fn allowance(&self, p: Dv, reach: f64) -> Option<f64> {
        let Some(skew) = self.skew else {
            return Some(0.0);
        };
        if !(reach >= 0.0 && reach.is_finite()) {
            return None;
        }
        let i = Ivl::from;
        let of = |x: Vec3| [i(x.x), i(x.y), i(x.z)];
        let dot = |a: I3, b: I3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let around = Ivl::new(-reach, reach);
        let [px, py, pz] = values(p);
        let o = skew.origin;
        let v = [
            px - i(o.x) + around,
            py - i(o.y) + around,
            pz - i(o.z) + around,
        ];
        let (a, b) = (of(skew.first), of(skew.second));
        let difference = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        if let Some(radius) = skew.cylinder {
            let c = self.origin;
            let u = v;
            let w = [i(o.x) - i(c.x), i(o.y) - i(c.y), i(o.z) - i(c.z)];
            let v = [
                px - i(c.x) + around,
                py - i(c.y) + around,
                pz - i(c.z) + around,
            ];
            let add = |x: I3, y: I3| [x[0] + y[0], x[1] + y[1], x[2] + y[2]];
            let less = add(cross(difference, v), cross(b, w));
            let sum = add(cross(a, v), cross(b, u));
            let e = dot(less, sum) + (i(1.0) - dot(a, a)) * dot(v, v)
                - (i(1.0) - dot(b, b)) * dot(u, u);
            let half = (i(e.mag()) / i(radius)).hi;
            return half.is_finite().then_some(half);
        }
        let sum = [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
        let ka = i(2.0) - dot(a, a);
        let bv = dot(b, v);
        let e = ka * dot(difference, v) * dot(sum, v) + (dot(b, b) - dot(a, a)) * bv * bv;
        let half = (Ivl::from(e.mag()) * i(0.5)).hi;
        half.is_finite().then_some(half)
    }

    /// The quadric whose meeting with the plane is the two quadrics' meeting.
    pub fn quadric(&self) -> &Implicit {
        &self.on
    }
}

fn cross(a: I3, b: I3) -> I3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `b` in the sense of `a` where the lines through `oa` along `a` and through `ob` along `b`
/// are meant as one, computed apart: `ob` within a billionth of `radius` of the first line, and
/// the axes within a billionth of each other. A frame found from points of a face far from the
/// origin is off by their rounding over the face's size, so more than a unit vector's own
/// ([`within_rounding`]). How far off the lines are is carried into the plane as a certified
/// bound ([`Radical::allowance`]), so this only keeps that bound far below any modelling
/// tolerance; it proves nothing itself.
pub(super) fn near_one_line(oa: Vec3, a: Vec3, ob: Vec3, b: Vec3, radius: f64) -> Option<Vec3> {
    const NEAR: f64 = 1e-9;
    let i = Ivl::from;
    let of = |x: Vec3| [i(x.x), i(x.y), i(x.z)];
    let less = |x: Vec3, y: Vec3| [i(x.x) - i(y.x), i(x.y) - i(y.y), i(x.z) - i(y.z)];
    let length = |v: I3| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().hi;
    let near = length(cross(of(a), less(ob, oa))) <= NEAR * radius;
    [b, -b]
        .into_iter()
        .find(|&c| near && length(less(a, c)) <= NEAR)
}

/// The middle of the points of the lines `(oa, a)` and `(ob, b)` nearest each other, in
/// floating point (a place to measure from, not a proved point: [`Radical::crossing_cylinders`]).
/// `None` for parallel lines, a direction of no length or a number not finite.
fn between_lines(oa: Vec3, a: Vec3, ob: Vec3, b: Vec3) -> Option<Vec3> {
    let gap = oa - ob;
    let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
    let (ga, gb) = (a.dot(gap), b.dot(gap));
    let det = aa * bb - ab * ab;
    if !(det > 0.0 && det.is_finite()) {
        return None;
    }
    // the parameters of the nearest points: `a·(gap + a ta − b tb) = 0`, and `b·` the same
    let (ta, tb) = ((ab * gb - bb * ga) / det, (aa * gb - ab * ga) / det);
    let middle = ((oa + a * ta) + (ob + b * tb)) * 0.5;
    (middle.x.is_finite() && middle.y.is_finite() && middle.z.is_finite()).then_some(middle)
}

/// Whether `n = w − a (a·w)`, `w = ob − oa`, is zero exactly: computed in error-free
/// arithmetic, so `false` where it is not, or where a product is out of the range that
/// arithmetic holds exactly (not shown zero). In rounded intervals the two terms of a
/// component along the axis are each enclosed apart and their difference never encloses
/// zero alone, even for origins on one line.
fn on_one_line(oa: Vec3, ob: Vec3, a: Vec3) -> bool {
    let w = [
        exact::sub(&[ob.x], &[oa.x]),
        exact::sub(&[ob.y], &[oa.y]),
        exact::sub(&[ob.z], &[oa.z]),
    ];
    let axis = [a.x, a.y, a.z];
    let along = w.iter().zip(axis).try_fold(Vec::new(), |sum, (wi, ai)| {
        Some(exact::add(&sum, &exact::scale(wi, ai)?))
    });
    let Some(along) = along else {
        return false;
    };
    w.iter().zip(axis).all(|(wi, ai)| {
        exact::scale(&along, ai).is_some_and(|part| exact::is_zero(&exact::sub(wi, &part)))
    })
}

/// (not in the fork, solidcraft#18252) How far from `p` two cones or cylinders whose axes are
/// parallel up to rounding, `a` and `b`, are proved to have no common point: `None` where that
/// is not shown, or for any other pair.
///
/// The proof works in a frame along an exactly unit direction `u` (`a`'s axis or `b`'s where
/// one is of unit length exactly, else the coordinate axis nearest `a`'s). Square to `u` at
/// height `z` (from `a`'s origin), each surface is within its tilt of a circle about its
/// origin's line along `u`: a point `x` of surface `q` (origin `o`, axis `a_q`, within `δ` of
/// `±u`, `|x − o| <= L`) has its own height `a_q·(x − o)` within `δ L` of `±u·(x − o)`, and
/// its distance from the line within `sqrt(δ L (2 + δ) L)` of `|r + t z_q|` (the implicit
/// surface's both nappes: `|x − o|² − z_q² = (r + t z_q)²`, and `|ρ − ρ'| <= sqrt(|ρ² − ρ'²|)`).
/// The two lines are `d`, the length of `o_b − o_a` square to `u`, apart; the circles share no
/// point where `d` exceeds the sum of the radii or is below their difference. Taken over a
/// whole band of heights in rounded interval arithmetic, that holds for every point of the
/// band near `p`, and a point within `h` of `p` is within `h` of `p`'s height. The band is
/// halved from the pair's own size (the lines' distance and the radii at `p`) until it holds,
/// up to 64 times: the largest such `h` is returned.
pub(super) fn apart_near(a: &Implicit, b: &Implicit, p: Vec3) -> Option<f64> {
    let (
        Implicit::Cone {
            origin: oa,
            axis: aa,
            radius: ra,
            tan_angle: ta,
        },
        Implicit::Cone {
            origin: ob,
            axis: ab,
            radius: rb,
            tan_angle: tb,
        },
    ) = (*a, *b)
    else {
        return None;
    };
    let unit = |x: Vec3| norm_defect(x).is_some_and(|d| d.lo == 0.0 && d.hi == 0.0);
    let nearest = if aa.x.abs() >= aa.y.abs() && aa.x.abs() >= aa.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if aa.y.abs() >= aa.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let u = [aa, ab, nearest].into_iter().find(|&x| unit(x))?;
    let i = Ivl::from;
    let of = |x: Vec3| [i(x.x), i(x.y), i(x.z)];
    let dot = |v: I3, w: I3| v[0] * w[0] + v[1] * w[1] + v[2] * w[2];
    let less = |v: I3, w: I3| [v[0] - w[0], v[1] - w[1], v[2] - w[2]];
    let length = |v: I3| dot(v, v).sqrt();
    let frame = of(u);
    let across = |v: I3| {
        let along = dot(v, frame);
        length(less(v, frame.map(|c| c * along)))
    };
    // a surface in the frame: its sense along `u`, its tilt from it, its origin's height and
    // how far its origin is from `p`
    let side = |o: Vec3, axis: Vec3| {
        let along = dot(of(axis), frame);
        let sense = if along.lo >= 0.0 { 1.0 } else { -1.0 };
        let tilt = length(less(of(axis), frame.map(|c| c * i(sense)))).hi;
        let height = dot(less(of(o), of(oa)), frame);
        let far = length(less(of(p), of(o))).hi;
        (sense, tilt, height, far)
    };
    let (sa, ea, ha, la) = side(oa, aa);
    let (sb, eb, hb, lb) = side(ob, ab);
    let d = across(less(of(ob), of(oa)));
    let zp = dot(less(of(p), of(oa)), frame);
    if !(d.is_finite() && zp.is_finite()) {
        return None;
    }
    // the distance from its line of surface `(r, t)` over the frame heights `z` within `h` of
    // `p`, its sense, tilt, origin height and distance from `p` as `side` gives them
    let radius = |r: f64, t: f64, (s, tilt, at, far): (f64, f64, Ivl, f64), z: Ivl, h: f64| {
        let reach = i(far) + i(h);
        let lean = i(tilt) * reach;
        let own = i(s) * (z - at) + Ivl::new(-lean.hi, lean.hi);
        let x = i(r) + i(t) * own;
        let x = if x.lo >= 0.0 {
            x
        } else if x.hi <= 0.0 {
            Ivl::new(-x.hi, -x.lo)
        } else {
            Ivl::new(0.0, x.mag())
        };
        let off = (lean * (i(2.0) + i(tilt)) * reach).sqrt().hi;
        Ivl::new((x - i(off)).lo.max(0.0), (x + i(off)).hi)
    };
    let radii = |z: Ivl, h: f64| {
        (
            radius(ra, ta, (sa, ea, ha, la), z, h),
            radius(rb, tb, (sb, eb, hb, lb), z, h),
        )
    };
    let apart = |h: f64| {
        let (x, y) = radii(zp + Ivl::new(-h, h), h);
        (x + y).hi < d.lo || (x - y).mig() > d.hi
    };
    let (x, y) = radii(zp, 0.0);
    let mut h = d.hi + x.hi + y.hi;
    for _ in 0..64 {
        if !(h.is_finite() && h > 0.0) {
            return None;
        }
        if apart(h) {
            return Some(h);
        }
        h *= 0.5;
    }
    None
}

/// (not in the fork, solidcraft#18252) How far from `p` the plane through `point` with normal
/// `normal` and the cone or cylinder `q`, whose axis is of unit length exactly
/// ([`norm_defect`] zero, as a cardinal axis), are proved to have no common point: `None`
/// where that is not shown, or for any other surface.
///
/// A point `x` of `q` (origin `o`, axis `a`) is `o + z a + ρ w` with `w` a unit vector square
/// to `a`, `z = a·(x − o)` and `ρ = |r + t z|` (the implicit surface's both nappes), so the
/// plane's function there, `n·(x − point)`, is `n·(o − point) + z n·a + ρ n·w`, and
/// `|n·w| <= |n − (n·a) a|`. A point within `h` of `p` has `z` within `h` of `a·(p − o)`
/// (`a` unit). Taken over that band of heights in rounded interval arithmetic, the function
/// excluding zero holds for every point of `q` within `h` of `p`. The band is halved from the
/// pair's own size (the plane's distance from `q`'s origin, the radius there and `p`'s
/// distance from it) until it holds, up to 64 times: the largest such `h` is returned.
pub(super) fn plane_apart_near(point: Vec3, normal: Vec3, q: &Implicit, p: Vec3) -> Option<f64> {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *q
    else {
        return None;
    };
    if !norm_defect(axis).is_some_and(|d| d.lo == 0.0 && d.hi == 0.0) {
        return None;
    }
    let i = Ivl::from;
    let of = |x: Vec3| [i(x.x), i(x.y), i(x.z)];
    let dot = |v: I3, w: I3| v[0] * w[0] + v[1] * w[1] + v[2] * w[2];
    let less = |v: I3, w: I3| [v[0] - w[0], v[1] - w[1], v[2] - w[2]];
    let length = |v: I3| dot(v, v).sqrt();
    let (n, a) = (of(normal), of(axis));
    let along = dot(n, a);
    let across = length(less(n, a.map(|c| c * along))).hi;
    let base = dot(n, less(of(origin), of(point)));
    let zp = dot(a, less(of(p), of(origin)));
    if !(base.is_finite() && zp.is_finite() && across.is_finite()) {
        return None;
    }
    let apart = |h: f64| {
        let z = zp + Ivl::new(-h, h);
        let rho = (i(radius) + i(tan_angle) * z).mag();
        let swing = (i(rho) * i(across)).hi;
        let f = base + along * z + Ivl::new(-swing, swing);
        f.lo > 0.0 || f.hi < 0.0
    };
    let far = length(less(of(p), of(origin))).hi;
    let mut h = (base.mag() / length(n).lo.max(f64::MIN_POSITIVE)) + far + radius.abs();
    for _ in 0..64 {
        if !(h.is_finite() && h > 0.0) {
            return None;
        }
        if apart(h) {
            return Some(h);
        }
        h *= 0.5;
    }
    None
}

/// Whether the plane and cylinder are disjoint in a ball of radius `h` about `p`.
/// For `v = x − origin`, let `z = a·v` and `v = za/|a|² + w`. The cylinder's
/// implicit equation `v·v − z² = r²` gives
/// `|w|² = r² − (1 − |a|²) z² / |a|²`. Including that term in the radial bound
/// accounts for rounding in the stored axis. The plane's signed value is enclosed
/// over the ball's projection `a·(p − origin) ± h|a|` on the axis.
pub(super) fn plane_cylinder_apart_in_ball(
    point: Vec3,
    normal: Vec3,
    q: &Implicit,
    p: Vec3,
    h: f64,
) -> bool {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *q
    else {
        return false;
    };
    if tan_angle != 0.0 || !h.is_finite() {
        return false;
    }
    let i = Ivl::from;
    let of = |v: Vec3| [i(v.x), i(v.y), i(v.z)];
    let dot =
        |[a, b, c]: I3, [x, y, z]: I3| a.mul_ulp(x).add_ulp(b.mul_ulp(y)).add_ulp(c.mul_ulp(z));
    let sub = |[a, b, c]: I3, [x, y, z]: I3| [a.sub_ulp(x), b.sub_ulp(y), c.sub_ulp(z)];
    let (a, n) = (of(axis), of(normal));
    let norm_sq = dot(a, a);
    if !norm_sq.is_finite() || norm_sq.lo <= 0.0 {
        return false;
    }
    let axial_radius = i(round_up(norm_sq.sqrt().hi)).mul_ulp(i(h)).hi;
    let z = dot(a, sub(of(p), of(origin))).add_ulp(Ivl::new(-axial_radius, axial_radius));
    let defect = i(1.0).sub_ulp(norm_sq).div_ulp(norm_sq);
    let rho_sq = i(radius)
        .mul_ulp(i(radius))
        .sub_ulp(defect.mul_ulp(z.mul_ulp(z)));
    let along = dot(n, a).div_ulp(norm_sq);
    let across = sub(n, a.map(|c| c.mul_ulp(along)));
    let swing = i(round_up(rho_sq.sqrt().hi))
        .mul_ulp(i(round_up(dot(across, across).sqrt().hi)))
        .hi;
    let height = dot(n, sub(of(origin), of(point)))
        .add_ulp(along.mul_ulp(z))
        .add_ulp(Ivl::new(-swing, swing));
    height.lo > 0.0 || height.hi < 0.0
}

/// How the curve in which a plane meets a cylinder lies over a second plane
/// ([`plane_cylinder_rise`]).
pub(super) struct Rise {
    /// The least height of the curve over the second plane.
    pub least: Ivl,
    /// Half the range of its heights: it reaches `least` plus twice this.
    pub swing: Ivl,
    /// An upper bound of `|u|`, how far a height moves for each unit the cylinder's wall
    /// (or the plane, across the cylinder) moves: the rounding of the walls' points counts
    /// that many times in `least`.
    pub gain: f64,
    /// A lower bound of the sine of the angle between the first plane and the cylinder's axis.
    pub steep: f64,
}

/// (solidcraft#32232) The heights, over the plane through `point` along `out` (any length:
/// the height of `x` is `out·(x − point) / |out|`), of the curve in which the plane through
/// `wall` with normal `normal` meets the cylinder `q`.
///
/// For `v = x − origin` write `v = t a + w` with `w` square to the axis `a`. The wall holds
/// `x` where `n·(origin − wall) + t n·a + n·w = 0`, so with `n·a` not zero `t` is a function
/// of `w`, and the height is affine in `w`:
/// `out·(x − point) = A + u·w`, `u = a × (out × n) / (n·a)`,
/// `A = out·(wall − point) + u·(origin − wall)`. These are
/// `u = out − n (out·a)/(n·a)` and the section centre's height with the
/// axial cancellation performed algebraically, before interval rounding.
/// On the cylinder `|w| = ρ`, so the heights are `A ± ρ |u|`: the curve (an ellipse) has one
/// lowest and one highest point, `2 ρ |u|` apart in height. `ρ` is the radius, for a stored
/// axis `a·a = 1 − δ` off unit length `ρ² = r² − t² (1 − δ) δ` ([`evaluate`]'s equation),
/// taken over every `t` the wall reaches within twice the radius of the axis.
///
/// `None` for a cone, a wall along the axis (the two then meet in lines, or not at all) or
/// where the arithmetic, rounded outward throughout, does not enclose a radius within twice
/// the stored one.
pub(super) fn plane_cylinder_rise(
    (point, out): (Vec3, Vec3),
    (wall, normal): (Vec3, Vec3),
    q: &Implicit,
) -> Option<Rise> {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *q
    else {
        return None;
    };
    if tan_angle != 0.0 {
        return None;
    }
    let i = Ivl::from;
    let of = |x: Vec3| [i(x.x), i(x.y), i(x.z)];
    let dot = |v: I3, w: I3| v[0] * w[0] + v[1] * w[1] + v[2] * w[2];
    let less = |v: I3, w: I3| [v[0] - w[0], v[1] - w[1], v[2] - w[2]];
    let cross = |v: I3, w: I3| {
        [
            v[1] * w[2] - v[2] * w[1],
            v[2] * w[0] - v[0] * w[2],
            v[0] * w[1] - v[1] * w[0],
        ]
    };
    let (m, n, a, o) = (of(out), of(normal), of(axis), of(origin));
    let along = dot(n, a);
    let (out_length, normal_length) = (dot(m, m).sqrt(), dot(n, n).sqrt());
    if !(along.mig() > 0.0 && out_length.lo > 0.0 && normal_length.is_finite()) {
        return None;
    }
    // The origin may be far down the cylinder's axis. Subtracting its two
    // axial heights after rounding can swamp a tangent section's zero height.
    // The triple product removes that dependency before enclosing the result.
    let u = cross(a, cross(m, n)).map(|v| v / along);
    let wall_height = dot(n, less(o, of(wall)));
    let base = dot(m, less(of(wall), of(point))) + dot(u, less(o, of(wall)));
    // every `t` at which the wall holds a point within twice the radius of the axis
    let r = i(radius);
    let across = (i(2.0) * r * normal_length).mag();
    let t = (wall_height + Ivl::new(-across, across)) / along;
    let defect = norm_defect(axis)?;
    let rho_sq = r * r - t.square() * (i(1.0) - defect) * defect;
    if !(rho_sq.lo > 0.0 && rho_sq.hi <= (i(4.0) * r * r).lo) {
        return None;
    }
    let slope = dot(u, u).sqrt() / out_length;
    let swing = rho_sq.sqrt() * slope;
    let least = base / out_length - swing;
    let steep = (i(along.mig()) / (normal_length * dot(a, a).sqrt())).lo;
    (least.is_finite() && swing.is_finite() && steep.is_finite()).then_some(Rise {
        least,
        swing,
        gain: slope.hi,
        steep,
    })
}

/// The gradient of `q`'s implicit function at `p`, enclosed (`None` for a surface
/// [`evaluate`] does not take).
pub(super) fn gradient_at(q: &Implicit, p: Vec3) -> Option<Dv> {
    evaluate(q, Dv::constant(p)).map(|(_, g, _)| g)
}

/// A plane through a displacement `d`, `normal.d = height`, based at `point`; or, at a
/// vertex of three curved surfaces, the third's equation in the plane's place.
#[derive(Clone, Copy)]
pub(super) struct Section {
    pub point: Dv,
    pub normal: Dv,
    pub height: Di,
    third: Option<Implicit>,
    /// The sign of `(∇a × ∇b)·normal` at the meeting before the move, where it is told
    /// ([`super::crossing`]): the meeting looked for has it too.
    turn: Option<Sense>,
}

impl Section {
    /// A normal section of the old edge.
    pub fn edge((point, normal): (Dv, Dv)) -> Self {
        Self {
            point,
            normal,
            height: Di::constant(0.0),
            third: None,
            turn: None,
        }
    }

    /// The third face's plane at a vertex.
    pub fn corner(point: Vec3, origin: Vec3, normal: Vec3) -> Self {
        let point = Dv::constant(point);
        let normal = Dv::constant(normal);
        Self {
            point,
            normal,
            height: Dv::constant(origin).sub(point).dot(normal),
            third: None,
            turn: None,
        }
    }

    /// A vertex of three curved surfaces: the displacement lies on `third`, not on a plane.
    pub fn surfaces(point: Vec3, third: Implicit) -> Self {
        Self {
            point: Dv::constant(point),
            normal: Dv::constant(Vec3::new(0.0, 0.0, 0.0)),
            height: Di::constant(0.0),
            third: Some(third),
            turn: None,
        }
    }

    /// The same section, its meeting looked for where the two surfaces cross as `turn` says.
    pub fn turning(self, turn: Option<Sense>) -> Self {
        Self { turn, ..self }
    }

    fn equations(self, a: &Implicit, b: &Implicit, d: Dv) -> Option<([Di; 3], [Dv; 3])> {
        let x = self.point.add(d);
        let (fa, ga, _) = evaluate_or_plane(a, x)?;
        let (fb, gb, _) = evaluate_or_plane(b, x)?;
        let (fc, gc) = match self.third {
            Some(c) => {
                let (f, g, _) = evaluate_or_plane(&c, x)?;
                (f, g)
            }
            None => (self.normal.dot(d) - self.height, self.normal),
        };
        Some(([fa, fb, fc], [ga, gb, gc]))
    }
}

/// A root's distance enclosure and whether both surfaces cross the section transversely.
pub(super) struct Meeting {
    pub distance: Ivl,
    pub transverse: bool,
}

/// Proves one meeting for every section in `over`. The same displacement box holds every
/// section's root. `mid` and `dt` give mean-value enclosures of the equations at the box's
/// centre; their rates hold the displacement fixed, as Krawczyk's value requires.
/// Failed convergence or a nappe not proved positive returns no meeting, never separation.
#[allow(clippy::large_types_passed_by_value)] // a section and its third surface
pub(super) fn meet(
    k: &Kernel,
    a: &Implicit,
    b: &Implicit,
    over: Section,
    mid: Section,
    dt: Ivl,
) -> Result<Option<Meeting>> {
    let at = |y: [f64; 3]| {
        k.check_cancelled(LOCAL_OP)?;
        let [x, y, z] = y;
        Ok(mid
            .equations(a, b, Dv::constant(Vec3::new(x, y, z)))
            .map(|(f, g)| {
                let [ga, gb, n] = g.map(|v| values(v).map(Ivl::mid));
                let [ax, ay, az] = ga;
                let [bx, by, bz] = gb;
                let [nx, ny, nz] = n;
                (
                    f.map(|v| v.v.mid()),
                    [[ax, bx, nx], [ay, by, ny], [az, bz, nz]],
                )
            }))
    };
    // (solidcraft#39008) Newton from the old point ends at the nearer crossing, or at none
    // beside a tangency between two: where that is not the one that crosses as the surfaces did,
    // it starts from that one
    let mut nearest = newton([0.0; 3], &at, &inverse_of_columns3)?;
    if let (Some(turn), None) = (mid.turn, mid.third) {
        let crosses = |root: Option<[f64; 3]>| -> Result<bool> {
            let Some(root) = root else {
                return Ok(false);
            };
            Ok(at(root)?.is_some_and(|(_, [x, y, z])| {
                let [a, b, n] = [0, 1, 2].map(|i| {
                    let of = |row: [f64; 3]| row.get(i).copied().unwrap_or(f64::NAN);
                    Vec3::new(of(x), of(y), of(z))
                });
                (a.cross(b).dot(n) > 0.0) == turn.turn
            }))
        };
        if !crosses(nearest)? {
            let of = |v: Dv| Vec3::new(v.x.v.mid(), v.y.v.mid(), v.z.v.mid());
            let plane = (of(mid.normal), mid.height.v.mid());
            // (not found is not gone: `crossing_near` follows a tangent, and from a wall that leans
            // over the moved face it misses the one looked for. The other is kept then: it only
            // says how far to extend, and the edge is chosen by the crossing's sense again)
            if let Some(start) = crossing_near(of(mid.point), plane, [a, b], turn) {
                let found = newton(start, &at, &inverse_of_columns3)?;
                if crosses(found)? {
                    nearest = found;
                }
            }
        }
    }
    let Some(root) = nearest else {
        return Ok(None);
    };
    let Some((_, j)) = at(root)? else {
        return Ok(None);
    };
    let Some(c) = inverse_of_columns3(&j) else {
        return Ok(None);
    };
    let value = |y: I3| {
        k.check_cancelled(LOCAL_OP)?;
        let d = enclosed(y);
        Ok(over
            .equations(a, b, d)
            .zip(mid.equations(a, b, d))
            .map(|((f, _), (m, _))| {
                let [a, b, c] = f;
                let [x, y, z] = m;
                [
                    mean_value(a, x, dt),
                    mean_value(b, y, dt),
                    mean_value(c, z, dt),
                ]
            }))
    };
    let jacobian = |y: I3| {
        k.check_cancelled(LOCAL_OP)?;
        Ok(over.equations(a, b, enclosed(y)).map(|(_, g)| {
            let [a, b, n] = g.map(values);
            let [ax, ay, az] = a;
            let [bx, by, bz] = b;
            let [nx, ny, nz] = n;
            [[ax, bx, nx], [ay, by, ny], [az, bz, nz]]
        }))
    };
    let Some(root) = krawczyk(root, c, &value, &jacobian)? else {
        return Ok(None);
    };
    let d = enclosed(root);
    let x = over.point.add(d);
    let (Some((_, ga, ra)), Some((_, gb, rb))) = (evaluate_or_plane(a, x), evaluate_or_plane(b, x))
    else {
        return Ok(None);
    };
    if !(ra.v.lo >= 0.0 && rb.v.lo >= 0.0) {
        return Ok(None);
    }
    let squared = root.into_iter().fold(Ivl::from(0.0), |sum, x| {
        let magnitude = Ivl::new(x.mig(), x.mag());
        sum + magnitude * magnitude
    });
    let distance = squared.sqrt();
    if !distance.is_finite() {
        return Ok(None);
    }
    // a third surface's own nappe, and its gradient in the plane's normal's place
    let across = match over.third {
        Some(c) => match evaluate_or_plane(&c, x) {
            Some((_, gc, rc)) if rc.v.lo >= 0.0 => gc,
            _ => return Ok(None),
        },
        None => over.normal,
    };
    let det = ga.cross(gb).dot(across);
    Ok(Some(Meeting {
        distance,
        transverse: det.excludes_zero(),
    }))
}
