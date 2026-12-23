//! Constant rounds between planes in closed form: the geometry of a round on a straight edge
//! between two planes, of its ends, of the corner where three of them meet, and of the faces
//! and curves the round is made of, as plain data ([`crate::eval`]'s kinds). solidcore-ops' rounds
//! (its `blend::exact_round`) put these together into the body's record in front of the fillet
//! sessions, which build every round this does not cover.
//!
//! Not upstream: a round of radius `r` on a straight edge
//! between two planes is a piece of the cylinder whose axis is where the planes' offsets by `r`
//! meet (into the material at a convex edge, out of it at a concave one); its cross-section is
//! the same circle all along the edge, so it touches each plane along a line, and every curve
//! and point of the result is known in closed form: nothing is traced, intersected or stitched.
//! A round ends square on a plane at right angles to its edge in a circular arc, or at the
//! corner where three rounds of one radius and convexity meet, on its section through the
//! centre of the ball touching the three planes; the corner is the ball's triangle between the
//! contacts, the patch [`ball_triangle_face`] makes. Each arc is a rational quadratic (Piegl &
//! Tiller, *The NURBS Book*, §7.3), the round's face the arc swept along the edge, and every
//! pcurve exact: a line on a plane, an iso-line of the round's net, and on a corner patch the
//! side's iso-line under the linear fractional change of parameter that takes one rational
//! quadratic of an arc to another (§6.4).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::blend::blend_corner::ball::ball_triangle_face;
use crate::eval::{Curve, Curve2, Frame, Surface};
use crate::math::det;
use crate::surface::face_surface::record_face;
use crate::topology::FaceId;
use crate::{Brep, Kernel, Vec3};

/// A point or vector.
pub type V3 = [f64; 3];

/// An axis-aligned box: its least and greatest corners.
pub type Bounds = [V3; 2];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V3) -> Option<V3> {
    let n = norm(a);
    (n > 1e-300 && n.is_finite()).then(|| scale(a, 1.0 / n))
}

/// How far, in radians, a plane may be from square to an edge and still be the square end of
/// its round.
const SQUARE: f64 = 1e-12;

/// `x > t`, false when either is NaN.
fn exceeds(x: f64, t: f64) -> bool {
    matches!(x.partial_cmp(&t), Some(std::cmp::Ordering::Greater))
}

/// `x <= t`, false when either is NaN.
fn at_most(x: f64, t: f64) -> bool {
    matches!(
        x.partial_cmp(&t),
        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
    )
}

/// A side of a corner patch's net: its control points, and its (u, v) at its parameter 0 and 1.
type Side2<'a> = (&'a [[f64; 4]], [f64; 2], [f64; 2]);

/// A plane's origin, its two axes and its unit natural normal, `u × v`.
#[derive(Clone, Copy)]
struct Plane {
    origin: V3,
    u: V3,
    v: V3,
    normal: V3,
}

impl Plane {
    fn of(s: &Surface) -> Option<Plane> {
        let (origin, u, v) = match s {
            Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } => (*origin, *u_axis, *v_axis),
            Surface::PlaneThrough {
                origin,
                u_point,
                v_point,
            } => (*origin, sub(*u_point, *origin), sub(*v_point, *origin)),
            _ => return None,
        };
        let normal = unit(cross(u, v))?;
        Some(Plane {
            origin,
            u,
            v,
            normal,
        })
    }

    /// The (u, v) of `p`, projected onto the plane.
    fn uv(&self, p: V3) -> Option<[f64; 2]> {
        let d = sub(p, self.origin);
        let (uu, uv, vv) = (
            dot(self.u, self.u),
            dot(self.u, self.v),
            dot(self.v, self.v),
        );
        let (a, b) = (dot(self.u, d), dot(self.v, d));
        let det = uu * vv - uv * uv;
        if !exceeds(det.abs(), 1e-300) {
            return None;
        }
        Some([(a * vv - b * uv) / det, (b * uu - a * uv) / det])
    }
}

/// A plane face as a round meets it: its surface, whether its normal out of the material is
/// the surface's natural normal, and, for a face along the edge, whether its loop runs along
/// the edge (from the edge's start to its end).
#[derive(Clone, Copy)]
pub struct Side<'a> {
    /// The face's surface: a plane.
    pub plane: &'a Surface,
    /// The face's outward normal is the plane's natural normal.
    pub outward: bool,
    /// The face's loop runs along the edge.
    pub forward: bool,
}

/// The unit normal out of the material of a plane face, `None` for another surface.
#[must_use]
pub fn outward_normal(plane: &Surface, outward: bool) -> Option<V3> {
    let p = Plane::of(plane)?;
    Some(if outward {
        p.normal
    } else {
        scale(p.normal, -1.0)
    })
}

/// A round on a straight edge between two planes, on the section through the edge's start.
#[derive(Clone, Copy, Debug)]
pub struct Round {
    radius: f64,
    /// The edge's start, and its unit direction to its end.
    a: V3,
    d: V3,
    /// Each side's outward normal.
    n: [V3; 2],
    /// +1 at a convex edge (material taken away), -1 at a concave one (material added).
    s: f64,
    /// The axis's point and the contacts on the start's section, from `a`.
    centre: V3,
    contact: [V3; 2],
    /// How fast the radius grows along `d` ([`Round::linear`]); 0 for a constant round.
    slope: f64,
    /// The axis's point and the contacts on a section of a ball of radius 1, from the edge's
    /// point there: each section's are these times its radius.
    unit: [V3; 3],
}

/// Where a round ends: its section's centre on the axis and its contact on each side.
#[derive(Clone, Copy, Debug)]
pub struct End {
    /// The section's centre.
    pub centre: V3,
    /// The contact on side 0's face and on side 1's.
    pub contacts: [V3; 2],
}

impl Round {
    /// The round of `radius` on the straight edge from `a` to `b` between the planes `sides`;
    /// `None` where the edge is not straight between them, the planes are tangent or fold back
    /// on each other, or the radius is not a size.
    #[must_use]
    pub fn new(a: V3, b: V3, sides: [Side<'_>; 2], radius: f64) -> Option<Round> {
        if !(radius > 0.0 && radius.is_finite()) {
            return None;
        }
        let d = unit(sub(b, a))?;
        let mut n = [[0.0; 3]; 2];
        let mut m = [[0.0; 3]; 2];
        for ((side, nk), mk) in sides.iter().zip(&mut n).zip(&mut m) {
            let plane = Plane::of(side.plane)?;
            *nk = outward_normal(side.plane, side.outward)?;
            // the edge lies in the plane
            if dot(plane.normal, d).abs() > 1e-9
                || dot(plane.normal, sub(a, plane.origin)).abs()
                    > 1e-9 * norm(sub(a, plane.origin)).max(1.0)
            {
                return None;
            }
            // the face lies to the left of its loop seen from its natural normal
            let along = if side.forward { d } else { scale(d, -1.0) };
            *mk = unit(cross(plane.normal, along))?;
        }
        let ([n0, n1], [m0, m1]) = (n, m);
        let bend = dot(m0, n1);
        if !exceeds(bend.abs(), 1e-6) || bend * dot(m1, n0) <= 0.0 {
            return None;
        }
        let s = if bend < 0.0 { 1.0 } else { -1.0 };
        let cos = dot(n0, n1);
        if !exceeds(1.0 + cos, 1e-6) {
            return None;
        }
        // the axis: n_k . x = -s r on the section through `a`, x = c (n0 + n1)
        let centre = scale(add(n0, n1), -s * radius / (1.0 + cos));
        let contact = [
            add(centre, scale(n0, s * radius)),
            add(centre, scale(n1, s * radius)),
        ];
        // each contact lies on its face's side of the edge
        if !(dot(contact[0], m0) > 1e-9 * radius && dot(contact[1], m1) > 1e-9 * radius) {
            return None;
        }
        let unit_centre = scale(add(n0, n1), -s / (1.0 + cos));
        let unit = [
            unit_centre,
            add(unit_centre, scale(n0, s)),
            add(unit_centre, scale(n1, s)),
        ];
        Some(Round {
            radius,
            a,
            d,
            n,
            s,
            centre,
            contact,
            slope: 0.0,
            unit,
        })
    }

    /// The round on the straight edge from `a` to `b` between the planes `sides` whose radius
    /// runs linearly from `radii[0]` at `a` to `radii[1]` at `b` (a variable round of a linear
    /// law), `None` as for [`Round::new`], where either radius is not a size, and where an
    /// end's radius is under [`LEAST_END_SHARE`] of the edge's length: such an end is nearly
    /// the cone's apex, and the fillet session closes it as before (the app's ladder case 007,
    /// 5 to 0.001 along 60, keeps its 15 edges and 10 vertices so). Equal radii are
    /// [`Round::new`]'s round.
    ///
    /// The ball of radius r(x) on the axis's point over the edge's point x touches each plane at
    /// the foot of its centre, so the contacts run along straight lines, the rails, as a
    /// constant round's do; the balls' centres lie on a straight line and their radius grows in
    /// proportion to the distance along it from the point where it would be 0, the apex. Their
    /// envelope, the rolling ball's round, is the right circular cone about that line through
    /// the apex whose half angle α has sin α = dr/ds (s the length along the centres' line),
    /// and the planes touch it along its lines through the rails ([`cone_face`]).
    #[must_use]
    pub fn linear(a: V3, b: V3, sides: [Side<'_>; 2], radii: [f64; 2]) -> Option<Round> {
        let [r0, r1] = radii;
        if !(r1 > 0.0 && r1.is_finite()) {
            return None;
        }
        let length = norm(sub(b, a));
        if r0.min(r1) < LEAST_END_SHARE * length {
            return None;
        }
        let mut round = Round::new(a, b, sides, r0)?;
        if r0 != r1 {
            round.slope = (r1 - r0) / length;
            if !round.slope.is_finite() {
                return None;
            }
        }
        Some(round)
    }

    /// The radius over the edge's point nearest `p`.
    #[must_use]
    pub fn radius_at(&self, p: V3) -> f64 {
        if self.slope == 0.0 {
            return self.radius;
        }
        self.radius + self.slope * dot(sub(p, self.a), self.d)
    }

    /// Whether the radius runs linearly along the edge ([`Round::linear`]), not constant.
    #[must_use]
    pub fn varies(&self) -> bool {
        self.slope != 0.0
    }

    /// The radius's greatest value between the edge's start and `b`, its end.
    #[must_use]
    pub fn greatest_radius(&self, b: V3) -> f64 {
        self.radius.max(self.radius_at(b))
    }

    /// The section of the ball over the edge's point `v`: its centre and contacts.
    fn section_at(&self, v: V3) -> End {
        if self.slope == 0.0 {
            return End {
                centre: add(v, self.centre),
                contacts: [add(v, self.contact[0]), add(v, self.contact[1])],
            };
        }
        let r = self.radius_at(v);
        let [c, p0, p1] = self.unit;
        End {
            centre: add(v, scale(c, r)),
            contacts: [add(v, scale(p0, r)), add(v, scale(p1, r))],
        }
    }

    /// How far the round's end curves leave a circle: at the end over `self`'s start and at the
    /// one over `b`, the edge's end, the distance from the middle of the end's curve
    /// ([`Round::section`]) to the ball's own circle in the end's plane, which touches both
    /// planes at the same contacts; the lesser of the two. 0 for a constant round. `None` where a
    /// section has no closed form.
    ///
    /// The cone's sections square to the edge are ellipses, which bulge off that circle by about
    /// `0.09 r k^2` between planes at a right angle, `k` the change of radius per unit of
    /// length: for a gentle round, by less than a body's tolerance.
    fn ends_off_circle(&self, b: V3) -> Option<f64> {
        if !self.varies() {
            return Some(0.0);
        }
        let off = |v: V3| -> Option<f64> {
            let end = self.section_at(v);
            let [p, q] = end.contacts;
            let Curve::RationalSpline { homogeneous, .. } = self.section(&end, p, q)?.1 else {
                return None;
            };
            let [h0, h1, h2] = homogeneous.as_slice() else {
                return None;
            };
            let mut mid = [0.0_f64; 4];
            for (out, ((x, y), z)) in mid.iter_mut().zip(h0.iter().zip(h1).zip(h2)) {
                *out = x + 2.0 * y + z;
            }
            let [x, y, z, w] = mid;
            let mid = exceeds(w, 0.0).then(|| scale([x, y, z], 1.0 / w))?;
            Some((norm(sub(mid, end.centre)) - self.radius_at(v)).abs())
        };
        Some(off(self.a)?.min(off(b)?))
    }

    /// Whether a linear round's end curves, over the edge's start and over `b`, its end, are
    /// told from circles on a body of `tolerance`: off them by at least [`OFF_CIRCLE`] of it.
    #[must_use]
    pub fn ends_leave_circles(&self, b: V3, tolerance: f64) -> bool {
        self.ends_off_circle(b)
            .is_some_and(|off| at_most(OFF_CIRCLE * tolerance, off))
    }

    /// Whether the edge is convex (the round takes material away).
    #[must_use]
    pub fn convex(&self) -> bool {
        self.s > 0.0
    }

    /// The radius.
    #[must_use]
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// The round's end at its vertex `v` on the plane `end` square to the edge (its outward
    /// normal by `outward`), `None` where that plane is not square to it.
    #[must_use]
    pub fn open_end(&self, v: V3, end: &Surface, outward: bool) -> Option<End> {
        let nf = outward_normal(end, outward)?;
        if !at_most(1.0 - dot(nf, self.d).abs(), SQUARE) {
            return None;
        }
        Some(self.section_at(v))
    }

    /// The round's end at a corner's ball centred at `ball`, `None` where the ball's centre is
    /// not on the round's axis.
    #[must_use]
    pub fn corner_end(&self, ball: V3) -> Option<End> {
        // a corner's ball is one radius: a round whose radius varies ends square only
        if self.varies() {
            return None;
        }
        let off = sub(ball, add(self.a, self.centre));
        let across = sub(off, scale(self.d, dot(off, self.d)));
        if norm(across) > 1e-9 * self.radius.max(1.0) {
            return None;
        }
        Some(End {
            centre: ball,
            contacts: [
                add(ball, scale(self.n[0], self.s * self.radius)),
                add(ball, scale(self.n[1], self.s * self.radius)),
            ],
        })
    }

    /// Whether the round runs forward along its edge from end `ends[0]` (at its start) to
    /// `ends[1]`: its face has a length.
    #[must_use]
    pub fn runs_between(&self, ends: [&End; 2]) -> bool {
        dot(sub(ends[1].centre, ends[0].centre), self.d) > 1e-6 * self.radius
    }

    /// A box holding the material the round takes away or adds, whatever its ends: the edge from
    /// `a` to `b` and the round's section at both.
    #[must_use]
    pub fn reach(&self, b: V3) -> Option<Bounds> {
        bounds(&self.reach_points(b))
    }

    /// Points whose convex hull holds the material the round takes away or adds, whatever its
    /// ends: the edge from `a` to `b` and the round's section at both (its arc lies in the
    /// triangle of its contacts and the edge's point, where the tangents at the contacts
    /// cross).
    #[must_use]
    pub fn reach_points(&self, b: V3) -> Vec<V3> {
        let mut points = vec![self.a, b];
        for at in [self.a, b] {
            let section = self.section_at(at);
            points.push(section.centre);
            points.extend(section.contacts);
        }
        points
    }
}

/// The centre of the ball of `radius` touching the three planes `faces` (each with its outward
/// normal's side) on the material's side at a convex corner, outside it at a concave one; `v`
/// the vertex where they meet. `None` where the planes nearly share a line.
#[must_use]
pub fn ball_centre(v: V3, faces: [(&Surface, bool); 3], convex: bool, radius: f64) -> Option<V3> {
    let [a, b, c] = [
        outward_normal(faces[0].0, faces[0].1)?,
        outward_normal(faces[1].0, faces[1].1)?,
        outward_normal(faces[2].0, faces[2].1)?,
    ];
    let det = dot(a, cross(b, c));
    if !exceeds(det.abs(), 1e-6) {
        return None;
    }
    // x with n_i . x = h: x = h (b x c + c x a + a x b) / det
    let h = if convex { -radius } else { radius };
    let sum = add(add(cross(b, c), cross(c, a)), cross(a, b));
    Some(add(v, scale(sum, h / det)))
}

/// The balls and ridges where four or more convex rounds of one radius meet at a vertex of
/// planes ([`apex`]).
#[derive(Clone, Debug)]
pub struct Apex {
    /// The balls: each touches the planes it lists.
    pub balls: Vec<ApexBall>,
    /// The ridges between the balls.
    pub ridges: Vec<ApexRidge>,
}

/// A ball of an [`Apex`].
#[derive(Clone, Debug)]
pub struct ApexBall {
    /// Its centre.
    pub centre: V3,
    /// The planes it touches (indices into [`apex`]'s `faces`), ascending.
    pub faces: Vec<usize>,
}

/// A ridge of an [`Apex`]: the round of two planes that share no edge, along the line where
/// they meet, between two balls that touch both.
#[derive(Clone, Copy, Debug)]
pub struct ApexRidge {
    /// Its two planes, `a` and `c` (indices into [`apex`]'s `faces`).
    pub faces: [usize; 2],
    /// Its balls at its start and its end (indices into [`Apex::balls`]).
    pub balls: [usize; 2],
    /// The ends of its edge: its balls' feet on the line where `a` and `c` meet.
    pub ends: [V3; 2],
    /// For `a` and `c`: whether a loop of the face along that edge (from `ends[0]` to
    /// `ends[1]`) would run forward ([`Side::forward`]), the face lying on the balls' side of
    /// the line.
    pub forward: [bool; 2],
}

/// Where four or more rounds of `radius`, all convex or all concave, meet at the vertex `v` of
/// the planes `faces` (each with its outward normal's side), the rounds on the pairs `ring`
/// (each two of the planes, every plane on two of them): the rounded solid near `v` is
/// `(K ⊖ B) ⊕ B` (convex; concave, the same of the material's complement, which is convex
/// near `v`), so it is read off the offsets of the planes by `radius` away from the balls'
/// far side: into the material where the rounds take it away, out of it where they add it. Near `v` they bound a
/// convex polyhedron whose vertices are the centres of the balls that touch three planes or
/// more (each a corner of the rounds and ridges there), whose edges between those vertices
/// are ridges (the lines where two planes' offsets meet that are no round's axis: a ball
/// rolling along one touches those two planes only, so there the solid is the round of the
/// line where the planes meet), and whose unbounded edges are the rounds' axes. Those balls
/// and ridges are the answer: one ball touching every plane where the offsets share a point
/// (`fillet/octahedron-all-edges`), two balls and a ridge for four planes that do not
/// (`fillet/rectangular-pyramid-all-edges`), a tree of ridges for more.
///
/// The balls are the points where three offsets meet that lie in every other offset, each
/// listing the planes whose offsets it lies on within `margin` (none past `margin` outside);
/// the ridges are the pairs of balls on the offsets of two planes that are no round's pair.
/// `None` where that is not a tree whose every round ends at one ball: three planes nearly
/// sharing a line, balls closer than `margin` that are not one, a round's axis meeting no
/// ball or two, a ridge's line meeting more than two balls.
#[must_use]
pub fn apex(
    v: V3,
    faces: &[(&Surface, bool)],
    ring: &[[usize; 2]],
    convex: bool,
    radius: f64,
    margin: f64,
) -> Option<Apex> {
    let n = faces.len();
    if n < 4 || ring.len() != n {
        return None;
    }
    // each plane's normal away from the balls: out of the material at a convex vertex, into
    // it at a concave one
    let normals: Vec<V3> = faces
        .iter()
        .map(|(s, outward)| outward_normal(s, *outward == convex))
        .collect::<Option<_>>()?;
    // how far inside the offset of plane `f` (on the balls' side) the point `p` lies
    let inside =
        |f: usize, p: V3| -> Option<f64> { Some(-dot(*normals.get(f)?, sub(p, v)) - radius) };
    let mut balls: Vec<ApexBall> = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            for k in j + 1..n {
                let (Some(a), Some(b), Some(c)) = (faces.get(i), faces.get(j), faces.get(k)) else {
                    return None;
                };
                // three planes nearly sharing a line meet nowhere near: no ball of theirs
                let Some(centre) = ball_centre(v, [*a, *b, *c], convex, radius) else {
                    continue;
                };
                let mut on = Vec::new();
                let mut out = false;
                for f in 0..n {
                    let d = inside(f, centre)?;
                    if d < -margin {
                        out = true;
                        break;
                    }
                    if d <= margin {
                        on.push(f);
                    }
                }
                if out {
                    continue;
                }
                if !(on.contains(&i) && on.contains(&j) && on.contains(&k)) {
                    return None;
                }
                match balls.iter().find(|b| shared(&b.faces, &on) >= 3) {
                    // the same ball, from another three of its planes
                    Some(b) if b.faces == on => {}
                    Some(_) => return None,
                    None => balls.push(ApexBall { centre, faces: on }),
                }
            }
        }
    }
    // every round ends at one ball
    let is_round = |a: usize, c: usize| ring.iter().any(|p| *p == [a, c] || *p == [c, a]);
    for &[a, c] in ring {
        if balls
            .iter()
            .filter(|b| b.faces.contains(&a) && b.faces.contains(&c))
            .count()
            != 1
        {
            return None;
        }
    }
    // the ridges: two balls on the offsets of two planes that are no round's pair
    let mut ridges: Vec<ApexRidge> = Vec::new();
    for (u, bu) in balls.iter().enumerate() {
        for (w, bw) in balls.iter().enumerate().skip(u + 1) {
            let both: Vec<usize> = bu
                .faces
                .iter()
                .copied()
                .filter(|f| bw.faces.contains(f))
                .collect();
            let &[a, c] = both.as_slice() else {
                if both.len() > 2 {
                    return None;
                }
                continue;
            };
            if is_round(a, c) {
                return None;
            }
            // one ridge on a line: no third ball on it
            if balls
                .iter()
                .filter(|b| b.faces.contains(&a) && b.faces.contains(&c))
                .count()
                != 2
            {
                return None;
            }
            let (na, nc) = (*normals.get(a)?, *normals.get(c)?);
            let along = cross(na, nc);
            let l2 = dot(along, along);
            if !exceeds(l2, 1e-12) {
                return None;
            }
            let foot = |p: V3| add(v, scale(along, dot(sub(p, v), along) / l2));
            let ends = [foot(bu.centre), foot(bw.centre)];
            let run = sub(ends[1], ends[0]);
            let forward = |f: usize| -> Option<bool> {
                let natural = outward_normal(faces.get(f)?.0, true)?;
                Some(dot(cross(natural, run), sub(bu.centre, ends[0])) > 0.0)
            };
            ridges.push(ApexRidge {
                faces: [a, c],
                balls: [u, w],
                ends,
                forward: [forward(a)?, forward(c)?],
            });
        }
    }
    // a tree: one fewer ridge than balls, every ball reached from the first
    if ridges.len() + 1 != balls.len() {
        return None;
    }
    let mut reached = vec![false; balls.len()];
    *reached.first_mut()? = true;
    for _ in 0..balls.len() {
        for r in &ridges {
            let [u, w] = r.balls;
            if *reached.get(u)? || *reached.get(w)? {
                *reached.get_mut(u)? = true;
                *reached.get_mut(w)? = true;
            }
        }
    }
    reached.iter().all(|r| *r).then_some(Apex { balls, ridges })
}

/// How many of the ascending lists `a` and `b`'s entries they share.
fn shared(a: &[usize], b: &[usize]) -> usize {
    a.iter().filter(|x| b.contains(x)).count()
}

/// Whether every one of `points` lies on one side of the plane `plane`, farther from it than
/// `margin`: then nothing in the plane comes within `margin` of their convex hull. `false` for
/// another surface, or no points.
#[must_use]
pub fn plane_clear_of(plane: &Surface, points: &[V3], margin: f64) -> bool {
    let Some(plane) = Plane::of(plane) else {
        return false;
    };
    let side = |p: &V3| dot(plane.normal, sub(*p, plane.origin));
    !points.is_empty()
        && (points.iter().all(|p| side(p) < -margin) || points.iter().all(|p| side(p) > margin))
}

/// Whether two points of a construction of `size` are one point.
#[must_use]
pub fn same_point(p: V3, q: V3, size: f64) -> bool {
    norm(sub(p, q)) <= 1e-9 * size.max(1.0)
}

/// The parameter of the point `p` on the line `line`.
#[must_use]
pub fn line_parameter(line: &Curve, p: V3) -> Option<f64> {
    let Curve::Line { start, end } = line else {
        return None;
    };
    let dir = sub(*end, *start);
    let l2 = dot(dir, dir);
    (l2 > 0.0).then(|| dot(sub(p, *start), dir) / l2)
}

/// Whether the interval `[lo, hi]` of a cut-back edge still has a length.
#[must_use]
pub fn interval_has_length(interval: [f64; 2]) -> bool {
    let [lo, hi] = interval;
    hi - lo > 1e-9 * lo.abs().max(hi.abs()).max(1.0)
}

/// The rational quadratic form of the arc about `centre` of `radius` from `p0` to `p1` (less
/// than a half turn), over [0, 1]: one span to a square turn, two past it, each span's middle
/// control point where the tangents at its ends cross, its weight the cosine of half its turn
/// (Piegl & Tiller, A7.1). Its knots and homogeneous control points.
fn arc_form(centre: V3, radius: f64, p0: V3, p1: V3) -> Option<(Vec<f64>, Vec<[f64; 4]>)> {
    let (a, b) = (sub(p0, centre), sub(p1, centre));
    let x = unit(a)?;
    let y = unit(sub(b, scale(x, dot(b, x))))?;
    let angle = det::atan2(dot(b, y), dot(b, x));
    if !(angle > 1e-6 && angle < std::f64::consts::PI - 1e-6) {
        return None;
    }
    let h = |p: V3, w: f64| [p[0] * w, p[1] * w, p[2] * w, w];
    if angle <= std::f64::consts::FRAC_PI_2 + 1e-12 {
        // one span: the tangents cross at c + (a + b) / (1 + cos), exact for a square turn
        let cos = dot(a, b) / (radius * radius);
        let w = (0.5 * (1.0 + cos)).sqrt();
        let pm = add(centre, scale(add(a, b), 1.0 / (1.0 + cos)));
        return Some((
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![h(p0, 1.0), h(pm, w), h(p1, 1.0)],
        ));
    }
    // two spans of half the turn each
    let half = angle / 2.0;
    let w = det::cos(half / 2.0);
    let at = |t: f64, r: f64| {
        add(
            centre,
            add(scale(x, r * det::cos(t)), scale(y, r * det::sin(t))),
        )
    };
    let tip = radius / w;
    Some((
        vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
        vec![
            h(p0, 1.0),
            h(at(half / 2.0, tip), w),
            h(at(half, radius), 1.0),
            h(at(1.5 * half, tip), w),
            h(p1, 1.0),
        ],
    ))
}

/// The point at `t` in [0, 1] of an arc's rational quadratic form ([`arc_form`]): its span's
/// Bézier curve at the span's own parameter.
fn arc_point(knots: &[f64], h: &[[f64; 4]], t: f64) -> Option<V3> {
    let spans = h.len().checked_sub(1)? / 2;
    if spans == 0 || h.len() != 2 * spans + 1 || knots.len() != h.len() + 3 {
        return None;
    }
    let n = spans as f64;
    let i = ((t * n).floor().max(0.0) as usize).min(spans - 1);
    let local = t * n - i as f64;
    bezier(h.get(2 * i..2 * i + 3)?, local)
}

/// The arc about `centre` of `radius` from `p0` to `p1`, less than a half turn: its circle, and
/// its rational quadratic form over [0, 1] ([`arc_form`]).
#[must_use]
pub fn arc(centre: V3, radius: f64, p0: V3, p1: V3) -> Option<(Curve, Curve)> {
    let x = unit(sub(p0, centre))?;
    let to1 = sub(p1, centre);
    let y = unit(sub(to1, scale(x, dot(to1, x))))?;
    let (knots, homogeneous) = arc_form(centre, radius, p0, p1)?;
    Some((
        Curve::Circle {
            frame: Frame {
                origin: centre,
                x_axis: x,
                y_axis: y,
            },
            radius,
        },
        Curve::RationalSpline { knots, homogeneous },
    ))
}

/// A round of a radius that varies ([`Round::linear`]) as its cone: its apex (the edge's point
/// where the radius would be 0), its axis (the balls' centres' line, unit, toward the larger
/// radius) and the cosine squared of its half angle.
#[derive(Clone, Copy, Debug)]
struct ConeOf {
    apex: V3,
    axis: V3,
    cos2: f64,
}

impl Round {
    /// The cone of a round whose radius varies, `None` for a constant one or where the balls
    /// grow as fast as their centres move apart (no envelope: each ball holds the next).
    fn cone(&self) -> Option<ConeOf> {
        if !self.varies() {
            return None;
        }
        let [c, _, _] = self.unit;
        // the centres' line: a + d x + c r(x); along it r grows by `slope` per x
        let along = add(self.d, scale(c, self.slope));
        let speed = norm(along);
        let sin = self.slope / speed;
        let cos2 = 1.0 - sin * sin;
        if !(exceeds(cos2, 1e-12) && cos2.is_finite()) {
            return None;
        }
        let axis = scale(along, self.slope.signum() / speed);
        let apex = add(self.a, scale(self.d, -self.radius / self.slope));
        Some(ConeOf { apex, axis, cos2 })
    }

    /// The section of the round by the plane through `end`'s contacts `p0` and `p1` square to
    /// the edge, from `p0` to `p1`: its curve (a circle's arc for a constant round, an
    /// ellipse's for a cone) and its rational quadratic form over [0, 1] ([`arc`]).
    ///
    /// The cone's section is the ellipse that touches each plane's line in the end plane at its
    /// contact (the cone touches the plane along the line through it), so its one rational
    /// quadratic span has the edge's point there, where those lines cross, for its middle
    /// control point; its weight is `s / (1 - s)`, `s` how far from the chord's middle toward
    /// that point the curve's middle (its shoulder) lies, found on the cone (Piegl & Tiller,
    /// §7.3: the shoulder of a conic of weight w is that share w / (1 + w) of the way).
    #[must_use]
    pub fn section(&self, end: &End, p0: V3, p1: V3) -> Option<(Curve, Curve)> {
        let Some(cone) = self.cone() else {
            return arc(end.centre, self.radius, p0, p1);
        };
        let v = add(self.a, scale(self.d, dot(sub(end.centre, self.a), self.d)));
        let w = cone.shoulder_weight(p0, p1, v)?;
        let ellipse = cone.ellipse(v, self.d, [p0, p1])?;
        let h = |p: V3, w: f64| [p[0] * w, p[1] * w, p[2] * w, w];
        Some((
            ellipse,
            Curve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: vec![h(p0, 1.0), h(v, w), h(p1, 1.0)],
            },
        ))
    }
}

impl ConeOf {
    /// `((x - apex) . axis)^2 - cos^2 |x - apex|^2`, as a quadratic in t along `p + t q`
    /// (`p` from the apex): its coefficients of t^2, t and 1. Positive inside the cone.
    fn along(&self, p: V3, q: V3) -> [f64; 3] {
        let (pu, qu) = (dot(p, self.axis), dot(q, self.axis));
        [
            qu * qu - self.cos2 * dot(q, q),
            2.0 * (pu * qu - self.cos2 * dot(p, q)),
            pu * pu - self.cos2 * dot(p, p),
        ]
    }

    /// The weight of the section's rational quadratic from `p0` to `p1` with its middle
    /// control point at `v`: where the cone crosses the segment from the chord's middle to
    /// `v`, the share `s` of the way, gives `s / (1 - s)`. `None` where it does not cross it
    /// once.
    fn shoulder_weight(&self, p0: V3, p1: V3, v: V3) -> Option<f64> {
        let m = scale(add(p0, p1), 0.5);
        let [a, b, c] = self.along(sub(m, self.apex), sub(v, m));
        // the chord's middle inside the cone, the edge's point outside it
        if !(exceeds(c, 0.0) && exceeds(0.0, a + b + c)) {
            return None;
        }
        let disc = b * b - 4.0 * a * c;
        if !exceeds(disc, 0.0) {
            return None;
        }
        // the root in (0, 1): the one where the sign changes from c's
        let q = -0.5 * (b + b.signum() * disc.sqrt());
        let roots = [q / a, c / q];
        let s = roots
            .into_iter()
            .find(|t| exceeds(*t, 0.0) && exceeds(1.0, *t))?;
        let w = s / (1.0 - s);
        (w.is_finite() && exceeds(w, 0.0)).then_some(w)
    }

    /// The ellipse the cone cuts from the plane through `v` square to `d`: its centre, its
    /// axes and radii, worked out from the cone's quadratic in two axes of the plane, its
    /// frame turned so that the arc from `arc[0]` to `arc[1]` (less than a half turn) runs
    /// anticlockwise about `x × y`, as a conic's NURBS form runs round it.
    fn ellipse(&self, v: V3, d: V3, arc: [V3; 2]) -> Option<Curve> {
        // two axes of the plane
        let seed = if d[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let e1 = unit(sub(seed, scale(d, dot(seed, d))))?;
        let e2 = cross(d, e1);
        // x = v + x1 e1 + x2 e2: Q(x) = x^T M x + 2 g . x + k, negative inside the cone
        let w = sub(v, self.apex);
        let (wu, u1, u2) = (dot(w, self.axis), dot(e1, self.axis), dot(e2, self.axis));
        let c2 = self.cos2;
        let m = [[c2 - u1 * u1, -u1 * u2], [-u1 * u2, c2 - u2 * u2]];
        let g = [c2 * dot(w, e1) - wu * u1, c2 * dot(w, e2) - wu * u2];
        let k = c2 * dot(w, w) - wu * wu;
        let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        if !exceeds(det, 0.0) || !exceeds(m[0][0], 0.0) {
            return None;
        }
        let x0 = [
            -(m[1][1] * g[0] - m[0][1] * g[1]) / det,
            -(m[0][0] * g[1] - m[1][0] * g[0]) / det,
        ];
        let k0 = k + g[0] * x0[0] + g[1] * x0[1];
        if !exceeds(0.0, k0) {
            return None;
        }
        // the eigenvalues of M, the larger one's direction first: (x - x0)^T M (x - x0) = -k0
        let half_trace = 0.5 * (m[0][0] + m[1][1]);
        let gap = det::hypot(0.5 * (m[0][0] - m[1][1]), m[0][1]);
        let (big, small) = (half_trace + gap, half_trace - gap);
        if !exceeds(small, 0.0) {
            return None;
        }
        let dir = if m[0][1].abs() > 1e-300 {
            [big - m[1][1], m[0][1]]
        } else if m[0][0] >= m[1][1] {
            [1.0, 0.0]
        } else {
            [0.0, 1.0]
        };
        // the minor axis along the larger eigenvalue's direction: the major axis is square to it
        let minor = unit(add(scale(e1, dir[0]), scale(e2, dir[1])))?;
        let major = cross(d, minor);
        let centre = add(v, add(scale(e1, x0[0]), scale(e2, x0[1])));
        let [p0, p1] = arc;
        let turn = dot(cross(sub(p0, centre), sub(p1, centre)), cross(major, minor));
        let minor = if exceeds(turn, 0.0) {
            minor
        } else if exceeds(0.0, turn) {
            scale(minor, -1.0)
        } else {
            return None;
        };
        Some(Curve::Ellipse {
            frame: Frame {
                origin: centre,
                x_axis: major,
                y_axis: minor,
            },
            radii: [(-k0 / small).sqrt(), (-k0 / big).sqrt()],
        })
    }
}

/// The balls of a round whose radius runs linearly along its edge, over its net's v from 0 to 1:
/// what its definition is made of ([`keep_definitions`]).
#[derive(Clone, Copy, Debug)]
pub struct LinearRolling {
    /// The centres of the balls at the net's first and last circle; the others lie on the line between them.
    pub centres: [V3; 2],
    /// Those balls' radii.
    pub radii: [f64; 2],
    /// Where those balls touch the face at v = 0, and the face at v = 1.
    pub rails: [[V3; 2]; 2],
}

/// A round's face: its cylinder and the net it is parameterised on (u along the section's arc,
/// v along the edge in its contact lines' parameter), its domain, its contact lines and the
/// pcurves of its loop.
#[derive(Clone, Debug)]
pub struct RoundFace {
    /// The cylinder.
    pub label: Surface,
    /// The balls a round of a varying radius is rolled by; `None` for a constant one.
    pub rolling: Option<LinearRolling>,
    /// The net: the start's end arc, as its rational quadratic, swept along the edge.
    pub net: Surface,
    /// The net's box.
    pub domain: [[f64; 2]; 2],
    /// The side (0 or 1) at u = 0 of a constant round's net, at v = 1 of a varying one's, whose u
    /// runs along the edge; the natural normal points away from the axis.
    pub u0_side: usize,
    /// Side 0's contact line and side 1's, and the interval of each between the round's ends.
    pub lines: [Curve; 2],
    /// The interval of both lines between the ends: [0, 1], or [1/4, 3/4] of a line run on half
    /// its length past an open end, as the fillet sessions run theirs.
    pub interval: [f64; 2],
    /// The pcurve of the end arc at the start and at the end, each arc running the way the
    /// face's loop does: the start's the way u does, from side `u0_side`'s contact to the
    /// other's, the end's back.
    pub arcs: [Curve2; 2],
    /// The pcurve of side 0's contact line and of side 1's, each from the start to the end.
    pub contacts: [Curve2; 2],
}

/// The face of `round` between its ends `ends` (at the edge's start and end); `open` says which
/// of them are open ends (on a plane square to the edge, [`Round::open_end`]).
#[must_use]
pub fn round_face(round: &Round, ends: [&End; 2], open: [bool; 2]) -> Option<RoundFace> {
    if round.varies() {
        return cone_face(round, ends, open);
    }
    let [e0, e1] = ends;
    let [p0, p1] = e0.contacts;
    let c0 = e0.centre;
    let length = dot(sub(e1.centre, c0), round.d);
    // the contact lines' parameter: the edge between the ends, run on half its length past
    // each end when either is open
    let (t0, t1) = if open.contains(&true) {
        (0.25, 0.75)
    } else {
        (0.0, 1.0)
    };
    let per = length / (t1 - t0);
    let line = |a: V3, b: V3| Curve::Line {
        start: sub(a, scale(round.d, t0 * per)),
        end: add(b, scale(round.d, (1.0 - t1) * per)),
    };
    let lines = [
        line(e0.contacts[0], e1.contacts[0]),
        line(e0.contacts[1], e1.contacts[1]),
    ];
    // u runs from the side where the natural normal, du x dv, points away from the axis
    let toward1 = sub(p1, p0);
    let u0_side = usize::from(!exceeds(dot(cross(toward1, round.d), sub(p0, c0)), 0.0));
    let (q0, q2) = if u0_side == 0 { (p0, p1) } else { (p1, p0) };
    let (u_knots, section) = arc_form(c0, round.radius, q0, q2)?;
    // each control point of the section, and it moved along the edge to the end's section
    let row = |c: &[f64; 4]| -> Vec<[f64; 4]> {
        let [x, y, z, w] = *c;
        let top = scale(round.d, length * w);
        vec![*c, [x + top[0], y + top[1], z + top[2], w]]
    };
    let net = Surface::RationalSpline {
        u_knots,
        v_knots: vec![t0, t0, t1, t1],
        homogeneous: section.iter().map(row).collect(),
    };
    // the label as the net runs: x to u = 0, y the way u goes, z = x × y along v
    let x = unit(sub(q0, c0))?;
    let y = unit(sub(sub(q2, c0), scale(x, dot(sub(q2, c0), x))))?;
    let line2 = |knots: [f64; 2], a: [f64; 2], b: [f64; 2]| Curve2::Spline {
        knots: vec![knots[0], knots[0], knots[1], knots[1]],
        points: vec![a, b],
    };
    // side 0's contact line at u = ua, side 1's at u = ub
    let (ua, ub) = if u0_side == 0 { (0.0, 1.0) } else { (1.0, 0.0) };
    Some(RoundFace {
        rolling: None,
        // its origin on the axis at the lines' parameter 0
        label: Surface::Cylinder {
            frame: Frame {
                origin: sub(c0, scale(round.d, t0 * per)),
                x_axis: x,
                y_axis: y,
            },
            radius: round.radius,
        },
        net,
        domain: [[0.0, 1.0], [t0, t1]],
        u0_side,
        lines,
        interval: [t0, t1],
        arcs: [
            line2([0.0, 1.0], [0.0, t0], [1.0, t0]),
            line2([0.0, 1.0], [1.0, t1], [0.0, t1]),
        ],
        contacts: [
            line2([t0, t1], [ua, t0], [ua, t1]),
            line2([t0, t1], [ub, t0], [ub, t1]),
        ],
    })
}

/// The face of a round whose radius varies ([`Round::linear`]) between its open ends `ends`
/// (square on a plane, at the edge's start and end): a piece of its cone, as [`round_face`]'s
/// is of its cylinder. `None` unless both ends are open.
///
/// The net is the one a rolling-ball round of this law is stored as (its definition certifies it,
/// [`keep_definitions`]), laid out as the fillet sessions lay theirs out: v from 0 to 1 along the
/// circles the balls touch their envelope in, square to the cone's axis, each one rational
/// quadratic arc (end weights 1, the middle the cosine of half its turn) between the two contact
/// lines, which are lines of the cone through its apex; u along those lines, from the edge's
/// start to its end, in proportion to the height along the axis, over the reach of the face's two
/// end arcs. Along u the net is a straight line, written as a cubic. Each circle is the start's end arc seen from the apex (a central projection takes a
/// conic's rational quadratic arc to one with weights `w eta`, `eta` each control point's
/// height), its weights made symmetric by a change of its parameter
/// `s -> s / (lambda (1 - s) + s)`, `lambda = sqrt(a0 / a2)` for weights `a`.
///
/// The ends are plane sections of the cone (ellipse arcs, [`Round::section`]), so the face is
/// trimmed by them: each end arc's pcurve, at the arc's own parameter `s`, is that change of
/// parameter for v and its height for u, the rational cubic `[u W D, v W D, W D]` (`W` the
/// arc's weight, `D = mu0 (1 - s) + mu1 s` the change's denominator). Each contact line's
/// pcurve is a line of constant v.
fn cone_face(round: &Round, ends: [&End; 2], open: [bool; 2]) -> Option<RoundFace> {
    if open != [true, true] {
        return None;
    }
    let cone = round.cone()?;
    let [e0, e1] = ends;
    let [p0, p1] = e0.contacts;
    let c0 = e0.centre;
    let length = dot(sub(e1.centre, c0), round.d);
    if !exceeds(length, 0.0) {
        return None;
    }
    // the contact lines' parameter: the edge between the ends, run on half its length past
    // each end, as [`round_face`]'s are
    let (t0, t1) = (0.25, 0.75);
    let line = |a: V3, b: V3| {
        let step = scale(sub(b, a), 1.0 / (t1 - t0));
        Curve::Line {
            start: sub(a, scale(step, t0)),
            end: add(b, scale(step, 1.0 - t1)),
        }
    };
    let lines = [
        line(e0.contacts[0], e1.contacts[0]),
        line(e0.contacts[1], e1.contacts[1]),
    ];
    // u runs along the edge (up the cone's axis, toward the larger radius, where `sense` is
    // 1; down it where the radius falls along the edge, -1); v runs to side `u0_side` (which
    // would be the one at u = 0 of a net laid out as a constant round's is), so that the natural
    // normal, du x dv, points away from the axis
    let sense = if exceeds(dot(cone.axis, round.d), 0.0) {
        1.0
    } else {
        -1.0
    };
    let along = scale(cone.axis, sense);
    let toward1 = sub(p1, p0);
    let u0_side = usize::from(!exceeds(dot(cross(toward1, along), sub(p0, c0)), 0.0));
    let across_of = |side: usize| if side == u0_side { 1.0 } else { 0.0 };
    // heights up the axis from the start's centre, and that centre's own above the apex
    let height = |p: V3| dot(sub(p, c0), cone.axis);
    let base = dot(sub(c0, cone.apex), cone.axis);
    // each end's ball: its circle's centre on the axis, and where the circle's tangents at the
    // two contacts meet (`middle` the cosine of half the turn between them)
    let hub = |end: &End| -> V3 {
        let [p, _] = end.contacts;
        add(
            end.centre,
            scale(cone.axis, dot(sub(p, end.centre), cone.axis)),
        )
    };
    let hubs = [hub(e0), hub(e1)];
    let (arm0, arm1) = (unit(sub(p0, hubs[0]))?, unit(sub(p1, hubs[0]))?);
    let half = 0.5 * (1.0 + dot(arm0, arm1));
    if !(exceeds(half, 0.0) && exceeds(1.0, half)) {
        return None;
    }
    let middle = half.sqrt();
    let meet = |end: &End, hub: V3| -> V3 {
        let [p, q] = end.contacts;
        add(hub, scale(sub(scale(add(p, q), 0.5), hub), 1.0 / half))
    };
    let meets = [meet(e0, hubs[0]), meet(e1, hubs[1])];
    // each end's arc as the face's loop runs it (from side `u0_side` at the start, back at the end),
    // as homogeneous control points [w p, w]
    let arc_of = |end: &End, side: usize| -> Option<[[f64; 4]; 3]> {
        let (a, b) = (*end.contacts.get(side)?, *end.contacts.get(1 - side)?);
        let Curve::RationalSpline { homogeneous, .. } = round.section(end, a, b)?.1 else {
            return None;
        };
        let [h0, h1, h2] = homogeneous.as_slice() else {
            return None;
        };
        Some([*h0, *h1, *h2])
    };
    let other = 1 - u0_side;
    let arcs3 = [arc_of(e0, u0_side)?, arc_of(e1, other)?];
    let point = |h: &[f64; 4]| -> Option<V3> {
        exceeds(h[3], 0.0).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
    };
    // the net's reach along the edge: the end arcs' own, as signed heights `sense h`. Each arc is
    // symmetric about the plane midway between the faces, and a height along the axis turns once
    // on it, at its middle: its ends and its middle bound it. (Its control points reach further,
    // on a steep round far toward the apex, where there is no room to extend the net.)
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for arc in &arcs3 {
        let [a, m, b] = arc;
        let mut mid = [0.0_f64; 4];
        for (out, ((x, y), z)) in mid.iter_mut().zip(a.iter().zip(m).zip(b)) {
            *out = x + 2.0 * y + z;
        }
        for h in [a, &mid, b] {
            let z = height(point(h)?);
            if !exceeds(base + z, 0.0) {
                return None;
            }
            lo = lo.min(sense * z);
            hi = hi.max(sense * z);
        }
    }
    if !exceeds(hi - lo, 0.0) {
        return None;
    }
    let along_of = |h: f64| (sense * h - lo) / (hi - lo);
    // the rows across, at heights lo and hi and at the thirds between: each control point runs
    // along its line between the two ends' balls, so the outer ones stay on the planes and a
    // slight taper, whose apex is far off, loses no digits to it
    let (g0, g1) = (height(p0), height(e1.contacts[0]));
    let share = |m: f64| (sense * m - g0) / (g1 - g0);
    let lerp = |a: V3, b: V3, m: f64| add(a, scale(sub(b, a), share(m)));
    let (near, far) = (other, u0_side);
    let homogeneous = [lo, lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0, hi]
        .iter()
        .map(|&m| {
            [
                (
                    lerp(*e0.contacts.get(near)?, *e1.contacts.get(near)?, m),
                    1.0,
                ),
                (lerp(meets[0], meets[1], m), middle),
                (lerp(*e0.contacts.get(far)?, *e1.contacts.get(far)?, m), 1.0),
            ]
            .iter()
            .map(|&(p, w)| Some([p[0] * w, p[1] * w, p[2] * w, w]))
            .collect()
        })
        .collect::<Option<Vec<Vec<[f64; 4]>>>>()?;
    let net = Surface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous,
    };
    // each end arc's pcurve: its u by a change of its own parameter (linear [D] times its
    // quadratic weight [W], in Bernstein form), v its height
    let times = |l: [f64; 2], q: [f64; 3]| -> [f64; 4] {
        [
            l[0] * q[0],
            (2.0 * l[0] * q[1] + l[1] * q[0]) / 3.0,
            (l[0] * q[2] + 2.0 * l[1] * q[1]) / 3.0,
            l[1] * q[2],
        ]
    };
    let pcurve = |h: &[[f64; 4]; 3], [ua, ub]: [f64; 2]| -> Option<Curve2> {
        let w = [h[0][3], h[1][3], h[2][3]];
        let z = [
            height(point(&h[0])?),
            height(point(&h[1])?),
            height(point(&h[2])?),
        ];
        let mu0 = (w[0] * (base + z[0]) / (w[2] * (base + z[2]))).sqrt();
        if !(mu0.is_finite() && exceeds(mu0, 0.0)) {
            return None;
        }
        let weight = times([mu0, 1.0], w);
        let across = times([ua * mu0, ub], w);
        let along = times(
            [mu0, 1.0],
            [
                w[0] * along_of(z[0]),
                w[1] * along_of(z[1]),
                w[2] * along_of(z[2]),
            ],
        );
        Some(Curve2::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            homogeneous: along
                .iter()
                .zip(&across)
                .zip(&weight)
                .map(|((u, v), w)| [*u, *v, *w])
                .collect(),
        })
    };
    let arcs = [
        pcurve(&arcs3[0], [1.0, 0.0])?,
        pcurve(&arcs3[1], [0.0, 1.0])?,
    ];
    let contact = |side: usize| -> Option<Curve2> {
        Some(Curve2::Spline {
            knots: vec![t0, t0, t1, t1],
            points: vec![
                [along_of(height(*e0.contacts.get(side)?)), across_of(side)],
                [along_of(height(*e1.contacts.get(side)?)), across_of(side)],
            ],
        })
    };
    // the balls of the net's first and last row
    let radius = |end: &End| norm(sub(end.contacts[0], end.centre));
    let (r0, r1) = (radius(e0), radius(e1));
    let ball = |m: f64| (lerp(c0, e1.centre, m), r0 + (r1 - r0) * share(m));
    let ((first_centre, first_radius), (last_centre, last_radius)) = (ball(lo), ball(hi));
    let rail = |side: usize| -> Option<[V3; 2]> {
        let (a, b) = (*e0.contacts.get(side)?, *e1.contacts.get(side)?);
        Some([lerp(a, b, lo), lerp(a, b, hi)])
    };
    Some(RoundFace {
        label: net.clone(),
        rolling: Some(LinearRolling {
            centres: [first_centre, last_centre],
            radii: [first_radius, last_radius],
            rails: [rail(near)?, rail(far)?],
        }),
        net,
        domain: [[0.0, 1.0], [0.0, 1.0]],
        u0_side,
        lines,
        interval: [t0, t1],
        arcs,
        contacts: [contact(0)?, contact(1)?],
    })
}

/// A corner's face: the ball's triangle as a patch carrying its sphere, its net and its box.
#[derive(Clone, Debug)]
pub struct CornerFace {
    /// The ball patch's label (its sphere).
    pub label: Surface,
    /// The patch: one rational Bézier patch, `homogeneous[i][j]` with i along u.
    pub net: Surface,
    /// Its box.
    pub domain: [[f64; 2]; 2],
    /// Its normal points out of the material.
    centre: V3,
    convex: bool,
}

/// The corner where three rounds of `radius` meet: the ball centred at `ball`'s triangle
/// between the `contacts`, its normal out of the material (`convex`: the rounds take material
/// away). `None` where the triangle is not one patch.
///
/// # Errors
///
/// A cancellation, and the kernel's failures building the patch.
pub fn corner_face(
    k: &Kernel,
    ball: V3,
    radius: f64,
    contacts: [V3; 3],
    convex: bool,
) -> crate::Result<Option<CornerFace>> {
    let v3 = |a: V3| Vec3::new(a[0], a[1], a[2]);
    let dirs: Option<Vec<Vec3>> = contacts
        .iter()
        .map(|p| unit(sub(*p, ball)).map(v3))
        .collect();
    let Some([d0, d1, d2]) = dirs.and_then(|d| <[Vec3; 3]>::try_from(d).ok()) else {
        return Ok(None);
    };
    let Some(surface) = ball_triangle_face(k, v3(ball), radius, &[d0, d1, d2], !convex)? else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let face = record_face(k, &surface, &domain)?;
    let (Surface::BallPatch { .. }, Some(net @ Surface::RationalSpline { .. }), true) =
        (&face.surface, &face.nurbs, face.agrees)
    else {
        return Ok(None);
    };
    Ok(Some(CornerFace {
        label: face.surface.clone(),
        net: net.clone(),
        domain: face.domain,
        centre: ball,
        convex,
    }))
}

impl CornerFace {
    /// Whether the loop through the contacts `corners` (in its order) runs clockwise about the
    /// face's outward normal, so that it must be turned; `None` where they lie on one line.
    #[must_use]
    pub fn turns(&self, corners: [V3; 3]) -> Option<bool> {
        let [pa, pb, pc] = corners;
        let middle = scale(add(add(pa, pb), pc), 1.0 / 3.0);
        let out = scale(
            sub(middle, self.centre),
            if self.convex { 1.0 } else { -1.0 },
        );
        let turn = dot(cross(sub(pb, pa), sub(pc, pa)), out);
        (turn != 0.0 && turn.is_finite()).then_some(turn < 0.0)
    }

    /// The pcurve on the patch of `arc` (an end arc's rational quadratic, [`arc`]), lying
    /// along one of the patch's sides: that side's (u, v) line run in the arc's own parameter.
    /// Two rational parametrisations of one circular arc with the same ends differ by a linear
    /// fractional change of parameter fixing them, so on each of the arc's spans (one to a
    /// square turn, two past it) the pcurve is a rational line, its weights from where the side
    /// passes the span's middle; over two spans, a rational polyline of degree 1 through the
    /// side's point at the arc's knot. `None` where the arc is not along a side, or the pcurve
    /// does not lift onto it.
    #[must_use]
    pub fn pcurve(&self, arc: &Curve) -> Option<Curve2> {
        let Curve::RationalSpline { homogeneous: a, .. } = arc else {
            return None;
        };
        // one span or two, each a rational quadratic
        let spans = match a.len() {
            3 => return self.one_span_pcurve(arc),
            5 => 2,
            _ => return None,
        };
        let span = |i: usize| a.get(2 * i..2 * i + 3);
        let Surface::RationalSpline {
            homogeneous: net, ..
        } = &self.net
        else {
            return None;
        };
        let (first, last) = (net.first()?, net.last()?);
        let [[u0, u1], [v0, v1]] = self.domain;
        let far: Vec<[f64; 4]> = net
            .iter()
            .map(|row| row.last().copied())
            .collect::<Option<_>>()?;
        // the sides: (control points along it, its (u, v) at the side's parameter 0 and 1)
        let sides: [Side2; 3] = [
            (first, [u0, v0], [u0, v1]),
            (last, [u1, v0], [u1, v1]),
            (&far, [u0, v1], [u1, v1]),
        ];
        let (start, end) = (bezier(span(0)?, 0.0)?, bezier(span(spans - 1)?, 1.0)?);
        let size = norm(sub(end, start)).max(1.0);
        for (side, uv0, uv1) in sides {
            let (s0, s1) = (bezier(side, 0.0)?, bezier(side, 1.0)?);
            if !((same_point(s0, start, size) && same_point(s1, end, size))
                || (same_point(s0, end, size) && same_point(s1, start, size)))
            {
                continue;
            }
            // the side's parameter at a point of the arc, by bisection along the chord
            let chord = sub(s1, s0);
            let param = |p: V3| -> Option<f64> {
                let (mut lo, mut hi) = (0.0f64, 1.0f64);
                for _ in 0..80 {
                    let mid = 0.5 * (lo + hi);
                    if dot(sub(bezier(side, mid)?, p), chord) < 0.0 {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                Some(0.5 * (lo + hi))
            };
            // the side's parameter at each span's ends, and each span's linear fractional map
            let mut at = Vec::new();
            at.push(if same_point(s0, start, size) {
                0.0
            } else {
                1.0
            });
            let mut ratios = Vec::new();
            for i in 0..spans {
                let h = span(i)?;
                let p_end = if i + 1 == spans {
                    1.0 - *at.first()?
                } else {
                    param(bezier(h, 1.0)?)?
                };
                let p_start = *at.last()?;
                let q = (param(bezier(h, 0.5)?)? - p_start) / (p_end - p_start);
                if !(q > 1e-9 && q < 1.0 - 1e-9) {
                    return None;
                }
                let ratio = q / (1.0 - q);
                // p(t) = p_start + (p_end - p_start) l t / ((1 - t) + l t)
                let map =
                    |t: f64| p_start + (p_end - p_start) * ratio * t / ((1.0 - t) + ratio * t);
                for t in [0.25, 0.75] {
                    if !same_point(bezier(side, map(t))?, bezier(h, t)?, size) {
                        return None;
                    }
                }
                ratios.push(ratio);
                at.push(p_end);
            }
            let uv = |p: f64| {
                [
                    uv0[0] + p * (uv1[0] - uv0[0]),
                    uv0[1] + p * (uv1[1] - uv0[1]),
                ]
            };
            // weights: w0 = 1, each next its span's ratio times the one before
            let mut w = 1.0;
            let mut homogeneous = Vec::new();
            for (i, &p) in at.iter().enumerate() {
                if i > 0 {
                    w *= *ratios.get(i - 1)?;
                }
                let q = uv(p);
                homogeneous.push([q[0] * w, q[1] * w, w]);
            }
            let knots = vec![0.0, 0.0, 0.5, 1.0, 1.0];
            return Some(Curve2::RationalSpline { knots, homogeneous });
        }
        None
    }

    /// [`CornerFace::pcurve`] of an arc of one span (a square turn or less), as it always was
    /// built: the pcurve on the patch of `arc` (an end arc's rational quadratic, [`arc`]), lying
    /// along one of the patch's sides: that side's (u, v) line run in the arc's own parameter.
    /// Two rational parametrisations of one circular arc with the same ends differ by a linear
    /// fractional change of parameter fixing them, so the pcurve is a rational line, its
    /// weights from where the side passes the arc's middle. `None` where the arc is not along
    /// a side, or the pcurve does not lift onto it.
    fn one_span_pcurve(&self, arc: &Curve) -> Option<Curve2> {
        let Curve::RationalSpline { homogeneous: a, .. } = arc else {
            return None;
        };
        // one span: a side of the patch is one rational quadratic
        if a.len() != 3 {
            return None;
        }
        let Surface::RationalSpline {
            homogeneous: net, ..
        } = &self.net
        else {
            return None;
        };
        let (first, last) = (net.first()?, net.last()?);
        let [[u0, u1], [v0, v1]] = self.domain;
        let far: Vec<[f64; 4]> = net
            .iter()
            .map(|row| row.last().copied())
            .collect::<Option<_>>()?;
        // the sides: (control points along it, its (u, v) at the side's parameter 0 and 1)
        let sides: [Side2; 3] = [
            (first, [u0, v0], [u0, v1]),
            (last, [u1, v0], [u1, v1]),
            (&far, [u0, v1], [u1, v1]),
        ];
        let (start, end) = (bezier(a, 0.0)?, bezier(a, 1.0)?);
        let size = norm(sub(end, start)).max(1.0);
        for (side, uv0, uv1) in sides {
            let (s0, s1) = (bezier(side, 0.0)?, bezier(side, 1.0)?);
            let forward = if same_point(s0, start, size) && same_point(s1, end, size) {
                true
            } else if same_point(s0, end, size) && same_point(s1, start, size) {
                false
            } else {
                continue;
            };
            // the side's parameter at the arc's middle, by bisection along the chord
            let middle = bezier(a, 0.5)?;
            let chord = sub(s1, s0);
            let (mut lo, mut hi) = (0.0f64, 1.0f64);
            for _ in 0..80 {
                let mid = 0.5 * (lo + hi);
                if dot(sub(bezier(side, mid)?, middle), chord) < 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let pm = 0.5 * (lo + hi);
            if !(pm > 1e-9 && pm < 1.0 - 1e-9) {
                return None;
            }
            let ratio = pm / (1.0 - pm);
            // forward: p(t) = l t / ((1 - t) + l t); backward: p(t) = l (1 - t) / (l (1 - t) + t)
            let at = |t: f64| {
                if forward {
                    ratio * t / ((1.0 - t) + ratio * t)
                } else {
                    ratio * (1.0 - t) / (ratio * (1.0 - t) + t)
                }
            };
            for t in [0.25, 0.75] {
                if !same_point(bezier(side, at(t))?, bezier(a, t)?, size) {
                    return None;
                }
            }
            let (uv_a, uv_b, wa, wb) = if forward {
                (uv0, uv1, 1.0, ratio)
            } else {
                (uv1, uv0, ratio, 1.0)
            };
            return Some(Curve2::RationalSpline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                homogeneous: vec![
                    [uv_a[0] * wa, uv_a[1] * wa, wa],
                    [uv_b[0] * wb, uv_b[1] * wb, wb],
                ],
            });
        }
        None
    }
}

/// A round face of a body built from [`round_face`], for [`keep_definitions`]: the face, the
/// two plane faces it rolls on, its radius and a point of its axis.
#[derive(Clone, Copy, Debug)]
pub struct KeptRound {
    /// The round's face.
    pub face: FaceId,
    /// The faces it rolls on: side 0's and side 1's.
    pub supports: [FaceId; 2],
    /// Its radius.
    pub radius: f64,
    /// A point of its axis.
    pub centre: V3,
    /// It runs along an arc about its supports' common axis (the circle class), not a line:
    /// the class reads each support's quadric and the ball's offset from it where the ball
    /// touches it (`centre` dropped onto the support), not at the middle of its box.
    pub arc: bool,
}

/// A face of a body built from [`round_face`] for a round whose radius varies, for
/// [`keep_definitions`].
#[derive(Clone, Copy, Debug)]
pub struct KeptLinear {
    /// The round's face.
    pub face: FaceId,
    /// Its balls.
    pub rolling: LinearRolling,
}

/// A corner face of a body built from [`corner_face`], for [`keep_definitions`]: the face, its
/// ball's centre and radius.
#[derive(Clone, Copy, Debug)]
pub struct KeptCorner {
    /// The corner's face.
    pub face: FaceId,
    /// The ball's centre.
    pub centre: V3,
    /// The ball's radius.
    pub radius: f64,
}

/// Each round's and corner's face of `b` given the definition the fillet sessions give theirs:
/// a round, the exact round of the line class on its two planes, or of the circle class on
/// its plane and its cylinder (#2485); a corner, the ball's
/// corner on its sphere bounded by its loop's curves (#2357); each certified on its face's net,
/// as the sessions certify theirs. A round whose radius varies becomes the rolling-ball blend of
/// its law, as the sessions' is, on its own net ([`linear_blend`]).
///
/// # Errors
///
/// A face, edge or surface `b` does not have; the definitions' construction and certificates.
pub fn keep_definitions(
    k: &Kernel,
    b: &mut Brep,
    rounds: &[KeptRound],
    corners: &[KeptCorner],
    linear: &[KeptLinear],
) -> crate::Result<()> {
    use crate::blend::fillet_exact::ClassInputs;
    use crate::math::Point2;
    use crate::nurbs::knots::Side as KnotSide;
    use crate::surface::procedural_blend::corner::CornerDefinition;
    use crate::surface::procedural_blend::exact::{ExactClass, ExactRound};
    let v3 = |a: V3| Vec3::new(a[0], a[1], a[2]);
    let missing = || crate::SolidError::invalid_input(OP_KEEP, "a face without its surface");
    for round in rounds {
        let centre = v3(round.centre);
        let mut supports = Vec::new();
        let mut uv = [Point2::new(0.0, 0.0); 2];
        let mut offsets = [0.0; 2];
        for ((&f, uv), offset) in round.supports.iter().zip(&mut uv).zip(&mut offsets) {
            let face = b.face(f)?;
            let surface = face.surface.as_ref().ok_or_else(missing)?;
            *uv = if round.arc {
                // where the ball touches it: a curved support's offset from the ball's centre
                // is the radius there only
                let drop = surface.drop_point::<crate::surface::surface::p4::NoObject>(
                    k,
                    centre,
                    &face.uv_domain,
                    &crate::surface::surface::p5::DropPointOptions::default(),
                )?;
                if !drop.success {
                    return Err(missing());
                }
                drop.result_uv
            } else {
                face.uv_domain.evaluate(0.5, 0.5)
            };
            let at = surface.evaluate_point(k, *uv)?;
            let normal = surface.evaluate_normal(k, *uv, KnotSide::Left, KnotSide::Left)?;
            *offset = (centre - at).dot(normal);
            supports.push(surface.copy(k)?);
        }
        let [s0, s1] = supports.as_slice() else {
            return Err(missing());
        };
        let inputs = ClassInputs {
            uv,
            offsets,
            centre,
            tol: b.tolerance(),
            ball_on_collapsed: false,
            radii_can_change: false,
        };
        let class = if round.arc {
            ExactClass::Circle
        } else {
            ExactClass::Line
        };
        let definition = ExactRound::create(k, class, [s0, s1], round.radius, None, inputs)?;
        let surface = b
            .face_mut(round.face)?
            .surface
            .as_mut()
            .ok_or_else(missing)?;
        // a round along an arc held as its torus is held as the fillet sessions hold the
        // circle class's rounds: the surface of revolution its net is (the section turned about
        // the axis, the same net and parameters), which its record keeps with its definition
        if round.arc
            && matches!(
                surface.kind(),
                crate::surface::surface::SurfaceKind::Torus(_)
            )
        {
            let form = crate::blend::fillet_section::station::as_b_spline(k, surface)?
                .ok_or_else(missing)?
                .into_owned();
            let mut revolution =
                crate::surface::implicit::AnalyticSupport::derive_revolution(k, &form)?;
            // the face owns it as it owned the torus, at the face's tolerance
            revolution.set_owner(surface.set_owner(None));
            *surface = revolution;
            b.sync_face_surface_tolerance(round.face)?;
        }
        let surface = b
            .face_mut(round.face)?
            .surface
            .as_mut()
            .ok_or_else(missing)?;
        definition.recertify(k, surface)?;
        surface.set_exact_round(Some(definition));
    }
    for corner in corners {
        let mut boundary = Vec::new();
        for e in crate::topology::face::p4::edges(b, corner.face, None, false, None)? {
            let curve = b.edge(e)?.curve.as_ref().ok_or_else(missing)?;
            boundary.push(crate::blend::fillet_corner::p1::nurbs_curve(curve)?.clone());
        }
        let definition = CornerDefinition::ball(v3(corner.centre), corner.radius, boundary)?;
        let surface = b
            .face_mut(corner.face)?
            .surface
            .as_mut()
            .ok_or_else(missing)?;
        definition.recertify(k, surface)?;
        surface.set_corner_definition(definition);
    }
    for round in linear {
        let tolerance = b.tolerance();
        let surface = b
            .face_mut(round.face)?
            .surface
            .as_mut()
            .ok_or_else(missing)?;
        // (the net's own parameters: the face keeps its domain and trims, and its surface's owner)
        let mut blend = linear_blend(k, surface, &round.rolling, tolerance)?;
        blend.set_owner(surface.owner());
        *surface = blend;
        b.sync_face_surface_tolerance(round.face)?;
    }
    Ok(())
}

/// The rolling-ball blend of a radius running linearly along the line of the balls' centres, on
/// `net`, its cone's own ([`cone_face`]): the definition a fillet session writes for such a round,
/// its two stations the net's first and last row. The net lies on the definition to rounding;
/// how far it is proved to, whatever "Certify geometry" says, is the bound the definition states.
fn linear_blend(
    k: &Kernel,
    net: &crate::surface::surface::Surface,
    rolling: &LinearRolling,
    tolerance: f64,
) -> crate::Result<crate::surface::surface::Surface> {
    use crate::blend::fillet_section::recertify::rebound;
    use crate::geom::extent2d::Extent2d;
    use crate::math::{Point3, Vec2};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::surface::plane::Plane;
    use crate::surface::procedural_blend::{BlendDefinitionInput, ProceduralBlend};
    use crate::surface::surface::{Surface as KernelSurface, SurfaceKind};
    let v3 = |a: V3| Vec3::new(a[0], a[1], a[2]);
    let refused = |why: &'static str| crate::SolidError::invalid_input(OP_KEEP, why);
    let SurfaceKind::BSpline(net) = net.kind() else {
        return Err(refused("a varying round's face is not its net"));
    };
    let [c0, c1] = rolling.centres;
    let [r0, r1] = rolling.radii;
    // each face the ball rolls on: its plane by the first contact, x along the rail, its normal
    // toward the ball, wide enough for every contact
    let mut supports = Vec::new();
    let mut seeds = Vec::new();
    for [p0, p1] in rolling.rails {
        let x = v3(sub(p1, p0));
        let normal = v3(sub(c0, p0));
        let length = x.length();
        let room = length + r0.max(r1);
        supports.push(KernelSurface::from(Plane::new(
            v3(p0),
            x,
            normal.cross(x),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-room, -room, length + room, room),
        )));
        seeds.push(BSplineCurve::create_line_segment(
            2,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(length, 0.0, 0.0),
        )?);
    }
    let ([s0, s1], [seed0, seed1]) = (supports.as_slice(), seeds.as_slice()) else {
        return Err(refused("a round rolls on two faces"));
    };
    let leader = BSplineCurve::create_line_segment(3, v3(c0), v3(c1))?;
    let law =
        BSplineCurve::create_line_segment(3, Point3::new(r0, 0.0, 0.0), Point3::new(r1, 0.0, 0.0))?;
    let input = BlendDefinitionInput {
        supports: [s0, s1],
        sides: [1.0, 1.0],
        offsets: [r0, r0],
        law: Some(&law),
        order: 1,
        thumbweight: 0.0,
        leader: &leader,
        seeds: [seed0, seed1],
        bound: tolerance,
        chamfer: None,
    };
    let mut blend = ProceduralBlend::create(k, net, &input, |order, _| order == 1)?;
    // proved in closed form, to rounding; stated a tenth of the tolerance, the most a net's bound
    // may be for the net to answer for its definition, which a version without the closed form
    // can prove too
    let stated = 0.1 * tolerance;
    if rebound(k, &blend, stated)?.is_none() {
        return Err(refused("the cone's net is not proved on its rolling ball"));
    }
    blend.def.bound = stated;
    // (as the sessions mark theirs, so no version refuses to read it)
    if k.uncertified() {
        blend.mark_uncertified();
    }
    Ok(KernelSurface::from(blend))
}

const OP_KEEP: &str = "blend::exact_round::keep_definitions";

/// A rational Bézier curve's point at `p` in [0, 1], from its homogeneous control points.
fn bezier(h: &[[f64; 4]], p: f64) -> Option<V3> {
    let mut q: Vec<[f64; 4]> = h.to_vec();
    while q.len() > 1 {
        q = q
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some([
                    a[0] + p * (b[0] - a[0]),
                    a[1] + p * (b[1] - a[1]),
                    a[2] + p * (b[2] - a[2]),
                    a[3] + p * (b[3] - a[3]),
                ]),
                _ => None,
            })
            .collect();
    }
    let [x, y, z, w] = *q.first()?;
    (w > 0.0).then(|| [x / w, y / w, z / w])
}

/// The pcurve on `plane` of an edge on `curve` (a line, or a circle on its rational form
/// `nurbs`) over `interval`, exact: the plane's (u, v) are an affine image of space; with the
/// (u, v) of its control points, which hold it. `None` for another curve.
#[must_use]
pub fn plane_pcurve(
    plane: &Surface,
    curve: &Curve,
    nurbs: Option<&Curve>,
    interval: [f64; 2],
) -> Option<(Curve2, Vec<[f64; 2]>)> {
    let plane = Plane::of(plane)?;
    let [lo, hi] = interval;
    match (curve, nurbs) {
        (Curve::Line { start, end }, None) => {
            let dir = sub(*end, *start);
            let a = plane.uv(add(*start, scale(dir, lo)))?;
            let b = plane.uv(add(*start, scale(dir, hi)))?;
            Some((
                Curve2::Spline {
                    knots: vec![lo, lo, hi, hi],
                    points: vec![a, b],
                },
                vec![a, b],
            ))
        }
        // an arc's or (a cone's end) an ellipse's rational form in the plane: its homogeneous
        // control points in the plane's (u, v), the same curve
        (
            Curve::Circle { .. } | Curve::Ellipse { .. },
            Some(Curve::RationalSpline { knots, homogeneous }),
        ) => {
            let mut h = Vec::new();
            let mut pts = Vec::new();
            for c in homogeneous {
                let w = c[3];
                if !exceeds(w, 0.0) {
                    return None;
                }
                let p = plane.uv([c[0] / w, c[1] / w, c[2] / w])?;
                h.push([p[0] * w, p[1] * w, w]);
                pts.push(p);
            }
            Some((
                Curve2::RationalSpline {
                    knots: knots.clone(),
                    homogeneous: h,
                },
                pts,
            ))
        }
        _ => None,
    }
}

/// `domain` grown round the (u, v) `points`.
#[must_use]
pub fn grown(domain: [[f64; 2]; 2], points: &[[f64; 2]]) -> [[f64; 2]; 2] {
    let [[mut u0, mut u1], [mut v0, mut v1]] = domain;
    for p in points {
        u0 = u0.min(p[0]);
        u1 = u1.max(p[0]);
        v0 = v0.min(p[1]);
        v1 = v1.max(p[1]);
    }
    [[u0, u1], [v0, v1]]
}

/// An edge of a plane face for [`plane_loops_hold`].
pub struct PlaneEdge<'a> {
    /// Its curve.
    pub curve: &'a Curve,
    /// The curve's rational form, where it has one.
    pub nurbs: Option<&'a Curve>,
    /// Its interval on the curve.
    pub interval: [f64; 2],
    /// Its vertices.
    pub vertices: [u32; 2],
    /// Their points.
    pub points: [V3; 2],
    /// Whether the rounds made it or cut it back.
    pub changed: bool,
    /// The face's loop it is on.
    pub r#loop: usize,
}

/// What a plane face's edge is in the face's (u, v).
enum Piece {
    /// A polyline along it: exact for a line, on the curve for an arc.
    Path(Vec<[f64; 2]>),
    /// A box round it (a curve this check does not follow).
    Box([f64; 2], [f64; 2]),
}

/// Whether the loops of a plane face (on `plane`, its box `domain`) are simple and nested: no
/// changed edge crosses or touches another of the face's edges but at a vertex they share, and
/// every loop but the outer lies inside the outer. `None` where an edge cannot be followed.
#[must_use]
pub fn plane_loops_hold(
    plane: &Surface,
    domain: [[f64; 2]; 2],
    edges: &[PlaneEdge<'_>],
    tolerance: f64,
) -> Option<bool> {
    let plane = Plane::of(plane)?;
    let mut pieces: Vec<Piece> = Vec::new();
    for e in edges {
        let piece = match (e.curve, e.nurbs) {
            (Curve::Line { start, end }, None) => {
                let dir = sub(*end, *start);
                let [lo, hi] = e.interval;
                Piece::Path(vec![
                    plane.uv(add(*start, scale(dir, lo)))?,
                    plane.uv(add(*start, scale(dir, hi)))?,
                ])
            }
            (
                Curve::Circle { .. } | Curve::Ellipse { .. },
                Some(Curve::RationalSpline { knots, homogeneous }),
            ) if e.changed && e.interval == [0.0, 1.0] => {
                let mut path = Vec::new();
                for i in 0..=32 {
                    path.push(plane.uv(arc_point(knots, homogeneous, f64::from(i) / 32.0)?)?);
                }
                Piece::Path(path)
            }
            _ => {
                let pts: Vec<[f64; 2]> = curve_points(e.curve, e.nurbs, e.interval)?
                    .iter()
                    .map(|p| plane.uv(*p))
                    .collect::<Option<_>>()?;
                let lo = pts
                    .iter()
                    .fold([f64::INFINITY; 2], |m, p| [m[0].min(p[0]), m[1].min(p[1])]);
                let hi = pts.iter().fold([f64::NEG_INFINITY; 2], |m, p| {
                    [m[0].max(p[0]), m[1].max(p[1])]
                });
                Piece::Box(lo, hi)
            }
        };
        pieces.push(piece);
    }
    let [[u0, u1], [v0, v1]] = domain;
    let eps = 1e-9 * (u1 - u0).abs().max((v1 - v0).abs()).max(1.0) + 10.0 * tolerance;
    for (i, (ea, pa)) in edges.iter().zip(&pieces).enumerate() {
        if !ea.changed {
            continue;
        }
        let Piece::Path(a) = pa else {
            return None;
        };
        for (j, (eb, pb)) in edges.iter().zip(&pieces).enumerate() {
            if i == j {
                continue;
            }
            let shared: Vec<[f64; 2]> = ea
                .vertices
                .iter()
                .zip(&ea.points)
                .filter(|(v, _)| eb.vertices.contains(v))
                .map(|(_, p)| plane.uv(*p))
                .collect::<Option<_>>()?;
            let at_shared = |x: [f64; 2]| {
                shared
                    .iter()
                    .any(|s| det::hypot(x[0] - s[0], x[1] - s[1]) <= eps)
            };
            match pb {
                Piece::Path(b) => {
                    for sa in a.windows(2) {
                        for sb in b.windows(2) {
                            if let ([a0, a1], [b0, b1]) = (sa, sb) {
                                if let Some(x) = segments_meet(*a0, *a1, *b0, *b1, eps) {
                                    if !at_shared(x) {
                                        return Some(false);
                                    }
                                }
                            }
                        }
                    }
                }
                Piece::Box(lo, hi) => {
                    let inside = |p: &[f64; 2]| {
                        p[0] >= lo[0] - eps
                            && p[0] <= hi[0] + eps
                            && p[1] >= lo[1] - eps
                            && p[1] <= hi[1] + eps
                    };
                    let corners = [*lo, [hi[0], lo[1]], *hi, [lo[0], hi[1]], *lo];
                    let crosses = a.windows(2).any(|sa| {
                        corners.windows(2).any(|c| match (sa, c) {
                            ([a0, a1], [c0, c1]) => {
                                segments_meet(*a0, *a1, *c0, *c1, eps).is_some()
                            }
                            _ => true,
                        })
                    });
                    if a.iter().any(inside) || crosses {
                        return Some(false);
                    }
                }
            }
        }
    }
    // nesting: the loop of the largest area is the outer, every other one lies inside it
    let loops = edges.iter().map(|e| e.r#loop).max().map_or(0, |m| m + 1);
    if loops > 1 {
        let polys: Vec<Vec<[f64; 2]>> = (0..loops)
            .map(|li| {
                edges
                    .iter()
                    .zip(&pieces)
                    .filter(|(e, _)| e.r#loop == li)
                    .flat_map(|(_, p)| match p {
                        Piece::Path(x) => x.clone(),
                        Piece::Box(lo, hi) => vec![*lo, *hi],
                    })
                    .collect()
            })
            .collect();
        let area = |p: &Vec<[f64; 2]>| -> f64 {
            p.iter()
                .zip(p.iter().cycle().skip(1))
                .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
                .sum::<f64>()
                .abs()
        };
        let (outer, ring) = polys
            .iter()
            .enumerate()
            .max_by(|a, b| area(a.1).total_cmp(&area(b.1)))?;
        for (li, p) in polys.iter().enumerate() {
            if li != outer && !p.iter().all(|x| inside_polygon(*x, ring)) {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Where segments `a0 a1` and `b0 b1` meet or come within `eps`, if they do.
fn segments_meet(
    a0: [f64; 2],
    a1: [f64; 2],
    b0: [f64; 2],
    b1: [f64; 2],
    eps: f64,
) -> Option<[f64; 2]> {
    let cr = |p: [f64; 2], q: [f64; 2]| p[0] * q[1] - p[1] * q[0];
    let r = [a1[0] - a0[0], a1[1] - a0[1]];
    let s = [b1[0] - b0[0], b1[1] - b0[1]];
    let (lr, ls) = (det::hypot(r[0], r[1]), det::hypot(s[0], s[1]));
    let denom = cr(r, s);
    if denom.abs() > 1e-12 * lr * ls {
        let w = [b0[0] - a0[0], b0[1] - a0[1]];
        let t = cr(w, s) / denom;
        let u = cr(w, r) / denom;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            return Some([a0[0] + t * r[0], a0[1] + t * r[1]]);
        }
    }
    // no crossing: they meet where an end of one is within eps of the other
    let nearest = |p: [f64; 2], o: [f64; 2], d: [f64; 2], l: f64| -> ([f64; 2], f64) {
        let t = if l > 0.0 {
            (((p[0] - o[0]) * d[0] + (p[1] - o[1]) * d[1]) / (l * l)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = [o[0] + t * d[0], o[1] + t * d[1]];
        (q, det::hypot(p[0] - q[0], p[1] - q[1]))
    };
    for (p, o, d, l) in [
        (a0, b0, s, ls),
        (a1, b0, s, ls),
        (b0, a0, r, lr),
        (b1, a0, r, lr),
    ] {
        let (q, gap) = nearest(p, o, d, l);
        if gap <= eps {
            return Some(q);
        }
    }
    None
}

/// Whether `p` is inside the closed polygon `ring` (crossing number).
fn inside_polygon(p: [f64; 2], ring: &[[f64; 2]]) -> bool {
    let mut inside = false;
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// The box round `points`.
#[must_use]
pub fn bounds(points: &[V3]) -> Option<Bounds> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in points {
        for ((l, h), x) in lo.iter_mut().zip(hi.iter_mut()).zip(p) {
            if !x.is_finite() {
                return None;
            }
            *l = l.min(*x);
            *h = h.max(*x);
        }
    }
    lo.iter().all(|x| x.is_finite()).then_some([lo, hi])
}

/// How far, in body tolerances, a linear round's end curves must leave a circle
/// ([`Round::ends_off_circle`]) for the round to be built on its cone.
///
/// An end curve nearer a circle than the tolerance a part's edges are read with is read as that
/// circle's arc (an outline swept from the round's end face is). The swept side is then a
/// cylinder that follows the cone's own end within a tolerance or so but not on it, and the two
/// surfaces, tangent to the same planes, cannot be told apart there: a block 38 x 42 x 59 with a
/// round of 4.812 to 4.929 (0.08 tolerances off a circle) had its end face pushed 1.335 into it
/// refused. Of 340 parts pushed in or out, the ones refused were of rounds 0.02 to 1.4 tolerances
/// off, and none was of one farther off. Ten keeps clear of them.
const OFF_CIRCLE: f64 = 10.0;

/// The least end radius of a linear round's cone ([`Round::linear`]), as a share of its
/// edge's length.
pub const LEAST_END_SHARE: f64 = 1.0e-3;

/// The largest extent of `points`' box along an axis, at least 1 (a size for tolerances that
/// scale with a part); 1 for no points or a point not finite.
#[must_use]
pub fn size_of(points: &[V3]) -> f64 {
    bounds(points).map_or(1.0, |[lo, hi]| {
        lo.iter().zip(hi).map(|(l, h)| h - l).fold(1.0, f64::max)
    })
}

/// Whether the clamped B-spline radius law of `degree`, `knots` and control radii `radii`
/// runs linearly from its first radius to its last: each control radius on that line at its
/// Greville abscissa, where a B-spline reproduces a linear function (its linear precision),
/// to `1e-12` of the largest radius.
#[must_use]
pub fn law_is_linear(degree: usize, knots: &[f64], radii: &[f64]) -> bool {
    let (Some(&first), Some(&last)) = (radii.first(), radii.last()) else {
        return false;
    };
    if degree == 0 || knots.len() != radii.len() + degree + 1 {
        return false;
    }
    let size = radii.iter().fold(0.0f64, |m, r| m.max(r.abs()));
    radii.iter().enumerate().all(|(i, &r)| {
        let g = knots
            .get(i + 1..=i + degree)
            .map_or(f64::NAN, |k| k.iter().sum::<f64>() / degree as f64);
        (r - (first + (last - first) * g)).abs() <= 1e-12 * size
    })
}

/// Whether two boxes come within `margin` of each other.
#[must_use]
pub fn overlap(a: &Bounds, b: &Bounds, margin: f64) -> bool {
    let ([alo, ahi], [blo, bhi]) = (a, b);
    alo.iter()
        .zip(ahi)
        .zip(blo.iter().zip(bhi))
        .all(|((al, ah), (bl, bh))| !(*al > bh + margin || *bl > ah + margin))
}

/// The tolerance of the edges and vertices the rounds make on a body whose intersection
/// tolerance is `body`: four times it, as the fillet sessions give theirs (their stitch's), so
/// that what is built after a round meets its edges as it met the sessions'.
#[must_use]
pub fn made_tolerance(body: f64) -> f64 {
    4.0 * body
}

/// The margin two boxes of a round of `radius` on a body of `tolerance` are kept apart by.
#[must_use]
pub fn margin(radius: f64, tolerance: f64) -> f64 {
    1e-6 * radius.max(1.0) + 10.0 * tolerance
}

/// Points whose box holds an edge on `curve` over `interval`: a line's ends, a NURBS form's or
/// a spline's control points. `None` for another curve.
#[must_use]
pub fn curve_points(curve: &Curve, nurbs: Option<&Curve>, interval: [f64; 2]) -> Option<Vec<V3>> {
    match nurbs.unwrap_or(curve) {
        Curve::Line { start, end } => {
            let dir = sub(*end, *start);
            Some(
                interval
                    .iter()
                    .map(|t| add(*start, scale(dir, *t)))
                    .collect(),
            )
        }
        Curve::Spline { points, .. } | Curve::Polyline { points } => Some(points.clone()),
        Curve::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .map(|h| (h[3] > 0.0).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]))
            .collect(),
        _ => None,
    }
}

/// Points whose box holds a face's surface: its NURBS form's control net (the whole surface),
/// or a spline surface's own. `None` for another surface (a plane's box is its edges').
#[must_use]
pub fn surface_points(surface: &Surface, nurbs: Option<&Surface>) -> Option<Vec<V3>> {
    match nurbs.unwrap_or(surface) {
        Surface::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .flatten()
            .map(|h| (h[3] > 0.0).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]))
            .collect(),
        Surface::Spline { points, .. } => Some(points.iter().flatten().copied().collect()),
        _ => None,
    }
}

/// Whether `surface` is a plane.
#[must_use]
pub fn is_plane(surface: &Surface) -> bool {
    Plane::of(surface).is_some()
}

pub mod chain;

#[cfg(test)]
mod tests;
