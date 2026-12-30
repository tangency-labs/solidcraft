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
//! 3 and 4 need a tangent plane at every point inside `F`: a face with a crease is not proved, nor an
//! inset that may fold back on itself in cusps ([`super::own_inset`]). And they tell of the inside of
//! `F` alone. All of it is told by 1, by
//! 5. the inset of `A`, its normals within a cone, farther than the gap from `B` along one
//!    direction.
//!
//! A face lies the wall from its own inset all over, so 1 to 5 tell the two by small pieces alone.
//! There the inset's own geometry tells it:
//! 6. `B` is a part of the base itself, and the square of the distance to every point of the inset of
//!    `A` is convex over the parameters that hold both ([`super::own_inset`]).
//!
//! An inset of a cone or a cylinder is held as one too, not as an offset of its face, so 6 knows no base
//! for it. Two of them about one axis are told whole by the lines they are made of, before any piece
//! is cut ([`crate::surface::cone::Cone::clears_about_its_axis`]).
//!
//! **Where a net stands in for a definition.** A face's pieces can be those of a net fitted to what the
//! face is (a blend, a swept wall), with a bound for how far the two lie apart and none for how far
//! their normals turn. The bound counts in every distance here. But 3 to 6 read the tangent planes of
//! `F`: for such an `F`, or the base of one, 1 and 2 alone are asked (#39522 review).
//!
//! **What gap to ask for.** An inset lies the wall from its own face all over, so of the whole wall no
//! bound could tell it: hulls say less than what they hold. Let the gap be less by `e` and 5 tells it
//! by pieces of a size `h` with about `h^2 / 8r < e` at a radius `r` of the face, however its net is
//! written. A caller asks for a thousandth of the wall less.
//!
//! The hulls, the derivatives and the rounding of both are those of
//! `offset/construction/bernstein.rs` and [`crate::query::distance_bound`]. The pieces of each face
//! are tested in groups ([`super::parts`]). No recursion: the pairs wait on a stack, and at most
//! [`MAX_PAIRS`] of them are cut.

use super::own_inset::{apart_at_most, is_plane, keeps_off, Lines};
use super::parts::{cos_of_sum, Cone, Hull, Leaf, Part};
use super::{
    boxes_apart, gap_along, surface_of, trim_segments_polled, uv_classified, FacePieces, PiecesFor,
    MAX_PAIRS,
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
use std::collections::BTreeMap;
use std::rc::Rc;

pub(super) const OP: &str = "query::contact::FaceClearance";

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
/// their Bezier segments, and how far off their extraction may have put those. `None` where one has
/// no such form.
struct Trims(Option<Vec<(Vec<[f64; 3]>, f64)>>);

impl Trims {
    /// # Errors
    ///
    /// Those of reading the face; a cancellation.
    fn of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Self> {
        let Some(fu) = b.face(f)?.faceuse else {
            return Ok(Self(None));
        };
        let mut all = Vec::new();
        for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
            for eu in loopuse::edgeuses(b, lu, None, None)? {
                let curve = eu1::uv_trim_curve(b, eu)?.0;
                match curve
                    .map(|c| trim_segments_polled(c, || k.check_cancelled(OP)))
                    .transpose()?
                    .flatten()
                {
                    Some((segments, off)) => {
                        all.extend(segments.into_iter().map(|segment| (segment, off)));
                    }
                    None => return Ok(Self(None)),
                }
            }
        }
        Ok(Self(Some(all)))
    }

    /// Whether one of them may cross the rectangle `uv`. Each is halved until its hull lies
    /// beside the rectangle or is no larger than it, so the answer gets as fine as the pieces do.
    ///
    /// # Errors
    ///
    /// A cancellation.
    fn cross(&self, k: &Kernel, uv: [f64; 4]) -> Result<bool> {
        let Some(segments) = &self.0 else {
            return Ok(true);
        };
        let [u0, u1, v0, v1] = uv;
        for (segment, off) in segments {
            let size = segment
                .iter()
                .flatten()
                .fold(0.0_f64, |m, x| m.max(x.abs()));
            let least = segment.iter().fold(f64::INFINITY, |m, [_, _, w]| m.min(*w));
            let mut work = vec![(segment.clone(), 0_usize)];
            while let Some((part, level)) = work.pop() {
                k.check_cancelled(OP)?;
                let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                for [x, y, w] in &part {
                    let at = [x / w, y / w];
                    for ((l, h), x) in lo.iter_mut().zip(&mut hi).zip(at) {
                        *l = l.min(x);
                        *h = h.max(x);
                    }
                }
                // (the segment was cut out with its own rounding, each halving rounds once a
                // degree, and a quotient of two so rounded is off by no more than this)
                let err = gamma(3 * part.len() * level + 3) * size + off;
                let widen = err * (1.0 + size / least) / (least - err) + gamma(2) * size / least;
                if widen.is_nan() || least <= err {
                    return Ok(true);
                }
                let ([ul, vl], [uh, vh]) = (lo.map(|x| x - widen), hi.map(|x| x + widen));
                if uh < u0 || ul > u1 || vh < v0 || vl > v1 {
                    continue;
                }
                if (uh - ul <= u1 - u0 && vh - vl <= v1 - v0) || level == TRIM_HALVINGS {
                    return Ok(true);
                }
                let (low, high) = halves(&part);
                work.push((low, level + 1));
                work.push((high, level + 1));
            }
        }
        Ok(false)
    }
}

/// A face's pieces in groups.
struct Grouped {
    face: FacePieces,
    trims: Trims,
    /// All of them; `None` for a face without any.
    all: Option<Rc<Part>>,
}

impl Grouped {
    /// Face `f` of `b`, its pieces those of `surface` about `origin`.
    fn of(k: &Kernel, b: &Brep, f: FaceId, surface: Surface, origin: Point3) -> Result<Self> {
        let face = FacePieces::of(k, b, f, surface, origin, PiecesFor::Wall)?;
        Ok(Self {
            trims: Trims::of(k, b, f)?,
            all: Part::of(k, &face.pieces, face.weight_err)?,
            face,
        })
    }

    /// Whether a part lies on the trimmed face: `Some(true)` for one no trim curve crosses, all of
    /// it inside; `Some(false)` for one all outside; `None` for any other.
    fn holds(&self, k: &Kernel, b: &mut Brep, part: &Part) -> Result<Option<bool>> {
        if let Some(known) = part.on.get() {
            return Ok(*known);
        }
        let around = part.around();
        let on = if self.face.crossed(around) && self.trims.cross(k, around)? {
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
    /// Whether that one is a plane, whose inset is a plane.
    flat: bool,
    creases: Creases,
    /// Where the base's first derivatives may jump; `None` where that is not known of the surface the
    /// inset is made from.
    lines: Option<Lines>,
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
            Creases::of(k, &of.face.pieces)?
        };
        // (a net fitted to the base has other normals than the base)
        let form = if of.face.slack > 0.0 {
            None
        } else {
            as_b_spline(k, &base)?
        };
        let net = form.as_ref().and_then(|f| f.gw_nurb());
        let lines = net.and_then(Lines::of);
        Ok(Self {
            flat: is_plane(&base, net),
            surface,
            of,
            above,
            side,
            creases,
            lines,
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
            let Some(hull) = Hull::of(curve, &part, self.origin) else {
                return Ok(false);
            };
            if hull.clears(&piece, gap) {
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
                let Some(halves) = piece.halves(k, along_u > along_v)? else {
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
            flat,
            creases,
            lines,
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
        if apart(from, to, far) {
            return Ok(Clear::Whole);
        }
        if let (SurfaceKind::Cone(own), SurfaceKind::Cone(inset)) =
            (own.surface.kind(), surface.kind())
        {
            // (the pieces hold all of the face, so their heights along the axis are its own)
            let axis = own.rev().position();
            let up = (self.origin - axis.origin()).dot(axis.z_axis());
            let (low, high) = from.extent_along(axis.z_axis());
            let heights = (round_down(low + up), round_up(high + up));
            if own.clears_about_its_axis(inset, heights, gap) {
                return Ok(Clear::Whole);
            }
        }
        // (its net's normals are not its own: module docs)
        let exact = of.face.slack <= 0.0;
        let middle = |p: &Part| {
            let [u0, u1, v0, v1] = p.uv;
            Point2::new(0.5 * (u0 + u1), 0.5 * (v0 + v1))
        };
        // whether this face is the one the inset lies over, to the room the gap leaves: 6
        let own_base = match lines {
            Some(lines) if *above > 0.0 => apart_at_most(k, from, to, binomials, MAX_PAIRS)?
                .filter(|off| round_down(above - off) > gap)
                .map(|_| lines),
            _ => None,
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
            if apart(&a, &s, far) {
                continue;
            }
            let by = if exact && *above > 0.0 {
                beyond(k, (&a, *above, *side), &s, gap, binomials)?
            } else {
                Beyond::No
            };
            if matches!(by, Beyond::Yes) {
                continue;
            }
            if let Some(lines) = own_base {
                if keeps_off(k, from, lines, (&a, *above, *side), &s, binomials)? {
                    continue;
                }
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
            if exact && !(again && on.is_none()) && leans(&a, &s, *side, deep) {
                let mut inner = true;
                for leaf in &a.leaves {
                    k.check_cancelled(OP)?;
                    let tangents = leaf.tangents(binomials)?;
                    let jumps = creases.within(&leaf.piece);
                    inner = tangents.ahead(leaf, (&s, own.slack), (jumps, gap), binomials)?
                        || deep > 0.0 && tangents.level((leaf, *side), &s, deep);
                    inner = inner
                        && (*above <= 0.0
                            || *flat
                            || leaf.has_regular_inset(k, (*above, *side), binomials)?);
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
                a.halves(k, a_u > a_v)?
            } else {
                s.halves(k, s_u > s_v)?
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
fn leans(a: &Part, s: &Part, side: f64, deep: f64) -> bool {
    let up = a.up();
    let apart = a.centre - s.centre;
    if let Ok(way) = (apart - up * apart.dot(up)).unitize() {
        if a.extent_along(way).0 > s.extent_along(way).1 {
            return true;
        }
    }
    let up = up * side;
    deep > 0.0 && s.extent_along(up).1 - a.extent_along(up).0 <= deep
}

/// What condition 5 says of two parts.
enum Beyond {
    /// The one is farther than the gap from the other.
    Yes,
    /// That is not proved.
    No,
}

/// The direction between the nearest points of two parts, each taken for flat: `apart` is the one's
/// middle less the other's, and each side of the first comes with a 1, of the second with a -1.
///
/// The line between the two middles leans where a long part lies beside a short one. It tells nothing
/// of them then, and the long one was cut down to the short one's size, over and over: 65,536 cuts did
/// not tell a face from its own inset (#34749). It is a direction to try, so it need not be exact: the
/// bound along it is what is proved.
fn between_nearest(apart: Vec3, sides: &[(Vec3, f64)]) -> Option<Vec3> {
    let between = sides.iter().fold(apart, |x, &(side, sign)| {
        let along = -sign * x.dot(side) / side.dot(side);
        if along.is_finite() {
            // (no farther from its middle than its ends)
            x + side * (sign * along.abs().min(0.5).copysign(along))
        } else {
            x
        }
    });
    between.unitize().ok()
}

/// Condition 5 of the module docs: whether all of the inset, `above` over the part `a` on its `side`,
/// is proved farther than `gap` from `s`, along the line between their nearest points or their two
/// middles, or along the inset's own normal. A point of the inset is one of `a` and `above` times a
/// unit vector within the cone of `a`'s normals.
fn beyond(
    k: &Kernel,
    (a, above, side): (&Part, f64, f64),
    s: &Part,
    gap: f64,
    binomials: &Binomials,
) -> Result<Beyond> {
    let cone = a.cone(k, binomials)?;
    let up = cone.map_or_else(|| a.up(), |c| c.axis) * side;
    let apart = a.centre + up * above - s.centre;
    let Ok(between) = apart.unitize() else {
        return Ok(Beyond::No);
    };
    let ([(a_u, _), (a_v, _)], [(s_u, _), (s_v, _)]) = (a.spans, s.spans);
    let sides = [(a_u, 1.0), (a_v, 1.0), (s_u, -1.0), (s_v, -1.0)];
    let near = between_nearest(apart, &sides).unwrap_or(between);
    let Some(Cone { cos, .. }) = cone else {
        return Ok(Beyond::No);
    };
    for way in [near, between, up, up * -1.0] {
        let least = cos_of_sum(way.dot(up), cos);
        let from = a.extent_along(way).0 + above * (least - gamma(16));
        if round_down(from - s.extent_along(way).1) * (1.0 - gamma(8)) > gap {
            return Ok(Beyond::Yes);
        }
    }
    Ok(Beyond::No)
}

/// The lines across which a face's surface changes its form, each with how far its tangent there
/// turns: what is left of the derivative beyond once the one before, times a positive number, is
/// taken from it, a coordinate of the homogeneous form.
#[derive(Debug, Default)]
struct Creases {
    /// Those across `u`, then those across `v`, in order: each line's parameter and what is left.
    lines: [Vec<(f64, f64)>; 2],
}

/// The parameters at which pieces start and end along one way, in order, each once. They are the
/// knots themselves, so two that differ are two, however little: with any room for rounding, two
/// knots at 1e12 passed for one, and the crease between them was not seen (#39522 review).
///
/// Pinned by `a_crease_is_seen_wherever_its_parameters_start`.
struct Places(Vec<f64>);

impl Places {
    fn of(ends: impl Iterator<Item = f64>) -> Self {
        let mut all: Vec<f64> = ends.collect();
        all.sort_by(f64::total_cmp);
        all.dedup();
        Self(all)
    }

    /// Which of them `t` is.
    fn place(&self, t: f64) -> usize {
        self.0.partition_point(|&p| p < t)
    }
}

impl Creases {
    /// Those of a face's pieces. The piece beyond a side, and the line the side lies on, are looked up
    /// by their places: a search through all pieces for each of them took a million comparisons at a
    /// thousand spans (#39522 review).
    ///
    /// Pinned by `the_creases_of_many_pieces_are_those_of_a_search_through_all`.
    ///
    /// # Errors
    ///
    /// A cancellation.
    fn of(k: &Kernel, pieces: &[Piece]) -> Result<Self> {
        let by_u = Places::of(pieces.iter().flat_map(|p| {
            let [u0, u1, ..] = p.uv;
            [u0, u1]
        }));
        let by_v = Places::of(pieces.iter().flat_map(|p| {
            let [.., v0, v1] = p.uv;
            [v0, v1]
        }));
        let mut both = [Vec::new(), Vec::new()];
        for (lines, along_u) in both.iter_mut().zip([true, false]) {
            let (on, side) = if along_u {
                (&by_u, &by_v)
            } else {
                (&by_v, &by_u)
            };
            // where a piece starts and ends along the way, and the side it has there
            let of = |p: &Piece| {
                let [u0, u1, v0, v1] = p.uv;
                let ([a0, a1], [c0, c1]) = if along_u {
                    ([u0, u1], [v0, v1])
                } else {
                    ([v0, v1], [u0, u1])
                };
                (on.place(a0), on.place(a1), [side.place(c0), side.place(c1)])
            };
            let mut starts: BTreeMap<(usize, [usize; 2]), &Piece> = BTreeMap::new();
            for p in pieces {
                k.check_cancelled(OP)?;
                let (start, _, across) = of(p);
                starts.entry((start, across)).or_insert(p);
            }
            let mut most: BTreeMap<usize, f64> = BTreeMap::new();
            for a in pieces {
                k.check_cancelled(OP)?;
                let (_, end, across) = of(a);
                if end + 1 >= on.0.len() {
                    continue;
                }
                let next = starts.get(&(end, across));
                let left = next.map_or(f64::INFINITY, |b| turn(a, b, along_u));
                most.entry(end)
                    .and_modify(|m| *m = m.max(left))
                    .or_insert(left);
            }
            *lines = most
                .into_iter()
                .filter_map(|(at, left)| on.0.get(at).map(|&t| (t, left)))
                .collect();
        }
        Ok(Self { lines: both })
    }

    /// The most the tangent along `u` and along `v` turns on a line that meets the piece.
    fn within(&self, p: &Piece) -> [f64; 2] {
        let [u0, u1, v0, v1] = p.uv;
        let [across_u, across_v] = &self.lines;
        [(across_u, u0, u1), (across_v, v0, v1)].map(|(lines, from, to)| {
            let first = lines.partition_point(|&(t, _)| t < from);
            let meets = lines.iter().skip(first);
            let meets = meets.take_while(|&&(t, _)| t <= to);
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
fn apart(a: &Part, b: &Part, gap: f64) -> bool {
    boxes_apart(a.around, b.around) > gap
        || [a.up(), b.up(), a.centre - b.centre]
            .into_iter()
            .any(|way| gap_along(array(way), a.extent_along(way), b.extent_along(way)) > gap)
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
    /// The control vectors of `S_u x S_v`, and the most a coordinate of one is off.
    normals: (Vec<[f64; 3]>, f64),
    /// The directions of the normals `S_u x S_v`; `None` where they are not told.
    pub(super) cone: Option<Cone>,
}

impl Tangents {
    /// Those of `p`, its weights within `weight_err`: all of them one where that is 0.
    pub(super) fn of(p: &Piece, weight_err: f64, binomials: &Binomials) -> Result<Self> {
        let [x, y, z, w] = p.h.clone();
        let [x, y, z] = [x, y, z].map(|f| Bounded { f, err: p.err });
        let w = Bounded {
            f: w,
            err: weight_err,
        };
        let along = |c: &Bounded, d: fn(&Bounded) -> Bounded| {
            if weight_err <= 0.0 {
                return Ok(d(c));
            }
            let first = d(c).mul(&w, binomials)?;
            first.sub(&c.mul(&d(&w), binomials)?, binomials)
        };
        let both = |d: fn(&Bounded) -> Bounded| -> Result<Bounded3> {
            Ok([along(&x, d)?, along(&y, d)?, along(&z, d)?])
        };
        let (u, v) = (both(Bounded::deriv_u)?, both(Bounded::deriv_v)?);
        let mut tangents = Self {
            normals: vectors(&cross_bounded(&u, &v, binomials)?),
            u,
            v,
            cone: None,
        };
        tangents.cone = tangents.cone();
        Ok(tangents)
    }

    /// The cone of the normals about the one in the middle. One is `N = sum c_i n_i` with `c_i >= 0`
    /// over the control vectors of `S_u x S_v`: with `cos` the least cosine of one of those with the
    /// axis, `N . axis >= cos sum c_i |n_i| >= cos |N|`.
    ///
    /// A control vector off by the share `e` of its length turns by an angle whose sine is at most
    /// `e`. Taken off the cosine instead, the same `e` let it turn by the square root of it: 0.02 for
    /// the last `1.5e-5` mm of a strip of a dome, so that its inset by 3 mm was not told from a face
    /// 0.04 mm farther than that, however small the pieces (#39522).
    ///
    /// Pinned by `the_normals_of_a_thin_strip_turn_by_no_more_than_its_rounding`.
    fn cone(&self) -> Option<Cone> {
        let [Ok(u), Ok(v)] = self.middle().map(Vec3::unitize) else {
            return None;
        };
        let axis = u.cross(v).unitize().ok()?;
        let (each, error) = &self.normals;
        let mut cos = 1.0_f64;
        for &[x, y, z] in each {
            let n = Vec3::new(x, y, z);
            let long = n.length();
            // (each of its three coordinates is off by `error`: `sqrt(3)` of it in all)
            let turn = 2.0 * error / long;
            // (a NaN is no proof)
            if turn.is_nan() || turn >= 1.0 {
                return None;
            }
            // (what the quotient and the root round by, `cos_of_sum` takes off both)
            let turned = ((1.0 - turn) * (1.0 + turn)).sqrt();
            cos = cos.min(cos_of_sum(n.dot(axis) / long, turned));
        }
        // (the directions within less than a right angle of the axis hold the sums of theirs)
        (cos > 0.0).then_some(Cone { axis, cos })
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

    /// Condition 3 of the module docs: all of `a`, whose tangents these are, ahead of all of `s` and of
    /// what lies within `slack` of it.
    fn ahead(
        &self,
        a: &Leaf,
        (s, slack): (&Part, f64),
        (jumps, gap): ([f64; 2], f64),
        binomials: &Binomials,
    ) -> Result<bool> {
        let Some([along_u, along_v]) = self.within_plane(centre(&a.piece) - s.centre) else {
            return Ok(false);
        };
        let part = |u: &Bounded, v: &Bounded| u.scale(along_u).add(&v.scale(along_v), binomials);
        let ([ux, uy, uz], [vx, vy, vz]) = (&self.u, &self.v);
        let (each, error) = vectors(&[part(ux, vx)?, part(uy, vy)?, part(uz, vz)?]);
        // (`x - s` has three coordinates of at most twice the size)
        let [u0, u1, v0, v1] = a.piece.uv;
        let each_of = a.piece.h.iter();
        let largest = each_of.fold(0.0_f64, |m, h| m.max(h.max_abs_coefficient()));
        let mut jump = 0.0;
        for (part, (by, span)) in [along_u, along_v]
            .into_iter()
            .zip(jumps.into_iter().zip([u1 - u0, v1 - v0]))
        {
            if part != 0.0 {
                jump += part.abs() * by * span;
            }
        }
        let size = a.hull.largest.max(s.size);
        let off = (6.0 * error * size + 4.0 * jump * largest * gap) * (1.0 + gamma(4));
        for [x, y, z] in each {
            let d = Vec3::new(x, y, z);
            let ahead = a.hull.extent_along(d).0 - s.extent_along(d).1;
            // (a NaN is no proof)
            let off = off + slack * d.length() * (1.0 + gamma(8));
            if ahead.is_nan() || round_down(ahead) <= off {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Condition 4 of the module docs: no point of `s` higher than `deep` over a tangent plane of
    /// `a`, whose tangents these are, on its `side`.
    fn level(&self, (a, side): (&Leaf, f64), s: &Part, deep: f64) -> bool {
        let [u, v] = self.middle();
        let Ok(middle) = u.cross(v).unitize() else {
            return false;
        };
        let (each, error) = &self.normals;
        let off = 6.0 * error * a.hull.largest.max(s.size) * (1.0 + gamma(4));
        let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
        for &[x, y, z] in each {
            let n = Vec3::new(x, y, z);
            let along = n.dot(middle);
            let rounding = gamma(8) * (x.abs() + y.abs() + z.abs());
            least = least.min(along - rounding - 2.0 * error);
            let ((a_lo, a_hi), (s_lo, s_hi)) = (a.hull.extent_along(n), s.extent_along(n));
            let high = if side < 0.0 { a_hi - s_lo } else { s_hi - a_lo };
            most = most.max(round_up(high));
        }
        // (a NaN is no proof)
        let most = most + off + gamma(4) * most.abs();
        least > 0.0 && most.is_finite() && most <= deep * least * (1.0 - gamma(8))
    }
}

/// What is asked of the hull of a piece of a curve.
impl Hull {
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
        (!points.is_empty()).then(|| Self::new(points, error))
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
        let (least, most) = self.extent_along(way);
        (most - least) + ASIDE * self.reach()
    }

    /// From its first point to its last.
    fn span(&self) -> Vec3 {
        match (self.points.first(), self.points.last()) {
            (Some(&[x0, y0, z0]), Some(&[x1, y1, z1])) => Vec3::new(x1 - x0, y1 - y0, z1 - z0),
            _ => Vec3::ZERO,
        }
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
    /// pieces' size, or along the line between their nearest points or their two middles.
    fn clears(&self, piece: &Part, gap: f64) -> bool {
        let apart = piece.centre - self.middle();
        let [(along_u, _), (along_v, _)] = piece.spans;
        let sides = [(along_u, 1.0), (along_v, 1.0), (self.span(), -1.0)];
        let near = between_nearest(apart, &sides).unwrap_or(apart);
        boxes_apart(self.around(), piece.around) > gap
            || [piece.up(), near, apart].into_iter().any(|way| {
                gap_along(array(way), self.extent_along(way), piece.extent_along(way)) > gap
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::tol::USE_DEFAULT;
    use crate::primitive::api_primitives::{create_box, create_cone};
    use crate::primitive::primitive_creation::p1::PrimitiveCreation;
    use crate::query::api_queries::surface_closest_point;
    use crate::query::distance_bound::BezierPatches;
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

    /// #40645 review: the control points a trim's Bezier segments are cut out with are rounded, by no
    /// more than the bound given with them. A spline of degree 12 whose points all have the same
    /// `u = 0.1` has it in every segment, whatever its knots, and so any other value is rounding: the
    /// 40 uneven spans here leave some. One span is cut out of nothing, and has none.
    #[test]
    fn the_rounding_of_a_trims_segments_is_bounded() {
        use crate::nurbs::math::{CPoint, NOW};
        let degree = 12;
        for spans in [1_usize, 2, 40] {
            let inner = (1..spans).map(|i| (i * i) as f64 / (spans * spans) as f64);
            let mut knots = vec![0.0; degree + 1];
            knots.extend(inner);
            knots.extend(vec![1.0; degree + 1]);
            let points = (0..degree + spans).map(|i| CPoint::new(0.1, (i % 3) as f64, 0.0, NOW));
            let nurb = crate::nurbs::crv_basic::Curve::new(points.collect(), degree, knots);
            let (segments, bound) = super::super::nurb_segments(&nurb.unwrap(), || Ok(()))
                .unwrap()
                .unwrap();
            assert_eq!(segments.len(), spans);
            let off = segments.iter().flatten().map(|q| (q[0] - 0.1).abs());
            let off = off.fold(0.0_f64, f64::max);
            assert!(off <= bound, "{spans} spans: {off:e} against {bound:e}");
            assert_eq!(bound > 0.0, spans > 1, "{spans} spans: {bound:e}");
            assert!(off > 0.0 || spans < 40, "nothing was rounded");
        }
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
    /// each and across its top, and are told to a thousandth of it; where it is 9.99 each comes within
    /// 4.99 of the other side, which is told too.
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
            assert_eq!(told(10.0, 4.995), vec![Clear::Whole; count], "{in_two}");
            assert_eq!(told(9.99, 4.95), vec![Clear::Whole; count], "{in_two}");
            assert!(told(9.99, 4.995).contains(&Clear::Nothing), "{in_two}");
            assert!(told(9.99, 4.991).contains(&Clear::Nothing), "{in_two}");
        }
    }

    /// What is told of face `f` of `b` against its own inset by `d`, moved to the side `towards` lies
    /// on, for each gap.
    fn own_inset_told(
        k: &Kernel,
        b: &mut Brep,
        f: FaceId,
        (d, towards): (f64, Point3),
        gaps: &[f64],
    ) -> Vec<Clear> {
        fitted_inset_told(k, b, f, (d, towards, 0.0), gaps)
    }

    /// The same of a face whose net is said to lie within `slack` of what the face is.
    fn fitted_inset_told(
        k: &Kernel,
        b: &mut Brep,
        f: FaceId,
        (d, towards, slack): (f64, Point3, f64),
        gaps: &[f64],
    ) -> Vec<Clear> {
        use crate::surface::offset_surface::OffsetSurface;
        let mut inset = b.clone_standing_for_self_keeping_definitions().unwrap();
        let base = surface_of(b, f).unwrap();
        let domain = b.face(f).unwrap().uv_domain;
        let middle = Point2::new(
            0.5 * (domain.min().x + domain.max().x),
            0.5 * (domain.min().y + domain.max().y),
        );
        let mut moved: Vec<(f64, Surface)> = [d, -d]
            .into_iter()
            .map(|d| {
                let made: Surface = OffsetSurface::new(k, d, base.clone(), true, 0)
                    .unwrap()
                    .into();
                let p = made.evaluate_point(k, middle).unwrap();
                ((p - towards).length(), made)
            })
            .collect();
        moved.sort_by(|(a, _), (b, _)| a.total_cmp(b));
        inset.face_mut(f).unwrap().surface = Some(moved.remove(0).1);
        let mut inside = FaceInside::of(k, &inset, f, Point3::ZERO).unwrap();
        if slack > 0.0 {
            assert!(
                inside.above > 0.0,
                "the inset is held as a surface of its own"
            );
            // (as it is made ready for such a net)
            inside.of.face.slack = slack;
            inside.lines = None;
        }
        let ready = FaceClearance::of(k, b, f, Point3::ZERO).unwrap();
        gaps.iter()
            .map(|&gap| {
                let found = ready.proves_inside(k, b, (&mut inset, &inside), gap);
                found.unwrap()
            })
            .collect()
    }

    /// #39522: a round wall of radius 52, 71 high, is told from its own inset by 3 to a thousandth of
    /// the wall, as the wall bends less than a sphere of radius 3 does. By the distance alone that takes
    /// pieces of half a millimetre, more than [`MAX_PAIRS`] pairs of them. No more than the wall is
    /// told.
    #[test]
    fn a_round_wall_is_told_from_its_own_inset() {
        let mut k = Kernel::default();
        let mut b = create_cone(&mut k, Point3::ZERO, 52.0, 52.0, 71.0).unwrap();
        let wall = face_through(&k, &b, Point3::new(0.0, 52.0, 7.0));
        let axis = Point3::new(0.0, 0.0, 35.5);
        let told = own_inset_told(&k, &mut b, wall, (3.0, axis), &[2.997, 3.003]);
        assert_eq!(told, [Clear::Whole, Clear::Nothing]);
    }

    /// #39522: the inset of a cone is a cone, not held as an offset of its face. A side that leans out by
    /// 45 degrees over a height of 20, from a radius of 20, is told from its inset by 6 to a thousandth
    /// of the wall, and no more than the wall is told. By pieces it takes more than [`MAX_PAIRS`] pairs.
    #[test]
    fn a_cone_is_told_from_its_inset_held_as_a_cone() {
        let mut k = Kernel::default();
        let inner = 20.0 - 6.0 * 2.0_f64.sqrt();
        let mut b = create_cone(&mut k, Point3::ZERO, 20.0, 40.0, 20.0).unwrap();
        let mut inset = create_cone(&mut k, Point3::ZERO, inner, inner + 20.0, 20.0).unwrap();
        let side = face_through(&k, &b, Point3::new(0.0, 27.0, 7.0));
        let beside = face_through(&k, &inset, Point3::new(0.0, inner + 7.0, 7.0));
        let origin = Point3::new(3.0, -2.0, 5.0);
        let inside = FaceInside::of(&k, &inset, beside, origin).unwrap();
        assert!(inside.above <= 0.0, "the inset is held as an offset");
        let ready = FaceClearance::of(&k, &b, side, origin).unwrap();
        let told = [5.994, 6.003].map(|gap| {
            let found = ready.proves_inside(&k, &mut b, (&mut inset, &inside), gap);
            found.unwrap()
        });
        assert_eq!(told, [Clear::Whole, Clear::Nothing]);
    }

    /// #39522 (review): how far the other face may lie from its net counts where one is told to lie
    /// ahead of the other. The top of a box ends 0.001 before the side of the next box, square to it:
    /// all of it lies to one side, so none of its inside is a nearest point. With a side that may lie
    /// 0.01 from its net it may lie on both, and nothing is told.
    #[test]
    fn a_face_beside_a_net_is_ahead_of_all_that_the_net_stands_for() {
        let mut k = Kernel::default();
        let mut top = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let beside = Point3::new(10.001, 0.0, 0.0);
        let mut b = create_box(&mut k, beside, 10.0, 10.0, 20.0).unwrap();
        let f = face_through(&k, &top, Point3::new(5.0, 5.0, 10.0));
        let side = face_through(&k, &b, Point3::new(10.001, 5.0, 10.0));
        let inside = FaceInside::of(&k, &top, f, Point3::ZERO).unwrap();
        for (slack, want) in [(0.0, Clear::Inside), (0.01, Clear::Nothing)] {
            let mut ready = FaceClearance::of(&k, &b, side, Point3::ZERO).unwrap();
            ready.of.face.slack = slack;
            let told = ready.proves_inside(&k, &mut b, (&mut top, &inside), 1.0);
            assert_eq!(told.unwrap(), want, "a net within {slack}");
        }
    }

    /// A gutter 10 long with a lid at `y = 10`, its one face below that swept from a curve of degree 2
    /// with these control points and knots, and that face.
    fn gutter(k: &mut Kernel, net: &[[f64; 2]], knots: Vec<f64>) -> (Brep, FaceId) {
        use crate::nurbs::math::{CPoint, NOW};
        let [first, last] = [net.first(), net.last()].map(|p| p.unwrap());
        let [from, to] = [last, first].map(|&[x, y]| Point3::new(x, y, 0.0));
        let net = net.iter().map(|&[x, y]| CPoint::new(x, y, 0.0, NOW));
        let nurb = crate::nurbs::crv_basic::Curve::new(net.collect(), 2, knots).unwrap();
        let bent: Curve =
            crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(nurb, 3, false).into();
        let lid = crate::primitive::api_curves::create_line_segment(from, to).unwrap();
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
        PrimitiveCreation::new(b.infinite_region(), 0, true)
            .create_linear_sweep(k, &mut b, vec![bent, lid.into()], Point3::Z, 10.0, true)
            .unwrap();
        b.refresh_cached_topology();
        let f = face_through(k, &b, Point3::new(0.0, 0.0, 5.0));
        (b, f)
    }

    /// #39522: a face that bends more than its wall allows is not taken for clear of its own inset.
    /// The trough `y = x^2 / 10` has the radius 5 at its bottom. The point `(0, d)` of its inset by
    /// `d` lies `x^2 + (x^2 / 10 - d)^2` from it, squared: `d` at the bottom while `d` is at most 5,
    /// and `sqrt(35)` = 5.916 at `x^2 = 10` for 6. So an inset by 4.9 keeps 4.9, and one by 6 does not
    /// keep 6.
    #[test]
    fn a_face_that_bends_more_than_its_wall_is_not_told_clear_of_its_inset() {
        let mut k = Kernel::default();
        // (its middle control point is where the tangents of the two ends meet)
        let net = [[-10.0, 10.0], [0.0, -10.0], [10.0, 10.0]];
        let (mut b, f) = gutter(&mut k, &net, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let inside = Point3::new(0.0, 8.0, 5.0);
        let told = own_inset_told(&k, &mut b, f, (4.9, inside), &[4.8999]);
        assert_eq!(told, [Clear::Whole]);
        let told = own_inset_told(&k, &mut b, f, (6.0, inside), &[5.93, 5.999]);
        assert_eq!(told, [Clear::Nothing, Clear::Nothing]);
    }

    /// #39522 (review): the normals of a net that stands in for a definition tell nothing. The trough
    /// above is told from its own inset by 4.9 while its net is what the face is. With the net said to
    /// lie within a nanometre of the face, no bound says how far the normals turn, and the inset is not
    /// told from it. It was, by the net's own normals.
    #[test]
    fn a_net_fitted_to_a_definition_is_not_told_by_its_normals() {
        let mut k = Kernel::default();
        let net = [[-10.0, 10.0], [0.0, -10.0], [10.0, 10.0]];
        let (mut b, f) = gutter(&mut k, &net, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let inside = Point3::new(0.0, 8.0, 5.0);
        for (slack, want) in [(0.0, Clear::Whole), (1e-6, Clear::Nothing)] {
            let told = fitted_inset_told(&k, &mut b, f, (4.9, inside, slack), &[4.8]);
            assert_eq!(told, [want], "a net within {slack}");
        }
    }

    /// The pieces of the net of the degree `degree` along `u`, 1 along `v`, with these rows of points.
    fn pieces_of(rows: &[[[f64; 3]; 2]], degree: usize, u: Vec<f64>) -> Vec<Piece> {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        let row = |row: &[[f64; 3]; 2]| row.map(|[x, y, z]| CPoint::new(x, y, z, NOW)).to_vec();
        let net = rows.iter().map(row).collect();
        let v = vec![0.0, 0.0, 1.0, 1.0];
        let net = crate::nurbs::srf_basic::Surface::new(net, degree, 1, u, v).unwrap();
        let net = Surface::from(BSplineSurface::from_nurb(net, false));
        let patches = BezierPatches::of(&Kernel::default(), &net).unwrap();
        patches.pieces_about(None, Point3::ZERO).unwrap().0
    }

    /// #39522 (review): flat points do not say that a surface bends little. `x = 4 t^3 + 1e-15 t`,
    /// `z = 1e-12 t` for `t` from -0.5 to 0.5, 1000 wide: flat to 1e-12, but at `t = 0` it stops all
    /// but moving along `x` and turns by nearly a right angle, on a radius far below the inset's 0.1.
    /// Neither it nor its halves have an inset told to be regular; it was, by its height alone. Nor has
    /// `x = 4 (u - 0.5)^3 + 0.5 + 1e-15 u`, `y = 1000 u v`, `z = 1e-12 u`, which does the same with one
    /// side drawn to a point.
    #[test]
    fn a_flat_piece_that_all_but_stops_is_not_told_to_have_a_regular_inset() {
        let binomials = Binomials::new();
        let regular = |part: &Rc<Part>| {
            let each = part.leaves.iter();
            let told = each.map(|l| {
                l.has_regular_inset(&Kernel::default(), (0.1, 1.0), &binomials)
                    .unwrap()
            });
            told.collect::<Vec<_>>()
        };
        let at = |t3: f64, t: f64| {
            let (x, z) = (4.0 * t3 + 1e-15 * t, 1e-12 * t);
            [[x, 0.0, z], [x, 1000.0, z]]
        };
        let sixth = 1.0 / 6.0;
        let rows = [
            at(-0.125, -0.5),
            at(0.125, -sixth),
            at(-0.125, sixth),
            at(0.125, 0.5),
        ];
        let knots = [vec![0.0; 4], vec![1.0; 4]].concat();
        let all = Part::of(&Kernel::default(), &pieces_of(&rows, 3, knots), 0.0)
            .unwrap()
            .unwrap();
        assert_eq!(regular(&all), [false], "the whole");
        for half in all.halves(&Kernel::default(), true).unwrap().unwrap() {
            assert_eq!(regular(&half), [false], "a half");
        }
        let knots = [vec![0.0; 4], vec![1.0; 4]].concat();
        let drawn = Part::of(
            &Kernel::default(),
            &pieces_of(&nearly_flat(), 3, knots),
            0.0,
        );
        let drawn = drawn.unwrap().unwrap();
        assert_eq!(regular(&drawn), [false], "one side drawn to a point");
        for half in drawn.halves(&Kernel::default(), true).unwrap().unwrap() {
            assert_eq!(regular(&half), [false], "a half of it");
        }
    }

    /// The control points of `x = 4 (u - 0.5)^3 + 0.5 + 1e-15 u`, `y = 1000 u v`, `z = 1e-12 u`.
    fn nearly_flat() -> [[[f64; 3]; 2]; 4] {
        let third = 1.0 / 3.0;
        [(0.0, 0.0), (1.0, third), (0.0, 2.0 * third), (1.0, 1.0)].map(|(x, u)| {
            let (x, z) = (x + 1e-15 * u, 1e-12 * u);
            [[x, 0.0, z], [x, 1000.0 * u, z]]
        })
    }

    /// #39522 (review): a plane is told by its kind or by points that lie in one beyond doubt: a tilted
    /// triangle, a net at one height. A net that is flat but for 1e-12 is none, with one side drawn to
    /// a point or without, nor is one whose weights differ.
    #[test]
    fn a_plane_is_told_by_its_points_and_a_nearly_flat_net_is_none() {
        use crate::nurbs::math::CPoint;
        let told = |rows: &[[[f64; 3]; 2]], w: f64| {
            let last = rows.len() - 1;
            let row = |(i, row): (usize, &[[f64; 3]; 2])| {
                let w = if i == last { w } else { 1.0 };
                row.map(|[x, y, z]| CPoint::new(w * x, w * y, w * z, w))
                    .to_vec()
            };
            let net = rows.iter().enumerate().map(row).collect();
            let ends = |n: usize| [vec![0.0; n], vec![1.0; n]].concat();
            let net = crate::nurbs::srf_basic::Surface::new(net, last, 1, ends(last + 1), ends(2));
            let net = net.unwrap();
            let base =
                crate::nurbs::b_spline_surface::BSplineSurface::from_nurb(net.clone(), false);
            is_plane(&Surface::from(base), Some(&net))
        };
        let triangle = [[[0.1, 0.2, 0.3]; 2], [[10.7, -5.3, 1.9], [9.1, 5.9, -3.7]]];
        assert!(told(&triangle, 1.0), "a tilted triangle");
        let level = [0.0, 3.0, 7.0].map(|x| [[x, 0.0, 0.3], [2.0 * x, 5.0, 0.3]]);
        assert!(told(&level, 1.0), "a net at one height");
        assert!(!told(&nearly_flat(), 1.0), "flat but for 1e-12");
        let twisted = [[[0.0, 0.0, 0.3]; 2], [[9.0, 0.0, 0.3], [9.0, 5.0, 0.4]]];
        assert!(told(&twisted, 1.0), "three points");
        assert!(!told(&twisted, 2.0), "not read where the weights differ");
        let plane = create_box(&mut Kernel::default(), Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        for &f in plane.face_list() {
            assert!(is_plane(&surface_of(&plane, f).unwrap(), None), "a box");
        }
    }

    /// The two sides of the gutter `y = |x|`, 10 long, their parameters from `from` on, each `span`.
    fn two_sides(from: f64, span: f64) -> Vec<Piece> {
        let at = |x: f64| [[x, x.abs(), 0.0], [x, x.abs(), 10.0]];
        let rows = [at(-10.0), at(0.0), at(10.0)];
        let mut pieces = pieces_of(&rows, 1, vec![0.0, 0.0, 1.0, 2.0, 2.0]);
        assert_eq!(pieces.len(), 2);
        for p in &mut pieces {
            let [u0, u1, ..] = &mut p.uv;
            [*u0, *u1] = [*u0, *u1].map(|u| from + span * u);
        }
        pieces
    }

    /// #39522 (review): the rectangle of a patch ends at its knots, to the last digit. From 0.2 to 0.9
    /// the sum `0.2 + (0.9 - 0.2)` is the double before 0.9, so the patch beyond did not start where
    /// this one ends.
    #[test]
    fn neighbouring_pieces_share_their_knot_to_the_last_digit() {
        let (a, b, c) = (0.2, 0.9, 1.6);
        assert!(a + (b - a) != b, "a sum that misses the knot");
        let rows = [0.0, 1.0, 2.0].map(|x| [[x, 0.0, 0.0], [x, 1.0, 0.0]]);
        let pieces = pieces_of(&rows, 1, vec![a, a, b, c, c]);
        let ends: Vec<[f64; 2]> = pieces.iter().map(|p| [p.uv[0], p.uv[1]]).collect();
        assert_eq!(ends, [[a, b], [b, c]]);
    }

    /// #39522 (review): the crease of a gutter is seen wherever its parameters start. From 1e12 on its
    /// knots passed for one another, and neither side was told of the crease; so they did where they
    /// are three neighbouring doubles.
    #[test]
    fn a_crease_is_seen_wherever_its_parameters_start() {
        let next = 1e12_f64.next_up() - 1e12;
        for (from, span) in [(0.0, 1.0), (1e12, 1.0), (1e12, next)] {
            let pieces = two_sides(from, span);
            let creases = Creases::of(&Kernel::default(), &pieces).unwrap();
            for p in &pieces {
                let [along_u, along_v] = creases.within(p);
                assert!(
                    along_u > 1.0 && along_v <= 0.0,
                    "from {from} by {span}: {along_u} {along_v}"
                );
            }
        }
    }

    /// #39522 (review): the creases of a net of 60 x 12 pieces, each point at a height of its own, and
    /// of the same pieces in another order and without a few of them, are those that a search through
    /// all pieces finds for each. A cancellation is seen while they are made ready.
    #[test]
    fn the_creases_of_many_pieces_are_those_of_a_search_through_all() {
        let (across, along) = (60_usize, 12_usize);
        let height = |i: usize, j: usize| ((i * 7 + j * 13) % 11) as f64 * 0.3;
        let mut pieces = Vec::new();
        for j in 0..along {
            // strips side by side, each a net of its own, moved to its place along `v`
            let at = |i: usize, j: usize| [i as f64, j as f64, height(i, j)];
            let rows: Vec<_> = (0..=across).map(|i| [at(i, j), at(i, j + 1)]).collect();
            let mut u: Vec<f64> = (0..=across).map(|i| 1e6 + 0.1 * i as f64).collect();
            u.insert(0, 1e6);
            u.push(1e6 + 0.1 * across as f64);
            let mut strip = pieces_of(&rows, 1, u);
            assert_eq!(strip.len(), across);
            for p in &mut strip {
                let [_, _, v0, v1] = &mut p.uv;
                [*v0, *v1] = [j as f64 / 3.0, (j + 1) as f64 / 3.0];
            }
            pieces.extend(strip);
        }
        let k = Kernel::default();
        for leave_out in [None, Some(17)] {
            if let Some(every) = leave_out {
                pieces.reverse();
                let mut n = 0;
                pieces.retain(|_| {
                    n += 1;
                    n % every != 0
                });
            }
            let made = Creases::of(&k, &pieces).unwrap();
            for (lines, along_u) in made.lines.iter().zip([true, false]) {
                let of = |p: &Piece| {
                    let [u0, u1, v0, v1] = p.uv;
                    if along_u {
                        [u0, u1, v0, v1]
                    } else {
                        [v0, v1, u0, u1]
                    }
                };
                let end = pieces.iter().map(|p| of(p)[1]).fold(0.0, f64::max);
                assert_eq!(lines.len(), if along_u { across - 1 } else { along - 1 });
                for &(t, left) in lines {
                    let on = pieces.iter().filter(|p| of(p)[1] == t);
                    let want = on.fold(0.0_f64, |most, a| {
                        let [_, a1, c0, c1] = of(a);
                        assert!(a1 < end, "the last line has nothing beyond it");
                        let next = pieces.iter().find(|b| {
                            let [b0, _, d0, d1] = of(b);
                            b0 == a1 && [c0, c1] == [d0, d1]
                        });
                        most.max(next.map_or(f64::INFINITY, |b| turn(a, b, along_u)))
                    });
                    assert_eq!(left.to_bits(), want.to_bits(), "along u {along_u}, at {t}");
                }
            }
            for p in &pieces {
                let [u0, u1, v0, v1] = p.uv;
                let want = [(0, u0, u1), (1, v0, v1)].map(|(way, from, to)| {
                    let on = |t: f64| t == from || t == to;
                    let met = made.lines[way].iter().filter(|&&(t, _)| on(t));
                    met.fold(0.0_f64, |m, &(_, left)| m.max(left))
                });
                assert_eq!(made.within(p), want);
            }
        }
        let mut stopped = Kernel::default();
        stopped.set_cancel_token(crate::kernel::CancelToken::after_polls(100));
        assert!(Creases::of(&stopped, &pieces).unwrap_err().is_cancelled());
    }

    /// #39522 (review): a group of two pieces is cut at the line between them, however short their
    /// knot spans are. With spans of 5e-13 the line was passed over, and each half held both pieces
    /// again. A piece between two neighbouring doubles has no halves.
    #[test]
    fn a_group_is_cut_at_its_lines_however_short_its_spans() {
        let next = 1e12_f64.next_up() - 1e12;
        for (from, span) in [(0.0, 1.0), (0.0, 5e-13), (1e12, next)] {
            let all = Part::of(&Kernel::default(), &two_sides(from, span), 0.0)
                .unwrap()
                .unwrap();
            let halves = all.halves(&Kernel::default(), true).unwrap().unwrap();
            assert_eq!(halves.map(|h| h.leaves.len()), [1, 1], "spans of {span}");
        }
        let mut one = two_sides(0.0, 1.0);
        one.truncate(1);
        for p in &mut one {
            let [u0, u1, ..] = &mut p.uv;
            [*u0, *u1] = [1.0, 1.0 + f64::EPSILON];
        }
        let one = Part::of(&Kernel::default(), &one, 0.0).unwrap().unwrap();
        assert!(one.halves(&Kernel::default(), true).unwrap().is_none());
    }

    /// #39522: a face with a crease is not told clear of its own inset by how little it bends beside
    /// the crease. Both sides of the gutter `y = |x|` are flat, and it is one surface with a double
    /// knot at the bottom. The inset by 3 of the one side runs on past the bottom, where it cuts
    /// through the other.
    #[test]
    fn a_creased_face_is_not_told_clear_of_its_inset() {
        let mut k = Kernel::default();
        let net = [
            [-10.0, 10.0],
            [-5.0, 5.0],
            [0.0, 0.0],
            [5.0, 5.0],
            [10.0, 10.0],
        ];
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        let (mut b, f) = gutter(&mut k, &net, knots);
        let told = own_inset_told(&k, &mut b, f, (3.0, Point3::new(0.0, 8.0, 5.0)), &[2.9]);
        assert_eq!(told, [Clear::Nothing]);
    }

    /// #34749: how far a weight may be off counts by the size of the weights, not by how far the piece
    /// lies from the origin. A round wall of radius 10 about an axis 1000 from it, halved 24 times each
    /// way: its normals turn by a ten-millionth there, and are told within a cone of a few degrees.
    /// With a coordinate's error in the weights they were not told at all, so no such piece was told
    /// by its normals, however often it was cut.
    #[test]
    fn the_normals_of_a_small_piece_far_from_the_origin_are_told() {
        let mut k = Kernel::default();
        let b = create_cone(&mut k, Point3::new(1000.0, 0.0, 0.0), 10.0, 10.0, 40.0).unwrap();
        let wall = face_through(&k, &b, Point3::new(1010.0, 0.0, 20.0));
        let wall = Grouped::of(&k, &b, wall, surface_of(&b, wall).unwrap(), Point3::ZERO).unwrap();
        let mut part = wall.all.unwrap();
        for along_u in [true, false].repeat(24) {
            let [_, half] = part.halves(&Kernel::default(), along_u).unwrap().unwrap();
            part = half;
        }
        let cone = part.cone(&k, &Binomials::new()).unwrap();
        assert!(cone.is_some_and(|c| c.cos > 0.99), "{cone:?}");
    }

    /// #39522: a normal turns by no more than the share its error has in its length. A strip
    /// `40 / 2^21` = 2e-5 mm high of a round wall of radius 10 about an axis 1000 from the origin,
    /// `2 pi 10 / 2^16` = 0.001 mm wide: its points are off by some 1e-12, so its normals by some 1e-6
    /// of their length, and that is the angle they turn by. With the share taken off the cosine they
    /// turned by a thousandth, and an inset by 3 mm moved with them by 0.003.
    #[test]
    fn the_normals_of_a_thin_strip_turn_by_no_more_than_its_rounding() {
        let mut k = Kernel::default();
        let b = create_cone(&mut k, Point3::new(1000.0, 0.0, 0.0), 10.0, 10.0, 40.0).unwrap();
        let wall = face_through(&k, &b, Point3::new(1010.0, 0.0, 20.0));
        let wall = Grouped::of(&k, &b, wall, surface_of(&b, wall).unwrap(), Point3::ZERO).unwrap();
        let mut part = wall.all.unwrap();
        for (along_u, times) in [(true, 16), (false, 21)] {
            for _ in 0..times {
                let [_, half] = part.halves(&Kernel::default(), along_u).unwrap().unwrap();
                part = half;
            }
        }
        let cone = part.cone(&k, &Binomials::new()).unwrap().unwrap();
        let turn = ((1.0 - cone.cos) * (1.0 + cone.cos)).sqrt();
        assert!(turn < 1e-4, "{turn}");
    }

    /// (#40645 review) How far the sides of a piece may be off counts against it, over the same rectangle
    /// as the other piece's and over a part of it: a plane 10 wide, its sides good to 0.0001 of their
    /// length, is not told to be another net to 1e-6.
    #[test]
    fn a_piece_whose_sides_may_be_off_is_not_told_the_same() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let of = |to_u: f64, off: f64| {
            let row = |x: f64| [0.0, 10.0].map(|y| CPoint::new(x, y, 5.0, NOW)).to_vec();
            let line = vec![0.0, 0.0, 1.0, 1.0];
            let net = vec![row(0.0), row(10.0)];
            let net = crate::nurbs::srf_basic::Surface::new(net, 1, 1, line.clone(), line).unwrap();
            let net = Surface::from(BSplineSurface::from_nurb(net, false));
            let patches = BezierPatches::of(&k, &net).unwrap().weights_apart();
            let within = Extent2d::from_bounds(0.0, 0.0, to_u, 1.0);
            let (mut pieces, _) = patches.pieces_about(Some(&within), Point3::ZERO).unwrap();
            for piece in &mut pieces {
                piece.off = [off, 0.0];
            }
            Part::of(&k, &pieces, patches.weight_err())
                .unwrap()
                .unwrap()
        };
        let whole = of(1.0, 0.0);
        let same = |b: &Part| apart_at_most(&k, &whole, b, &Binomials::new(), MAX_PAIRS).unwrap();
        for to_u in [1.0, 0.5] {
            assert!(same(&of(to_u, 0.0)).is_some_and(|by| by < 1e-9), "{to_u}");
            assert_eq!(same(&of(to_u, 1e-4)), None, "{to_u}");
        }
    }

    /// #39522: a net and the same one cut down along `u` alone count as one surface over a strip
    /// `5e-6` of `v` narrow too, 182 from the origin: nothing was cut along `v` there, and how far the
    /// net lies from the origin says nothing of how far the cut moves it. A net 0.00001 higher is
    /// another surface.
    #[test]
    fn a_net_cut_down_along_u_is_the_same_surface_over_its_narrowest_strip() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let of = |lifted: f64, to_u: f64| {
            let row = |i: i32| {
                let at = |j: i32| {
                    let (x, y) = (182.0 - 10.0 * f64::from(i), 20.0 * f64::from(j));
                    CPoint::new(x, y, 0.5 * f64::from(i * i + j * j) + lifted, NOW)
                };
                (0..6).map(at).collect::<Vec<_>>()
            };
            let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
            let v = [1.0, 1.0, 1.0, 1.0, 1.4, 1.400_005, 2.0, 2.0, 2.0, 2.0];
            let net = (0..4).map(row).collect();
            let net = crate::nurbs::srf_basic::Surface::new(net, 3, 3, u, v.to_vec()).unwrap();
            let net = Surface::from(BSplineSurface::from_nurb(net, false));
            let patches = BezierPatches::of(&k, &net).unwrap().weights_apart();
            let within = Extent2d::from_bounds(0.0, 1.0, to_u, 2.0);
            let (pieces, _) = patches.pieces_about(Some(&within), Point3::ZERO).unwrap();
            Part::of(&Kernel::default(), &pieces, patches.weight_err())
                .unwrap()
                .unwrap()
        };
        let within = |a: &Rc<Part>, b: &Part, budget: usize| {
            apart_at_most(&k, a, b, &Binomials::new(), budget).unwrap()
        };
        let apart = |a: &Rc<Part>, b: &Part| within(a, b, MAX_PAIRS);
        let (whole, cut) = (of(0.0, 1.0), of(0.0, 0.7));
        let off = apart(&whole, &cut);
        // the strips along `v` are the same in both, so each is compared with one other
        let strips = cut.leaves.len();
        assert!(strips > 1);
        assert_eq!(within(&whole, &cut, strips), off);
        assert_eq!(within(&whole, &cut, strips - 1), None);
        assert!(off.is_some_and(|off| off < 1e-8), "{off:?}");
        assert_eq!(apart(&of(1e-5, 1.0), &cut), None);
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
