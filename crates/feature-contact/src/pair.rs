//! Two flat parts where they stand: whether they share volume, and how far apart they are.
use std::borrow::Cow;

use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{BoolOp, planar_regions_boolean};
use solidcraft_math::prelude::*;
use solidcraft_math::{ArcMap, Rigid3};

use crate::directions::{Matched, Part, Reading, matched};
use crate::segments::{Boxed, MEET, area, box_gap, clearance, distance, inside, meetings};
use crate::{Layer, NARROW_LEVELS, Outline, PARALLEL, READ};

/// How deep a boundary has to go into the other part to be an overlap (mm). The kernel's exact
/// intersections find no shared volume in a contact less deep than about this. Parts placed touching,
/// a rounding error into each other, have to stay touching: a drive that starts in an overlap is let
/// out of it unchecked.
const DEPTH: f64 = 2e-5;
/// Pairs with more segments to compare are left to the solids.
const MAX_COMPARED: usize = 1 << 20;

/// Which layers of two parts overlap: the directions the two are compared along, by their index in their
/// bodies', and the layers' indices. The default, no layers, is of parts clear of each other.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetLayers {
    along: (usize, usize),
    layers: Vec<(usize, usize)>,
}

impl MetLayers {
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }
}

/// Two flat parts where they stand, in the plane of the first.
pub struct FlatPair<'a> {
    along: (usize, usize),
    /// Which way up the second stands on the first's plane (1 or -1), and how far along its normal.
    stance: (f64, f64),
    a: &'a [Layer],
    b: Vec<Layer>,
    /// The layers of the two as they are between the levels they share, where holes across one are
    /// known exactly and the other is the same all through ([`Outline::narrowed`]); `None` where no
    /// layer is narrowed.
    narrowed: Option<(Cow<'a, [Layer]>, Vec<Layer>)>,
}

impl<'a> FlatPair<'a> {
    /// Parts `a` and `b`, placed by `at_a` and `at_b` (the images of the axes, then the shift), read along the
    /// directions that takes and are not read yet. `None` when the two are not flat along one direction
    /// there, a placement is not a rigid motion, or the two have too many segments or are too far apart to be
    /// compared.
    pub fn between(a: Part<'a>, at_a: &[[f64; 4]; 4], b: Part<'a>, at_b: &[[f64; 4]; 4]) -> Option<Self> {
        let (at_a, at_b) = (rigid(at_a)?, rigid(at_b)?);
        let along = loop {
            match matched(a, &at_a, b, &at_b) {
                Matched::Along(ia, ib) => break (ia, ib),
                Matched::Nowhere => return None,
                Matched::Unread(unread) => unread.iter().for_each(Reading::read),
            }
        };
        Self::new(along, (a.outline(along.0)?, &at_a), (b.outline(along.1)?, &at_b))
    }

    /// The bodies with outlines `a` and `b`, read along every direction, those of the least rank first
    /// ([`Outline::rank`]): the first of `a` parallel to one of `b`, and the first of those.
    #[cfg(test)]
    pub(crate) fn of_outlines(a: &'a [Outline], at_a: &[[f64; 4]; 4], b: &[Outline], at_b: &[[f64; 4]; 4]) -> Option<Self> {
        let (at_a, at_b) = (rigid(at_a)?, rigid(at_b)?);
        let (ia, ib) = a.iter().enumerate().find_map(|(ia, oa)| {
            let n = at_a.vector(oa.plane.normal());
            b.iter().position(|ob| crate::parallel(n, at_b.vector(ob.plane.normal()))).map(|ib| (ia, ib))
        })?;
        Self::new((ia, ib), (a.get(ia)?, &at_a), (b.get(ib)?, &at_b))
    }

    /// The indices of the two directions the parts are compared along.
    #[cfg(test)]
    pub(crate) fn along_indices(&self) -> (usize, usize) {
        self.along
    }

    /// The layers of the first, and those of the second where it stands, in the plane of the first.
    #[cfg(test)]
    pub(crate) fn layers(&self) -> (&[Layer], &[Layer]) {
        (self.a, &self.b)
    }

    /// The bodies with outlines `a` and `b`, each placed by what is with it, compared along those two, whose
    /// indices are `along`.
    fn new(along: (usize, usize), (a, at_a): (&'a Outline, &Rigid3), (b, at_b): (&Outline, &Rigid3)) -> Option<Self> {
        // `b` is placed as if square to `a`'s plane: off by the turn between the two, times how far it
        // reaches, which has to stay within what an outline is read to.
        let turn = at_a.vector(a.plane.normal()).cross(at_b.vector(b.plane.normal())).len();
        if turn * b.reach > READ {
            return None;
        }
        let segs = |o: &Outline| o.layers.iter().map(|l| l.segs.len() + l.least.as_ref().map_or(0, |least| least.segs.len())).sum::<usize>();
        if segs(a).saturating_mul(segs(b)) > MAX_COMPARED {
            return None;
        }
        // `b`'s plane and levels as `a`'s plane has them; turned over when the two face opposite ways.
        let b_to_a = at_b.then(&at_a.inverse());
        let place = |p: Vec2| a.plane.to_local(b_to_a.point(b.plane.to_world(p)));
        let arcs = ArcMap::rigid(place);
        let facing = a.plane.normal().dot(b_to_a.vector(b.plane.normal())).signum();
        let shift = a.plane.height(b_to_a.shift);
        let moved = |l: &Loop2| {
            let l = Loop2 { segs: l.segs.iter().map(|s| s.mapped(place, arcs)).collect() };
            if arcs.mirrored { l.reversed() } else { l }
        };
        let regions = |rs: &[Region2]| rs.iter().map(|r| Region2 { outer: moved(&r.outer), holes: r.holes.iter().map(moved).collect() }).collect();
        let placed = |l: &Layer, lo: f64, hi: f64| Layer {
            least: l.least.as_ref().map(|least| Box::new(Layer::new(lo, hi, regions(&least.regions)))),
            curved: l.curved,
            ..Layer::new(lo, hi, regions(&l.regions))
        };
        let layers: Vec<Layer> = b
            .layers
            .iter()
            .map(|l| {
                let (p, q) = (shift + facing * l.lo, shift + facing * l.hi);
                placed(l, p.min(q), p.max(q))
            })
            .collect();
        // Against a part the same all through, a layer with holes across is what it has between the
        // levels the two share ([`Outline::narrowed`]).
        let alone = |o: &Outline| match o.layers.as_slice() {
            [l] if l.least.is_none() => Some((l.lo, l.hi)),
            _ => None,
        };
        let mut theirs: Option<Vec<Layer>> = None;
        if let Some((x, y)) = alone(a) {
            let (p, q) = (facing * (x - shift), facing * (y - shift));
            for (i, l) in layers.iter().enumerate() {
                if let Some(narrowed) = b.narrowed(i, p.min(q), p.max(q))
                    && let Some(at) = theirs.get_or_insert_with(|| layers.clone()).get_mut(i)
                {
                    *at = placed(&narrowed, l.lo, l.hi);
                }
            }
        }
        let mut own: Option<Vec<Layer>> = None;
        if let [one] = layers.as_slice()
            && alone(b).is_some()
        {
            for i in 0..a.layers.len() {
                if let Some(narrowed) = a.narrowed(i, one.lo, one.hi)
                    && let Some(at) = own.get_or_insert_with(|| a.layers.clone()).get_mut(i)
                {
                    *at = (*narrowed).clone();
                }
            }
        }
        let narrowed = (own.is_some() || theirs.is_some()).then(|| {
            let own = own.map_or(Cow::Borrowed(a.layers.as_slice()), Cow::Owned);
            (own, theirs.unwrap_or_else(|| layers.clone()))
        });
        let usable = layers.iter().chain(narrowed.iter().flat_map(|(_, b)| b)).all(Layer::is_usable);
        usable.then_some(Self { along, stance: (facing, shift), a: &a.layers, b: layers, narrowed })
    }

    /// Whether the two stand as they do `there` between the levels they share here, the second the same
    /// way up and as far along the first's normal, but for the last digits ([`NARROW_LEVELS`]): a move
    /// between the two in which they stay parallel (as they are at both ends, or there would be no pair)
    /// keeps them in the same layers, each with the same section. In a move that does not, a part that
    /// is the same all through can meet a layer with a hole across at levels other than those it
    /// shares with it here, where the hole is narrower.
    pub fn keeps_levels(&self, there: &FlatPair<'_>) -> bool {
        self.along == there.along && self.stance.0 == there.stance.0 && (self.stance.1 - there.stance.1).abs() <= NARROW_LEVELS
    }

    /// Whether a layer is taken as it is between the levels the two share ([`Outline::narrowed`]):
    /// [`FlatPair::gap`] then depends on whether a move keeps them.
    pub fn is_narrowed(&self) -> bool {
        self.narrowed.is_some()
    }

    /// How many pairs of segments a check compares at most.
    pub fn compared(&self) -> usize {
        let holed = |a: &Layer, b: &Layer| if a.least.is_some() || b.least.is_some() { a.least().segs.len() * b.least().segs.len() } else { 0 };
        self.pairs(true).map(|(_, a, b)| a.segs.len() * b.segs.len() + holed(a, b)).sum()
    }

    /// Each layer of the first with each of the second: as they are between the levels the two share
    /// where `narrowed` and a layer is ([`FlatPair::narrowed`]), else as read.
    fn pairs(&self, narrowed: bool) -> impl Iterator<Item = ((usize, usize), &Layer, &Layer)> {
        let (a, b) = match &self.narrowed {
            Some((a, b)) if narrowed => (&**a, b.as_slice()),
            _ => (self.a, self.b.as_slice()),
        };
        a.iter().enumerate().flat_map(move |(i, a)| b.iter().enumerate().map(move |(j, b)| ((i, j), a, b)))
    }

    /// The layers that share volume: none, when the two parts share none. Outlines more than `touch`
    /// (mm) apart settle it by their distance. `None`: undecided.
    pub fn overlap(&self, touch: f64) -> Option<MetLayers> {
        let mut met = MetLayers { along: self.along, layers: Vec::new() };
        let mut undecided = false;
        for (layers, a, b) in self.pairs(true) {
            match holed_overlap(a, b, touch) {
                Some(true) => met.layers.push(layers),
                Some(false) => {}
                None => undecided = true,
            }
        }
        (!met.is_empty() || !undecided).then_some(met)
    }

    /// The distance between the two parts, for a placement where they are clear of each other. With
    /// layers found overlapping where a move leads, the distance between those: a part that rests on
    /// one layer of another is no distance from it, and still has a way to go to the next. Where holes
    /// pass across, the parts are no nearer than the most there can be of them and no further than the
    /// least there is: `None` where the two differ, which leaves the distance to the solids. Of curved
    /// walls, held between two outlines, the distance from the outline that holds the part: no more than
    /// the part's, and less by no more than the band between the two outlines ([`crate::curves`]).
    ///
    /// With `levels_kept`, for moves that keep the levels the two share ([`FlatPair::keeps_levels`]),
    /// a layer narrowed to them is taken as it is there ([`Outline::narrowed`]): the distance is the one
    /// in the plane to the hole's wall at the shared level furthest from its axis. That is no distance
    /// in space: the hole is narrower nearer its top and bottom, and a corner of the other part over
    /// them can be nearer it. A move that keeps the levels comes no nearer the wall than that.
    pub fn gap(&self, met: &MetLayers, levels_kept: bool) -> Option<f64> {
        let all = met.is_empty() || met.along != self.along;
        let (mut most, mut least) = (f64::INFINITY, f64::INFINITY);
        for (_, a, b) in self.pairs(levels_kept).filter(|(layers, ..)| all || met.layers.contains(layers)) {
            let apart = gap(a, b);
            most = most.min(apart);
            // (Where no hole passes the least there is is the most: the same distance.)
            least = least.min(if a.holed() || b.holed() { gap(a.without_holes(), b.without_holes()) } else { apart });
        }
        (least <= most * (1.0 + 1e-12) + 1e-12).then_some(most)
    }

    /// Whether no layers but those of `met` can meet on the way from here to `there`, where they are
    /// clear too, when no point comes further than `travel` nearer the other part: the gaps at the two
    /// ends together are more than that. A layer over another at both ends, such as one of a part lying
    /// on a plate, is over it on the way. Where holes pass across, the gaps are those of the most there
    /// can be of each, which the parts are no nearer than: as the layers are between the levels the two
    /// share where the move keeps them ([`FlatPair::keeps_levels`]), else as read.
    pub fn apart_until(&self, there: &FlatPair<'_>, met: &MetLayers, travel: f64) -> bool {
        let over = |top: &Layer, bottom: &Layer| top.lo >= bottom.hi - DEPTH;
        let kept = self.keeps_levels(there);
        self.along == there.along
            && self.pairs(kept).zip(there.pairs(kept)).all(|((layers, a, b), (_, c, d))| {
                (met.along == self.along && met.layers.contains(&layers))
                    || (over(a, b) && over(c, d))
                    || (over(b, a) && over(d, c))
                    || gap(a, b) + gap(c, d) > travel
            })
    }
}

/// The rigid motion `m` is, if it is one (a mirror is not).
fn rigid(m: &[[f64; 4]; 4]) -> Option<Rigid3> {
    let [x, y, z, shift] = m.map(|[x, y, z, _]| Vec3::new(x, y, z));
    Rigid3::frame(shift, x, y).filter(|f| f.z.dist(z) <= PARALLEL)
}

/// How far the thicknesses of two layers overlap (negative: the gap between them).
fn thickness(a: &Layer, b: &Layer) -> f64 {
    a.hi.min(b.hi) - a.lo.max(b.lo)
}

/// Whether two layers share volume. Where holes pass across one, or curved walls are held between two
/// outlines, the two are clear when the most there can be of each is, and overlap when the least there
/// is of each does; between the two it is not told here. `None`: undecided.
fn holed_overlap(a: &Layer, b: &Layer, touch: f64) -> Option<bool> {
    let most = overlap(a, b, touch)?;
    if !most || (a.least.is_none() && b.least.is_none()) {
        return Some(most);
    }
    overlap(a.least(), b.least(), touch)?.then_some(true)
}

/// Whether two layers share volume, as their sections have them. `None`: undecided.
pub(crate) fn overlap(a: &Layer, b: &Layer, touch: f64) -> Option<bool> {
    if thickness(a, b) <= DEPTH {
        return Some(false);
    }
    let apart = boundary_distance(a, b);
    if apart > touch {
        // A boundary inside the other part, all of it more than `DEPTH` in, is an overlap; one that may
        // be less deep is looked at as one that meets the other boundary.
        let within = one_in_other(a, b);
        if !within || apart > DEPTH {
            return Some(within);
        }
    }
    // The boundary of a shared region is made of pieces of the two boundaries, each between two points
    // where they meet and inside the other outline or along its boundary: one point of each tells.
    let beside = touch.max(3.0 * DEPTH);
    match (enters(&a.segs, &b.segs, beside), enters(&b.segs, &a.segs, beside)) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        // Boundaries run along each other where that does not tell: the area they share.
        _ => {
            let shared = planar_regions_boolean(&a.regions, &b.regions, BoolOp::Intersect, 1e-6).ok()?;
            // A sliver no deeper than `DEPTH` along its whole length is a touch, as everywhere else.
            let deep = |r: &Region2| {
                let around: f64 = r.loops().flat_map(|l| &l.segs).map(Seg2::length).sum();
                r.loops().map(area).sum::<f64>() > DEPTH * 0.5 * around
            };
            Some(shared.iter().any(deep))
        }
    }
}

/// The distance between two layers that are clear of each other.
fn gap(a: &Layer, b: &Layer) -> f64 {
    // One over the other, however far it is to the edge: parts resting on each other may have
    // thicknesses that overlap by a rounding error.
    let across = if one_in_other(a, b) { 0.0 } else { boundary_distance(a, b) };
    Vec2::new(across, thickness(a, b).min(0.0)).len()
}

/// The least distance between the two outlines' boundaries (0 where they meet).
fn boundary_distance(a: &Layer, b: &Layer) -> f64 {
    let mut best = f64::INFINITY;
    for (s, x) in &a.segs {
        for (t, y) in &b.segs {
            if box_gap(x, y) < best {
                best = best.min(distance(s, t));
            }
        }
    }
    best
}

/// Whether a boundary of one outline lies in the other's material, for boundaries that do not meet
/// (so one point of each loop tells).
fn one_in_other(a: &Layer, b: &Layer) -> bool {
    let any = |of: &Layer, into: &Layer| {
        let starts = of.regions.iter().flat_map(Region2::loops).filter_map(|l| l.segs.first());
        starts.into_iter().any(|s| inside(s.start(), &into.segs))
    };
    any(a, b) || any(b, a)
}

/// Whether a piece of the boundary `from`, cut where it meets the boundary `into`, shows that the two
/// share area: it runs inside the other part, or along its boundary on the same side; or whether a
/// corner of `from` lies more than `DEPTH` inside the other part. `beside` is how
/// far into its own part a piece that runs along the other boundary is looked at. `None`: unsure.
fn enters(from: &[Boxed], into: &[Boxed], beside: f64) -> Option<bool> {
    let mut unsure = false;
    for (s, bounds) in from {
        // A corner further in than a touch: the pieces either side of it may be too short to show it.
        let corner = s.start();
        if clearance(corner, into) > DEPTH && inside(corner, into) {
            return Some(true);
        }
        let mut cuts = vec![0.0, 1.0];
        for (t, other) in into {
            if box_gap(bounds, other) <= MEET {
                cuts.extend(meetings(s, t).map(|p| s.closest_param(p)));
            }
        }
        cuts.sort_by(f64::total_cmp);
        for piece in cuts.windows(2) {
            let [start, end] = *piece else { continue };
            let long = (end - start) * s.length();
            if long <= MEET {
                continue;
            }
            let middle = 0.5 * (start + end);
            let p = s.point_at(middle);
            if clearance(p, into) > DEPTH {
                if inside(p, into) {
                    return Some(true);
                }
                continue;
            }
            // Along the other boundary: a point beside it, in its own part, that is also in the other
            // one shows that they lie on the same side.
            let Some(along) = s.derivative(middle).normalized() else { continue };
            let q = p + along.perp() * beside;
            let deep = |part: &[Boxed]| (clearance(q, part) > DEPTH).then(|| inside(q, part));
            match (deep(from), deep(into)) {
                (Some(true), Some(true)) => return Some(true),
                (Some(true), Some(false)) => {}
                // The sliver of an edge past a corner it barely passes has no room beside it, and
                // bounds no overlap by itself.
                _ => unsure |= long > beside,
            }
        }
    }
    (!unsure).then_some(false)
}
