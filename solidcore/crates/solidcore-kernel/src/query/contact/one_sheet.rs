//! Not upstream (solidcraft#34749 review): whether a ball that touches a surface at one point keeps
//! clear of all the rest of it.
//!
//! A point of an inset is `x = p + d n(p)`: it lies `|d|` from its face at `p`, and the ball of that
//! radius about it touches the face there. So the inset is exactly the wall from the face all over,
//! and from a face that carries on smoothly from it along the edge between them. Bounds on the
//! distance of two pieces show that only when they are cut as fine as the tolerance. Here it is shown
//! on the surface that the two are parts of, a sheet with one pair of parameters.
//!
//! On one sheet it is told by its curvature ([`super::bend`]): towards the ball's centre the sheet
//! curves less than the ball does, and over the rectangle that holds both points its tangents do not
//! turn back. What its knot lines add, a step and a jump of the tangents, is taken off.
//!
//! **Across an edge.** The other face starts on a line of the base, its seam `C`, with or without a
//! corner there, and the inset runs on past it to where it meets the next. Take `p` on the base `h`
//! past the seam (less than nothing before it), `c` on the seam at the same place along it, and `s` on
//! the face, `x` along the seam from `c` and `y >= 0` past it. With `B` the base's derivatives and `F`
//! the face's, each a mean along a straight line of parameters,
//! - `D = F_x x + F_y y - B_y h`;
//! - `2 n . D = L_F[(x, y), (x, y)] - 2 h x n . B_xy - 2 h y t n . B_yy + h^2 n . B_yy + 2 y n . J`,
//!   for the corner `J = F_y - t B_y` at `c` and any number `t`: `n(p) . B_y(c) = -h n . B_yy`, as
//!   `n(p)` is square to `B_y(p)`, and `F_x = B_x` at `c`.
//!
//! So `2 d n . D - |D|^2` is a quadratic form in `x`, `y` and `h` and a term in `y` alone, the corner's.
//! Where the face bends away from the inset that term is negative, and the inset past the seam is
//! farther from the face than the wall though its hull never shows it: beside the seam the two are
//! exactly the wall apart. The most the sum can be, `x` and `h` free or within their ranges, is taken
//! from `d^2`.

use super::bend::{is_one, Bend, Turn};
use crate::geom::certified::gamma;
use crate::offset::construction::bernstein::{Binomials, Bounded};
use crate::query::distance_bound::Piece;
use crate::Result;
use cad_geom::interval::{round_down, round_up, Interval};
use std::cell::OnceCell;
use std::rc::Rc;

/// Two nets are one surface where they lie no farther apart than this, in millimetres: those of one
/// surface restricted or extended differ by rounding alone. What they do differ by is taken off the
/// distance shown.
const SAME: f64 = 1e-6;

/// Over more tiles than this a rectangle's derivatives are those of all of each tile it has a part of.
const MOST_TILES: usize = 16;

/// Over more tiles than this a rectangle's bend is that of all of each tile it has a part of.
const FEW_TILES: usize = 4;

/// How far a parameter may be off a line it lies on, against its size.
const ON_LINE: f64 = 1e-11;

fn room(at: f64) -> f64 {
    ON_LINE * (1.0 + at.abs())
}

/// One of the two parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    U,
    V,
}

impl Way {
    const fn other(self) -> Self {
        match self {
            Self::U => Self::V,
            Self::V => Self::U,
        }
    }
}

/// A rectangle of the two parameters, each from its least to its largest.
#[derive(Clone, Copy, Debug)]
struct Rect {
    u: [f64; 2],
    v: [f64; 2],
}

impl Rect {
    const fn of([u0, u1, v0, v1]: [f64; 4]) -> Self {
        Self {
            u: [u0, u1],
            v: [v0, v1],
        }
    }

    const fn along(&self, way: Way) -> [f64; 2] {
        match way {
            Way::U => self.u,
            Way::V => self.v,
        }
    }

    /// The same with `span` for its range of the parameter `way`.
    const fn with(self, way: Way, span: [f64; 2]) -> Self {
        match way {
            Way::U => Self { u: span, v: self.v },
            Way::V => Self { u: self.u, v: span },
        }
    }

    /// The least one that holds both.
    fn hull(self, o: Self) -> Self {
        let both = |[a, b]: [f64; 2], [c, d]: [f64; 2]| [a.min(c), b.max(d)];
        Self {
            u: both(self.u, o.u),
            v: both(self.v, o.v),
        }
    }

    /// What the two have in common; a side from more to less where that is nothing.
    fn common(self, o: Self) -> Self {
        let both = |[a, b]: [f64; 2], [c, d]: [f64; 2]| [a.max(c), b.min(d)];
        Self {
            u: both(self.u, o.u),
            v: both(self.v, o.v),
        }
    }

    /// Whether it has an inside.
    fn is_wide(&self) -> bool {
        [self.u, self.v].iter().all(|[a, b]| b - a > room(*a))
    }
}

/// A vector, each coordinate in an interval.
type Range3 = [Interval; 3];

fn dot(a: &Range3, b: &Range3) -> Interval {
    let each = a.iter().zip(b).map(|(x, y)| x.mul(*y));
    each.fold(Interval::ZERO, Interval::add)
}

fn cross([ax, ay, az]: &Range3, [bx, by, bz]: &Range3) -> Range3 {
    [
        ay.mul(*bz).sub(az.mul(*by)),
        az.mul(*bx).sub(ax.mul(*bz)),
        ax.mul(*by).sub(ay.mul(*bx)),
    ]
}

/// The least and the largest length of a vector.
fn length(a: &Range3) -> Interval {
    let each = a.iter().map(|x| x.square());
    let square = each.fold(Interval::ZERO, Interval::add);
    let from = Interval {
        lo: square.lo.max(0.0),
        hi: square.hi,
    };
    from.sqrt()
}

pub(super) fn larger(x: Interval) -> f64 {
    x.lo.abs().max(x.hi.abs())
}

/// The derivatives of a sheet over a rectangle.
#[derive(Clone, Copy)]
struct Jet {
    u: Range3,
    v: Range3,
    uu: Range3,
    uv: Range3,
    vv: Range3,
}

impl Jet {
    fn hull(self, o: Self) -> Self {
        let both = |[a, b, c]: Range3, [x, y, z]: Range3| [a.hull(x), b.hull(y), c.hull(z)];
        Self {
            u: both(self.u, o.u),
            v: both(self.v, o.v),
            uu: both(self.uu, o.uu),
            uv: both(self.uv, o.uv),
            vv: both(self.vv, o.vv),
        }
    }

    /// The derivatives seen from a line of the parameter `way`: along it, across it towards larger
    /// parameters (`up`) or smaller, then the second ones along, both and across.
    fn seen(&self, way: Way, up: bool) -> [Range3; 5] {
        let turned = |r: Range3| if up { r } else { r.map(|x| x.scale(-1.0)) };
        let mixed = turned(self.uv);
        match way {
            Way::V => [self.u, turned(self.v), self.uu, mixed, self.vv],
            Way::U => [self.v, turned(self.u), self.vv, mixed, self.uu],
        }
    }

    /// The unit normal's range; `None` where the two tangents may be parallel.
    fn normal(&self) -> Option<Range3> {
        let n = cross(&self.u, &self.v);
        let long = length(&n);
        (long.lo > 0.0 && long.is_finite()).then(|| n.map(|x| x.div(long)))
    }
}

/// The numbers `f` takes over the unit square, or over a part of it.
pub(super) fn range(f: &Bounded) -> Interval {
    Interval {
        lo: round_down(f.f.min_coefficient() - f.err),
        hi: round_up(f.f.max_coefficient() + f.err),
    }
}

/// One Bezier piece of a surface: its homogeneous form about the surface's centre and that form's
/// derivatives, each with what it may be off by.
struct Tile {
    at: Rect,
    /// The derivatives all over it.
    whole: Jet,
    /// The form itself, then by `u`, `v`, `uu`, `uv` and `vv`.
    forms: [[Bounded; 4]; 6],
    /// How it bends all over.
    bend: OnceCell<Bend>,
}

impl Tile {
    /// The piece `p` about `centre`.
    fn of(p: &Piece, centre: [f64; 3], binomials: &Binomials) -> Result<Self> {
        let [x, y, z, w] = p.bounded();
        let [cx, cy, cz] = centre;
        let form = [
            x.add_scaled(&w, -cx, binomials)?,
            y.add_scaled(&w, -cy, binomials)?,
            z.add_scaled(&w, -cz, binomials)?,
            w,
        ];
        let at = Rect::of(p.uv);
        let by = |f: &[Bounded; 4], way: Way| {
            let [from, to] = at.along(way);
            f.each_ref().map(|c| {
                let c = match way {
                    Way::U => c.deriv_u(),
                    Way::V => c.deriv_v(),
                };
                let mut c = c.scale(1.0 / (to - from));
                // (the span and its inverse each round once)
                c.err = round_up(c.err + gamma(4) * c.f.max_abs_coefficient());
                c
            })
        };
        let (u, v) = (by(&form, Way::U), by(&form, Way::V));
        let (uu, uv, vv) = (by(&u, Way::U), by(&u, Way::V), by(&v, Way::V));
        let forms = [form, u, v, uu, uv, vv];
        let whole = Self::ranges(&forms).1;
        Ok(Self {
            at,
            whole,
            forms,
            bend: OnceCell::new(),
        })
    }

    /// The forms over the part of the tile that is `rect`, no smaller than it.
    fn part(&self, rect: Rect) -> [[Bounded; 4]; 6] {
        let place = |[from, to]: [f64; 2], [a, b]: [f64; 2]| {
            let off = 8.0 * f64::EPSILON * (1.0 + (from.abs() + to.abs()) / (to - from));
            let within = |t: f64| if t > 0.0 { t.min(1.0) } else { 0.0 };
            let of = |t: f64| (t - from) / (to - from);
            [within(of(a) - off), within(of(b) + off)]
        };
        let ([a0, a1], [b0, b1]) = (place(self.at.u, rect.u), place(self.at.v, rect.v));
        let over = |form: &[Bounded; 4]| {
            form.each_ref().map(|c| {
                // (over a part it is still that, without the rounding of the cuts)
                if is_one(c) {
                    c.clone()
                } else {
                    c.restrict(a0, a1, b0, b1)
                }
            })
        };
        self.forms.each_ref().map(over)
    }

    /// The derivatives over the part of `rect` the tile holds, and where that lies.
    fn over(&self, rect: Rect) -> (Range3, Jet) {
        Self::ranges(&self.part(rect))
    }

    /// How it bends all over.
    fn bend(&self, binomials: &Binomials) -> Result<&Bend> {
        if let Some(known) = self.bend.get() {
            return Ok(known);
        }
        let bend = Bend::of(&self.forms, binomials)?;
        Ok(self.bend.get_or_init(|| bend))
    }

    /// The derivatives all over the unit square of `forms`, and where that lies.
    fn ranges(forms: &[[Bounded; 4]; 6]) -> (Range3, Jet) {
        let ranges = forms.each_ref().map(|form| form.each_ref().map(range));
        let [[x, y, z, w], u, v, uu, uv, vv] = ranges;
        let at = [x, y, z].map(|c| c.div(w));
        // (`X = S W`, so `S_u W = X_u - S W_u`, and so on)
        let less = |[x, y, z, _]: [Interval; 4], terms: &[(&Range3, Interval)]| {
            let mut left = [x, y, z];
            for (s, by) in terms {
                for (c, s) in left.iter_mut().zip(s.iter()) {
                    *c = c.sub(s.mul(*by));
                }
            }
            left.map(|c| c.div(w))
        };
        let ([.., wu], [.., wv]) = (u, v);
        let ([.., wuu], [.., wuv], [.., wvv]) = (uu, uv, vv);
        let (su, sv) = (less(u, &[(&at, wu)]), less(v, &[(&at, wv)]));
        let jet = Jet {
            uu: less(uu, &[(&su, wu.scale(2.0)), (&at, wuu)]),
            uv: less(uv, &[(&su, wv), (&sv, wu), (&at, wuv)]),
            vv: less(vv, &[(&sv, wv.scale(2.0)), (&at, wvv)]),
            u: su,
            v: sv,
        };
        (at, jet)
    }

    /// How far this tile over `rect` and `o` over `on_o` lie apart where the two count alike, and how
    /// far their tangents do, those along `u` and those along `v`; infinite where they do not compare.
    /// `off`: from this one's centre to the other's.
    fn apart(
        &self,
        rect: Rect,
        (o, on_o, off): (&Self, Rect, [f64; 3]),
        binomials: &Binomials,
    ) -> Result<[f64; 3]> {
        let ([form, u, v, ..], [o_form, o_u, o_v, ..]) = (self.part(rect), o.part(on_o));
        let moved = |[x, y, z, w]: [Bounded; 4]| -> Result<[Bounded; 4]> {
            let [dx, dy, dz] = off;
            Ok([
                x.add_scaled(&w, dx, binomials)?,
                y.add_scaled(&w, dy, binomials)?,
                z.add_scaled(&w, dz, binomials)?,
                w,
            ])
        };
        let (o_form, o_u, o_v) = (moved(o_form)?, moved(o_u)?, moved(o_v)?);
        let ([.., w], [.., o_w]) = (&form, &o_form);
        // (the two may count their weights by a factor)
        let factor = w.f.eval(0.5, 0.5) / o_w.f.eval(0.5, 0.5);
        let least = range(w).lo.min(range(o_w).lo * factor * (1.0 - gamma(2)));
        if !(factor > 0.0 && factor.is_finite() && least > 0.0) {
            return Ok([f64::INFINITY; 3]);
        }
        let most = |f: &[Bounded; 4], g: &[Bounded; 4]| -> Result<[f64; 2]> {
            let mut each = [0.0_f64; 4];
            for (most, (f, g)) in each.iter_mut().zip(f.iter().zip(g)) {
                *most = larger(range(&f.sub(&g.scale(factor), binomials)?));
            }
            let [x, y, z, w] = each;
            Ok([x + y + z, w])
        };
        let ([p, w], [pu, wu], [pv, wv]) =
            (most(&form, &o_form)?, most(&u, &o_u)?, most(&v, &o_v)?);
        let (at, jet) = self.over(rect);
        let far = length(&at).hi;
        // `S - T = ((X - Y) - S (W - V)) / V` for `S = X / W` and `T = Y / V`; the same once more
        // for the tangents, `S_u - T_u = ((X_u - Y_u) - S (W_u - V_u) - (S - T) V_u
        // - S_u (W - V)) / V`
        let [dx, dy, dz] = off;
        let step = (p + far * w) / least + gamma(4) * (dx.abs() + dy.abs() + dz.abs());
        let turn = |by: f64, by_w: f64, tangent: &Range3, [.., o_w]: &[Bounded; 4]| {
            let of_w = larger(range(o_w)) * factor;
            (by + far * by_w + step * of_w + length(tangent).hi * w) / least
        };
        let turned = [turn(pu, wu, &jet.u, &o_u), turn(pv, wv, &jet.v, &o_v)];
        let [turn_u, turn_v] = turned;
        Ok([step, turn_u, turn_v].map(|x| round_up(x * (1.0 + gamma(32)))))
    }
}

/// Tiles, none of which holds a part of another, by where they lie.
struct Tiles {
    /// By column, and up each column; with each, whether it is one of the other face's.
    each: Vec<(Rc<Tile>, bool)>,
    /// The range of `u` of each column, and where its tiles start and end.
    columns: Vec<([f64; 2], [usize; 2])>,
}

impl Tiles {
    fn of(mut each: Vec<(Rc<Tile>, bool)>) -> Self {
        each.sort_by(|(a, _), (b, _)| {
            let of_u = a.at.u.partial_cmp(&b.at.u);
            let then = a.at.v.partial_cmp(&b.at.v);
            let first = of_u.unwrap_or(std::cmp::Ordering::Equal);
            first.then(then.unwrap_or(std::cmp::Ordering::Equal))
        });
        let mut from = 0;
        let columns = each.chunk_by(|(a, _), (b, _)| a.at.u == b.at.u);
        let columns = columns.filter_map(|column| {
            let start = from;
            from += column.len();
            column.first().map(|(t, _)| (t.at.u, [start, from]))
        });
        let columns = columns.collect();
        Self { each, columns }
    }

    /// Those that have a part of `rect`, or of a line that it is.
    fn within(&self, rect: Rect) -> impl Iterator<Item = &(Rc<Tile>, bool)> {
        let [from, to] = rect.u;
        let across = self.columns.iter();
        let across = across.filter(move |([a, b], _)| *a <= to && from <= *b);
        across.flat_map(move |&(_, [start, end])| {
            let column = self.each.get(start..end).unwrap_or(&[]);
            let [from, to] = rect.v;
            let first = column.partition_point(|(t, _)| t.at.along(Way::V)[1] < from);
            let on = column.get(first..).unwrap_or(&[]);
            on.iter()
                .take_while(move |(t, _)| t.at.along(Way::V)[0] <= to)
        })
    }

    /// Those that meet the line `at` of the parameter `way` from the side `below` it, or above.
    fn beside(&self, way: Way, at: f64, below: bool) -> impl Iterator<Item = &Rc<Tile>> {
        let ends = move |[a, b]: [f64; 2]| ((if below { b } else { a }) - at).abs() <= room(at);
        let each = self.each.iter().map(|(t, _)| t);
        each.filter(move |t| ends(t.at.along(way)))
    }
}

/// A line between two tiles: the way it is crossed, where it is, and how far the tangents jump there.
type Line = (Way, f64, f64);

/// A surface as its tiles.
pub(super) struct Sheet {
    centre: [f64; 3],
    tiles: Tiles,
    lines: Vec<Line>,
    /// The largest step across a line.
    step: f64,
    around: Rect,
}

impl Sheet {
    /// That of `pieces`, all of one surface; `None` where there are none, or where two that meet do not
    /// compare.
    pub(super) fn of(pieces: &[Piece], binomials: &Binomials) -> Result<Option<Self>> {
        let Some(first) = pieces.first() else {
            return Ok(None);
        };
        let centre = first.centre().0;
        let tiles = pieces
            .iter()
            .map(|p| -> Result<_> { Ok((Rc::new(Tile::of(p, centre, binomials)?), false)) });
        Self::joined(centre, tiles.collect::<Result<_>>()?, None, binomials)
    }

    /// The sheet of `tiles`. `known`, for tiles of two faces: the lines and the largest step within
    /// each, and how far from the first one's centre the other's lies; then only where one of each
    /// meet they are compared.
    fn joined(
        centre: [f64; 3],
        tiles: Vec<(Rc<Tile>, bool)>,
        known: Option<(Vec<Line>, f64, [f64; 3])>,
        binomials: &Binomials,
    ) -> Result<Option<Self>> {
        let all = known.is_none();
        let (mut lines, mut widest, off) = known.unwrap_or_default();
        let back = off.map(|x| -x);
        let Some(around) = tiles.iter().map(|(t, _)| t.at).reduce(Rect::hull) else {
            return Ok(None);
        };
        let tiles = Tiles::of(tiles);
        for (a, of_a) in &tiles.each {
            for way in [Way::U, Way::V] {
                let [_, end] = a.at.along(way);
                let beside = a.at.with(way, [end - room(end), end + room(end)]);
                for (b, of_b) in tiles.within(beside) {
                    let [start, _] = b.at.along(way);
                    let both = a.at.common(b.at);
                    let [from, to] = both.along(way.other());
                    let meets = (end - start).abs() <= room(end) && to - from > room(from);
                    if !meets || !all && of_a == of_b {
                        continue;
                    }
                    let line = both.with(way, [end, end]);
                    let to_b = match (of_a, of_b) {
                        (false, true) => off,
                        (true, false) => back,
                        _ => [0.0; 3],
                    };
                    let [step, turn_u, turn_v] = a.apart(line, (b, line, to_b), binomials)?;
                    let turn = turn_u + turn_v;
                    if !(step.is_finite() && turn.is_finite()) {
                        return Ok(None);
                    }
                    widest = widest.max(step);
                    let same = |(w, at, _): &&mut Line| *w == way && (*at - end).abs() <= room(end);
                    match lines.iter_mut().find(same) {
                        Some((_, _, most)) => *most = most.max(turn),
                        None => lines.push((way, end, turn)),
                    }
                }
            }
        }
        Ok(Some(Self {
            centre,
            tiles,
            lines,
            step: widest,
            around,
        }))
    }

    /// The tiles with the part of `rect` each holds; `None` where they do not cover it.
    fn parts(&self, rect: Rect) -> Option<Vec<(&Tile, Rect)>> {
        // (a side of no length, on a line, is covered by the tiles that hold it)
        let size = |[a, b]: [f64; 2], [from, to]: [f64; 2]| {
            if to > from {
                (b - a) / (to - from)
            } else if b >= a {
                1.0
            } else {
                0.0
            }
        };
        let (mut held, mut parts) = (0.0, Vec::new());
        for (t, _) in self.tiles.within(rect) {
            let both = t.at.common(rect);
            let (along_u, along_v) = (size(both.u, rect.u), size(both.v, rect.v));
            if along_u > 0.0 && along_v > 0.0 {
                held += along_u * along_v;
                parts.push((&**t, both));
            }
        }
        (held >= 1.0 - 1e-9).then_some(parts)
    }

    /// The derivatives over `rect`; `None` where the tiles do not cover it.
    fn over(&self, rect: Rect) -> Option<Jet> {
        let parts = self.parts(rect)?;
        let many = parts.len() > MOST_TILES;
        let each = parts.into_iter().map(|(t, both)| {
            let is_all = both.u == t.at.u && both.v == t.at.v;
            if many || is_all {
                t.whole
            } else {
                t.over(both).1
            }
        });
        each.reduce(Jet::hull)
    }

    /// The jumps of the tangents on the lines that meet `rect`, all together, and the steps there.
    fn jumps(&self, rect: Rect) -> [f64; 2] {
        let meets = self.lines.iter().filter(|(way, at, _)| {
            let [from, to] = rect.along(*way);
            from - room(*at) <= *at && *at <= to + room(*at)
        });
        let sum = meets.fold([0.0, 0.0], |[jump, step], (_, _, turn)| {
            [jump + turn, step + self.step]
        });
        sum.map(|x| round_up(x * (1.0 + gamma(self.lines.len() + 1))))
    }
}

/// Where the other face starts: on its own line `from`, the line `at` of the base, towards larger
/// parameters of both (`up`) or smaller.
#[derive(Clone, Copy, Debug)]
struct Seam {
    way: Way,
    at: f64,
    from: f64,
    up: bool,
    /// How far the two lie apart there, and how far their tangents along it do.
    step: f64,
    slide: f64,
    /// How fast the face runs from it against the base.
    pace: f64,
}

impl Seam {
    /// How far past its line the range `span` of a parameter lies.
    fn past(&self, [from, to]: [f64; 2], line: f64) -> [f64; 2] {
        if self.up {
            [round_down(from - line), round_up(to - line)]
        } else {
            [round_down(line - to), round_up(line - from)]
        }
    }
}

/// What is told of a piece of an inset and one of the other face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Told {
    /// They keep the distance.
    Clear,
    /// The other face bends towards the inset at the edge between them, so the two insets meet: a
    /// distance alone cannot be shown up to there.
    Meets,
    /// Nothing.
    Nothing,
}

/// How the base of an inset and another face hang together: the face is a part of the base, or it
/// starts on lines of it.
pub(super) struct Joint<'a> {
    base: &'a Sheet,
    face: &'a Sheet,
    /// The two as one sheet, and how far they, and their tangents, lie apart where both are.
    whole: Option<(Sheet, [f64; 2])>,
    seams: Vec<Seam>,
    binomials: &'a Binomials,
}

impl<'a> Joint<'a> {
    /// That of `base` and `face`, both made about one origin; `None` where they do not.
    pub(super) fn of(
        base: &'a Sheet,
        face: &'a Sheet,
        binomials: &'a Binomials,
    ) -> Result<Option<Self>> {
        let whole = Self::one(base, face, binomials)?;
        let mut seams = Self::seams(base, face, binomials)?;
        if whole.is_some() {
            // (a line of the one sheet: nothing is told across it that the sheet does not tell)
            seams.retain(|s| (s.from - s.at).abs() > room(s.at));
        }
        let some = whole.is_some() || !seams.is_empty();
        Ok(some.then_some(Self {
            base,
            face,
            whole,
            seams,
            binomials,
        }))
    }

    /// The two as one sheet, where the face is a part of the base.
    fn one(base: &Sheet, face: &Sheet, binomials: &Binomials) -> Result<Option<(Sheet, [f64; 2])>> {
        if !base.around.common(face.around).is_wide() {
            return Ok(None);
        }
        let off = between(base, face);
        let mut differ = [0.0_f64; 2];
        for (b, _) in &base.tiles.each {
            for (f, _) in face.tiles.within(b.at) {
                let both = b.at.common(f.at);
                if both.is_wide() {
                    let [step, turn_u, turn_v] = b.apart(both, (f, both, off), binomials)?;
                    let [most, most_turn] = differ;
                    differ = [most.max(step), most_turn.max(turn_u + turn_v)];
                    if step.is_nan() || step > SAME {
                        return Ok(None);
                    }
                }
            }
        }
        let own = base.tiles.each.iter().map(|(t, _)| t);
        let own = own.filter(|t| !t.at.common(face.around).is_wide());
        let own = own.map(|t| (Rc::clone(t), false));
        let next = face.tiles.each.iter().map(|(t, _)| (Rc::clone(t), true));
        let mut lines = base.lines.clone();
        for &(way, at, turn) in &face.lines {
            let same = |(w, t, _): &&mut Line| *w == way && (*t - at).abs() <= room(at);
            match lines.iter_mut().find(same) {
                Some((_, _, most)) => *most = most.max(turn),
                None => lines.push((way, at, turn)),
            }
        }
        let known = Some((lines, base.step.max(face.step), off));
        let whole = Sheet::joined(base.centre, own.chain(next).collect(), known, binomials)?;
        Ok(whole.map(|sheet| (sheet, differ)))
    }

    /// The lines of the base the face starts on.
    fn seams(base: &Sheet, face: &Sheet, binomials: &Binomials) -> Result<Vec<Seam>> {
        let mut seams = Vec::new();
        for way in [Way::U, Way::V] {
            let mut lines: Vec<f64> = base.around.along(way).to_vec();
            let of_way = base.lines.iter().filter(|(w, ..)| *w == way);
            lines.extend(of_way.map(|(_, at, _)| *at));
            let [first, last] = face.around.along(way);
            for (from, up) in [(first, true), (last, false)] {
                for &at in &lines {
                    seams.extend(Self::seam(base, face, (way, at, from, up), binomials)?);
                }
            }
        }
        Ok(seams)
    }

    /// The seam on the line `at` of the base and `from` of the face, where the two meet there all
    /// along what they have in common of it.
    fn seam(
        base: &Sheet,
        face: &Sheet,
        (way, at, from, up): (Way, f64, f64, bool),
        binomials: &Binomials,
    ) -> Result<Option<Seam>> {
        let off = between(base, face);
        let (mut step, mut slide, mut pace) = (0.0_f64, 0.0_f64, None);
        for b in base.tiles.beside(way, at, up) {
            for f in face.tiles.beside(way, from, !up) {
                let both = b.at.common(f.at.with(way, b.at.along(way)));
                let [low, high] = both.along(way.other());
                if high - low <= room(low) {
                    continue;
                }
                let [on_b, on_f] = [at, from].map(|line| both.with(way, [line, line]));
                // (one point first, to try no line in vain)
                if pace.is_none() {
                    let middle = 0.5 * (low + high);
                    let ends = [(b, on_b, [0.0; 3]), (f, on_f, off)].map(|(t, on, off)| {
                        let (p, jet) = t.over(on.with(way.other(), [middle, middle]));
                        let [_, across, ..] = jet.seen(way, up);
                        let p = p.map(Interval::midpoint);
                        let mut moved = [0.0; 3];
                        for (m, (p, off)) in moved.iter_mut().zip(p.iter().zip(off)) {
                            *m = p + off;
                        }
                        (moved, across.map(Interval::midpoint))
                    });
                    let [(p, of_b), (q, of_f)] = ends;
                    if p.iter().zip(&q).any(|(x, y)| (x - y).abs() > SAME) {
                        return Ok(None);
                    }
                    let each = of_b.iter().zip(&of_f);
                    let (bb, bf) = each.fold((0.0, 0.0), |(m, n), (x, y)| (m + x * x, n + x * y));
                    let times = bf / bb;
                    if !(times > 0.0 && times.is_finite()) {
                        return Ok(None);
                    }
                    pace = Some(times);
                }
                let [apart, turn_u, turn_v] = b.apart(on_b, (f, on_f, off), binomials)?;
                step = step.max(apart);
                slide = slide.max(if way == Way::U { turn_v } else { turn_u });
                if step.is_nan() || step > SAME || slide.is_nan() {
                    return Ok(None);
                }
            }
        }
        Ok(pace.map(|pace| Seam {
            way,
            at,
            from,
            up,
            step,
            slide,
            pace,
        }))
    }

    /// What it says of the piece `a` of the base, moved by `d` along `S_u x S_v`, and the piece `s` of
    /// the face, both rectangles of their parameters: whether they are proved `gap` apart.
    pub(super) fn tells(&self, a: [f64; 4], s: [f64; 4], d: f64, gap: f64) -> Result<Told> {
        let (a, s) = (Rect::of(a), Rect::of(s));
        for fine in [false, true] {
            if self.on_one([a, s], d, fine)?.is_some_and(|x| x >= gap) {
                return Ok(Told::Clear);
            }
        }
        let mut told = Told::Nothing;
        for seam in &self.seams {
            match self.across(seam, a, s, d) {
                Some((least, _)) if least >= gap => return Ok(Told::Clear),
                Some((_, true)) => told = Told::Meets,
                _ => {}
            }
        }
        Ok(told)
    }

    /// The least distance shown where the two are one sheet, by the bend of all of each tile, or (`fine`)
    /// by that of the parts of a few.
    fn on_one(&self, [a, s]: [Rect; 2], d: f64, fine: bool) -> Result<Option<f64>> {
        let Some((sheet, [step, turn])) = &self.whole else {
            return Ok(None);
        };
        let rect = a.hull(s);
        let Some(parts) = sheet.parts(rect) else {
            return Ok(None);
        };
        if fine && parts.len() > FEW_TILES {
            return Ok(None);
        }
        let turned = if fine {
            let of = |(tile, part): (&Tile, Rect)| Bend::of(&tile.part(part), self.binomials);
            let bends: Vec<Bend> = parts.into_iter().map(of).collect::<Result<_>>()?;
            Turn::of(&bends.iter().collect::<Vec<_>>(), d)
        } else {
            let bends = parts.iter().map(|(tile, _)| tile.bend(self.binomials));
            Turn::of(&bends.collect::<Result<Vec<_>>>()?, d)
        };
        let ([u0, u1], [v0, v1]) = (rect.u, rect.v);
        let least = turned.and_then(|turned| {
            let least = turned.keeps(d, sheet.jumps(rect), [u1 - u0, v1 - v0])?;
            // (where the base and the face are not the same to the last digit)
            let off = step + d.abs() * turned.tilted(*turn);
            Some(round_down(least - off * (1.0 + gamma(4))))
        });
        Ok(least.filter(|x| !x.is_nan()))
    }

    /// The least distance shown across `seam` (module docs), and whether the face bends towards the
    /// inset there all along the piece `a`. `None` where the two do not cover what lies between.
    fn across(&self, seam: &Seam, a: Rect, s: Rect, d: f64) -> Option<(f64, bool)> {
        let Seam {
            way, at, from, up, ..
        } = *seam;
        let other = way.other();
        let ([h0, h1], [y0, y1]) = (seam.past(a.along(way), at), seam.past(s.along(way), from));
        // (the face lies past it; a parameter of it is off its line by rounding at most)
        let y = [y0.max(0.0), y1.max(0.0)];
        let line = a.with(way, [at, at]);
        let on_base = a.hull(line);
        let own = a.with(way, [from, from]);
        let on_face = own.hull(s);
        let normal = self.base.over(a)?.normal()?;
        let [_, b_y, _, b_xy, b_yy] = self.base.over(on_base)?.seen(way, up);
        let [f_x, f_y, f_xx, f_xy, f_yy] = self.face.over(on_face)?.seen(way, up);
        let [_, before, ..] = self.base.over(line)?.seen(way, up);
        let [_, after, ..] = self.face.over(own)?.seen(way, up);
        let pace = Interval::point(seam.pace);
        let bend = |r: &Range3| dot(&normal, r).mul(Interval::point(d));
        let corner = {
            let mut j = after;
            for (j, b) in j.iter_mut().zip(before) {
                *j = j.sub(b.mul(pace));
            }
            bend(&j).scale(2.0)
        };
        // the form's coefficients: of `x` and `y`, then with `h`
        let xx = bend(&f_xx).sub(dot(&f_x, &f_x));
        let xy = bend(&f_xy).sub(dot(&f_x, &f_y));
        let yy = bend(&f_yy).sub(dot(&f_y, &f_y));
        let xh = dot(&f_x, &b_y).sub(bend(&b_xy));
        let yh = dot(&f_y, &b_y).sub(bend(&b_yy).mul(pace));
        let hh = bend(&b_yy).sub(dot(&b_y, &b_y));
        if xx.hi.is_nan() || xx.hi >= 0.0 {
            return None;
        }
        // `x` free: the most over it is this form in `y` and `h`
        let yy = yy.sub(xy.square().div(xx));
        let yh = yh.sub(xy.mul(xh).div(xx));
        let hh = hh.sub(xh.square().div(xx));
        // with `h` free as well, or within its range
        let free = if hh.hi < 0.0 {
            most_of(yy.sub(yh.square().div(hh)).hi, corner.hi, y)
        } else {
            f64::INFINITY
        };
        let within = {
            let by = corner.add(yh.scale(2.0).mul(Interval { lo: h0, hi: h1 }));
            let [least, most] = if h0 > 0.0 {
                [h0, h1]
            } else if h1 < 0.0 {
                [-h1, -h0]
            } else {
                [0.0, h1.max(-h0)]
            };
            let by_h = if hh.hi < 0.0 {
                round_up(hh.hi * round_down(least * least))
            } else {
                round_up(hh.hi * round_up(most * most))
            };
            round_up(most_of(yy.hi, by.hi, y) + by_h)
        };
        let most = free.min(within);
        // what the lines and the seam add: a jump `j` of the tangents turns `2 d n . D` by `2 |d| j`
        // for each unit of the parameters, and a step moves a point
        let ([base_jump, base_step], [face_jump, face_step]) =
            (self.base.jumps(on_base), self.face.jumps(on_face));
        let [low, high] = on_face.along(other);
        let long = (high - low) + y1.abs() + h0.abs().max(h1.abs());
        let off = 2.0 * d.abs() * (seam.slide + base_jump * (1.0 + seam.pace) + face_jump) * long;
        let left = round_down(d * d * (1.0 - gamma(2)) - round_up(most + off * (1.0 + gamma(16))));
        if left.is_nan() || left <= 0.0 {
            return Some((0.0, corner.lo > 0.0));
        }
        let steps = (seam.step + base_step + face_step) * (1.0 + gamma(4));
        let least = round_down(left.sqrt() * (1.0 - gamma(4)) - steps);
        Some((least, corner.lo > 0.0))
    }
}

/// From the centre of `base` to that of `face`.
fn between(base: &Sheet, face: &Sheet) -> [f64; 3] {
    let ([x, y, z], [a, b, c]) = (base.centre, face.centre);
    [a - x, b - y, c - z]
}

/// The most `g y^2 + k y` is for a `y` from `from` to `to`, neither less than nothing, rounded up.
fn most_of(g: f64, k: f64, [from, to]: [f64; 2]) -> f64 {
    let at = |y: f64| round_up(round_up(round_up(g * y) + k) * y);
    let ends = at(from).max(at(to));
    // (between the ends only where it has its top there)
    let top = -k / (2.0 * g);
    if g < 0.0 && from < top && top < to {
        ends.max(round_up(k * k / (-4.0 * g) * (1.0 + gamma(4))))
    } else {
        ends
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::Kernel;
    use crate::math::{det, Point3};
    use crate::nurbs::b_spline_surface::p1::BSplineSurface;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic;
    use crate::query::distance_bound::pieces_about;
    use std::f64::consts::PI;

    /// The trough `z = x^2 / (2 r) + lift` over `x` from `from` to `to` and `y` from 0 to 10, with
    /// `y / 10` for its `v` and `pace x` for its `u`.
    fn trough([from, to]: [f64; 2], r: f64, lift: f64, pace: f64) -> Vec<Piece> {
        let heights = [from * from, from * to, to * to].map(|x| x / (2.0 * r) + lift);
        let across = [from, 0.5 * (from + to), to];
        let row = |(x, z): (f64, f64)| [0.0, 10.0].map(|y| CPoint::new(x, y, z, NOW)).to_vec();
        let net = across.into_iter().zip(heights).map(row).collect();
        let [a, b] = [from * pace, to * pace];
        let (u, v) = (vec![a, a, a, b, b, b], vec![0.0, 0.0, 1.0, 1.0]);
        let net = srf_basic::Surface::new(net, 2, 1, u, v).unwrap();
        let surface = BSplineSurface::from_nurb(net, false).into();
        pieces_about(&Kernel::default(), &surface, None, Point3::ZERO)
            .unwrap()
            .0
    }

    /// What is told of the pieces `a` and `s` of `base` and `face`, `None` where the two do not hang
    /// together.
    fn told(base: &[Piece], face: &[Piece], a: [f64; 4], s: [f64; 4], d: [f64; 2]) -> Option<Told> {
        let binomials = Binomials::new();
        let sheet = |pieces| Sheet::of(pieces, &binomials).unwrap().unwrap();
        let (base, face) = (sheet(base), sheet(face));
        let joint = Joint::of(&base, &face, &binomials).unwrap();
        let [d, gap] = d;
        joint.map(|joint| joint.tells(a, s, d, gap).unwrap())
    }

    /// #34749: on a trough of radius 10 at its bottom a ball of radius 9 in it keeps clear of it all
    /// round the point it touches it at, and one of 11 does not; from below any does. The inset is
    /// `d` away, no more: past that nothing is told.
    #[test]
    fn a_ball_keeps_clear_up_to_the_least_radius() {
        let base = trough([-5.0, 5.0], 10.0, 0.0, 1.0);
        let near = [-0.2, 0.2, 0.4, 0.45];
        let of = |a, s, d: f64, gap: f64| told(&base, &base, a, s, [d, gap]).unwrap();
        assert_eq!(of(near, near, 9.0, 9.0 - 1e-9), Told::Clear);
        assert_eq!(of(near, near, 11.0, 11.0 - 1e-9), Told::Nothing);
        assert_eq!(of(near, near, 11.0, 8.0), Told::Nothing);
        assert_eq!(of(near, near, -50.0, 50.0 - 1e-9), Told::Clear);
        assert_eq!(of(near, near, 9.0, 9.0 + 1e-9), Told::Nothing);
        // farther out the trough is flatter: 10 (1 + (4 / 10)^2)^1.5 = 12.49 at x = 4
        let out = [4.0, 4.1, 0.4, 0.42];
        assert_eq!(of(out, out, 11.0, 11.0 - 1e-9), Told::Clear);
        // and a place the sheet does not hold tells nothing
        let off = [4.9, 5.2, 0.4, 0.45];
        assert_eq!(of(near, off, 1.0, 0.9), Told::Nothing);
    }

    /// #34749: how fast the parameter runs does not count. The trough of radius 10 again, its `u` three
    /// times as fast at `x = 1` as at `x = -1`: a ball of 3 keeps clear of all of it, told at once. The
    /// second derivatives alone, the largest of one place against the normal of another, say no.
    #[test]
    fn a_ball_keeps_clear_however_the_parameter_runs() {
        // x = -1 + u + u^2 and z = x^2 / 20, as polynomials of degree 4
        let (x, z) = ([-1.0, 1.0, 1.0, 0.0, 0.0], [1.0, -2.0, -1.0, 2.0, 1.0]);
        let of = |power: [f64; 5], i: usize| {
            let binomials = Binomials::new();
            let part = |(k, c): (usize, &f64)| c * binomials.get(i, k) / binomials.get(4, k);
            power.iter().enumerate().map(part).sum::<f64>()
        };
        let row = |i: usize| {
            let at = |y: f64| CPoint::new(of(x, i), y, of(z, i) / 20.0, NOW);
            [0.0, 10.0].map(at).to_vec()
        };
        let u = [[0.0; 5], [1.0; 5]].concat();
        let net =
            srf_basic::Surface::new((0..5).map(row).collect(), 4, 1, u, vec![0.0, 0.0, 1.0, 1.0]);
        let surface = BSplineSurface::from_nurb(net.unwrap(), false).into();
        let base = pieces_about(&Kernel::default(), &surface, None, Point3::ZERO);
        let base = base.unwrap().0;
        let all = [0.0, 1.0, 0.4, 0.5];
        let of = |d: f64| told(&base, &base, all, all, [d, d - 1e-9]).unwrap();
        assert_eq!(of(3.0), Told::Clear);
        assert_eq!(of(11.0), Told::Nothing);
    }

    /// #34749: what a round turns by with its curvature counts squared. An arc of 10 degrees, of a
    /// radius of 5, as one rational piece: the ball of 4.6 keeps clear of all of it, told at once.
    #[test]
    fn a_ball_keeps_clear_in_a_round_nearly_its_own() {
        let (sin, cos) = (det::sin(PI / 36.0), det::cos(PI / 36.0));
        let row = |(x, z, w): (f64, f64, f64)| {
            let at = |y: f64| CPoint::new(x * w, y * w, z * w, w);
            [0.0, 10.0].map(at).to_vec()
        };
        let low = 5.0 - 5.0 * cos;
        let net = [
            (-5.0 * sin, low, 1.0),
            (0.0, 5.0 - 5.0 / cos, cos),
            (5.0 * sin, low, 1.0),
        ];
        let (u, v) = (vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]);
        let net = srf_basic::Surface::new(net.map(row).to_vec(), 2, 1, u, v).unwrap();
        let surface = BSplineSurface::from_nurb(net, false).into();
        let base = pieces_about(&Kernel::default(), &surface, None, Point3::ZERO);
        let base = base.unwrap().0;
        let all = [0.0, 1.0, 0.4, 0.5];
        let of = |d: f64| told(&base, &base, all, all, [d, d - 1e-9]).unwrap();
        assert_eq!(of(4.6), Told::Clear);
        assert_eq!(of(5.1), Told::Nothing);
    }

    /// #34749: across an edge without a corner, however fast the parameter runs on: up to `x = 0` a
    /// trough of radius 10, from there one of 4, whose parameter runs 3 times as fast. A ball of 3.5
    /// keeps clear of both, one of 4.5 does not. Past the edge the inset of the first comes nearer to
    /// the second than that: 3.4961 at `x = 0.1`, and by no more than is asked for at 1e-8.
    #[test]
    fn a_ball_keeps_clear_across_an_edge_without_a_corner() {
        let mut base = trough([-5.0, 0.0], 10.0, 0.0, 1.0);
        base.extend(trough([0.0, 1.0], 10.0, 0.0, 1.0));
        let face = trough([0.0, 5.0], 4.0, 0.0, 3.0);
        let own = |to: f64| [-0.1, to, 0.4, 0.41];
        let next = [0.0, 0.3, 0.4, 0.41];
        let of = |to, d: f64| told(&base, &face, own(to), next, [d, d - 1e-7]).unwrap();
        assert_eq!(of(0.0, 3.5), Told::Clear);
        assert_eq!(of(0.0, 4.5), Told::Nothing);
        assert_eq!(of(0.1, 3.5), Told::Nothing);
        assert_eq!(of(1e-8, 3.5), Told::Clear);
        // the other way round, and with a step between the two
        let first = trough([-5.0, 0.0], 10.0, 0.0, 1.0);
        let turned = told(&face, &first, next, own(0.0), [3.5, 3.5 - 1e-7]);
        assert_eq!(turned, Some(Told::Clear));
        let off = trough([0.0, 5.0], 4.0, 0.001, 3.0);
        assert_eq!(told(&base, &off, own(0.0), next, [3.5, 3.4]), None);
    }

    /// #34749: across a corner at `x = 1`, where the slope goes from 0.1 to 0.25. From below the
    /// second face bends away: the inset of the first keeps its distance past the edge as well, right
    /// from it, though it is exactly that far from the edge itself. From above the two insets meet, 0.25
    /// before the edge: well before that the distance is kept, up to the edge it is not.
    #[test]
    fn a_corner_is_told_by_the_side_it_bends_to() {
        let mut base = trough([-5.0, 1.0], 10.0, 0.0, 1.0);
        base.extend(trough([1.0, 2.0], 10.0, 0.0, 1.0));
        let face = trough([1.0, 5.0], 4.0, 0.05 - 0.125, 1.0);
        let of = |a: [f64; 2], d: f64| {
            let ([from, to], next) = (a, [1.0, 1.2, 0.4, 0.42]);
            let a = [from, to, 0.4, 0.42];
            told(&base, &face, a, next, [d, d.abs() - 1e-7]).unwrap()
        };
        assert_eq!(of([0.9, 1.0], -3.5), Told::Clear);
        assert_eq!(of([1.0, 1.2], -3.5), Told::Clear);
        assert_eq!(of([0.9, 1.0], 3.5), Told::Meets);
        assert_eq!(of([1.0, 1.2], 3.5), Told::Meets);
        assert_eq!(of([0.0, 0.1], 3.5), Told::Clear);
    }
}
