//! Not upstream (solidcraft#34749 review): a proof that a cavity keeps its distance from a face
//! of the body it was made in, over the whole of its edges and faces.
//!
//! A strip whose inset closes is left out of a shell. That is right where no point of the cavity
//! made without it lies nearer to a face than the wall. A closest point asked for here and there
//! does not tell: a bulge between two of them stays unseen. Here the curves and surfaces are cut
//! into pieces, each in the hull of its control points, and every pair of pieces is decided by
//! bounds.
//!
//! **Why edges and faces are proved apart.** The point of the cavity nearest to the face lies on
//! the cavity's boundary, so on one of its edges or inside one of its faces.
//! - On an edge, its distance is bounded over the edge's whole interval
//!   ([`FaceClearance::proves`]).
//! - Inside a face `F`, the line from it to the nearest point of the other face is square to `F`
//!   ([`FaceClearance::proves_inside`]). `F` lies the wall from the face it is the inset of, and
//!   next to the strip it comes nearer than that to the strip's surface wherever it runs on past
//!   its own edge, so a distance alone cannot be proved there. The right angle can be excluded:
//!   there the strip lies wholly to one side.
//!
//! For a pair of pieces `A` of `F` and `B` of the other face one of these is enough:
//! 1. the hulls are farther apart than the gap;
//! 2. `A` is off the trimmed face `F`, or `B` off its own;
//! 3. along one direction `d` in the tangent planes of `A`, all of `A` lies ahead of all of `B`:
//!    `(x - s) . d > 0` for every `x` of `A` and `s` of `B`. A step back along `d` then brings
//!    every point of `A` nearer to `B`, so none of them is a nearest point inside `F`. With
//!    `d = a S_u + b S_v` the vectors `d` over `A` are positive combinations of the control
//!    vectors of `a (X_u W - X W_u) + b (X_v W - X W_v)`, so the hulls' extents along each of
//!    those decide it.
//!
//! Where `F` is held as an exact offset at `w` of a base surface, `A` is a piece of the base. The
//! two have the same tangent planes, so 3 reads the same, and at a nearest point inside `F` the
//! base's point lies over the other face's at a depth between `w - gap` and `w + gap` along its
//! normal. So 1 asks for `w + gap`, and one more condition is enough:
//! 4. no point of `B` is higher than `w - gap` over a tangent plane of `A`, on the side `F` lies on
//!    (its normals are positive combinations of the control vectors of `S_u x S_v`).
//!
//! 3 and 4 need a tangent plane at every point inside `F`: a face with a crease is not proved. And
//! they tell of the inside of `F` alone. All of it is told by 1, by
//! 5. the inset of `A`, its normals within a cone, farther than the gap from `B` along one
//!    direction, and by
//! 6. the two faces as one surface, or across the edge between them ([`super::one_sheet`]): there
//!    the inset is exactly the wall away, and no hull shows that.
//!
//! The hulls, the derivatives and the rounding of both are those of
//! `offset/construction/bernstein.rs` and [`crate::query::distance_bound`]. The pieces of each face
//! are tested in groups ([`super::parts`]). No recursion: the pairs wait on a stack, and at most
//! [`MAX_PAIRS`] of them are cut.

use super::one_sheet::{Joint, Sheet, Told};
use super::parts::{cos_of_sum, Cone, Part};
use super::{
    boxes_apart, gap_along, surface_of, trim_segments, uv_classified, FacePieces, MAX_PAIRS,
};
use crate::blend::fillet_section::station::as_b_spline;
use crate::curve::curve::Curve;
use crate::eval::query::halves;
use crate::geom::certified::gamma;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::offset::construction::bernstein::{cross_bounded, Binomials, Bounded, Bounded3};
use crate::query::distance_bound::Piece;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{edgeuse::p1 as eu1, loopuse, Brep, FaceId};
use crate::Result;
use cad_geom::interval::{round_down, round_up};
use std::cell::OnceCell;
use std::rc::Rc;

const OP: &str = "query::contact::FaceClearance";

/// What is proved of a face and another one ([`FaceClearance::proves_inside`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clear {
    /// Nothing.
    Nothing,
    /// No point inside it is a nearest one within the gap: that leaves its edges.
    Inside,
    /// All of it keeps the gap, up to its edges and with them.
    Whole,
}

/// How much a piece's size across the direction it is to be told apart in counts against its
/// size along it, when the larger is cut: long pieces beside an edge stay long.
const ASIDE: f64 = 0.1;

/// The most halvings of a trim curve beside one piece: far below what doubles tell apart.
const TRIM_HALVINGS: usize = 48;

pub(super) type Box3 = ([f64; 3], [f64; 3]);

/// A face's trim curves in its surface's parameters: the homogeneous control points of each of
/// their Bezier segments. `None` where one has no such form.
struct Trims(Option<Vec<Vec<[f64; 3]>>>);

impl Trims {
    fn of(b: &Brep, f: FaceId) -> Result<Self> {
        let Some(fu) = b.face(f)?.faceuse else {
            return Ok(Self(None));
        };
        let mut all = Vec::new();
        for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
            for eu in loopuse::edgeuses(b, lu, None, None)? {
                let curve = eu1::uv_trim_curve(b, eu)?.0;
                match curve.map(trim_segments).transpose()?.flatten() {
                    Some(segments) => all.extend(segments),
                    None => return Ok(Self(None)),
                }
            }
        }
        Ok(Self(Some(all)))
    }

    /// Whether one of them may cross the rectangle `uv`. Each is halved until its hull lies
    /// beside the rectangle or is no larger than it, so the answer gets as fine as the pieces do.
    fn cross(&self, uv: [f64; 4]) -> bool {
        let Some(segments) = &self.0 else {
            return true;
        };
        let [u0, u1, v0, v1] = uv;
        for segment in segments {
            let size = segment
                .iter()
                .flatten()
                .fold(0.0_f64, |m, x| m.max(x.abs()));
            let least = segment.iter().fold(f64::INFINITY, |m, [_, _, w]| m.min(*w));
            let mut work = vec![(segment.clone(), 0_usize)];
            while let Some((part, level)) = work.pop() {
                let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                for [x, y, w] in &part {
                    let at = [x / w, y / w];
                    for ((l, h), x) in lo.iter_mut().zip(&mut hi).zip(at) {
                        *l = l.min(x);
                        *h = h.max(x);
                    }
                }
                // (each halving rounds once a degree, and a quotient of two so rounded is off by
                // no more than this)
                let err = gamma(3 * part.len() * level + 3) * size;
                let widen = err * (1.0 + size / least) / (least - err) + gamma(2) * size / least;
                if widen.is_nan() || least <= err {
                    return true;
                }
                let ([ul, vl], [uh, vh]) = (lo.map(|x| x - widen), hi.map(|x| x + widen));
                if uh < u0 || ul > u1 || vh < v0 || vl > v1 {
                    continue;
                }
                if (uh - ul <= u1 - u0 && vh - vl <= v1 - v0) || level == TRIM_HALVINGS {
                    return true;
                }
                let (low, high) = halves(&part);
                work.push((low, level + 1));
                work.push((high, level + 1));
            }
        }
        false
    }
}

/// A face's pieces in groups, and as one surface.
struct Grouped {
    face: FacePieces,
    trims: Trims,
    /// All of them; `None` for a face without any.
    all: Option<Rc<Part>>,
    sheet: OnceCell<Option<Sheet>>,
}

impl Grouped {
    /// Face `f` of `b`, its pieces those of `surface` about `origin`.
    fn of(k: &Kernel, b: &Brep, f: FaceId, surface: Surface, origin: Point3) -> Result<Self> {
        let face = FacePieces::of(k, b, f, surface, origin, false)?;
        Ok(Self {
            trims: Trims::of(b, f)?,
            all: Part::of(&face.pieces)?,
            face,
            sheet: OnceCell::new(),
        })
    }

    fn sheet(&self, binomials: &Binomials) -> Result<Option<&Sheet>> {
        if let Some(known) = self.sheet.get() {
            return Ok(known.as_ref());
        }
        let sheet = Sheet::of(&self.face.pieces, binomials)?;
        Ok(self.sheet.get_or_init(|| sheet).as_ref())
    }

    /// Whether a part lies on the trimmed face: `Some(true)` for one no trim curve crosses, all of
    /// it inside; `Some(false)` for one all outside; `None` for any other.
    fn holds(&self, k: &Kernel, b: &mut Brep, part: &Part) -> Result<Option<bool>> {
        if let Some(known) = part.on.get() {
            return Ok(*known);
        }
        let on = if self.face.crossed(part.uv) && self.trims.cross(part.uv) {
            None
        } else {
            uv_classified(k, b, &self.face, part.uv, false)?
        };
        Ok(*part.on.get_or_init(|| on))
    }
}

/// A face made ready for curves and faces to be proved clear of it.
pub struct FaceClearance {
    origin: Point3,
    of: Grouped,
    binomials: Binomials,
}

/// A face made ready for its inside to be proved clear of other faces
/// ([`FaceClearance::proves_inside`]).
pub struct FaceInside {
    surface: Surface,
    /// Its pieces: of its surface, or of the one it is held as an exact offset of.
    of: Grouped,
    /// How far from that one it lies.
    above: f64,
    /// On which side of it, along `S_u x S_v`: 1 or -1.
    side: f64,
    creases: Creases,
}

impl FaceInside {
    /// Face `f` of `b`, made ready about `origin`: the one the other faces are made ready about.
    ///
    /// # Errors
    ///
    /// Those of [`FaceClearance::of`].
    pub fn of(k: &Kernel, b: &Brep, f: FaceId, origin: Point3) -> Result<Self> {
        let surface = surface_of(b, f)?;
        let (base, off) = match surface.kind() {
            SurfaceKind::OffsetSurface(o) => (o.base_surface().clone(), o.offset_distance()),
            _ => (surface.clone(), 0.0),
        };
        let (above, side) = (off.abs(), if off < 0.0 { -1.0 } else { 1.0 });
        let of = Grouped::of(k, b, f, base.clone(), origin)?;
        let creases = if is_smooth(k, &base)? {
            Creases::default()
        } else {
            Creases::of(&of.face.pieces)
        };
        Ok(Self {
            surface,
            of,
            above,
            side,
            creases,
        })
    }
}

/// The least size of a part, in millimetres, that is cut.
const LEAST_PART: f64 = 1e-9;

/// The most cuts made to tell the edges of a face with its inside, so that none of them need be told
/// alone.
const MORE_PAIRS: usize = 1 << 12;

impl FaceClearance {
    /// Face `f` of `b`, made ready about `origin`, a point near the bodies.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a surface without a NURBS form; those of its pieces and of the trim
    /// curves' boxes.
    pub fn of(k: &Kernel, b: &Brep, f: FaceId, origin: Point3) -> Result<Self> {
        let of = Grouped::of(k, b, f, surface_of(b, f)?, origin)?;
        Ok(Self {
            origin,
            of,
            binomials: Binomials::new(),
        })
    }

    /// Whether every point of `curve` over `part` is proved to lie farther than `gap` from the
    /// face, of the body `b` it was made ready from. `false` where that is not proved: a point of
    /// the face lies nearer, the curve has no certain hull, or [`MAX_PAIRS`] cuts do not decide
    /// it.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and of the face's classification; a cancellation.
    pub fn proves(
        &self,
        k: &Kernel,
        b: &mut Brep,
        curve: &Curve,
        part: Extent1d,
        gap: f64,
    ) -> Result<bool> {
        let own = &self.of.face;
        let gap = round_up(gap + own.slack);
        if !(gap.is_finite() && gap > 0.0) {
            return Ok(false);
        }
        let Some(all) = &self.of.all else {
            return Ok(true);
        };
        let mut work = vec![(part, Rc::clone(all))];
        let mut cuts = 0_usize;
        while let Some((part, piece)) = work.pop() {
            k.check_cancelled(OP)?;
            let Some(hull) = CurveHull::of(curve, &part, self.origin) else {
                return Ok(false);
            };
            if hull.clears(&piece, gap)? {
                continue;
            }
            let inside = match self.of.holds(k, b, &piece)? {
                Some(false) => continue,
                on => on == Some(true),
            };
            let (from, to) = (part.min(), part.max());
            let middle = 0.5 * (from + to);
            if inside {
                // a point of the face and one of the curve that lie no farther apart: no proof
                let p = curve.evaluate_point(k, middle)? - self.origin;
                if p.distance(piece.centre) < gap {
                    return Ok(false);
                }
            }
            cuts += 1;
            if cuts > MAX_PAIRS {
                return Ok(false);
            }
            // the longest side is cut, one across the way the two are told apart counting less: a
            // line square to a face it passes beside is told whole, not in thousands of parts
            let way = hull.middle() - piece.centre;
            let way = way.unitize().unwrap_or(Vec3::ZERO);
            let [along_u, along_v] = piece.sizes(way, ASIDE);
            if hull.size(way) < along_u.max(along_v) {
                let Some(halves) = piece.halves(along_u > along_v)? else {
                    return Ok(false);
                };
                work.extend(halves.map(|half| (part, half)));
            } else if from < middle && middle < to {
                work.push((Extent1d::from_min_max(middle, to), Rc::clone(&piece)));
                work.push((Extent1d::from_min_max(from, middle), piece));
            } else {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether it is proved that no point inside the face `inside`, of the body `other`, is a
    /// nearest one to this face, of `b`, within `gap` of it (module docs). With the edges of
    /// `inside` proved farther than `gap` ([`Self::proves`]), all of it is. [`Clear::Nothing`] where
    /// that is not proved.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and of the faces' classifications; a cancellation.
    pub fn proves_inside(
        &self,
        k: &Kernel,
        b: &mut Brep,
        (other, inside): (&mut Brep, &FaceInside),
        gap: f64,
    ) -> Result<Clear> {
        let FaceInside {
            surface,
            of,
            above,
            side,
            creases,
        } = inside;
        let (own, binomials) = (&self.of.face, &self.binomials);
        let gap = round_up(gap + own.slack + of.face.slack);
        if !(gap.is_finite() && gap > 0.0) {
            return Ok(Clear::Nothing);
        }
        let far = round_up(above + gap);
        // how high over the base a point of this face may lie and still be the gap from the other
        let deep = round_down(above - gap);
        let (Some(from), Some(to)) = (&of.all, &self.of.all) else {
            return Ok(Clear::Whole);
        };
        if apart(from, to, far)? {
            return Ok(Clear::Whole);
        }
        // (a face that is no inset lies nowhere exactly the gap from another)
        let joint = match (of.sheet(binomials)?, self.of.sheet(binomials)?) {
            (Some(base), Some(face)) if *above > 0.0 => Joint::of(base, face, binomials)?,
            _ => None,
        };
        let middle = |p: &Part| {
            let [u0, u1, v0, v1] = p.uv;
            Point2::new(0.5 * (u0 + u1), 0.5 * (v0 + v1))
        };
        let mut work = vec![[Rc::clone(from), Rc::clone(to)]];
        // the pairs told of the points inside the face alone, where one of its edges runs
        let mut edged = Vec::new();
        // whether those are being told once more, edges and all
        let mut again = false;
        let (mut cuts, mut most) = (0_usize, MAX_PAIRS);
        loop {
            let Some([a, s]) = work.pop() else {
                if again || edged.is_empty() {
                    break;
                }
                again = true;
                most = cuts + MORE_PAIRS;
                work.append(&mut edged);
                continue;
            };
            k.check_cancelled(OP)?;
            if apart(&a, &s, far)? {
                continue;
            }
            if *above > 0.0 && beyond((&a, *above, *side), &s, gap, binomials)? {
                continue;
            }
            let hung = joint
                .as_ref()
                .map(|joint| joint.tells(a.uv, s.uv, side * above, gap));
            let hung = hung.transpose()?;
            if hung == Some(Told::Clear) {
                continue;
            }
            let on = of.holds(k, other, &a)?;
            if on == Some(false) {
                continue;
            }
            let s_on = self.of.holds(k, b, &s)?;
            if s_on == Some(false) {
                continue;
            }
            let untold = if again { Clear::Inside } else { Clear::Nothing };
            if hung != Some(Told::Nothing)
                && !(again && on.is_none())
                && leans(&a, &s, *side, deep)?
            {
                let mut inner = true;
                for leaf in &a.leaves {
                    let (piece, tangents) = (&leaf.piece, leaf.tangents(binomials)?);
                    inner = tangents.ahead(piece, &s, creases.within(piece), gap, binomials)?
                        || deep > 0.0 && tangents.level((piece, *side), &s, deep, binomials)?;
                    if !inner {
                        break;
                    }
                }
                if inner {
                    if on.is_none() {
                        edged.push([a, s]);
                    }
                    continue;
                }
            }
            if on == Some(true) && s_on == Some(true) {
                let of_f = surface.evaluate_point(k, middle(&a))?;
                if of_f.distance(own.surface.evaluate_point(k, middle(&s))?) < gap {
                    return Ok(untold);
                }
            }
            cuts += 1;
            // the longest side is cut, one across the way the two are told apart counting less
            let apart = a.centre - s.centre;
            let up = a.up();
            let way = (apart - up * apart.dot(up)).unitize().unwrap_or(Vec3::ZERO);
            let ([a_u, a_v], [s_u, s_v]) = (a.sizes(way, ASIDE), s.sizes(way, ASIDE));
            let largest = a_u.max(a_v).max(s_u.max(s_v));
            if cuts > most || largest.is_nan() || largest < LEAST_PART {
                return Ok(untold);
            }
            let of_a = a_u.max(a_v) >= s_u.max(s_v);
            let halves = if of_a {
                a.halves(a_u > a_v)?
            } else {
                s.halves(s_u > s_v)?
            };
            let Some(halves) = halves else {
                return Ok(untold);
            };
            work.extend(halves.map(|half| {
                if of_a {
                    [half, Rc::clone(&s)]
                } else {
                    [Rc::clone(&a), half]
                }
            }));
        }
        Ok(Clear::Whole)
    }
}

/// Whether conditions 3 or 4 may hold for a whole group `a`, by its middle: a group whose middle they
/// do not hold for is cut before each of its pieces is asked.
fn leans(a: &Part, s: &Part, side: f64, deep: f64) -> Result<bool> {
    let up = a.up();
    let apart = a.centre - s.centre;
    if let Ok(way) = (apart - up * apart.dot(up)).unitize() {
        if a.extent_along(way)?.0 > s.extent_along(way)?.1 {
            return Ok(true);
        }
    }
    let up = up * side;
    Ok(deep > 0.0 && s.extent_along(up)?.1 - a.extent_along(up)?.0 <= deep)
}

/// Condition 5 of the module docs: whether all of the inset, `above` over the part `a` on its `side`,
/// is proved farther than `gap` from `s`, along the line between their two middles or along the
/// inset's own normal. A point of the inset is one of `a` and `above` times a unit vector within the
/// cone of `a`'s normals.
fn beyond(
    (a, above, side): (&Part, f64, f64),
    s: &Part,
    gap: f64,
    binomials: &Binomials,
) -> Result<bool> {
    let Some(Cone { axis, cos }) = a.cone(binomials)? else {
        return Ok(false);
    };
    let up = axis * side;
    let Ok(between) = (a.centre + up * above - s.centre).unitize() else {
        return Ok(false);
    };
    for way in [between, up, up * -1.0] {
        let least = cos_of_sum(way.dot(up), cos);
        let from = a.extent_along(way)?.0 + above * (least - gamma(16));
        if round_down(from - s.extent_along(way)?.1) * (1.0 - gamma(8)) > gap {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The lines across which a face's surface changes its form, each with how far its tangent there
/// turns: what is left of the derivative beyond once the one before, times a positive number, is
/// taken from it, a coordinate of the homogeneous form.
#[derive(Debug, Default)]
struct Creases {
    /// Those across `u`, then those across `v`: each line's parameter and what is left.
    lines: [Vec<(f64, f64)>; 2],
}

impl Creases {
    fn of(pieces: &[Piece]) -> Self {
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-12 * (1.0 + a.abs());
        let lines = [true, false].map(|along_u| {
            let of = |p: &Piece| {
                let [u0, u1, v0, v1] = p.uv;
                if along_u {
                    ([u0, u1], [v0, v1])
                } else {
                    ([v0, v1], [u0, u1])
                }
            };
            let end = pieces
                .iter()
                .fold(f64::NEG_INFINITY, |m, p| m.max(of(p).0[1]));
            let mut lines: Vec<(f64, f64)> = Vec::new();
            for a in pieces {
                let ([_, a1], [c0, c1]) = of(a);
                if near(a1, end) {
                    continue;
                }
                let next = pieces.iter().find(|b| {
                    let ([b0, _], [d0, d1]) = of(b);
                    near(b0, a1) && near(c0, d0) && near(c1, d1)
                });
                let left = next.map_or(f64::INFINITY, |b| turn(a, b, along_u));
                match lines.iter_mut().find(|(t, _)| near(*t, a1)) {
                    Some((_, most)) => *most = most.max(left),
                    None => lines.push((a1, left)),
                }
            }
            lines
        });
        Self { lines }
    }

    /// The most the tangent along `u` and along `v` turns on a line that meets the piece.
    fn within(&self, p: &Piece) -> [f64; 2] {
        let [u0, u1, v0, v1] = p.uv;
        let [across_u, across_v] = &self.lines;
        [(across_u, u0, u1), (across_v, v0, v1)].map(|(lines, from, to)| {
            let room = 1e-12 * (1.0 + from.abs());
            let meets = lines
                .iter()
                .filter(|(t, _)| (from - room..=to + room).contains(t));
            meets.fold(0.0_f64, |m, (_, left)| m.max(*left))
        })
    }
}

/// What is left of the derivative of `b` along the side it shares with `a`, the end of `a`, once
/// that of `a` there times the number that fits it best is taken away.
fn turn(a: &Piece, b: &Piece, along_u: bool) -> f64 {
    let span = |p: &Piece| {
        let [u0, u1, v0, v1] = p.uv;
        if along_u {
            u1 - u0
        } else {
            v1 - v0
        }
    };
    let mut both = Vec::new();
    for (f, g) in a.h.iter().zip(&b.h) {
        let (f, g) = if along_u {
            (f.deriv_u(), g.deriv_u())
        } else {
            (f.deriv_v(), g.deriv_v())
        };
        let (Some(f), Some(g)) = (side(&f, along_u, true), side(&g, along_u, false)) else {
            return f64::INFINITY;
        };
        if f.len() != g.len() {
            return f64::INFINITY;
        }
        both.extend(
            f.into_iter()
                .zip(g)
                .map(|(x, y)| (x / span(a), y / span(b))),
        );
    }
    let (xx, xy) = both
        .iter()
        .fold((0.0, 0.0), |(m, n), (x, y)| (m + x * x, n + x * y));
    let times = xy / xx;
    if times.is_nan() || times <= 0.0 {
        return f64::INFINITY;
    }
    let left = both
        .iter()
        .fold(0.0_f64, |m, (x, y)| m.max((y - times * x).abs()));
    left * times.recip().max(1.0)
}

/// The coefficients of `f` along one of its sides: at the end (or the start) of `u` (or `v`).
fn side(
    f: &crate::offset::construction::bernstein::Bernstein2,
    along_u: bool,
    end: bool,
) -> Option<Vec<f64>> {
    let (du, dv) = f.degrees();
    let row = dv + 1;
    // (row `i` holds the coefficients `i * row ..` in `v`)
    let (from, step, count) = if along_u {
        (if end { du * row } else { 0 }, 1, row)
    } else {
        (if end { dv } else { 0 }, row, du + 1)
    };
    let c = f.coefficients();
    (0..count)
        .map(|i| c.get(from + i * step).copied())
        .collect()
}

/// Whether `s` has a tangent plane that turns without a jump all over: an analytic surface has,
/// and a net without a knot as many times as its degree.
fn is_smooth(k: &Kernel, s: &Surface) -> Result<bool> {
    if matches!(
        s.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    ) {
        return Ok(true);
    }
    let form = as_b_spline(k, s)?;
    let Some(net) = form.as_ref().and_then(|f| f.gw_nurb()) else {
        return Ok(false);
    };
    let smooth = |knots: &[f64], degree: usize| {
        let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
            return false;
        };
        // (equal knots stand together)
        knots
            .chunk_by(|a, b| a == b)
            .all(|run| run.len() < degree || run.first().is_none_or(|&t| t <= first || t >= last))
    };
    Ok(smooth(net.u_knots(), net.p()) && smooth(net.v_knots(), net.q()))
}

/// A piece's centre.
fn centre(p: &Piece) -> Vec3 {
    let ([x, y, z], _) = p.centre();
    Vec3::new(x, y, z)
}

const fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// Whether two parts are proved farther than `gap` apart: by their boxes, or along either one's
/// normal, which tells two that lie flat to each other by the square of their size, or along the
/// line between their centres.
fn apart(a: &Part, b: &Part, gap: f64) -> Result<bool> {
    if boxes_apart(a.around, b.around) > gap {
        return Ok(true);
    }
    for way in [a.up(), b.up(), a.centre - b.centre] {
        if gap_along(array(way), a.extent_along(way)?, b.extent_along(way)?) > gap {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The largest coordinate of a piece's points and a part's.
fn size_of(a: &Piece, b: &Part) -> Result<f64> {
    let (lo, hi) = a.widened_box()?;
    let largest = lo.iter().chain(&hi).fold(0.0_f64, |m, x| m.max(x.abs()));
    Ok(largest.max(b.size))
}

/// The control vectors of a bounded vector polynomial, and the most a coordinate of one is off.
fn vectors([x, y, z]: &Bounded3) -> (Vec<[f64; 3]>, f64) {
    let each = x.f.coefficients().iter().zip(y.f.coefficients());
    let each = each.zip(z.f.coefficients());
    let error = x.err.max(y.err).max(z.err);
    (each.map(|((&x, &y), &z)| [x, y, z]).collect(), error)
}

/// The two tangents of a piece `X / W`, each times `W^2`: `X_u W - X W_u` and `X_v W - X W_v`.
pub(super) struct Tangents {
    u: Bounded3,
    v: Bounded3,
    /// The directions of the normals `S_u x S_v`; `None` where they are not told.
    pub(super) cone: Option<Cone>,
}

impl Tangents {
    pub(super) fn of(p: &Piece, binomials: &Binomials) -> Result<Self> {
        let [x, y, z, w] = p.bounded();
        let along = |c: &Bounded, d: fn(&Bounded) -> Bounded| {
            let first = d(c).mul(&w, binomials)?;
            first.sub(&c.mul(&d(&w), binomials)?, binomials)
        };
        let both = |d: fn(&Bounded) -> Bounded| -> Result<Bounded3> {
            Ok([along(&x, d)?, along(&y, d)?, along(&z, d)?])
        };
        let mut tangents = Self {
            u: both(Bounded::deriv_u)?,
            v: both(Bounded::deriv_v)?,
            cone: None,
        };
        tangents.cone = tangents.normals(binomials)?;
        Ok(tangents)
    }

    /// The cone of the normals about the one in the middle. One is `N = sum c_i n_i` with `c_i >= 0`
    /// over the control vectors of `S_u x S_v`: with `cos` the least cosine of one of those with the
    /// axis, `N . axis >= cos sum c_i |n_i| >= cos |N|`.
    fn normals(&self, binomials: &Binomials) -> Result<Option<Cone>> {
        let [Ok(u), Ok(v)] = self.middle().map(Vec3::unitize) else {
            return Ok(None);
        };
        let Ok(axis) = u.cross(v).unitize() else {
            return Ok(None);
        };
        let (each, error) = vectors(&cross_bounded(&self.u, &self.v, binomials)?);
        let mut cos = 1.0_f64;
        for [x, y, z] in each {
            let n = Vec3::new(x, y, z);
            let off = 2.0 * error + gamma(8) * (x.abs() + y.abs() + z.abs());
            let (up, long) = (n.dot(axis) - off, n.length());
            if !(up > 0.0 && long > off) {
                return Ok(None);
            }
            cos = cos.min(up / (long + off) * (1.0 - gamma(4)));
        }
        Ok(Some(Cone { axis, cos }))
    }

    /// The two in the middle of the piece.
    fn middle(&self) -> [Vec3; 2] {
        [&self.u, &self.v].map(|[x, y, z]| {
            let at = |c: &Bounded| c.f.eval(0.5, 0.5);
            Vec3::new(at(x), at(y), at(z))
        })
    }

    /// `(a, b)` for which `a S_u + b S_v` is the part of `way` in the tangent plane in the middle;
    /// `None` where the two tangents do not span one.
    fn within_plane(&self, way: Vec3) -> Option<[f64; 2]> {
        let [u, v] = self.middle();
        let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
        let det = uu * vv - uv * uv;
        if det.is_nan() || det <= 1e-12 * uu * vv {
            return None;
        }
        let (to_u, to_v) = (way.dot(u), way.dot(v));
        Some([(to_u * vv - to_v * uv) / det, (to_v * uu - to_u * uv) / det])
    }

    /// Condition 3 of the module docs: all of `a`, whose tangents these are, ahead of all of `s`.
    fn ahead(
        &self,
        a: &Piece,
        s: &Part,
        jumps: [f64; 2],
        gap: f64,
        binomials: &Binomials,
    ) -> Result<bool> {
        let Some([along_u, along_v]) = self.within_plane(centre(a) - s.centre) else {
            return Ok(false);
        };
        let part = |u: &Bounded, v: &Bounded| u.scale(along_u).add(&v.scale(along_v), binomials);
        let ([ux, uy, uz], [vx, vy, vz]) = (&self.u, &self.v);
        let (each, error) = vectors(&[part(ux, vx)?, part(uy, vy)?, part(uz, vz)?]);
        // (`x - s` has three coordinates of at most twice the size)
        let [u0, u1, v0, v1] = a.uv;
        let largest =
            a.h.iter()
                .fold(0.0_f64, |m, h| m.max(h.max_abs_coefficient()));
        let mut jump = 0.0;
        for (part, (by, span)) in [along_u, along_v]
            .into_iter()
            .zip(jumps.into_iter().zip([u1 - u0, v1 - v0]))
        {
            if part != 0.0 {
                jump += part.abs() * by * span;
            }
        }
        let off = (6.0 * error * size_of(a, s)? + 4.0 * jump * largest * gap) * (1.0 + gamma(4));
        for d in each {
            let [x, y, z] = d;
            let ahead = a.extent_along(d)?.0 - s.extent_along(Vec3::new(x, y, z))?.1;
            // (a NaN is no proof)
            if ahead.is_nan() || round_down(ahead) <= off {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Condition 4 of the module docs: no point of `s` higher than `deep` over a tangent plane of
    /// `a`, whose tangents these are, on its `side`.
    fn level(
        &self,
        (a, side): (&Piece, f64),
        s: &Part,
        deep: f64,
        binomials: &Binomials,
    ) -> Result<bool> {
        let [u, v] = self.middle();
        let Ok(middle) = u.cross(v).unitize() else {
            return Ok(false);
        };
        let (each, error) = vectors(&cross_bounded(&self.u, &self.v, binomials)?);
        let off = 6.0 * error * size_of(a, s)? * (1.0 + gamma(4));
        let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
        for n in each {
            let [x, y, z] = n;
            let along = Vec3::new(x, y, z).dot(middle);
            let rounding = gamma(8) * (x.abs() + y.abs() + z.abs());
            least = least.min(along - rounding - 2.0 * error);
            let ((a_lo, a_hi), (s_lo, s_hi)) =
                (a.extent_along(n)?, s.extent_along(Vec3::new(x, y, z))?);
            let high = if side < 0.0 { a_hi - s_lo } else { s_hi - a_lo };
            most = most.max(round_up(high));
        }
        // (a NaN is no proof)
        let most = most + off + gamma(4) * most.abs();
        Ok(least > 0.0 && most.is_finite() && most <= deep * least * (1.0 - gamma(8)))
    }
}

/// The hull of a piece of a curve about a point: its points, and how far each of their
/// coordinates may be off.
struct CurveHull {
    points: Vec<[f64; 3]>,
    error: f64,
}

impl CurveHull {
    /// That of `curve` over `part` about `origin`; `None` where no hull is certain.
    fn of(curve: &Curve, part: &Extent1d, origin: Point3) -> Option<Self> {
        let mut points = Vec::new();
        let mut error = 0.0_f64;
        for (p, e) in curve.piece_hull_points(part)? {
            let q = array(p - origin);
            let size = array(p)
                .iter()
                .chain(&array(origin))
                .fold(0.0_f64, |m, x| m.max(x.abs()));
            // (each difference rounds by at most gamma_1 of its two terms)
            let e = round_up(e + gamma(4) * size);
            if !(e.is_finite() && e >= 0.0 && q.iter().all(|x| x.is_finite())) {
                return None;
            }
            error = error.max(e);
            points.push(q);
        }
        (!points.is_empty()).then_some(Self { points, error })
    }

    /// The box that holds the piece.
    fn widened_box(&self) -> Box3 {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in &self.points {
            for ((l, h), &x) in lo.iter_mut().zip(&mut hi).zip(p) {
                *l = l.min(round_down(x - self.error));
                *h = h.max(round_up(x + self.error));
            }
        }
        (lo, hi)
    }

    /// The certified range of `x . u` over the piece, as [`Piece::extent_along`] gives a
    /// surface's.
    fn extent_along(&self, u: [f64; 3]) -> (f64, f64) {
        let [a, b, c] = u;
        let norm1 = a.abs() + b.abs() + c.abs();
        let (mut least, mut most, mut size) = (f64::INFINITY, f64::NEG_INFINITY, 0.0_f64);
        for &[x, y, z] in &self.points {
            let d = x * a + y * b + z * c;
            least = least.min(d);
            most = most.max(d);
            size = size.max(x.abs()).max(y.abs()).max(z.abs());
        }
        let slack = (self.error + gamma(4) * (size + self.error)) * norm1 * (1.0 + gamma(4));
        (round_down(least - slack), round_up(most + slack))
    }

    /// How far its points lie from its first one at most.
    fn reach(&self) -> f64 {
        let at = |&[x, y, z]: &[f64; 3]| Vec3::new(x, y, z);
        let Some(first) = self.points.first().map(at) else {
            return 0.0;
        };
        self.points
            .iter()
            .fold(0.0, |m, p| m.max(at(p).distance(first)))
    }

    /// Its size where the unit vector `way` tells it apart: along that, and [`ASIDE`] of the whole.
    fn size(&self, way: Vec3) -> f64 {
        let (least, most) = self.extent_along(array(way));
        (most - least) + ASIDE * self.reach()
    }

    /// Halfway from its first point to its last.
    fn middle(&self) -> Vec3 {
        match (self.points.first(), self.points.last()) {
            (Some(&[x0, y0, z0]), Some(&[x1, y1, z1])) => {
                Vec3::new(0.5 * (x0 + x1), 0.5 * (y0 + y1), 0.5 * (z0 + z1))
            }
            _ => Vec3::ZERO,
        }
    }

    /// Whether it is proved farther than `gap` from the part `piece` of a surface: by their
    /// boxes, along the surface's normal, which tells a curve beside a face by the square of the
    /// pieces' size, or along the line between the two middles.
    fn clears(&self, piece: &Part, gap: f64) -> Result<bool> {
        if boxes_apart(self.widened_box(), piece.around) > gap {
            return Ok(true);
        }
        for along in [piece.up(), piece.centre - self.middle()] {
            let way = array(along);
            if gap_along(way, self.extent_along(way), piece.extent_along(along)?) > gap {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::geom::tol::USE_DEFAULT;
    use crate::primitive::api_primitives::{create_box, create_cone};
    use crate::primitive::primitive_creation::p1::PrimitiveCreation;
    use crate::query::api_queries::surface_closest_point;
    use crate::topology::brep::p3::new_brep;

    /// A B-spline of one Bezier piece through control points `points`, over 0 to 1.
    fn one_piece(points: &[[f64; 3]]) -> Curve {
        use crate::nurbs::math::{CPoint, NOW};
        let degree = points.len() - 1;
        let net = points.iter().map(|&[x, y, z]| CPoint::new(x, y, z, NOW));
        let knots = [vec![0.0; degree + 1], vec![1.0; degree + 1]].concat();
        let nurb = crate::nurbs::crv_basic::Curve::new(net.collect(), degree, knots).unwrap();
        crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(nurb, 3, false).into()
    }

    /// The face of `b` whose surface holds `p`, and no other face.
    fn face_through(k: &Kernel, b: &Brep, p: Point3) -> FaceId {
        let on = |&f: &FaceId| {
            let surface = surface_of(b, f).unwrap();
            let found = surface_closest_point(k, &surface, p).unwrap();
            found.closest.distance < 1e-9
        };
        let found: Vec<FaceId> = b.face_list().iter().copied().filter(on).collect();
        assert_eq!(found.len(), 1);
        found[0]
    }

    fn unit() -> Extent1d {
        Extent1d::from_min_max(0.0, 1.0)
    }

    /// #34749: a curve is proved clear of a round wall up to its least distance, wherever along the
    /// curve that lies, and no farther. The wall is a cylinder of radius 10; a line passes 5 from it
    /// at a slant, and a parabola through (15, -20, 20), (14, 0, 20) and (15, 20, 20) comes within 4
    /// of it at its middle alone, 14 from the axis.
    #[test]
    fn a_curve_is_proved_clear_of_a_round_wall_up_to_its_least_distance() {
        let mut k = Kernel::default();
        let mut b = create_cone(&mut k, Point3::ZERO, 10.0, 10.0, 40.0).unwrap();
        let wall = face_through(&k, &b, Point3::new(10.0, 0.0, 20.0));
        let ready = FaceClearance::of(&k, &b, wall, Point3::ZERO).unwrap();
        let line = one_piece(&[[15.0, -20.0, 5.0], [15.0, 20.0, 35.0]]);
        let bent = one_piece(&[[15.0, -20.0, 20.0], [13.0, 0.0, 20.0], [15.0, 20.0, 20.0]]);
        for (curve, least) in [(&line, 5.0), (&bent, 4.0)] {
            let mut proves = |gap: f64| ready.proves(&k, &mut b, curve, unit(), gap).unwrap();
            assert!(proves(least - 1e-4), "{least}");
            assert!(!proves(least + 1e-4), "{least}");
        }
    }

    /// #34749: what the box of a trimmed face holds beside the face does not count. The top of a
    /// cylinder of radius 10 has the point (9, 9) in its box; a line square to it there passes
    /// `9 sqrt(2) - 10` = 2.728 from the face.
    #[test]
    fn a_curve_beside_a_trimmed_face_is_told_by_the_face_not_its_box() {
        let mut k = Kernel::default();
        let mut b = create_cone(&mut k, Point3::ZERO, 10.0, 10.0, 40.0).unwrap();
        let top = face_through(&k, &b, Point3::new(3.0, 3.0, 40.0));
        let ready = FaceClearance::of(&k, &b, top, Point3::ZERO).unwrap();
        let across = one_piece(&[[9.0, 9.0, 39.0], [9.0, 9.0, 41.0]]);
        let mut proves = |gap: f64| ready.proves(&k, &mut b, &across, unit(), gap).unwrap();
        assert!(proves(2.727));
        assert!(!proves(2.729));
    }

    /// #34749: a face that comes nearest to another inside it is told there, where no edge of it
    /// does. The box's side `x = 15` faces a cylinder of radius 10 about `z`, 5 from it at `y = 0`.
    #[test]
    fn a_nearest_point_inside_a_face_is_told() {
        let mut k = Kernel::default();
        let mut round = create_cone(&mut k, Point3::ZERO, 10.0, 10.0, 40.0).unwrap();
        let wall = face_through(&k, &round, Point3::new(10.0, 0.0, 20.0));
        let ready = FaceClearance::of(&k, &round, wall, Point3::ZERO).unwrap();
        let mut b = create_box(&mut k, Point3::new(15.0, -20.0, 5.0), 20.0, 40.0, 30.0).unwrap();
        let side = face_through(&k, &b, Point3::new(15.0, 7.0, 11.0));
        let side = FaceInside::of(&k, &b, side, Point3::ZERO).unwrap();
        let mut proves = |gap: f64| {
            let found = ready.proves_inside(&k, &mut round, (&mut b, &side), gap);
            found.unwrap() != Clear::Nothing
        };
        assert!(proves(4.999));
        assert!(!proves(5.001));
    }

    /// The sides of a keyhole swept along `z`, `neck` wide at its narrowest and 40 above that, in one
    /// face or in two that meet at its top without a corner; with the body they bound.
    fn keyhole(k: &mut Kernel, neck: f64, in_two: bool) -> (Brep, Vec<FaceId>) {
        use crate::nurbs::math::{CPoint, NOW};
        let aside = 0.5 * neck - 5.0;
        let outline = |points: &[[f64; 2]]| -> Curve {
            let net = points.iter().map(|&[x, y]| CPoint::new(x, y, 0.0, NOW));
            let spans = u32::try_from(points.len() - 2).unwrap();
            let inner = (1..spans).map(f64::from);
            let ends = [vec![0.0; 3], inner.collect(), vec![f64::from(spans); 3]];
            let nurb = crate::nurbs::crv_basic::Curve::new(net.collect(), 2, ends.concat());
            crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(nurb.unwrap(), 3, false).into()
        };
        // (at its narrowest, over y = 0, a side is `aside + 5` from the middle)
        let left =
            [[-10.0, -10.0], [0.0, 0.0], [-20.0, 20.0], [-20.0, 60.0]].map(|[x, y]| [x - aside, y]);
        let mut right = left.map(|[x, y]| [-x, y]);
        right.reverse();
        let mut sides = if in_two {
            let top = [[0.0, 60.0]];
            vec![
                outline(&[&left[..], &top].concat()),
                outline(&[&top[..], &right].concat()),
            ]
        } else {
            vec![outline(&[left, right].concat())]
        };
        let [from, to] = [right[3], left[0]].map(|[x, y]| Point3::new(x, y, 0.0));
        sides.push(
            crate::primitive::api_curves::create_line_segment(from, to)
                .unwrap()
                .into(),
        );
        let count = sides.len() - 1;
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
        PrimitiveCreation::new(b.infinite_region(), 0, true)
            .create_linear_sweep(k, &mut b, sides, Point3::Z, 10.0, true)
            .unwrap();
        b.refresh_cached_topology();
        let round = |&f: &FaceId| {
            let surface = surface_of(&b, f).unwrap();
            [
                Point3::new(-5.0 - aside, 0.0, 5.0),
                Point3::new(5.0 + aside, 0.0, 5.0),
            ]
            .iter()
            .any(|&p| {
                surface_closest_point(k, &surface, p)
                    .unwrap()
                    .closest
                    .distance
                    < 1e-9
            })
        };
        let found: Vec<FaceId> = b.face_list().iter().copied().filter(round).collect();
        assert_eq!(found.len(), count);
        (b, found)
    }

    /// (#34749 review) An inset is told clear of the whole of its own face, not of the part beside it
    /// alone, and so of a face that carries on from its own. The sides of a keyhole come back to
    /// within `neck` of each other. Their insets by 5 lie 5 from both where that is 10, to the end of
    /// each and across its top; where it is 9.99 each comes within 4.99 of the other side, which 0.99
    /// of the wall would not tell.
    #[test]
    fn a_face_that_comes_back_near_its_own_inset_is_told() {
        for in_two in [false, true] {
            let told = |neck: f64, gap: f64| {
                let mut k = Kernel::default();
                let (mut b, sides) = keyhole(&mut k, neck, in_two);
                let mut inset = b.clone_standing_for_self_keeping_definitions().unwrap();
                let mut each = Vec::new();
                for &f in &sides {
                    // (moved to the inside of the keyhole: its middle is nearer then)
                    let base = surface_of(&b, f).unwrap();
                    let domain = b.face(f).unwrap().uv_domain;
                    let moved = [5.0, -5.0].map(|d| -> Surface {
                        crate::surface::offset_surface::OffsetSurface::new(
                            &k,
                            d,
                            base.clone(),
                            true,
                            0,
                        )
                        .unwrap()
                        .into()
                    });
                    let middle = Point2::new(
                        0.5 * (domain.min().x + domain.max().x),
                        0.5 * (domain.min().y + domain.max().y),
                    );
                    let from_middle = |s: &Surface| {
                        let p = s.evaluate_point(&k, middle).unwrap();
                        (p - Point3::new(0.0, 35.0, p.z)).length()
                    };
                    let [one, other] = moved;
                    let inward = if from_middle(&one) < from_middle(&other) {
                        one
                    } else {
                        other
                    };
                    inset.face_mut(f).unwrap().surface = Some(inward);
                    let inside = FaceInside::of(&k, &inset, f, Point3::ZERO).unwrap();
                    for &of in &sides {
                        let ready = FaceClearance::of(&k, &b, of, Point3::ZERO).unwrap();
                        let found = ready.proves_inside(&k, &mut b, (&mut inset, &inside), gap);
                        each.push(found.unwrap());
                    }
                }
                each
            };
            let count = if in_two { 4 } else { 1 };
            assert_eq!(
                told(10.0, 5.0 - 1e-5),
                vec![Clear::Whole; count],
                "{in_two}"
            );
            assert_eq!(told(9.99, 4.95), vec![Clear::Whole; count], "{in_two}");
            assert!(told(9.99, 5.0 - 1e-5).contains(&Clear::Nothing), "{in_two}");
            assert!(told(9.99, 4.991).contains(&Clear::Nothing), "{in_two}");
        }
    }

    /// #34749: a face nearest to another all along an edge of its own is proved clear up to that
    /// distance, though its plane runs on past the edge and comes nearer there. The top `z = 10` of a
    /// plate is an L, its notch from `y = 20` on; a box's bottom at `z = 14` begins at `y = 23`, 5
    /// from the notch's edge over 70 mm and 4 from the plane behind it. Told by the distance alone
    /// that takes pieces no larger than the 0.0001 asked for here, all along the edge. Past 5 no
    /// point inside the top is the nearest one either: that the edge is nearer, the edge's own proof
    /// tells.
    #[test]
    fn a_face_nearest_at_its_edge_is_clear_up_to_there() {
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::ZERO, 100.0, 40.0, 10.0).unwrap();
        let notch = create_box(&mut k, Point3::new(-1.0, 20.0, -1.0), 91.0, 21.0, 12.0).unwrap();
        let mut plate = boolean_difference(&mut k, plate, notch).unwrap();
        let top = face_through(&k, &plate, Point3::new(50.0, 10.0, 10.0));
        let top = FaceInside::of(&k, &plate, top, Point3::ZERO).unwrap();
        let mut b = create_box(&mut k, Point3::new(10.0, 23.0, 14.0), 70.0, 7.0, 5.0).unwrap();
        let bottom = face_through(&k, &b, Point3::new(20.0, 25.0, 14.0));
        let ready = FaceClearance::of(&k, &b, bottom, Point3::ZERO).unwrap();
        let mut proves = |gap: f64| {
            let found = ready.proves_inside(&k, &mut b, (&mut plate, &top), gap);
            found.unwrap() != Clear::Nothing
        };
        assert!(proves(4.9999));
        assert!(proves(5.01));
        let rim = one_piece(&[[0.0, 20.0, 10.0], [90.0, 20.0, 10.0]]);
        let mut proves = |gap: f64| ready.proves(&k, &mut b, &rim, unit(), gap).unwrap();
        assert!(proves(4.9999));
        assert!(!proves(5.01));
    }
}
