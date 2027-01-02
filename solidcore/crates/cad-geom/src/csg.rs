//! A solid written as a recipe (boxes, turned and drawn shapes, moved, joined, cut and
//! intersected), and whether a point lies in it (#14193): what a design written out as
//! constructive code stands for, so that it can be compared with the solid it was written from.
//!
//! Every function takes plain values and returns a value; none panics. No outside sources.

use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::sync::Arc;

use cad_values::{Plane, Vec2, Vec3};

use crate::affine::{IDENTITY, Matrix, apply_point, concat};
use crate::det::DetMath;
use crate::prelude::*;
use crate::ring::Ring;

/// A solid as a recipe.
#[derive(Clone, Debug)]
pub enum Solid {
    /// From the origin to these three lengths.
    Block([f64; 3]),
    /// About +Z from z = 0.
    Cone {
        /// The radius at z = 0.
        bottom: f64,
        /// The radius at `height`.
        top: f64,
        /// Up to this z.
        height: f64,
    },
    /// About the origin.
    Ball(f64),
    /// Closed outlines in XY (a point is inside when it lies in an odd number of them), from z = 0
    /// up to the height.
    Prism(Vec<Ring<Vec2>>, f64),
    /// Outlines in (distance from Z, height along Z), turned about Z by an angle in radians from
    /// the half plane of +X towards +Y.
    Turned(Vec<Ring<Vec2>>, f64),
    /// Triangles closed round the solid.
    Facets(Arc<Facets>),
    /// A solid placed; the matrix takes a point of the placed solid back to the solid.
    Placed(Box<Matrix>, Arc<Solid>),
    /// All of them together.
    Union(Vec<Arc<Solid>>),
    /// The first less all the others.
    Difference(Vec<Arc<Solid>>),
    /// What lies in every one of them.
    Intersection(Vec<Arc<Solid>>),
}

/// The triangles of a closed surface, with its box.
#[derive(Clone, Debug)]
pub struct Facets {
    points: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    low: [f64; 3],
    high: [f64; 3],
    /// A box round each [`RUN`] triangles, in their order: a mesh lists neighbours together, so a
    /// ray passes most of them by.
    runs: Vec<[[f64; 3]; 2]>,
}

/// How far round a corner material is looked for that a cut has left there.
const NEAR: f64 = 1e-4;

/// Triangles to a box of [`Facets`].
const RUN: usize = 24;

/// The box round these places.
fn box_of<'a>(places: impl IntoIterator<Item = &'a [f64; 3]>) -> [[f64; 3]; 2] {
    let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in places {
        for ((l, h), v) in low.iter_mut().zip(&mut high).zip(p) {
            *l = l.min(*v);
            *h = h.max(*v);
        }
    }
    [low, high]
}

/// Whether a ray from `p` (no part of `ray` nought) meets the box made larger by `slack`.
fn ray_meets(p: Vec3, ray: Vec3, [low, high]: &[[f64; 3]; 2], slack: f64) -> bool {
    let (mut from, mut to) = (0.0_f64, f64::INFINITY);
    for ((v, d), (l, h)) in [(p.x, ray.x), (p.y, ray.y), (p.z, ray.z)]
        .into_iter()
        .zip(low.iter().zip(high))
    {
        let (a, b) = ((l - slack - v) / d, (h + slack - v) / d);
        from = from.max(a.min(b));
        to = to.min(a.max(b));
    }
    from <= to
}

impl Facets {
    /// The surface of these triangles, each three places in `points`.
    #[must_use]
    pub fn new(points: Vec<[f64; 3]>, triangles: Vec<[u32; 3]>) -> Facets {
        let [low, high] = box_of(&points);
        let runs = triangles
            .chunks(RUN)
            .map(|run| box_of(run.iter().flatten().filter_map(|i| points.get(*i as usize))))
            .collect();
        Facets {
            points,
            triangles,
            low,
            high,
            runs,
        }
    }

    /// The surface of a mesh's triangles, with one entry a corner however many faces meet there:
    /// the corners are rounded to a millionth. A triangle left with two corners in one place has
    /// gone.
    #[must_use]
    pub fn welded(positions: impl IntoIterator<Item = Vec3>, triangles: &[[u32; 3]]) -> Facets {
        let mut index: BTreeMap<[u64; 3], u32> = BTreeMap::new();
        let mut points: Vec<[f64; 3]> = Vec::new();
        let at: Vec<u32> = positions
            .into_iter()
            .map(|p| {
                let q = [p.x, p.y, p.z].map(|v| (v * 1e6).round() / 1e6 + 0.0);
                *index.entry(q.map(f64::to_bits)).or_insert_with(|| {
                    points.push(q);
                    points.len().saturating_sub(1) as u32
                })
            })
            .collect();
        let corner = |i: u32| at.get(i as usize).copied().unwrap_or(0);
        let kept = triangles
            .iter()
            .map(|t| t.map(corner))
            .filter(|[a, b, c]| a != b && b != c && c != a)
            .collect();
        Facets::new(points, kept)
    }

    /// The corners.
    #[must_use]
    pub fn points(&self) -> &[[f64; 3]] {
        &self.points
    }

    /// The triangles, each three places in [`Facets::points`].
    #[must_use]
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// Whether a ray from `p` meets the triangles an odd number of times. An edge is measured the
    /// same from both of its triangles, but for the sign, so a ray that passes close by one goes
    /// through exactly one of the two. A ray that meets an edge or a corner itself says nothing,
    /// and the next one is asked.
    fn contains(&self, p: Vec3) -> bool {
        let inside_box = [p.x, p.y, p.z]
            .iter()
            .zip(self.low.iter().zip(&self.high))
            .all(|(v, (l, h))| v >= l && v <= h);
        if !inside_box {
            return false;
        }
        let corner = |i: u32| self.points.get(i as usize).map(|q| Vec3::from(*q) - p);
        // Far above the rounding of a place, so no triangle the ray only just meets is passed by.
        let slack = 1e-9
            * self
                .low
                .iter()
                .chain(&self.high)
                .fold(1.0_f64, |m, v| m.max(v.abs()));
        let mut inside = false;
        for ray in [
            Vec3::new(0.577_213_1, 0.303_141_9, 0.758_213_7),
            Vec3::new(-0.281_314_7, 0.871_351_3, 0.402_113_9),
            Vec3::new(0.413_717_3, -0.592_171_1, 0.691_357_9),
        ] {
            let (mut crossings, mut clear) = (0_usize, true);
            let met = self
                .triangles
                .chunks(RUN)
                .zip(&self.runs)
                .filter(|(_, run)| ray_meets(p, ray, run, slack))
                .flat_map(|(triangles, _)| triangles);
            for &[a, b, c] in met {
                let (Some(a), Some(b), Some(c)) = (corner(a), corner(b), corner(c)) else {
                    continue;
                };
                let sides = [a.cross(b), b.cross(c), c.cross(a)].map(|n| ray.dot(n));
                let along = sides.iter().all(|s| *s >= 0.0);
                if !(along || sides.iter().all(|s| *s <= 0.0)) {
                    continue;
                }
                // Ahead of the point, not behind it: which side of the triangle the point is on.
                let ahead = a.dot(b.cross(c));
                if (ahead > 0.0) == along && ahead != 0.0 {
                    // A triangle seen edge on has no side of its own: its neighbours count.
                    if sides.iter().all(|s| *s == 0.0) {
                        continue;
                    }
                    clear &= sides.iter().all(|s| *s != 0.0);
                    crossings = crossings.saturating_add(1);
                }
            }
            inside = crossings % 2 == 1;
            if clear {
                break;
            }
        }
        inside
    }
}

/// The box round the box from `low` to `high` once `place` has placed it.
#[must_use]
pub fn box_at(place: &Matrix, [low, high]: [[f64; 3]; 2]) -> [Vec3; 2] {
    let (mut from, mut to) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for corner in 0..8_u8 {
        let (mut p, mut bit) = (low, 1_u8);
        for (v, h) in p.iter_mut().zip(&high) {
            if corner & bit != 0 {
                *v = *h;
            }
            bit <<= 1;
        }
        let q = apply_point(place, p);
        for ((f, t), v) in from.iter_mut().zip(&mut to).zip(q) {
            *f = f.min(v);
            *t = t.max(v);
        }
    }
    [Vec3::from(from), Vec3::from(to)]
}

/// The box round a circle of this radius about `[x, y]`.
#[must_use]
pub fn circle_box([x, y]: [f64; 2], radius: f64) -> [Vec2; 2] {
    [
        Vec2::new(x - radius, y - radius),
        Vec2::new(x + radius, y + radius),
    ]
}

/// The box round all of these outlines. Without any it is empty: from infinity down.
#[must_use]
pub fn outlines_box(rings: &[Ring<Vec2>]) -> [Vec2; 2] {
    let none = [
        Vec2::new(f64::INFINITY, f64::INFINITY),
        Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
    ];
    rings.iter().map(Ring::bounds).fold(none, |[l, h], b| {
        [
            Vec2::new(l.x.min(b.min.x), l.y.min(b.min.y)),
            Vec2::new(h.x.max(b.max.x), h.y.max(b.max.y)),
        ]
    })
}

/// The middle of a box.
#[must_use]
pub fn middle([low, high]: [Vec3; 2]) -> Vec3 {
    (low + high) * 0.5
}

/// Whether two points of a plane are one, but for `within` in both directions together.
#[must_use]
pub fn same_spot(a: Vec2, b: Vec2, within: f64) -> bool {
    (a.x - b.x).abs() + (a.y - b.y).abs() < within
}

/// By how many halves of `by` each value moved between `now` and `then`, to the nearest whole one.
#[must_use]
pub fn halves_moved(now: &[[f64; 3]], then: &[[f64; 3]], by: f64) -> Vec<[f64; 3]> {
    let halves = |(a, b): (&[f64; 3], &[f64; 3])| {
        let mut out = [0.0; 3];
        for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
            *o = ((b - a) / by * 2.0).round();
        }
        out
    };
    now.iter().zip(then).map(halves).collect()
}

/// The values of `now` moved by each of the `parts`: halves as [`halves_moved`] gives them, times
/// a length.
#[must_use]
pub fn moved_by_halves(now: &[[f64; 3]], parts: &[(&[[f64; 3]], f64)]) -> Vec<[f64; 3]> {
    let mut out = now.to_vec();
    for (halves, by) in parts {
        for (o, h) in out.iter_mut().flatten().zip(halves.iter().flatten()) {
            *o += h * 0.5 * by;
        }
    }
    out
}

/// Whether as many values stand on both sides, each within `within` of its own.
#[must_use]
pub fn all_near(a: &[[f64; 3]], b: &[[f64; 3]], within: f64) -> bool {
    a.len() == b.len()
        && a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(a, b)| (a - b).abs() < within)
}

/// Whether two boxes share some space; two that only touch do not.
#[must_use]
pub fn boxes_overlap([a, b]: [Vec3; 2], [c, d]: [Vec3; 2]) -> bool {
    a.x < d.x && c.x < b.x && a.y < d.y && c.y < b.y && a.z < d.z && c.z < b.z
}

/// Whether `p` lies in an odd number of the outlines.
fn in_outlines(loops: &[Ring<Vec2>], p: Vec2) -> bool {
    loops.iter().filter(|ring| ring.contains(p)).count() % 2 == 1
}

impl Solid {
    /// `solid` placed; `back` takes a placed point back to it.
    #[must_use]
    pub fn placed(back: Matrix, solid: Arc<Solid>) -> Arc<Solid> {
        if back == IDENTITY {
            solid
        } else {
            Arc::new(Solid::Placed(Box::new(back), solid))
        }
    }

    /// The boxes, in space, of the pieces that add material: `place` takes the solid there. What
    /// is cut away or left by an intersection is not taken off them.
    fn pieces(&self, place: &Matrix, out: &mut Vec<[Vec3; 2]>) {
        let mut add = |low, high| out.push(box_at(place, [low, high]));
        match self {
            Solid::Block(size) => add([0.0; 3], *size),
            Solid::Cone {
                bottom,
                top,
                height,
            } => {
                let r = bottom.max(*top);
                add([-r, -r, 0.0], [r, r, *height]);
            }
            Solid::Ball(r) => add([-r; 3], [*r; 3]),
            Solid::Prism(loops, height) => {
                for b in loops.iter().map(Ring::bounds) {
                    add([b.min.x, b.min.y, 0.0], [b.max.x, b.max.y, *height]);
                }
            }
            Solid::Turned(loops, _) => {
                for b in loops.iter().map(Ring::bounds) {
                    let r = b.max.x;
                    add([-r, -r, b.min.y], [r, r, b.max.y]);
                }
            }
            Solid::Facets(facets) => add(facets.low, facets.high),
            Solid::Placed(back, solid) => solid.pieces(&concat(&undone(back), place), out),
            Solid::Union(parts) => {
                for part in parts {
                    part.pieces(place, out);
                }
            }
            Solid::Difference(parts) | Solid::Intersection(parts) => {
                if let Some(first) = parts.first() {
                    first.pieces(place, out);
                }
            }
        }
    }

    /// The boxes, in space, of the pieces that add material. What is cut away or left by an
    /// intersection is not taken off them.
    #[must_use]
    pub fn boxes(&self) -> Vec<[Vec3; 2]> {
        let mut out = Vec::new();
        self.pieces(&IDENTITY, &mut out);
        out
    }

    /// The most solids that hold each other, this one the outermost: how deep [`Solid::contains`]
    /// goes.
    #[must_use]
    pub fn depth(&self) -> usize {
        let deepest = |parts: &[Arc<Solid>]| parts.iter().map(|s| s.depth()).max().unwrap_or(0);
        let below = match self {
            Solid::Placed(_, solid) => solid.depth(),
            Solid::Union(parts) | Solid::Difference(parts) | Solid::Intersection(parts) => {
                deepest(parts)
            }
            _ => 0,
        };
        below.saturating_add(1)
    }

    /// `parts` joined. A union first among them takes the others in, so that joining one after
    /// another does not nest.
    #[must_use]
    pub fn joined(parts: Vec<Arc<Solid>>) -> Solid {
        let first = parts.first().cloned();
        match first.as_deref() {
            Some(Solid::Union(all)) => Solid::Union(
                all.iter()
                    .cloned()
                    .chain(parts.into_iter().skip(1))
                    .collect(),
            ),
            _ => Solid::Union(parts),
        }
    }

    /// The first of `parts` less the others; cuts one after another do not nest.
    #[must_use]
    pub fn cut(parts: Vec<Arc<Solid>>) -> Solid {
        let first = parts.first().cloned();
        match first.as_deref() {
            Some(Solid::Difference(all)) => Solid::Difference(
                all.iter()
                    .cloned()
                    .chain(parts.into_iter().skip(1))
                    .collect(),
            ),
            _ => Solid::Difference(parts),
        }
    }

    /// Whether a corner or a rim of a piece lies `out` with the piece's material still there, `place`
    /// taking the solid there: however thin the piece is, the solid then reaches out. `kept` says
    /// of such a corner whether what is taken from the piece leaves material at it.
    fn corner_out(
        &self,
        place: &Matrix,
        out: &dyn Fn(&Vec3) -> bool,
        kept: &dyn Fn(&Vec3) -> bool,
    ) -> bool {
        match self {
            Solid::Placed(back, solid) => {
                return solid.corner_out(&concat(&undone(back), place), out, kept);
            }
            Solid::Union(parts) => return parts.iter().any(|s| s.corner_out(place, out, kept)),
            Solid::Difference(parts) | Solid::Intersection(parts) => {
                // A corner lies on the surface, where `contains` may answer either way, so the places
                // close round it are asked.
                let back = undone(place);
                let left = |p: &Vec3| {
                    let near = Vec3::from(apply_point(&back, [p.x, p.y, p.z]));
                    let by = Vec3::new(NEAR, NEAR, NEAR);
                    spread(near - by, near + by, 4)
                        .into_iter()
                        .any(|q| self.contains(q))
                        && kept(p)
                };
                return parts
                    .first()
                    .is_some_and(|s| s.corner_out(place, out, &left));
            }
            _ => {}
        }
        let mut boxes = Vec::new();
        self.pieces(place, &mut boxes);
        if !boxes.iter().flatten().any(out) {
            return false;
        }
        let past = |p: [f64; 3]| {
            let p = Vec3::from(apply_point(place, p));
            out(&p) && kept(&p)
        };
        // Eight ways round Z, through `sweep`.
        let round = |r: f64, z: f64, sweep: f64| {
            (0..=8_u8).any(|k| {
                let a = sweep * f64::from(k) * 0.125;
                past([r * a.det_cos(), r * a.det_sin(), z])
            })
        };
        match self {
            Solid::Block([x, y, z]) => (0..8_u8).any(|k| {
                let at = |bit: u8, v: f64| if k & bit == 0 { 0.0 } else { v };
                past([at(1, *x), at(2, *y), at(4, *z)])
            }),
            Solid::Cone {
                bottom,
                top,
                height,
            } => round(*bottom, 0.0, TAU) || round(*top, *height, TAU),
            Solid::Ball(r) => round(*r, 0.0, TAU) || past([0.0, 0.0, *r]) || past([0.0, 0.0, -r]),
            Solid::Prism(loops, height) => loops
                .iter()
                .flat_map(Ring::edges)
                .any(|(p, _)| past([p.x, p.y, 0.0]) || past([p.x, p.y, *height])),
            Solid::Turned(loops, sweep) => loops
                .iter()
                .flat_map(Ring::edges)
                .any(|(p, _)| round(p.x, p.y, *sweep)),
            Solid::Facets(facets) => facets.points.iter().any(|p| past(*p)),
            _ => false,
        }
    }

    /// Whether the solid has material more than `slack` outside the box from `low` to `high`: a
    /// corner of a piece that is still there tells it, and points through each piece that reaches
    /// out of the box, `n` a side. Points taken round one body
    /// alone cannot tell it from the same body beside a second one far away.
    #[must_use]
    pub fn reaches_past(&self, low: Vec3, high: Vec3, slack: f64, n: u32) -> bool {
        let (low, high) = ([low.x, low.y, low.z], [high.x, high.y, high.z]);
        let out = |p: &Vec3| {
            [p.x, p.y, p.z]
                .iter()
                .zip(low.iter().zip(&high))
                .any(|(v, (l, h))| *v < l - slack || *v > h + slack)
        };
        if self.corner_out(&IDENTITY, &out, &|_| true) {
            return true;
        }
        self.boxes()
            .into_iter()
            .filter(|[from, to]| out(from) || out(to))
            .any(|[from, to]| {
                spread(from, to, n)
                    .into_iter()
                    .any(|p| out(&p) && self.contains(p))
            })
    }

    /// Whether the point lies in the solid. On its surface either answer may come.
    #[must_use]
    pub fn contains(&self, p: Vec3) -> bool {
        match self {
            Solid::Block([x, y, z]) => {
                (0.0..=*x).contains(&p.x) && (0.0..=*y).contains(&p.y) && (0.0..=*z).contains(&p.z)
            }
            Solid::Cone {
                bottom,
                top,
                height,
            } => {
                if !(0.0..=*height).contains(&p.z) || *height <= 0.0 {
                    return false;
                }
                let r = bottom + (top - bottom) * p.z / height;
                r >= 0.0 && p.x * p.x + p.y * p.y <= r * r
            }
            Solid::Ball(r) => p.dot(p) <= r * r,
            Solid::Prism(loops, height) => {
                (0.0..=*height).contains(&p.z) && in_outlines(loops, Vec2::new(p.x, p.y))
            }
            Solid::Turned(loops, sweep) => {
                let turned = p.y.det_atan2(p.x).rem_euclid(TAU);
                turned <= *sweep
                    && in_outlines(loops, Vec2::new((p.x * p.x + p.y * p.y).sqrt(), p.z))
            }
            Solid::Facets(facets) => facets.contains(p),
            Solid::Placed(back, solid) => {
                solid.contains(Vec3::from(apply_point(back, [p.x, p.y, p.z])))
            }
            Solid::Union(parts) => parts.iter().any(|s| s.contains(p)),
            Solid::Difference(parts) => parts.split_first().is_some_and(|(first, rest)| {
                first.contains(p) && !rest.iter().any(|s| s.contains(p))
            }),
            Solid::Intersection(parts) => !parts.is_empty() && parts.iter().all(|s| s.contains(p)),
        }
    }
}

/// The placement that takes back `m`, which turns, mirrors and moves only.
fn undone(m: &Matrix) -> Matrix {
    let [x, y, z, t] = m;
    let back = |a: &[f64; 4]| {
        let ([ax, ay, az, _], [tx, ty, tz, _]) = (a, t);
        -(ax * tx + ay * ty + az * tz)
    };
    let ([x0, x1, x2, _], [y0, y1, y2, _], [z0, z1, z2, _]) = (x, y, z);
    [
        [*x0, *y0, *z0, 0.0],
        [*x1, *y1, *z1, 0.0],
        [*x2, *y2, *z2, 0.0],
        [back(x), back(y), back(z), 1.0],
    ]
}

/// The middle and the radius of the one whole circle that these arcs (middle, radius, turn) make up,
/// if they do.
#[must_use]
pub fn whole_circle(arcs: impl IntoIterator<Item = (Vec2, f64, f64)>) -> Option<(Vec2, f64)> {
    let mut found: Option<(Vec2, f64)> = None;
    let mut turned = 0.0;
    for (center, radius, sweep) in arcs {
        let (c, r) = *found.get_or_insert((center, radius));
        if (c.x - center.x).abs() + (c.y - center.y).abs() + (r - radius).abs() > 1e-7 {
            return None;
        }
        turned += sweep;
    }
    found.filter(|_| (turned.abs() - TAU).abs() < 1e-6)
}

/// The low corner and the sides of a loop that is a rectangle along the axes.
#[must_use]
pub fn upright_rectangle(ring: &[Vec2]) -> Option<(Vec2, [f64; 2])> {
    let [a, b, c, d] = <[Vec2; 4]>::try_from(ring).ok()?;
    let level = |p: Vec2, q: Vec2| (p.y - q.y).abs() < 1e-9;
    let upright = |p: Vec2, q: Vec2| (p.x - q.x).abs() < 1e-9;
    let square = level(a, b) && upright(b, c) && level(c, d) && upright(d, a)
        || upright(a, b) && level(b, c) && upright(c, d) && level(d, a);
    square.then(|| {
        (
            Vec2::new(a.x.min(c.x), a.y.min(c.y)),
            [(a.x - c.x).abs(), (a.y - c.y).abs()],
        )
    })
}

/// Whether two sets of outlines have the same corners in the same order.
#[must_use]
pub fn same_outlines(a: &[Vec<Vec2>], b: &[Vec<Vec2>]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(p, q)| (p.x - q.x).abs() + (p.y - q.y).abs() < 1e-9)
        })
}

/// The two points `by` off `p` along the unit vector `normal`, and against it.
#[must_use]
pub fn either_side(p: Vec3, normal: Vec3, by: f64) -> [Vec3; 2] {
    [p + normal * by, p - normal * by]
}

/// What the box from `low` to `high`, made a tenth larger, holds of `piece`.
#[must_use]
pub fn clipped([from, to]: [Vec3; 2], low: Vec3, high: Vec3) -> Option<[Vec3; 2]> {
    let by = (high - low) * 0.05;
    let (low, high) = (low - by, high + by);
    let from = Vec3::new(from.x.max(low.x), from.y.max(low.y), from.z.max(low.z));
    let to = Vec3::new(to.x.min(high.x), to.y.min(high.y), to.z.min(high.z));
    (from.x <= to.x && from.y <= to.y && from.z <= to.z).then_some([from, to])
}

/// Points spread through a box a tenth larger than the one from `low` to `high`, `n` a side, each
/// off the middle of its cell so that they do not lie on the planes parts are drawn on.
#[must_use]
pub fn spread(low: Vec3, high: Vec3, n: u32) -> Vec<Vec3> {
    let span = high - low;
    let (from, span) = (low - span * 0.05, span * 1.1);
    let at = |i: u32, off: f64| (f64::from(i) + off) / f64::from(n.max(1));
    (0..n)
        .flat_map(|i| (0..n).flat_map(move |j| (0..n).map(move |k| (i, j, k))))
        .map(|(i, j, k)| {
            from + Vec3::new(
                span.x * at(i, 0.437),
                span.y * at(j, 0.561),
                span.z * at(k, 0.523),
            )
        })
        .collect()
}

/// The placement whose X, Y and Z axes are these three, at `origin`.
#[must_use]
pub fn frame(origin: Vec3, [x, y, z]: [Vec3; 3]) -> Matrix {
    [
        [x.x, x.y, x.z, 0.0],
        [y.x, y.y, y.z, 0.0],
        [z.x, z.y, z.z, 0.0],
        [origin.x, origin.y, origin.z, 1.0],
    ]
}

/// The placement of a sketch plane `up` along its normal: sketch x, sketch y and the normal.
#[must_use]
pub fn plane_frame(plane: &Plane, up: f64) -> Matrix {
    let n = plane.normal();
    frame(plane.origin + n * up, [plane.x, plane.y, n])
}

/// A placement at `origin` with Z along the unit vector `axis`; X as close to world X (or, when
/// the axis runs along it, Y) as it can be.
#[must_use]
pub fn axis_frame(origin: Vec3, axis: Vec3) -> Option<Matrix> {
    let near = if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let x = (near - axis * near.dot(axis)).normalized()?;
    Some(frame(origin, [x, axis.cross(x), axis]))
}

/// Outlines drawn on `plane`, to be turned about the line through `origin` along `direction` (in
/// the plane's coordinates), as (distance from the line, place along it), with the placement that
/// takes them there: Z along `axis` (the line's own direction in space, or against it) and X
/// towards the side the outlines lie on. `None` for a line without a direction, and for outlines
/// on both sides of it.
#[must_use]
pub fn turned_frame(
    plane: &Plane,
    (origin, direction): (Vec2, Vec2),
    axis: Vec3,
    loops: &[Vec<Vec2>],
) -> Option<(Matrix, Vec<Vec<Vec2>>)> {
    let d = direction.normalized()?;
    let side = Vec2::new(-d.y, d.x);
    let line = plane.x * d.x + plane.y * d.y;
    let along = if line.dot(axis) < 0.0 { -1.0 } else { 1.0 };
    let reach = |p: &Vec2| (*p - origin).dot(side);
    let (low, high) = loops
        .iter()
        .flatten()
        .map(reach)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), r| {
            (l.min(r), h.max(r))
        });
    let slack = 1e-7 * (high - low).abs().max(1.0);
    let out = if low >= -slack {
        1.0
    } else if high <= slack {
        -1.0
    } else {
        return None;
    };
    let turned = loops
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|p| Vec2::new((reach(p) * out).max(0.0), (*p - origin).dot(d) * along))
                .collect()
        })
        .collect();
    let z = line * along;
    let x = (plane.x * side.x + plane.y * side.y) * out;
    let at = plane.origin + plane.x * origin.x + plane.y * origin.y;
    Some((frame(at, [x, z.cross(x), z]), turned))
}

/// The axis (a unit vector) and the angle, between 0 and a half turn, of a placement's turn.
/// `None` for no turn, and for a half turn, whose axis this does not read.
#[must_use]
pub fn turn_of(m: &Matrix) -> Option<(Vec3, f64)> {
    let [x, y, z, _] = m;
    let twice = Vec3::new(y[2] - z[1], z[0] - x[2], x[1] - y[0]);
    let sine = twice.dot(twice).sqrt();
    let cosine = x[0] + y[1] + z[2] - 1.0;
    (sine > 1e-9).then(|| (twice * (1.0 / sine), sine.det_atan2(cosine)))
}

/// [`turn_of`], a half turn being about `axis`, which its placement alone does not say.
#[must_use]
pub fn turn_about(m: &Matrix, axis: Vec3) -> Option<(Vec3, f64)> {
    turn_of(m).or_else(|| {
        let [x, y, z, _] = m;
        let half = x[0] + y[1] + z[2] < 0.0;
        axis.normalized().filter(|_| half).map(|a| (a, TAU * 0.5))
    })
}

/// Whether two placements are the same to a ten-millionth of a millimetre, and of a unit axis.
#[must_use]
pub fn same_placement(a: &Matrix, b: &Matrix) -> bool {
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(p, q)| (p - q).abs() <= 1e-7)
}

/// Placements that only move, found again by where they move to, within what [`same_placement`]
/// takes as the same.
#[derive(Debug, Default)]
pub struct Moves(BTreeMap<[i64; 3], (usize, [f64; 3])>);

impl Moves {
    /// Of these, the ones that only move, each with its place among them all.
    #[must_use]
    pub fn new<'a>(placements: impl IntoIterator<Item = &'a Matrix>) -> Moves {
        let mut out = Moves::default();
        for (i, m) in placements.into_iter().enumerate() {
            let [x, y, z, [a, b, c, w]] = *m;
            if same_placement(&[x, y, z, [0.0, 0.0, 0.0, w]], &IDENTITY) {
                let by = [a, b, c];
                out.0.entry(by.map(cell)).or_insert((i, by));
            }
        }
        out
    }

    /// The place among them of the one that moves by `by`.
    #[must_use]
    pub fn find(&self, by: [f64; 3]) -> Option<usize> {
        // A place this close to the side of its cell may have been put in the next one.
        let ends = [by.map(|v| cell(v - 1e-7)), by.map(|v| cell(v + 1e-7))];
        (0..8_u8).find_map(|k| {
            let [low, high] = ends;
            let pick = |bit: u8, a: i64, b: i64| if k & bit == 0 { a } else { b };
            let key = [
                pick(1, low[0], high[0]),
                pick(2, low[1], high[1]),
                pick(4, low[2], high[2]),
            ];
            let (i, at) = self.0.get(&key)?;
            at.iter()
                .zip(by)
                .all(|(p, q)| (p - q).abs() <= 1e-7)
                .then_some(*i)
        })
    }
}

/// The cell, a thousandth of a micrometre wide, a coordinate lies in.
fn cell(v: f64) -> i64 {
    (v * 1e6).round() as i64
}

/// The turns about X, then Y, then Z, in whole quarter turns, that make the matrix's axes, when
/// there are such turns.
#[must_use]
pub fn quarter_turns(m: &Matrix) -> Option<[i32; 3]> {
    let quarter = |k: i32| match k {
        0 => (0.0, 1.0),
        1 => (1.0, 0.0),
        2 => (0.0, -1.0),
        _ => (-1.0, 0.0),
    };
    let turned = |[a, b, c]: [i32; 3], p: [f64; 3]| {
        let ((sa, ca), (sb, cb), (sc, cc)) = (quarter(a), quarter(b), quarter(c));
        let [x, y, z] = p;
        let (y, z) = (ca * y - sa * z, sa * y + ca * z);
        let (x, z) = (cb * x + sb * z, cb * z - sb * x);
        [cc * x - sc * y, sc * x + cc * y, z]
    };
    let [x, y, z, _] = m;
    (0..64).map(|k| [k % 4, k / 4 % 4, k / 16]).find(|&turns| {
        [
            ([1.0, 0.0, 0.0], x),
            ([0.0, 1.0, 0.0], y),
            ([0.0, 0.0, 1.0], z),
        ]
        .iter()
        .all(|(axis, image)| {
            turned(turns, *axis)
                .iter()
                .zip(image.iter())
                .all(|(a, b)| (a - b).abs() < 1e-12)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// A box of 2 by 1 by 4 turned a quarter about z and moved: where it lies, its middle, and that
    /// a box touching it shares no space with it while one reaching in does.
    #[test]
    fn a_placed_box_lies_where_it_was_turned_to() {
        let mut quarter = IDENTITY;
        quarter[0] = [0.0, 1.0, 0.0, 0.0];
        quarter[1] = [-1.0, 0.0, 0.0, 0.0];
        quarter[3] = [10.0, 20.0, 30.0, 1.0];
        let there = box_at(&quarter, [[0.0; 3], [2.0, 1.0, 4.0]]);
        assert_eq!(there, [at(9.0, 20.0, 30.0), at(10.0, 22.0, 34.0)]);
        assert_eq!(middle(there), at(9.5, 21.0, 32.0));
        let up_to = |x: f64| [at(0.0, 0.0, 0.0), at(x, 50.0, 50.0)];
        assert!(!boxes_overlap(there, up_to(9.0)), "they only touch");
        assert!(boxes_overlap(there, up_to(9.1)));
        assert!(same_spot(
            Vec2::new(1.0, 2.0),
            Vec2::new(1.0, 2.0 + 1e-10),
            1e-9
        ));
        assert!(!same_spot(Vec2::new(1.0, 2.0), Vec2::new(1.0, 2.1), 1e-9));
    }

    /// The box round a circle of 3 about (10, -2), and the one round two triangles, each of which
    /// reaches further than the other on two sides.
    #[test]
    fn a_box_goes_round_a_circle_and_round_all_the_outlines() {
        let p = Vec2::new;
        assert_eq!(circle_box([10.0, -2.0], 3.0), [p(7.0, -5.0), p(13.0, 1.0)]);
        let left = Ring::new(vec![p(-4.0, 1.0), p(2.0, 1.0), p(0.0, 9.0)]);
        let right = Ring::new(vec![p(1.0, -3.0), p(6.0, 0.0), p(5.0, 2.0)]);
        assert_eq!(outlines_box(&[left, right]), [p(-4.0, -3.0), p(6.0, 9.0)]);
        let [low, high] = outlines_box(&[]);
        assert!(low.x > high.x && low.y > high.y, "no outline, no box");
    }

    /// Values that move by one, minus a half and none of a length of 8 made 10, then of two lengths
    /// together; one that moves by a third of it does not land where its nearest half says.
    #[test]
    fn values_move_by_halves_of_a_length() {
        let now = [[8.0, -4.0, 5.0]];
        let halves = halves_moved(&now, &[[10.0, -5.0, 5.0]], 2.0);
        assert_eq!(halves, [[2.0, -1.0, 0.0]]);
        assert_eq!(moved_by_halves(&now, &[(&halves, -8.0)]), [[0.0, 0.0, 5.0]]);
        let other = [[0.0, 2.0, 1.0]];
        let both = moved_by_halves(&now, &[(&halves, 2.0), (&other, 6.0)]);
        assert!(all_near(&both, &[[10.0, 1.0, 8.0]], 1e-9));
        let third = [[8.0 + 2.0 / 3.0, -4.0, 5.0]];
        let nearest = halves_moved(&now, &third, 2.0);
        assert!(!all_near(
            &moved_by_halves(&now, &[(&nearest, 2.0)]),
            &third,
            1e-6
        ));
        assert!(!all_near(&now, &[], 1e-6), "as many on both sides");
    }

    /// A plate with a hole through it and a post on it: points in the plate, in the hole, in the
    /// post and above the plate, each worked out by hand.
    #[test]
    fn a_plate_cut_and_joined_holds_the_points_it_should() {
        let plate = Arc::new(Solid::Block([20.0, 10.0, 4.0]));
        let move_back = |x: f64, y: f64, z: f64| {
            let mut m = IDENTITY;
            m[3] = [-x, -y, -z, 1.0];
            m
        };
        let bar = |r: f64| {
            Arc::new(Solid::Cone {
                bottom: r,
                top: r,
                height: 10.0,
            })
        };
        let hole = Solid::placed(move_back(5.0, 5.0, -1.0), bar(2.0));
        let post = Solid::placed(move_back(15.0, 5.0, 0.0), bar(1.0));
        let part = Solid::Union(vec![Arc::new(Solid::Difference(vec![plate, hole])), post]);
        assert!(part.contains(at(1.0, 1.0, 1.0)));
        assert!(!part.contains(at(5.0, 5.0, 2.0)), "in the hole");
        assert!(part.contains(at(15.0, 5.0, 9.0)), "in the post");
        assert!(!part.contains(at(10.0, 5.0, 5.0)), "over the plate");
        assert!(!part.contains(at(15.0, 5.0, 10.5)), "over the post");
    }

    /// A ring turned by a quarter holds only that quarter, and its hole stays open.
    #[test]
    fn a_quarter_ring_ends_where_its_turn_does() {
        let ring = |a: f64, b: f64| {
            Ring::new(vec![
                Vec2::new(a, 0.0),
                Vec2::new(b, 0.0),
                Vec2::new(b, 3.0),
                Vec2::new(a, 3.0),
            ])
        };
        let quarter = Solid::Turned(vec![ring(4.0, 8.0)], TAU / 4.0);
        assert!(quarter.contains(at(4.0, 4.0, 1.0)));
        assert!(!quarter.contains(at(4.0, -4.0, 1.0)), "past the turn");
        assert!(!quarter.contains(at(1.0, 1.0, 1.0)), "in the hole");
        assert!(!quarter.contains(at(4.0, 4.0, 3.5)), "over the ring");
    }

    /// Triangles closed round a corner of a cube hold the points of that corner only.
    #[test]
    fn facets_hold_what_they_close_round() {
        let points = vec![
            [0.0, 0.0, 0.0],
            [6.0, 0.0, 0.0],
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 6.0],
        ];
        let triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let corner = Solid::Facets(Arc::new(Facets::new(points, triangles)));
        for p in spread(at(0.0, 0.0, 0.0), at(6.0, 6.0, 6.0), 7) {
            let by_hand = p.x > 0.0 && p.y > 0.0 && p.z > 0.0 && p.x + p.y + p.z < 6.0;
            assert_eq!(corner.contains(p), by_hand, "{p:?}");
        }
    }

    /// Points of a cube whose ray passes close by, or through, an edge two triangles share or a
    /// corner are inside, whichever way the squares are split.
    #[test]
    fn a_ray_by_a_shared_edge_counts_one_crossing() {
        let points: Vec<[f64; 3]> = (0..8_u8)
            .map(|i| [i & 1, (i >> 1) & 1, i >> 2].map(f64::from))
            .collect();
        let squares: [[u32; 4]; 6] = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        for turned in [false, true] {
            let triangles = squares
                .iter()
                .flat_map(|&[a, b, c, d]| {
                    if turned {
                        [[b, c, d], [b, d, a]]
                    } else {
                        [[a, b, c], [a, c, d]]
                    }
                })
                .collect();
            let cube = Solid::Facets(Arc::new(Facets::new(points.clone(), triangles)));
            assert!(cube.contains(at(0.422_786_889_999_999_97, 0.696_858_1, 0.241_786_3)));
            let ray = at(0.577_213_1, 0.303_141_9, 0.758_213_7);
            for i in 0..200 {
                let t = f64::from(i) / 200.0;
                // On both diagonals of the top, on an upright edge, and at the far corner.
                for end in [
                    at(t, t, 1.0),
                    at(t, 1.0 - t, 1.0),
                    at(1.0, 1.0, t),
                    at(1.0, 1.0, 1.0),
                ] {
                    for back in [0.01, 0.1, 0.3] {
                        let p = end - ray * back;
                        let within = [p.x, p.y, p.z]
                            .iter()
                            .all(|v| (1e-6..1.0 - 1e-6).contains(v));
                        assert!(!within || cube.contains(p), "{p:?}");
                    }
                }
            }
        }
    }

    /// Moves are found by where they go, also over the side of a cell; turns are not.
    #[test]
    fn moves_are_found_again() {
        let by = |x: f64, y: f64| {
            let mut m = IDENTITY;
            m[3] = [x, y, 0.0, 1.0];
            m
        };
        let quarter = frame(Vec3::X * 7.0, [Vec3::Y, -Vec3::X, Vec3::Z]);
        let all = [
            by(10.0, 0.0),
            quarter,
            by(20.0, -3.0),
            by(0.5e-6 - 4e-8, 1.0),
        ];
        let moves = Moves::new(&all);
        assert_eq!(moves.find([10.0, 0.0, 0.0]), Some(0));
        assert_eq!(moves.find([20.0, -3.0 + 5e-8, 0.0]), Some(2));
        assert_eq!(
            moves.find([0.5e-6 + 4e-8, 1.0, 0.0]),
            Some(3),
            "the next cell"
        );
        assert_eq!(moves.find([7.0, 0.0, 0.0]), None, "it turns too");
        assert_eq!(moves.find([20.0, -3.1, 0.0]), None);
    }

    /// A block beside the box asked about is found, turned and moved ones too; one cut away again,
    /// and one inside the box, are not.
    #[test]
    fn material_far_from_the_box_is_found() {
        let block = Arc::new(Solid::Block([10.0, 10.0, 5.0]));
        let far = |x: f64| {
            let mut m = IDENTITY;
            m[3] = [-x, 0.0, 0.0, 1.0];
            Solid::placed(m, block.clone())
        };
        let past = |s: &Solid| s.reaches_past(at(0.0, 0.0, 0.0), at(10.0, 10.0, 5.0), 0.01, 9);
        assert!(!past(&block));
        let both = Arc::new(Solid::Union(vec![block.clone(), far(500.0)]));
        assert!(past(&both));
        assert!(!past(&Solid::Difference(vec![both, far(500.0)])));
        // A strip 0.1 wide, aslant: no point of 9 a side meets it, its corners do.
        let strip = Ring::new(
            [(100.0, 3.0), (200.0, 90.0), (200.0, 90.1), (100.0, 3.1)]
                .map(|(x, y)| Vec2::new(x, y))
                .to_vec(),
        );
        let strip = Arc::new(Solid::Prism(vec![strip], 5.0));
        let beside = Arc::new(Solid::Union(vec![block.clone(), strip.clone()]));
        assert!(past(&beside));
        assert!(
            !past(&Solid::Difference(vec![beside.clone(), strip])),
            "cut away again"
        );
        let hole = Solid::placed(IDENTITY, Arc::new(Solid::Block([4.0, 4.0, 5.0])));
        assert!(
            past(&Solid::Difference(vec![beside, hole])),
            "a cut elsewhere leaves the strip"
        );
        // Turned a quarter about Z it lies where x is below nought.
        let quarter = frame(Vec3::ZERO, [Vec3::Y, -Vec3::X, Vec3::Z]);
        assert!(past(&Solid::placed(undone(&quarter), block.clone())));
        let ring = |x: f64| {
            Ring::new(
                [(x, 0.0), (x + 4.0, 0.0), (x + 4.0, 4.0), (x, 4.0)]
                    .map(|(x, y)| Vec2::new(x, y))
                    .to_vec(),
            )
        };
        assert!(past(&Solid::Prism(vec![ring(1.0), ring(80.0)], 5.0)));
        assert!(!past(&Solid::Prism(vec![ring(1.0), ring(5.5)], 5.0)));
        assert!(past(&Solid::Turned(vec![ring(1.0)], TAU)), "round the axis");
    }

    /// Cuts and joins one after another stay side by side, and hold what they did nested.
    #[test]
    fn steps_of_one_kind_do_not_nest() {
        let small = |x: f64| {
            let mut m = IDENTITY;
            m[3] = [-x, 0.0, 0.0, 1.0];
            Solid::placed(m, Arc::new(Solid::Block([1.0, 1.0, 9.0])))
        };
        let mut plate = Arc::new(Solid::Block([4000.0, 5.0, 5.0]));
        let mut row = small(0.0);
        for i in 1..1000_u32 {
            let tool = small(2.0 * f64::from(i));
            plate = Arc::new(Solid::cut(vec![plate, tool.clone()]));
            row = Arc::new(Solid::joined(vec![row, tool]));
        }
        assert_eq!((plate.depth(), row.depth()), (3, 3));
        for (x, tool) in [(2.5, true), (3.5, false), (1998.5, true), (1999.5, false)] {
            assert_eq!(plate.contains(at(x, 0.5, 2.0)), !tool, "at {x}");
            assert_eq!(row.contains(at(x, 0.5, 2.0)), tool, "at {x}");
        }
    }

    /// A turn is read back from its placement: about an upright and a leaning axis.
    #[test]
    fn a_turn_is_read_from_its_placement() {
        let (s, c) = (0.6, 0.8);
        let about_z = frame(at(4.0, 2.0, 0.0), [at(c, s, 0.0), at(-s, c, 0.0), Vec3::Z]);
        let (axis, angle) = turn_of(&about_z).expect("a turn");
        assert!((axis - Vec3::Z).dot(axis - Vec3::Z) < 1e-24);
        assert!((angle - s.det_atan2(c)).abs() < 1e-12);
        // X to Y, Y to Z and Z to X: a third of a turn about the diagonal.
        let (axis, angle) =
            turn_of(&frame(Vec3::ZERO, [Vec3::Y, Vec3::Z, Vec3::X])).expect("a turn");
        assert!((axis.x - axis.y).abs() + (axis.y - axis.z).abs() < 1e-12 && axis.x > 0.0);
        assert!((angle - TAU / 3.0).abs() < 1e-12);
        assert!(turn_of(&IDENTITY).is_none());
        assert!(same_placement(&about_z, &about_z) && !same_placement(&about_z, &IDENTITY));
    }

    /// The quarter turns found give back every one of the 24 ways a cube can stand; a lean and a
    /// mirror have none.
    #[test]
    fn quarter_turns_are_found_for_every_way_a_cube_stands() {
        let axes = [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z];
        let mut ways = 0;
        for x in axes {
            for y in axes.iter().copied().filter(|y| x.dot(*y) == 0.0) {
                assert!(quarter_turns(&frame(Vec3::ZERO, [x, y, x.cross(y)])).is_some());
                assert!(quarter_turns(&frame(Vec3::ZERO, [x, y, y.cross(x)])).is_none());
                ways += 1;
            }
        }
        assert_eq!(ways, 24);
        // About X first: Y goes to Z and Z to -Y.
        let m = frame(Vec3::ZERO, [Vec3::X, Vec3::Z, -Vec3::Y]);
        assert_eq!(quarter_turns(&m), Some([1, 0, 0]));
        let lean = frame(Vec3::ZERO, [at(0.8, 0.6, 0.0), at(-0.6, 0.8, 0.0), Vec3::Z]);
        assert_eq!(quarter_turns(&lean), None);
    }

    /// Outlines on either side of the line they turn about are measured away from it, along the
    /// axis given, and the placement takes each point back to where it was drawn.
    #[test]
    fn an_outline_is_measured_from_the_line_it_turns_about() {
        let plane = Plane::XZ;
        let drawn = vec![
            Vec2::new(-5.0, 1.0),
            Vec2::new(-9.0, 1.0),
            Vec2::new(-9.0, 4.0),
        ];
        let line = (Vec2::new(-2.0, 0.0), Vec2::new(0.0, 3.0));
        for axis in [plane.y, -plane.y] {
            let (place, rings) =
                turned_frame(&plane, line, axis, std::slice::from_ref(&drawn)).expect("one side");
            let ring = rings.first().expect("one outline");
            for (rz, p) in ring.iter().zip(&drawn) {
                assert!((rz.x - (-2.0 - p.x)).abs() < 1e-12);
                let back = Vec3::from(apply_point(&place, [rz.x, 0.0, rz.y]));
                let there = plane.origin + plane.x * p.x + plane.y * p.y;
                assert!((back - there).dot(back - there) < 1e-20);
            }
        }
        let across = [vec![Vec2::new(-5.0, 0.0), Vec2::new(1.0, 0.0)]];
        assert!(turned_frame(&plane, line, plane.y, &across).is_none());
    }

    /// Two half turns about one middle are a circle; about two middles, or one of them alone, none.
    #[test]
    fn arcs_that_close_about_one_middle_are_a_circle() {
        let (m, half) = (Vec2::new(3.0, -2.0), TAU / 2.0);
        assert_eq!(
            whole_circle([(m, 5.0, half), (m, 5.0, half)]),
            Some((m, 5.0))
        );
        assert_eq!(whole_circle([(m, 5.0, half)]), None);
        assert_eq!(
            whole_circle([(m, 5.0, half), (Vec2::new(3.0, 2.0), 5.0, half)]),
            None
        );
        assert_eq!(whole_circle([(m, 5.0, half), (m, 5.1, half)]), None);
    }

    /// A rectangle is found from either side it may start on; the same one turned, or with a corner
    /// moved, is none.
    #[test]
    fn a_rectangle_along_the_axes_is_known_by_its_corners() {
        let ring = |p: [(f64, f64); 4]| p.map(|(x, y)| Vec2::new(x, y));
        let found = Some((Vec2::new(1.0, 2.0), [3.0, 5.0]));
        let corners = [(1.0, 2.0), (4.0, 2.0), (4.0, 7.0), (1.0, 7.0)];
        assert_eq!(upright_rectangle(&ring(corners)), found);
        let [a, b, c, d] = corners;
        assert_eq!(upright_rectangle(&ring([d, c, b, a])), found);
        assert_eq!(upright_rectangle(&ring([b, c, d, a])), found);
        assert_eq!(upright_rectangle(&ring([a, b, (4.0, 7.5), d])), None);
        assert_eq!(
            upright_rectangle(&ring([(0.0, 1.0), (1.0, 0.0), (2.0, 1.0), (1.0, 2.0)])),
            None
        );
        assert!(same_outlines(
            &[ring(corners).to_vec()],
            &[ring(corners).to_vec()]
        ));
        assert!(!same_outlines(
            &[ring(corners).to_vec()],
            &[ring([d, c, b, a]).to_vec()]
        ));
        assert!(!same_outlines(&[ring(corners).to_vec()], &[]));
    }

    /// A cube of many triangles answers as the block does, for points in it, round it and level
    /// with its corners: the boxes of the runs pass no triangle by that a ray meets.
    #[test]
    fn facets_in_runs_answer_as_the_block() {
        let n = 6_u32;
        let mut places = Vec::new();
        let mut triangles = Vec::new();
        for (side, out) in [
            (0, false),
            (0, true),
            (1, false),
            (1, true),
            (2, false),
            (2, true),
        ] {
            let place = |i: u32, j: u32| {
                let (a, b) = (f64::from(i) / f64::from(n), f64::from(j) / f64::from(n));
                let c = if out { 1.0 } else { 0.0 };
                match side {
                    0 => at(c, a, b),
                    1 => at(b, c, a),
                    _ => at(a, b, c),
                }
            };
            for (i, j) in (0..n).flat_map(|i| (0..n).map(move |j| (i, j))) {
                let from = places.len() as u32;
                places.extend([
                    place(i, j),
                    place(i + 1, j),
                    place(i + 1, j + 1),
                    place(i, j + 1),
                ]);
                triangles.extend([[from, from + 1, from + 2], [from, from + 2, from + 3]]);
            }
        }
        let cube = Solid::Facets(Arc::new(Facets::welded(places, &triangles)));
        let block = Solid::Block([1.0; 3]);
        for p in spread(at(-0.5, -0.5, -0.5), at(1.5, 1.5, 1.5), 13) {
            assert_eq!(cube.contains(p), block.contains(p), "{p:?}");
        }
        for (p, inside) in [
            (at(0.5, 0.5, 0.5), true),
            (at(1.0 / 6.0, 1.0 / 3.0, 0.5), true),
            (at(-1.0, 0.5, 0.5), false),
            (at(0.5, 0.5, -1e-6), false),
            (at(0.5, 0.5, 1e-6), true),
        ] {
            assert_eq!(cube.contains(p), inside, "{p:?}");
        }
    }

    /// A tool that starts above a part and ends far below it is looked at where the part is, and
    /// one beside the part nowhere.
    #[test]
    fn a_tools_box_is_clipped_to_the_parts() {
        let (low, high) = (at(0.0, 0.0, 0.0), at(20.0, 40.0, 10.0));
        let drill = [at(3.0, 3.0, -50.0), at(5.0, 5.0, 11.0)];
        assert_eq!(
            clipped(drill, low, high),
            Some([at(3.0, 3.0, -0.5), at(5.0, 5.0, 10.5)])
        );
        assert_eq!(
            clipped([at(22.0, 0.0, 0.0), at(25.0, 5.0, 5.0)], low, high),
            None
        );
    }

    /// Faces that hold their corners each for itself share them after the weld, and a sliver whose
    /// corners fall into one place is left out.
    #[test]
    fn a_meshs_corners_are_welded() {
        let (a, b, c, d) = (
            at(0.0, 0.0, 0.0),
            at(1.0, 0.0, 0.0),
            at(1.0, 1.0, 0.0),
            at(0.0, 1.0, 0.0),
        );
        let near = at(1.0 + 1e-9, 0.0, -0.0);
        let mesh = Facets::welded(
            [a, b, c, a, c, d, b, near, c],
            &[[0, 1, 2], [3, 4, 5], [6, 7, 8]],
        );
        assert_eq!(mesh.points().len(), 4);
        assert_eq!(mesh.triangles(), [[0, 1, 2], [0, 2, 3]]);
    }
}
