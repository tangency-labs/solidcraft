//! Keeps a closed offset on the whole of the projected outline it copies. An edit upstream can cut
//! a corner of the projected face, which gives the outline an edge the offset has no copy of, or
//! take such an edge away again (#7146).
use crate::{CurveKind, Shape, Sketch, SketchError, intersections};
use cad_values::Vec2;
use solidcraft_geom::prelude::*;
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, SketchError>;

/// How near two ends are one corner, as the offset's own refresh reads it.
const TOUCH: f64 = 1e-6;

/// Each curve's first index by its id.
type CurveAt = std::collections::HashMap<String, usize>;

/// A projected line or arc as an offset chain walks it: its curve, whether forward, and its ends.
#[derive(Clone, Copy)]
struct Walked {
    curve: usize,
    forward: bool,
    from: Vec2,
    to: Vec2,
}

/// The offset copy of a walked piece: its shape, uncut, and its two ends.
type Copied = (Shape, Vec2, Vec2);

/// The edges of the outline that lie between source `after` and the next: each with its direction
/// and the ends of its copy.
struct Gap {
    after: usize,
    pieces: Vec<(Walked, Vec2, Vec2)>,
}

fn broken() -> SketchError {
    SketchError::Invalid("an offset source vanished or changed shape".into())
}

impl Sketch {
    /// Puts every closed offset of a projected outline on the whole of that outline.
    pub(crate) fn offsets_follow_outlines(&mut self) -> Result<()> {
        if self.links.is_empty() || !self.offsets.iter().any(|o| o.closed && o.topology.is_none()) {
            return Ok(());
        }
        let mut curve_at = self.curves_by_id();
        for index in 0..self.offsets.len() {
            if let Some(whole) = self.offset_on_whole_outline(index, &curve_at)? {
                *self = whole;
                curve_at = self.curves_by_id();
            }
        }
        Ok(())
    }

    /// The sketch with closed offset `index` refreshed on the whole of the projected outline its
    /// sources come from: a source that is gone is let go where its neighbours now meet, and an
    /// edge between two sources that no longer meet is taken in where its copy has room. A source
    /// whose copy has no room any more is let go when the offset can't be made with it. `None`
    /// when nothing changes, or no offset comes of it.
    ///
    /// # Errors
    /// When something in the sketch uses a copy that has to go.
    fn offset_on_whole_outline(&self, index: usize, curve_at: &CurveAt) -> Result<Option<Sketch>> {
        let Some(offset) = self.offsets.get(index).filter(|o| o.closed && o.topology.is_none() && o.sources.len() > 1) else {
            return Ok(None);
        };
        let n = offset.sources.len();
        if offset.outputs.len() < n {
            return Ok(None);
        }
        let refreshed = |mut sketch: Sketch| sketch.refresh_analytic_offsets(index..index + 1).is_ok().then_some(sketch);
        let gone: BTreeSet<usize> = offset.sources.iter().enumerate().filter(|(_, (id, _))| !curve_at.contains_key(id)).map(|(i, _)| i).collect();
        let mut whole = std::borrow::Cow::Borrowed(self);
        if !gone.is_empty() {
            if !self.neighbours_meet(index, &gone, curve_at) {
                return Ok(None);
            }
            whole.to_mut().let_go(index, &gone, "with a projected edge gone")?;
        }
        let gaps = whole.outline_gaps(index, &whole.curves_by_id());
        if !gone.is_empty() || !gaps.is_empty() {
            let mut longer = whole.clone().into_owned();
            if longer.take_in(index, &gaps).is_ok()
                && let Some(done) = refreshed(longer)
            {
                return Ok(Some(done));
            }
        }
        let mut over = whole.sources_run_over(index, &whole.curves_by_id());
        if over.is_empty() || refreshed(whole.clone().into_owned()).is_some() {
            return Ok(None);
        }
        // Each round lets at least one go, so this ends.
        while !over.is_empty() && whole.offsets.get(index).is_some_and(|o| o.sources.len() > over.len() + 1) {
            whole.to_mut().let_go(index, &over, "with no room for its whole outline")?;
            if let Some(done) = refreshed(whole.clone().into_owned()) {
                return Ok(Some(done));
            }
            over = whole.sources_run_over(index, &whole.curves_by_id());
        }
        Ok(None)
    }

    /// Whether the projected edges on either side of offset `index`'s sources `gone` meet.
    fn neighbours_meet(&self, index: usize, gone: &BTreeSet<usize>, curve_at: &CurveAt) -> bool {
        let Some(offset) = self.offsets.get(index) else { return false };
        let n = offset.sources.len();
        let kept: Vec<usize> = (0..n).filter(|i| !gone.contains(i)).collect();
        let piece = |i: usize| offset.sources.get(i).and_then(|(id, forward)| self.walked(*curve_at.get(id)?, *forward));
        kept.len() > 1
            && kept.iter().zip(kept.iter().cycle().skip(1)).filter(|(i, j)| (**i + 1) % n != **j).all(|(i, j)| {
                piece(*i).zip(piece(*j)).is_some_and(|(x, y)| self.link_of(x.curve) == self.link_of(y.curve) && x.to.dist(y.from) <= TOUCH)
            })
    }

    /// The projected sources of offset `index` whose copies have no room between the copies of
    /// the sources beside them, on the same outline.
    fn sources_run_over(&self, index: usize, curve_at: &CurveAt) -> BTreeSet<usize> {
        let Some(offset) = self.offsets.get(index) else { return BTreeSet::new() };
        let n = offset.sources.len();
        let source = |i: usize| offset.sources.get(i % n).and_then(|(id, forward)| self.walked(*curve_at.get(id)?, *forward));
        let copies = |w: &Walked| self.copied(w, offset.distance).is_some();
        (0..n)
            .filter(|i| {
                let Some(((before, piece), next)) = source(i + n - 1).zip(source(*i)).zip(source(i + 1)) else { return false };
                let link = self.link_of(piece.curve);
                self.link_of(before.curve) == link
                    && self.link_of(next.curve) == link
                    && copies(&before)
                    && copies(&next)
                    && self.copies_with_room(&before, vec![piece], &next, offset.distance).is_none()
            })
            .collect()
    }

    pub(crate) fn curves_by_id(&self) -> CurveAt {
        let mut map = CurveAt::new();
        for (i, curve) in self.curves.iter().enumerate() {
            map.entry(curve.id.clone()).or_insert(i);
        }
        map
    }

    /// Projected curve `curve` walked `forward`, a line or an arc.
    fn walked(&self, curve: usize, forward: bool) -> Option<Walked> {
        let c = self.curves.get(curve).filter(|c| c.link.is_some())?;
        let (CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. }) = c.kind else { return None };
        let (a, b) = (self.point(a)?, self.point(b)?);
        let (from, to) = if forward { (a, b) } else { (b, a) };
        Some(Walked { curve, forward, from, to })
    }

    fn link_of(&self, curve: usize) -> Option<&str> {
        self.curves.get(curve)?.link.as_deref()
    }

    /// `piece` copied `distance` to its left; `None` where an arc's copy has no radius.
    fn copied(&self, piece: &Walked, distance: f64) -> Option<Copied> {
        match self.curves.get(piece.curve)?.kind {
            CurveKind::Line { .. } => {
                let (a, b) = cad_geom::sketch::line_copy(piece.from, piece.to, distance)?;
                Some((Shape::Line { a, b }, a, b))
            }
            CurveKind::Arc { c, .. } => {
                let c = self.point(c)?;
                let (r, a, b) = cad_geom::sketch::arc_copy(c, piece.from, piece.to, if piece.forward { distance } else { -distance })?;
                Some((Shape::Round { c, r, start: 0.0, sweep: std::f64::consts::TAU }, a, b))
            }
            _ => None,
        }
    }

    /// Where closed offset `index` leaves edges of its projected outline out whose copies have room.
    fn outline_gaps(&self, index: usize, curve_at: &CurveAt) -> Vec<Gap> {
        let Some(offset) = self.offsets.get(index) else { return Vec::new() };
        let n = offset.sources.len();
        let source = |i: usize| {
            let (id, forward) = offset.sources.get(i % n)?;
            self.walked(*curve_at.get(id)?, *forward)
        };
        (0..n)
            .filter_map(|after| {
                let (before, next) = (source(after)?, source(after + 1)?);
                let link = self.link_of(before.curve).filter(|link| self.link_of(next.curve) == Some(link))?;
                if before.to.dist(next.from) <= TOUCH {
                    return None;
                }
                let run = self.run_between(link, before.to, next.from, &offset.sources)?;
                let pieces = self.copies_with_room(&before, run, &next, offset.distance)?;
                Some(Gap { after, pieces })
            })
            .collect()
    }

    /// The curves of `link` that run from `from` to `to`, none of them in `sources`: `None` unless
    /// exactly one way leads there.
    fn run_between(&self, link: &str, from: Vec2, to: Vec2, sources: &[(String, bool)]) -> Option<Vec<Walked>> {
        let free: Vec<usize> = (0..self.curves.len())
            .filter(|i| self.link_of(*i) == Some(link))
            .filter(|i| self.curves.get(*i).is_some_and(|c| sources.iter().all(|(id, _)| *id != c.id)))
            .collect();
        let mut run: Vec<Walked> = Vec::new();
        let mut at = from;
        while at.dist(to) > TOUCH {
            let mut next = free
                .iter()
                .filter(|i| run.iter().all(|w| w.curve != **i))
                .flat_map(|i| [self.walked(*i, true), self.walked(*i, false)])
                .flatten()
                .filter(|w| w.from.dist(at) <= TOUCH);
            let one = next.next()?;
            if next.next().is_some() {
                return None;
            }
            at = one.to;
            run.push(one);
        }
        Some(run)
    }

    /// The copies of `run`, cut where each meets its neighbours: `None` when one of them has no
    /// room between the others, as a short edge an offset runs over.
    fn copies_with_room(&self, before: &Walked, run: Vec<Walked>, next: &Walked, distance: f64) -> Option<Vec<(Walked, Vec2, Vec2)>> {
        let chain: Vec<Walked> = std::iter::once(*before).chain(run).chain(std::iter::once(*next)).collect();
        let copies: Vec<Copied> = chain.iter().map(|w| self.copied(w, distance)).collect::<Option<_>>()?;
        let joints: Vec<Vec2> = copies
            .windows(2)
            .map(|pair| {
                let [x, y] = pair else { return None };
                if x.2.dist(y.1) < TOUCH {
                    return Some(x.2);
                }
                let guess = (x.2 + y.1) * 0.5;
                intersections(&x.0, &y.0).into_iter().min_by(|p, q| p.dist(guess).total_cmp(&q.dist(guess)))
            })
            .collect::<Option<_>>()?;
        let inner = chain.get(1..chain.len().checked_sub(1)?)?;
        inner
            .iter()
            .zip(joints.windows(2))
            .map(|(w, ends)| {
                let [start, end] = *ends else { return None };
                let room = match self.curves.get(w.curve)?.kind {
                    CurveKind::Arc { c, .. } => cad_geom::sketch::arc_runs_along(self.point(c)?, [start, end], [w.from, w.to], w.forward, 1e-7),
                    _ => cad_geom::sketch::runs_along(start, end, w.from, w.to, 1e-7),
                };
                room.then_some((*w, start, end))
            })
            .collect()
    }

    /// The point an offset's copy starts or ends at (`end`), the way its source is walked.
    fn copy_end(&self, output: &str, forward: bool, end: bool) -> Option<usize> {
        match self.curves.get(self.curve_index(output)?)?.kind {
            CurveKind::Line { a, b } => Some(if end { b } else { a }),
            CurveKind::Arc { a, b, .. } => Some(if end == forward { b } else { a }),
            _ => None,
        }
    }

    /// Moves the start of an offset's copy to point `to`.
    fn start_copy_at(&mut self, output: &str, forward: bool, to: usize) -> Option<()> {
        let index = self.curve_index(output)?;
        match &mut self.curves.get_mut(index)?.kind {
            CurveKind::Line { a, .. } => *a = to,
            CurveKind::Arc { a, .. } if forward => *a = to,
            CurveKind::Arc { b, .. } => *b = to,
            _ => return None,
        }
        Some(())
    }

    /// Adds the edges of `gaps` to offset `index`, each with a copy between those of its neighbours.
    /// The copy before a gap keeps its end point, so what is tied to that corner stays on it.
    fn take_in(&mut self, index: usize, gaps: &[Gap]) -> Result<()> {
        // From the last, so the places before it still count.
        for gap in gaps.iter().rev() {
            let offset = self.offsets.get(index).ok_or_else(broken)?.clone();
            let n = offset.sources.len();
            let place = |i: usize| Some((offset.outputs.get(i % n)?.clone(), offset.sources.get(i % n)?.1));
            let ((before, forward), (next, next_forward)) = place(gap.after).zip(place(gap.after + 1)).ok_or_else(broken)?;
            let mut corner = self.copy_end(&before, forward, true).ok_or_else(broken)?;
            if self.copy_end(&next, next_forward, false) != Some(corner) {
                return Err(broken());
            }
            let look = self.curve_index(&before).and_then(|i| self.curves.get(i)).ok_or_else(broken)?.clone();
            let (mut sources, mut outputs) = (Vec::new(), Vec::new());
            for (piece, start, end) in &gap.pieces {
                let source = self.curves.get(piece.curve).ok_or_else(broken)?.clone();
                let made = match source.kind {
                    CurveKind::Arc { c, .. } => {
                        let centre = self.point(c).ok_or_else(broken)?;
                        if piece.forward {
                            self.add_arc(centre, *start, *end, [Some(c), Some(corner), None], None)?
                        } else {
                            self.add_arc(centre, *end, *start, [Some(c), None, Some(corner)], None)?
                        }
                    }
                    _ => self.add_line(*start, *end, Some(corner), None, None)?,
                };
                let copy = self.curves.get_mut(made).ok_or_else(broken)?;
                copy.construction = look.construction;
                copy.centerline = look.centerline;
                let id = copy.id.clone();
                corner = self.copy_end(&id, piece.forward, true).ok_or_else(broken)?;
                sources.push((source.id, piece.forward));
                outputs.push(id);
            }
            self.start_copy_at(&next, next_forward, corner).ok_or_else(broken)?;
            let offset = self.offsets.get_mut(index).ok_or_else(broken)?;
            offset.sources.splice(gap.after + 1..gap.after + 1, sources);
            offset.outputs.splice(gap.after + 1..gap.after + 1, outputs);
        }
        Ok(())
    }

    /// Drops sources `out` of offset `index`, with their copies. The copies on either side then
    /// share the end of the first of them.
    ///
    /// # Errors
    /// When something else uses one of those copies (`cause` says why they go).
    fn let_go(&mut self, index: usize, out: &BTreeSet<usize>, cause: &str) -> Result<()> {
        let offset = self.offsets.get(index).ok_or_else(broken)?.clone();
        let n = offset.sources.len();
        let kept: Vec<usize> = (0..n).filter(|i| !out.contains(i)).collect();
        let place = |i: usize| Some((offset.outputs.get(i)?, offset.sources.get(i)?.1));
        for (&i, &j) in kept.iter().zip(kept.iter().cycle().skip(1)) {
            if (i + 1) % n != j {
                let ((copy, forward), (next, next_forward)) = place(i).zip(place(j)).ok_or_else(broken)?;
                let corner = self.copy_end(copy, forward, true).ok_or_else(broken)?;
                self.start_copy_at(next, next_forward, corner).ok_or_else(broken)?;
            }
        }
        let at = |ids: &mut dyn Iterator<Item = &String>| ids.filter_map(|id| self.curve_index(id)).collect::<Vec<usize>>();
        let gone: Vec<&String> = out.iter().filter_map(|i| offset.outputs.get(*i)).collect();
        let (curves, removed) = (at(&mut offset.outputs.iter()), at(&mut gone.iter().copied()));
        let used: BTreeSet<usize> =
            self.curves.iter().enumerate().filter(|(i, _)| !removed.contains(i)).flat_map(|(_, c)| c.kind.point_ids()).collect();
        let points = removed.iter().filter_map(|i| self.curves.get(*i)).flat_map(|c| c.kind.point_ids());
        // An arc's centre is the projection's own point.
        let points = points.filter(|p| !used.contains(p) && self.points.get(*p).is_some_and(|p| p.link.is_none())).collect();
        self.check_offset_loses_nothing_used(&offset.outputs, &curves, &removed, &points, cause)?;
        let first = kept.first().and_then(|i| offset.outputs.get(*i)).ok_or_else(broken)?;
        for constraint in &mut self.constraints {
            if let crate::ConstraintKind::OffsetDistance { output, .. } = &mut constraint.kind
                && gone.contains(&&*output)
            {
                output.clone_from(first);
            }
        }
        let record = self.offsets.get_mut(index).ok_or_else(broken)?;
        record.sources = kept.iter().filter_map(|i| offset.sources.get(*i).cloned()).collect();
        // The outputs past the sources' own are rounds, which stay.
        record.outputs = offset.outputs.iter().enumerate().filter(|(i, _)| !out.contains(i)).map(|(_, id)| id.clone()).collect();
        self.remove_curves(&removed);
        Ok(())
    }
}
