//! Not upstream (solidcraft#34749 review): the pieces of a face in groups, each tested as a whole
//! before it is cut.
//!
//! A face can be a net of thousands of narrow strips: the end wall of one dome is 19 by 365. Every
//! strip of one face against every strip of another within reach of it is millions of pairs, while the
//! two faces lie so to each other that a few hundred groups tell it. So the pieces start as one group,
//! a group is cut at a line between its pieces near its middle, and only a group of one row is cut
//! through its pieces. What is found out about a group is kept with it, as it meets many others.

use super::clearance::{Box3, Tangents};
use super::own_inset::{is_regular, Bends};
use crate::geom::certified::gamma;
use crate::math::Vec3;
use crate::offset::construction::bernstein::{Binomials, Bounded};
use crate::query::distance_bound::Piece;
use crate::Result;
use cad_geom::interval::{round_down, round_up};
use std::cell::OnceCell;
use std::rc::Rc;

/// The directions the normals of a piece point in: all within an angle of `axis`, whose cosine is no
/// less than `cos`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cone {
    pub(super) axis: Vec3,
    pub(super) cos: f64,
}

/// The cosine of the sum of two angles whose cosines are no less than these, or less than it; -1 from
/// a half turn on.
pub(super) fn cos_of_sum(a: f64, b: f64) -> f64 {
    let [a, b] = [a, b].map(|c| (c - 8.0 * f64::EPSILON).min(1.0));
    if a <= -1.0 || b <= -1.0 || a <= -b {
        return -1.0;
    }
    let [sin_a, sin_b] = [a, b].map(|c| (1.0 - c * c).max(0.0).sqrt() * (1.0 + gamma(4)));
    (a * b - sin_a * sin_b - 8.0 * f64::EPSILON).max(-1.0)
}

/// The hull of a piece of a curve or of a surface about a point: its control points, and how far each
/// of their coordinates may be off.
pub(super) struct Hull {
    pub(super) points: Vec<[f64; 3]>,
    error: f64,
    /// The largest coordinate of a point of the piece.
    pub(super) largest: f64,
}

impl Hull {
    pub(super) fn new(points: Vec<[f64; 3]>, error: f64) -> Self {
        let most = points.iter().flatten().fold(0.0_f64, |m, x| m.max(x.abs()));
        Self {
            points,
            error,
            largest: round_up(most + error),
        }
    }

    /// The box that holds the piece.
    pub(super) fn around(&self) -> Box3 {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in &self.points {
            for ((l, h), &x) in lo.iter_mut().zip(&mut hi).zip(p) {
                *l = l.min(round_down(x - self.error));
                *h = h.max(round_up(x + self.error));
            }
        }
        (lo, hi)
    }

    /// The certified range of `x . way` over the piece.
    pub(super) fn extent_along(&self, way: Vec3) -> (f64, f64) {
        let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
        for &[x, y, z] in &self.points {
            let d = x * way.x + y * way.y + z * way.z;
            least = least.min(d);
            most = most.max(d);
        }
        let norm1 = way.x.abs() + way.y.abs() + way.z.abs();
        let slack = (self.error + gamma(4) * self.largest) * norm1 * (1.0 + gamma(4));
        (round_down(least - slack), round_up(most + slack))
    }

    /// Whether its points lie in one plane square to the unit vector `up`, as far as doubles tell.
    pub(super) fn is_flat(&self, up: Vec3) -> bool {
        let heights = self.points.iter();
        let heights = heights.map(|&[x, y, z]| x * up.x + y * up.y + z * up.z);
        let (least, most) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| {
            (lo.min(h), hi.max(h))
        });
        most - least <= 16.0 * (self.error + gamma(4) * self.largest)
    }
}

/// A piece, with what is worked out of it once.
pub(super) struct Leaf {
    pub(super) piece: Piece,
    /// The bound of its weights' error alone; 0 where all of them are one.
    weight_err: f64,
    pub(super) hull: Hull,
    tangents: OnceCell<Tangents>,
    bends: OnceCell<Bends>,
    /// Whether the inset over it is regular ([`is_regular`]): a piece belongs to one face, and that
    /// has one inset.
    regular: OnceCell<bool>,
}

impl Leaf {
    fn new(piece: Piece, weight_err: f64) -> Result<Self> {
        let (points, error) = piece.hull()?;
        Ok(Self {
            piece,
            weight_err,
            hull: Hull::new(points, error),
            tangents: OnceCell::new(),
            bends: OnceCell::new(),
            regular: OnceCell::new(),
        })
    }

    fn halves(&self, along_u: bool) -> Result<[Rc<Self>; 2]> {
        let [_, _, _, w] = &self.piece.h;
        let (du, dv) = w.degrees();
        let count = 2 * if along_u { du } else { dv } + 2;
        // (weights that are all one stay so: a halving takes the mean of two)
        let weight_err = if self.weight_err > 0.0 {
            self.weight_err + gamma(count) * (w.max_abs_coefficient() + self.weight_err)
        } else {
            0.0
        };
        let [first, second] = self.piece.halves(along_u)?;
        let of = |half| Self::new(half, weight_err).map(Rc::new);
        Ok([of(first)?, of(second)?])
    }

    pub(super) fn tangents(&self, binomials: &Binomials) -> Result<&Tangents> {
        if let Some(known) = self.tangents.get() {
            return Ok(known);
        }
        let tangents = Tangents::of(&self.piece, self.weight_err, binomials)?;
        Ok(self.tangents.get_or_init(|| tangents))
    }

    pub(super) fn bends(&self, binomials: &Binomials) -> Result<&Bends> {
        if let Some(known) = self.bends.get() {
            return Ok(known);
        }
        let bends = Bends::of(&self.piece, self.weight_err, binomials)?;
        Ok(self.bends.get_or_init(|| bends))
    }

    /// Whether the inset `above` it on its `side` is told to be regular all over it.
    pub(super) fn has_regular_inset(
        self: &Rc<Self>,
        (above, side): (f64, f64),
        binomials: &Binomials,
    ) -> Result<bool> {
        if let Some(&known) = self.regular.get() {
            return Ok(known);
        }
        let regular = match Part::new(vec![Rc::clone(self)]) {
            Some(alone) => is_regular((&alone, self), (above, side), binomials)?,
            None => false,
        };
        Ok(*self.regular.get_or_init(|| regular))
    }

    /// Its homogeneous form, each coordinate with what it may be off by.
    pub(super) fn bounded(&self) -> [Bounded; 4] {
        let [x, y, z, w] = self.piece.h.clone();
        let [x, y, z] = [x, y, z].map(|f| Bounded {
            f,
            err: self.piece.err,
        });
        let w = Bounded {
            f: w,
            err: self.weight_err,
        };
        [x, y, z, w]
    }

    /// Whether one side of its net is drawn to a point, as far as doubles tell.
    pub(super) fn is_drawn_to_a_point(&self) -> bool {
        let [_, _, _, w] = &self.piece.h;
        let across = w.degrees().1 + 1;
        let room = 4.0 * (self.hull.error + gamma(4) * self.hull.largest);
        // from the point `from`, every `by`-th of the next ones
        let is_point = |from: usize, by: usize, count: usize| {
            let mut side = (0..count).map_while(|k| self.hull.points.get(from + k * by));
            side.next().is_some_and(|first| {
                side.all(|p| p.iter().zip(first).all(|(a, b)| (a - b).abs() <= room))
            })
        };
        let rows = w.degrees().0 + 1;
        is_point(0, 1, across)
            || is_point((rows - 1) * across, 1, across)
            || is_point(0, across, rows)
            || is_point(across - 1, across, rows)
    }

    /// Whether the middle of it along `u` or along `v` lies between its ends: where they are two
    /// neighbouring doubles, a half would be the whole again.
    fn has_middle(&self, along_u: bool) -> bool {
        let [from, to] = self.rect_along(along_u);
        let middle = 0.5 * (from + to);
        from < middle && middle < to
    }

    fn rect_along(&self, along_u: bool) -> [f64; 2] {
        let [u0, u1, v0, v1] = self.piece.uv;
        if along_u {
            [u0, u1]
        } else {
            [v0, v1]
        }
    }

    /// The point at the parameters `u` and `v`, or at the nearest ones it holds.
    fn point(&self, u: f64, v: f64) -> Vec3 {
        let within = |t: f64, [from, to]: [f64; 2]| {
            let part = (t - from) / (to - from);
            if part > 0.0 {
                part.min(1.0)
            } else {
                0.0
            }
        };
        let [u0, u1, v0, v1] = self.piece.uv;
        let ([x, y, z, w], u, v) = (&self.piece.h, within(u, [u0, u1]), within(v, [v0, v1]));
        let w = w.eval(u, v);
        Vec3::new(x.eval(u, v) / w, y.eval(u, v) / w, z.eval(u, v) / w)
    }
}

/// Some pieces of a face that lie together.
pub(super) struct Part {
    pub(super) leaves: Vec<Rc<Leaf>>,
    /// The least rectangle that holds theirs.
    pub(super) uv: [f64; 4],
    pub(super) around: Box3,
    /// Three directions square to each other, along `u`, across it and up, and how far the pieces
    /// reach along each.
    frame: [(Vec3, [f64; 2]); 3],
    /// The largest coordinate.
    pub(super) size: f64,
    pub(super) centre: Vec3,
    /// From one end to the other along `u` and along `v`, and how long the way is over the middle.
    pub(super) spans: [(Vec3, f64); 2],
    cone: OnceCell<Option<Cone>>,
    /// Whether it lies on the trimmed face.
    pub(super) on: OnceCell<Option<bool>>,
    halves: [OnceCell<[Rc<Self>; 2]>; 2],
}

impl Part {
    /// The part of all of `pieces`, their weights within `weight_err`; `None` for none.
    pub(super) fn of(pieces: &[Piece], weight_err: f64) -> Result<Option<Rc<Self>>> {
        let leaves = pieces
            .iter()
            .map(|p| Leaf::new(p.clone(), weight_err).map(Rc::new));
        Ok(Self::new(leaves.collect::<Result<_>>()?))
    }

    fn new(leaves: Vec<Rc<Leaf>>) -> Option<Rc<Self>> {
        let hull = |[a, b, c, d]: [f64; 4], [e, f, g, h]: [f64; 4]| {
            [a.min(e), b.max(f), c.min(g), d.max(h)]
        };
        let uv = leaves.iter().map(|l| l.piece.uv).reduce(hull)?;
        let mut around = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for leaf in &leaves {
            let (lo, hi) = leaf.hull.around();
            for (a, x) in around.0.iter_mut().zip(lo) {
                *a = a.min(x);
            }
            for (a, x) in around.1.iter_mut().zip(hi) {
                *a = a.max(x);
            }
        }
        let corners = around.0.iter().chain(&around.1);
        let size = corners.fold(0.0_f64, |m, x| m.max(x.abs()));
        let [u0, u1, v0, v1] = uv;
        let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
        let at = |u: f64, v: f64| {
            let holds = |l: &&Rc<Leaf>| {
                let [a, b, c, d] = l.piece.uv;
                a <= u && u <= b && c <= v && v <= d
            };
            let leaf = leaves.iter().find(holds).or_else(|| leaves.first());
            leaf.map_or(Vec3::ZERO, |l| l.point(u, v))
        };
        let centre = at(um, vm);
        let ends = [[at(u0, vm), at(u1, vm)], [at(um, v0), at(um, v1)]];
        let spans = ends.map(|[a, b]| (b - a, (centre - a).length() + (b - centre).length()));
        let frame = frame_of(spans.map(|(span, _)| span));
        let frame = if let [_] = leaves.as_slice() {
            // (one piece is told by its own points)
            frame.map(|way| (way, [0.0; 2]))
        } else {
            let mut each = frame.map(|way| (way, [f64::INFINITY, f64::NEG_INFINITY]));
            for leaf in &leaves {
                for (way, [least, most]) in &mut each {
                    let (from, to) = leaf.hull.extent_along(*way);
                    *least = least.min(from);
                    *most = most.max(to);
                }
            }
            each
        };
        Some(Rc::new(Self {
            leaves,
            uv,
            around,
            frame,
            size,
            centre,
            spans,
            cone: OnceCell::new(),
            on: OnceCell::new(),
            halves: [OnceCell::new(), OnceCell::new()],
        }))
    }

    /// The normal in its middle; one of the axes where it has none.
    pub(super) const fn up(&self) -> Vec3 {
        let [_, _, (up, _)] = self.frame;
        up
    }

    /// How large it is along `u` and along `v` where the unit vector `way` tells it apart: along that,
    /// and `aside` of the whole.
    pub(super) fn sizes(&self, way: Vec3, aside: f64) -> [f64; 2] {
        self.spans
            .map(|(span, long)| span.dot(way).abs() + aside * long)
    }

    /// Whether a line between its pieces runs across `u`.
    pub(super) fn has_lines_across_u(&self) -> bool {
        let [from, ..] = self.uv;
        self.leaves.iter().any(|l| {
            let [start, _] = l.rect_along(true);
            start > from
        })
    }

    /// The certified range of `x . way` over it.
    pub(super) fn extent_along(&self, way: Vec3) -> (f64, f64) {
        if let [leaf] = self.leaves.as_slice() {
            return leaf.hull.extent_along(way);
        }
        // `x` is the sum of its parts along the frame's directions but for what those are off
        let (mut least, mut most) = (0.0_f64, 0.0_f64);
        for (along, [from, to]) in self.frame {
            let by = along.dot(way);
            let ends = [by * from, by * to];
            let [a, b] = ends;
            least += a.min(b);
            most += a.max(b);
        }
        let slack = gamma(32) * self.size * (way.x.abs() + way.y.abs() + way.z.abs());
        (round_down(least - slack), round_up(most + slack))
    }

    /// The directions the normals along `S_u x S_v` point in all over it; `None` where they are not
    /// told.
    pub(super) fn cone(&self, binomials: &Binomials) -> Result<Option<Cone>> {
        if let Some(known) = self.cone.get() {
            return Ok(*known);
        }
        let mut each = Vec::new();
        for leaf in &self.leaves {
            each.push(leaf.tangents(binomials)?.cone);
        }
        let cone = each
            .into_iter()
            .collect::<Option<Vec<Cone>>>()
            .and_then(|each| {
                let axis = each
                    .iter()
                    .fold(Vec3::ZERO, |m, c| m + c.axis)
                    .unitize()
                    .ok()?;
                let cos = |c: &Cone| cos_of_sum(c.axis.dot(axis), c.cos);
                let cos = each.iter().map(cos).fold(1.0_f64, f64::min);
                Some(Cone { axis, cos })
            });
        Ok(*self.cone.get_or_init(|| cone))
    }

    /// Its two halves along `u` or along `v`: on both sides of a line between its pieces, the one
    /// nearest to its middle, or of each of its pieces where there is none. `None` where that leaves
    /// nothing on one side, or a piece has no middle.
    ///
    /// Two lines are told apart by the rounding of their own parameters, however short the knot spans
    /// between them are: a line passed over left a group whose halves were the group again (#39522
    /// review, `a_group_is_cut_at_its_lines_however_short_its_spans`).
    pub(super) fn halves(&self, along_u: bool) -> Result<Option<[Rc<Self>; 2]>> {
        let [by_v, by_u] = &self.halves;
        let known = if along_u { by_u } else { by_v };
        if let Some([a, b]) = known.get() {
            return Ok(Some([Rc::clone(a), Rc::clone(b)]));
        }
        let [u0, u1, v0, v1] = self.uv;
        let (from, to) = if along_u { (u0, u1) } else { (v0, v1) };
        let middle = 0.5 * (from + to);
        let room = 4.0 * f64::EPSILON * from.abs().max(to.abs());
        let starts = self.leaves.iter().map(|l| {
            let [start, _] = l.rect_along(along_u);
            start
        });
        let mut lines: Vec<f64> = starts
            .filter(|t| t - from > room && to - t > room)
            .collect();
        lines.sort_by(|a, b| {
            let off = |t: f64| (t - middle).abs();
            off(*a)
                .partial_cmp(&off(*b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        lines.dedup();
        let whole = |t: &f64| {
            self.leaves.iter().all(|l| {
                let [start, end] = l.rect_along(along_u);
                end - t <= room || t - start <= room
            })
        };
        let (mut low, mut high) = (Vec::new(), Vec::new());
        if let Some(line) = lines.into_iter().find(whole) {
            for leaf in &self.leaves {
                let [_, end] = leaf.rect_along(along_u);
                let side = if end - line <= room {
                    &mut low
                } else {
                    &mut high
                };
                side.push(Rc::clone(leaf));
            }
        } else {
            if !self.leaves.iter().all(|l| l.has_middle(along_u)) {
                return Ok(None);
            }
            for leaf in &self.leaves {
                let [first, second] = leaf.halves(along_u)?;
                low.push(first);
                high.push(second);
            }
        }
        let (Some(low), Some(high)) = (Self::new(low), Self::new(high)) else {
            return Ok(None);
        };
        let [a, b] = known.get_or_init(|| [low, high]);
        Ok(Some([Rc::clone(a), Rc::clone(b)]))
    }
}

/// Three unit vectors square to each other: along `u`, as nearly along `v` as can be, and up.
fn frame_of([u, v]: [Vec3; 2]) -> [Vec3; 3] {
    let axes = [
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    ];
    let (Ok(along), Ok(across)) = (u.unitize(), v.unitize()) else {
        return axes;
    };
    let Ok(up) = along.cross(across).unitize() else {
        return axes;
    };
    match up.cross(along).unitize() {
        // (two that are nearly one way give none that are square to each other by rounding alone)
        Ok(across) if up.dot(along).abs() < 4.0 * f64::EPSILON => [along, across, up],
        _ => axes,
    }
}
