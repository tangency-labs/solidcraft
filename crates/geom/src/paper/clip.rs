//! Clips (#4890 A8): an object's items cut to its [`Clip`], a rectangle or a circle, keeping what
//! lies inside. [`Scene::prepare`](super::Scene::prepare) does it once, before any
//! writer, so every writer draws the same cut lines and fills.
//!
//! - Each piece of a stroke is cut where it crosses the clip's edge, and a part is kept when its
//!   middle is inside; on the edge, within [`EPS`], counts as inside. A line or an arc is cut where
//!   its equation says; one within [`EPS`] of touching the edge, on either side, touches it at one
//!   cut. Any other curve is halved ([`Seg2::part`]) while its control points lie either side of
//!   the edge (widened by [`EPS`]), until they span at most [`CUT_MM`], and is cut there: at most
//!   [`MAX_HALVINGS`] halvings a piece. Each part is the same kind of piece as the whole.
//! - Kept parts that follow one another and meet stay one stroke, open. A stroke wholly inside is
//!   kept as it is, closed if it was. A closed stroke cut open rejoins across its seam where its
//!   ends meet, so the parts on either side of it are one line with one join.
//! - A dashed stroke keeps its pattern: each part's phase is where along the whole stroke it
//!   starts, so its dashes fall where they did. Across the seam of a closed one the pattern is
//!   continuous only when the stroke's length is a whole number of patterns from its phase, so the
//!   parts rejoin there only then.
//! - Parts no longer than [`EPS`], such as a touch at a tangent, are dropped.
//! - A fill wholly inside is kept and one wholly outside is dropped, an edge along the clip's (within
//!   [`EPS`]) being on either side; one that crosses the edge, or lies round the whole clip, isn't
//!   supported yet.
//! - A picture wholly outside is dropped. Pixels aren't geometry, so one crossing the edge stays
//!   whole here, and [`GridItem::Picture`](super::grid::GridItem::Picture) gives its writer the clip
//!   to cut it at. Text isn't supported yet.

use cad_geom::det::DetMath;
use std::f64::consts::TAU;

use super::{Budget, Clip, Dashes, Group, Invalid, Item, RECORD_LIMIT, Result, meet};
use crate::prelude::*;
use crate::{Aabb2, EPS};
use cad_values::{Region2, Seg2, Vec2};

/// How closely a curve's crossing of a clip's edge is found: the span of its last part's control
/// points, in millimetres.
pub const CUT_MM: f64 = 1e-9;
/// The most halvings one piece takes to find where it crosses a clip's edge: each crossing takes
/// about 50 (1e5 mm halved to 1e-9 mm), and a degree-9 piece crosses a rectangle at most 36 times.
pub const MAX_HALVINGS: usize = 1 << 12;

impl Clip {
    /// Whether `p` is inside, or on the edge within [`EPS`].
    pub fn holds(&self, p: Vec2) -> bool {
        self.depth(p) >= -EPS
    }

    /// How far inside the edge `p` is: negative outside.
    fn depth(&self, p: Vec2) -> f64 {
        match *self {
            Clip::Rect { min, max } => (p.x - min.x).min(max.x - p.x).min(p.y - min.y).min(max.y - p.y),
            Clip::Circle { center, radius } => radius - p.dist(center),
        }
    }

    /// The box round it.
    pub fn bounds(&self) -> Aabb2 {
        match *self {
            Clip::Rect { min, max } => Aabb2 { min, max },
            Clip::Circle { center, radius } => Aabb2 { min: center - Vec2::new(radius, radius), max: center + Vec2::new(radius, radius) },
        }
    }

    /// Whether any of `rect` is inside: its point nearest a circle's centre is.
    fn meets(&self, rect: &Aabb2) -> bool {
        match *self {
            Clip::Rect { .. } => self.bounds().meets(rect),
            Clip::Circle { center, .. } => self.holds(Vec2::new(center.x.clamp(rect.min.x, rect.max.x), center.y.clamp(rect.min.y, rect.max.y))),
        }
    }

    /// Whether all of `rect` is inside: both shapes are convex, so its corners say.
    pub(super) fn holds_all(&self, rect: &Aabb2) -> bool {
        [rect.min, Vec2::new(rect.max.x, rect.min.y), rect.max, Vec2::new(rect.min.x, rect.max.y)].into_iter().all(|corner| self.holds(corner))
    }

    /// A point inside.
    fn middle(&self) -> Vec2 {
        match *self {
            Clip::Rect { min, max } => (min + max) / 2.0,
            Clip::Circle { center, .. } => center,
        }
    }

    /// Where `seg` crosses the clip's edge, as parameters in (0, 1) in order.
    fn cuts(&self, seg: &Seg2) -> Result<Vec<f64>> {
        let mut cuts = match (*self, seg) {
            (Clip::Rect { min, max }, Seg2::Line { a, b }) => {
                let d = *b - *a;
                [(a.x, d.x, min.x), (a.x, d.x, max.x), (a.y, d.y, min.y), (a.y, d.y, max.y)]
                    .into_iter()
                    .filter(|&(_, d, _)| d != 0.0)
                    .map(|(from, d, to)| (to - from) / d)
                    .collect()
            }
            (Clip::Circle { center, radius }, Seg2::Line { a, b }) => {
                // From the line's point nearest the centre, half the chord either way. A line within
                // EPS of touching the circle, either side, only touches it: one cut there, never a
                // sliver of chord, and never a line outside kept whole by its middle.
                let (d, f) = (*b - *a, *a - center);
                let t = -f.dot(d) / d.dot(d);
                let gap = radius - (f + d * t).len();
                if gap.is_nan() || gap < -EPS {
                    Vec::new()
                } else if gap <= EPS {
                    vec![t]
                } else {
                    let half = (radius * radius - (f + d * t).len2()).max(0.0).sqrt() / d.len();
                    vec![t - half, t + half]
                }
            }
            (clip, &Seg2::Arc { center, radius, start, sweep }) => {
                let along = |angle: f64| (angle - start).rem_euclid(TAU) / sweep;
                let backwards = |angle: f64| (start - angle).rem_euclid(TAU) / -sweep;
                let angles = arc_angles(clip, center, radius);
                angles.into_iter().map(|angle| if sweep > 0.0 { along(angle) } else { backwards(angle) }).collect()
            }
            _ => self.halved(seg)?,
        };
        // A piece is split no nearer its ends, or another cut, than `MIN_SPLIT`: cuts closer than
        // that are one cut.
        cuts.retain(|t: &f64| t.is_finite() && *t > Seg2::MIN_SPLIT && *t < 1.0 - Seg2::MIN_SPLIT);
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|later, kept| *later - *kept <= Seg2::MIN_SPLIT);
        Ok(cuts)
    }

    /// Where a curve crosses the edge, by halving it while its control points lie either side.
    fn halved(&self, seg: &Seg2) -> Result<Vec<f64>> {
        let (mut cuts, mut todo, mut halvings) = (Vec::new(), vec![(*seg, 0.0, 1.0)], 0);
        while let Some((piece, t0, t1)) = todo.pop() {
            let (lo, hi) = span(&piece);
            if !self.straddles(&piece, lo, hi) {
                continue;
            }
            if lo.dist(hi) <= CUT_MM {
                // A conic's halves are re-normalised (`Seg2::split_at`), so their parameters aren't the
                // whole's: its cut is found by the point. Every other piece's is the range's middle.
                let t = if matches!(seg, Seg2::Conic { .. }) { seg.closest_param(piece.point_at(0.5)) } else { (t0 + t1) / 2.0 };
                cuts.push(t);
                continue;
            }
            halvings += 1;
            if halvings > MAX_HALVINGS {
                return Err(Invalid("not supported yet: a curve this close along a clip's edge (#4890 A8)"));
            }
            let (left, right) = piece.split_at(0.5);
            let t = (t0 + t1) / 2.0;
            todo.extend([(right, t, t1), (left, t0, t)]);
        }
        Ok(cuts)
    }

    /// Whether the control points of `piece`, spanning `lo` to `hi`, may lie either side of the
    /// edge widened by [`EPS`]: the piece lies within its control points.
    fn straddles(&self, piece: &Seg2, lo: Vec2, hi: Vec2) -> bool {
        match *self {
            Clip::Rect { min, max } => {
                let (min, max) = (min - Vec2::new(EPS, EPS), max + Vec2::new(EPS, EPS));
                let across = |at: f64, lo: f64, hi: f64| lo <= at && at <= hi;
                let beside = |lo: f64, hi: f64, min: f64, max: f64| lo <= max && hi >= min;
                ((across(min.x, lo.x, hi.x) || across(max.x, lo.x, hi.x)) && beside(lo.y, hi.y, min.y, max.y))
                    || ((across(min.y, lo.y, hi.y) || across(max.y, lo.y, hi.y)) && beside(lo.x, hi.x, min.x, max.x))
            }
            Clip::Circle { center, radius } => {
                let r = radius + EPS;
                let nearest = Vec2::new(center.x.clamp(lo.x, hi.x), center.y.clamp(lo.y, hi.y));
                let farthest = controls(piece).iter().map(|p| p.dist(center)).fold(0.0, f64::max);
                nearest.dist(center) <= r && farthest >= r
            }
        }
    }
}

/// A curve's control points: it lies within them (a conic's weight is above 0).
fn controls(seg: &Seg2) -> Vec<Vec2> {
    match *seg {
        Seg2::Line { a, b } => vec![a, b],
        Seg2::Cubic { p0, p1, p2, p3 } => vec![p0, p1, p2, p3],
        Seg2::Conic { a, apex, b, .. } => vec![a, apex, b],
        Seg2::Bezier { n, ref p } => p.iter().take(usize::from(n) + 1).copied().collect(),
        // Never halved: cut where its equation says.
        Seg2::Arc { .. } => Vec::new(),
    }
}

/// The corners of the box round a curve's control points.
fn span(seg: &Seg2) -> (Vec2, Vec2) {
    let points = controls(seg);
    let lo = points.iter().fold(Vec2::new(f64::INFINITY, f64::INFINITY), |m, p| Vec2::new(m.x.min(p.x), m.y.min(p.y)));
    let hi = points.iter().fold(Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY), |m, p| Vec2::new(m.x.max(p.x), m.y.max(p.y)));
    (lo, hi)
}

/// The angles round `center` where the circle of `radius` there meets `clip`'s edge.
fn arc_angles(clip: Clip, center: Vec2, radius: f64) -> Vec<f64> {
    match clip {
        Clip::Rect { min, max } => {
            let mut angles = Vec::new();
            // An edge within EPS of touching the circle, either side, only touches it: one angle there.
            let touches = |c: f64| radius - c.abs() * radius <= EPS;
            let meets = |c: f64| (c.abs() - 1.0) * radius <= EPS;
            for x in [min.x, max.x] {
                let c = (x - center.x) / radius;
                if meets(c) {
                    angles.extend(if touches(c) { vec![c.signum().det_acos()] } else { vec![c.det_acos(), -c.det_acos()] });
                }
            }
            for y in [min.y, max.y] {
                let s = (y - center.y) / radius;
                if meets(s) {
                    angles.extend(if touches(s) { vec![s.signum().det_asin()] } else { vec![s.det_asin(), std::f64::consts::PI - s.det_asin()] });
                }
            }
            angles
        }
        Clip::Circle { center: other, radius: r } => {
            let apart = other - center;
            let d = apart.len();
            if d == 0.0 || d > radius + r + EPS || d < (radius - r).abs() - EPS {
                return Vec::new();
            }
            // The cosine rule: the angle at `center` between `other` and either crossing. Circles within
            // EPS of touching, either side, only touch: one angle there.
            let half = ((radius * radius + d * d - r * r) / (2.0 * radius * d)).clamp(-1.0, 1.0).det_acos();
            if (radius + r - d).abs().min((d - (radius - r).abs()).abs()) <= EPS {
                return vec![apart.angle() + half];
            }
            vec![apart.angle() - half, apart.angle() + half]
        }
    }
}

/// `group` with its items cut to `clip`.
pub fn clipped(group: &Group, clip: &Clip) -> Result<Group> {
    clipped_in(group, clip, None)
}

/// A scene's clip cut can charge the records as it keeps them. A caller that will simplify the
/// cut before putting it in a scene can still take the exact cut.
pub(super) fn clipped_in(group: &Group, clip: &Clip, mut budget: Option<&mut Budget>) -> Result<Group> {
    charge(budget.as_deref_mut(), 1)?;
    let mut items = Vec::new();
    for item in &group.items {
        match item {
            Item::Stroke { path, closed, width_mm, pattern, layer } => {
                let mut cut = stroke(clip, path, *closed, *width_mm, pattern.as_ref(), budget.as_deref_mut())?;
                for item in &mut cut {
                    if let Item::Stroke { layer: kept, .. } = item {
                        *kept = *layer;
                    }
                }
                items.append(&mut cut);
            }
            Item::Fill { region } => {
                if inside(clip, region)? {
                    charge(budget.as_deref_mut(), item.records())?;
                    items.push(item.clone());
                }
            }
            Item::Text(_) => return Err(Invalid("not supported yet: text in a clipped object (#4890 A8)")),
            Item::Picture(picture) => {
                // A picture with its own clip is cut to that in place of its object's, as the grid
                // cuts it: it stays while that window meets it.
                if picture.clip.as_ref().unwrap_or(clip).meets(&picture.rect) {
                    charge(budget.as_deref_mut(), item.records())?;
                    items.push(item.clone());
                }
            }
        }
    }
    Ok(Group { object: group.object, kind: group.kind, items })
}

fn charge(budget: Option<&mut Budget>, records: usize) -> Result<()> {
    budget.map_or(Ok(()), |budget| budget.add(records))
}

/// Whether a fill is wholly inside `clip` (kept) or wholly outside (dropped): every part of its
/// edges between where they meet the clip's edge lies on one side, or along the edge, within
/// [`EPS`], which is either side.
fn inside(clip: &Clip, region: &Region2) -> Result<bool> {
    const CROSSING: Invalid = Invalid("not supported yet: a fill crossing a clip's edge (#4890 A8)");
    let mut all = None;
    for seg in region.loops().flat_map(|l| &l.segs) {
        let mut bounds = vec![0.0];
        bounds.extend(clip.cuts(seg)?);
        bounds.push(1.0);
        for pair in bounds.windows(2) {
            let depth = clip.depth(seg.part(pair[0], pair[1]).point_at(0.5));
            if depth.abs() <= EPS {
                continue;
            }
            let here = depth > 0.0;
            if all.is_some_and(|all| all != here) {
                return Err(CROSSING);
            }
            all = Some(here);
        }
    }
    // Wholly outside, its edge may still go round the clip; wholly along the edge, it is the clip.
    match all {
        Some(false) if region.contains(clip.middle()) => Err(CROSSING),
        Some(here) => Ok(here),
        None => Ok(region.contains(clip.middle())),
    }
}

/// A run of kept parts: how far along the stroke it starts, and its pieces.
struct Run {
    from_mm: f64,
    path: Vec<Seg2>,
}

/// The parts of a stroke inside `clip`, as strokes in order.
fn stroke(clip: &Clip, path: &[Seg2], closed: bool, width_mm: f64, pattern: Option<&Dashes>, budget: Option<&mut Budget>) -> Result<Vec<Item>> {
    let mut runs: Vec<Run> = Vec::new();
    // A closed path can join its last and first runs, saving one item. Keep at most that much
    // provisional output. A wholly kept path uses the original pieces, regardless of cuts.
    let room = budget.as_ref().map_or(usize::MAX, |b| b.remaining() + usize::from(closed));
    let mut records = 0usize;
    // `going`: the last part kept reached the end of its piece, or only parts too short to keep
    // came after it, so the next kept part carries its run on where it meets it: two short parts
    // skipped either side of a vertex just outside can leave more than EPS between the two.
    let (mut along, mut going, mut whole) = (0.0, false, true);
    for seg in path {
        let mut bounds = vec![0.0];
        bounds.extend(clip.cuts(seg)?);
        bounds.push(1.0);
        for pair in bounds.windows(2) {
            let piece = seg.part(pair[0], pair[1]);
            let length = piece.length();
            let from_mm = along;
            along += length;
            if !clip.holds(piece.point_at(0.5)) {
                if records > room {
                    return Err(RECORD_LIMIT);
                }
                (going, whole) = (false, false);
                continue;
            }
            if length <= EPS {
                continue;
            }
            if records > room {
                continue;
            }
            let previous = runs.last_mut().filter(|run| going && run.path.last().is_some_and(|last| meet(last, &piece)));
            records = records.saturating_add(1 + usize::from(previous.is_none()));
            if records > room {
                if whole {
                    continue;
                }
                return Err(RECORD_LIMIT);
            }
            match previous {
                Some(run) => run.path.push(piece),
                None => runs.push(Run { from_mm, path: vec![piece] }),
            }
            going = true;
        }
    }
    let dashes = |from_mm: f64| {
        pattern.map(|d| {
            let period: f64 = d.lengths_mm.iter().sum();
            Dashes { lengths_mm: d.lengths_mm.clone(), phase_mm: (d.phase_mm + from_mm).rem_euclid(period) }
        })
    };
    if whole {
        charge(budget, 1usize.saturating_add(path.len()))?;
        return Ok(vec![Item::Stroke { path: path.to_vec(), closed, width_mm, pattern: dashes(0.0), layer: None }]);
    }
    // Across the seam: the run that reached the end, then the one that started at the start, where
    // they meet.
    let continuous = pattern.is_none_or(|d| {
        let period: f64 = d.lengths_mm.iter().sum();
        let drift = along.rem_euclid(period);
        drift <= EPS || drift >= period - EPS
    });
    let meets = runs.last().and_then(|run| run.path.last()).zip(runs.first().and_then(|run| run.path.first())).is_some_and(|(a, b)| meet(a, b));
    if closed && going && continuous && meets && runs.len() > 1 && runs.first().is_some_and(|run| run.from_mm <= EPS) {
        let first = runs.remove(0);
        records -= 1;
        if let Some(last) = runs.last_mut() {
            last.path.extend(first.path);
        }
    }
    charge(budget, records)?;
    Ok(runs.into_iter().map(|run| Item::Stroke { path: run.path, closed: false, width_mm, pattern: dashes(run.from_mm), layer: None }).collect())
}

#[cfg(test)]
#[path = "clip_tests.rs"]
mod tests;
