//! A chain offset rebuilt at a distance where it has other curves than it holds (#31417): the
//! curves that are still there keep their ids, the others are added and removed.
//!
//! Which stretch of the plain offset a curve covers does not depend on the distance, so a fit at
//! the distance the curves were made at says which of the new fit's curves each one is.
use std::collections::{BTreeMap, BTreeSet};

use super::{End, Fit, Fitted, Mode, Out, Raw, Run, Src, crossings, samples, shape_changed, smooth_fitted, spline_kind};
use crate::freeform_offset::{FreeformChainOffset, Result, bad};
use crate::{ConstraintKind, CurveKind, LinkSource, Sketch, SketchPatternKind};
use cad_values::Vec2;

/// Where a curve of the new fit goes: the points it takes from the held curves (`None`: a new
/// one is added).
struct Plan<'a> {
    out: &'a Out,
    /// The held curve (by place in the record) this curve is.
    mate: Option<usize>,
    /// Its junctions.
    start: usize,
    end: usize,
    interior: Vec<Option<usize>>,
    centre: Option<usize>,
}

/// How much of the plain offset two runs both cover, in piece parameters.
fn overlap(a: &[(usize, f64, f64)], b: &[(usize, f64, f64)]) -> f64 {
    a.iter().flat_map(|(p, from, to)| b.iter().filter(move |(q, ..)| q == p).map(move |(_, f, t)| (to.min(*t) - from.max(*f)).max(0.0))).sum()
}

/// Which held curve each new one is: the same kind, the largest shared stretch first, ties by
/// order, and never one with nothing in common.
fn pair(new: &[(&Out, &Run)], old: &[(&Out, &Run)], held: &[CurveKind]) -> Vec<Option<usize>> {
    let mut shared: Vec<(f64, usize, usize)> = Vec::new();
    for (j, (out, run)) in new.iter().enumerate() {
        for (i, ((_, was), kind)) in old.iter().zip(held).enumerate() {
            let common = overlap(run, was);
            if out.fits(kind) && common > 1e-9 {
                shared.push((common, j, i));
            }
        }
    }
    shared.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut mates = vec![None; new.len()];
    let mut used = vec![false; held.len()];
    for (_, j, i) in shared {
        if let (Some(mate), Some(taken)) = (mates.get_mut(j), used.get_mut(i))
            && mate.is_none()
            && !*taken
        {
            *mate = Some(i);
            *taken = true;
        }
    }
    mates
}

impl Sketch {
    /// The new distance's fit in `mode`, holding no curve's form.
    fn refit(&self, raw: &Raw, mode: Mode) -> Result<Vec<Fitted>> {
        if mode == Mode::Smooth
            && let Ok(fitted) = smooth_fitted(raw, Fit::Exact, &[])
        {
            return Ok(fitted);
        }
        let fit = if mode == Mode::Legacy { Fit::Legacy } else { Fit::Exact };
        let us = samples(raw);
        let pts = us.iter().map(|u| raw.point(*u)).collect::<Result<Vec<_>>>()?;
        let crossings = crossings(raw, &us, &pts)?;
        self.kept_curves(raw, &us, &crossings, fit, &[])
    }

    /// Rebuild `record`, whose curves (`held`) are not the ones its offset has at its distance
    /// `raw`, from the ones it had at `previous`. Everything that uses a curve or point the offset
    /// loses refuses it, before anything changes.
    pub(super) fn reshape_chain_offset(
        &mut self,
        record: &FreeformChainOffset,
        raw: &Raw,
        order: &[(usize, bool)],
        held: &[CurveKind],
        previous: Option<f64>,
    ) -> Result<()> {
        let previous = previous.filter(|d| d.to_bits() != raw.d.to_bits()).ok_or_else(shape_changed)?;
        let Ok(was) = Raw::chain(self, order, previous) else { return Err(shape_changed()) };
        let corner = |p: &Src| matches!(p, Src::Corner { .. });
        if was.pieces.len() != raw.pieces.len() || was.pieces.iter().zip(&raw.pieces).any(|(a, b)| corner(a) != corner(b)) {
            return Err(shape_changed());
        }
        let Ok(Some((old_fit, _, mode))) = self.rebuild_fit(&was, order, held) else { return Err(shape_changed()) };
        // Its pieces are not counted as `raw`'s, so they don't say which curve is which.
        if mode == Mode::Joined {
            return Err(shape_changed());
        }
        let new_fit = self.refit(raw, mode)?;
        fn flat(fitted: &[Fitted]) -> Vec<(&Out, &Run)> {
            fitted.iter().flat_map(|arc| arc.outs.iter().zip(&arc.runs)).collect()
        }
        let (old, new) = (flat(&old_fit), flat(&new_fit));
        let curves =
            record.outputs.iter().map(|id| self.curve_index(id).ok_or_else(|| bad("an offset output vanished"))).collect::<Result<Vec<_>>>()?;
        // Each held curve's end points, the way the chain runs.
        let ends = curves
            .iter()
            .zip(&old)
            .map(|(c, (out, _))| match (self.curves.get(*c).map(|c| &c.kind), out) {
                (Some(CurveKind::Spline { pts, .. }), _) => pts.first().copied().zip(pts.last().copied()).ok_or_else(shape_changed),
                (Some(CurveKind::Line { a, b }), _) => Ok((*a, *b)),
                (Some(CurveKind::Arc { a, b, .. }), Out::Arc { sweep, .. }) => Ok(if *sweep >= 0.0 { (*a, *b) } else { (*b, *a) }),
                _ => Err(shape_changed()),
            })
            .collect::<Result<Vec<_>>>()?;
        let mates = pair(&new, &old, held);
        if mates.iter().all(Option::is_none) {
            return Err(shape_changed());
        }

        // The junctions of the new curves, shared as `add_fitted` shares them.
        let mut junctions: Vec<Vec2> = Vec::new();
        let mut corners: BTreeMap<usize, usize> = BTreeMap::new();
        let mut plans: Vec<Plan> = Vec::with_capacity(new.len());
        let mut mate = mates.iter();
        for arc in &new_fit {
            let mut junction = |end: End, at: Vec2, junctions: &mut Vec<Vec2>| {
                let mut add = || {
                    junctions.push(at);
                    junctions.len() - 1
                };
                match end {
                    End::Crossing(i) => *corners.entry(i).or_insert_with(add),
                    End::Free | End::Seam => add(),
                }
            };
            let (first, _) = arc.outs.first().map(Out::ends).ok_or_else(|| bad("empty offset arc"))?;
            let arc_start = junction(arc.start, first, &mut junctions);
            let mut start = arc_start;
            for (k, out) in arc.outs.iter().enumerate() {
                let (_, at) = out.ends();
                let end = if k + 1 < arc.outs.len() {
                    junction(End::Free, at, &mut junctions)
                } else if arc.end == End::Seam {
                    arc_start
                } else {
                    junction(arc.end, at, &mut junctions)
                };
                let interior = match out {
                    Out::Spline { nodes, .. } => vec![None; nodes.len().saturating_sub(2)],
                    _ => Vec::new(),
                };
                plans.push(Plan { out, mate: mate.next().copied().flatten(), start, end, interior, centre: None });
                start = end;
            }
        }

        // The old points the new curves take. A junction whose curves agree on one takes it
        // first, so that an unchanged corner keeps its point.
        let mut wanted: Vec<Vec<usize>> = vec![Vec::new(); junctions.len()];
        for plan in &plans {
            let Some(&(a, b)) = plan.mate.and_then(|i| ends.get(i)) else { continue };
            for (junction, point) in [(plan.start, a), (plan.end, b)] {
                if let Some(list) = wanted.get_mut(junction) {
                    list.push(point);
                }
            }
        }
        let mut taken: BTreeSet<usize> = BTreeSet::new();
        let mut at_junction: Vec<Option<usize>> = vec![None; junctions.len()];
        for agreed in [true, false] {
            for (list, slot) in wanted.iter().zip(&mut at_junction) {
                if slot.is_none() && (!agreed || list.windows(2).all(|w| w[0] == w[1])) {
                    *slot = list.iter().copied().find(|p| !taken.contains(p));
                    taken.extend(*slot);
                }
            }
        }
        for plan in &mut plans {
            let Some(kind) = plan.mate.and_then(|i| curves.get(i)).and_then(|c| self.curves.get(*c)).map(|c| &c.kind) else { continue };
            match kind {
                CurveKind::Spline { pts, .. } => {
                    let mut reuse = pts.iter().skip(1).take(pts.len().saturating_sub(2)).copied().filter(|p| !taken.contains(p)).collect::<Vec<_>>();
                    reuse.truncate(plan.interior.len());
                    taken.extend(reuse.iter().copied());
                    for (slot, point) in plan.interior.iter_mut().zip(reuse) {
                        *slot = Some(point);
                    }
                }
                CurveKind::Arc { c, .. } => {
                    plan.centre = Some(*c).filter(|c| !taken.contains(c));
                    taken.extend(plan.centre);
                }
                _ => {}
            }
        }

        let kept: BTreeSet<usize> = plans.iter().filter_map(|p| p.mate.and_then(|i| curves.get(i).copied())).collect();
        let removed: Vec<usize> = curves.iter().copied().filter(|c| !kept.contains(c)).collect();
        let gone: BTreeSet<usize> =
            curves.iter().filter_map(|c| self.curves.get(*c)).flat_map(|c| c.kind.point_ids()).filter(|p| *p != 0 && !taken.contains(p)).collect();
        self.check_offset_loses_nothing_used(record, &curves, &removed, &gone)?;

        // Construction and centreline curves of the offset are added as such, where all agree.
        let all = |is: fn(&crate::Curve) -> bool| curves.iter().filter_map(|c| self.curves.get(*c)).all(is);
        let (construction, centerline) = (all(|c| c.construction), all(|c| c.centerline));
        let points = at_junction
            .iter()
            .zip(&junctions)
            .map(|(point, at)| match point {
                Some(point) => Ok(*point),
                None => self.add_point(*at, None),
            })
            .collect::<Result<Vec<_>>>()?;
        let mut outputs = Vec::with_capacity(plans.len());
        for plan in &plans {
            let start = *points.get(plan.start).ok_or_else(|| bad("offset junction out of range"))?;
            let end = *points.get(plan.end).ok_or_else(|| bad("offset junction out of range"))?;
            self.hold_point(start, plan.out.ends().0);
            self.hold_point(end, plan.out.ends().1);
            let kind = match plan.out {
                Out::Spline { nodes, periodic, knots, .. } => {
                    let mut pts = vec![start];
                    for (point, at) in plan.interior.iter().zip(nodes.iter().skip(1)) {
                        let point = match point {
                            Some(point) => *point,
                            None => self.add_point(*at, None)?,
                        };
                        self.hold_point(point, *at);
                        pts.push(point);
                    }
                    pts.push(end);
                    spline_kind(pts, *periodic, knots)
                }
                Out::Arc { center, sweep, .. } => {
                    let c = match plan.centre {
                        Some(c) => c,
                        None => self.add_point(*center, None)?,
                    };
                    self.hold_point(c, *center);
                    // Sketch arcs run counter-clockwise from `a` to `b`.
                    if *sweep >= 0.0 { CurveKind::Arc { c, a: start, b: end } } else { CurveKind::Arc { c, a: end, b: start } }
                }
                Out::Line { .. } => CurveKind::Line { a: start, b: end },
            };
            let curve = match plan.mate.and_then(|i| curves.get(i).copied()) {
                Some(curve) => {
                    if let Some(held) = self.curves.get_mut(curve) {
                        held.kind = kind;
                    }
                    curve
                }
                None => {
                    let curve = self.add_curve(kind, None)?;
                    if let Some(added) = self.curves.get_mut(curve) {
                        added.construction = construction;
                        added.centerline = centerline;
                    }
                    curve
                }
            };
            outputs.push(self.curves.get(curve).ok_or_else(|| bad("an offset output vanished"))?.id.clone());
        }

        // The record first, then the dimension: removing a curve drops what still names it.
        let mut updated = record.clone();
        updated.outputs = outputs;
        let held_record = self.freeform_chain_offsets.iter_mut().find(|r| r.outputs == record.outputs);
        held_record.ok_or_else(|| bad("an offset association vanished"))?.outputs.clone_from(&updated.outputs);
        self.move_chain_outputs(&updated, &new_fit)?;
        let lost: BTreeSet<String> = removed.iter().filter_map(|c| self.curves.get(*c)).map(|c| c.id.clone()).collect();
        let survivor = plans.iter().zip(&updated.outputs).find(|(plan, _)| plan.mate.is_some()).map(|(_, id)| id.clone());
        let survivor = survivor.ok_or_else(shape_changed)?;
        for constraint in &mut self.constraints {
            if let ConstraintKind::OffsetDistance { output, .. } = &mut constraint.kind
                && lost.contains(output.as_str())
            {
                output.clone_from(&survivor);
            }
        }
        self.drop_curves(&removed);
        self.remove_points(&gone.into_iter().collect::<Vec<_>>());
        Ok(())
    }

    /// Refuse, naming it, when something uses a curve (`removed`) or point (`gone`) that the
    /// offset `record`, of the curves `curves`, is about to lose.
    fn check_offset_loses_nothing_used(
        &self,
        record: &FreeformChainOffset,
        curves: &[usize],
        removed: &[usize],
        gone: &BTreeSet<usize>,
    ) -> Result<()> {
        let refuse = |lost: String, user: String| {
            Err(bad(&format!("at this distance the offset loses {lost}, which {user}; remove that or break the offset")))
        };
        // Every lost curve and point by id, as it is named in the refusal.
        let lost: BTreeMap<&str, String> = removed
            .iter()
            .filter_map(|c| self.curves.get(*c))
            .map(|c| (c.id.as_str(), format!("`{}`", c.id)))
            .chain(gone.iter().filter_map(|p| self.points.get(*p)).map(|p| (p.id.as_str(), format!("point `{}`", p.id))))
            .collect();
        let named = |id: &str| lost.get(id).cloned();
        let curve_name = |c: usize| removed.contains(&c).then(|| self.curves.get(c).and_then(|c| named(&c.id))).flatten();
        let point_name = |p: usize| self.points.get(p).filter(|_| gone.contains(&p)).and_then(|p| named(&p.id));
        for constraint in &self.constraints {
            if matches!(&constraint.kind, ConstraintKind::OffsetDistance { output, .. } if record.outputs.contains(output)) {
                continue;
            }
            let (points, lines) = constraint.kind.indices();
            if let Some(what) = lines.into_iter().find_map(curve_name).or_else(|| points.into_iter().find_map(point_name)) {
                return refuse(what, format!("`{}` uses", constraint.id));
            }
        }
        for (index, curve) in self.curves.iter().enumerate() {
            if curves.contains(&index) {
                continue;
            }
            let what = curve.kind.point_ids().into_iter().find_map(point_name).or_else(|| curve.spline_guide_owner().and_then(named));
            if let Some(what) = what {
                return refuse(what, format!("`{}` uses", curve.id));
            }
        }
        for pattern in &self.patterns {
            let mut ids: Vec<&String> = pattern.entities.iter().collect();
            match &pattern.kind {
                SketchPatternKind::Circular { center, .. } => ids.push(center),
                SketchPatternKind::Rectangular { direction, direction2, .. } => ids.extend(direction.iter().chain(direction2)),
            }
            for instance in &pattern.instances {
                ids.extend(&instance.curves);
                ids.extend(instance.points.iter().flat_map(|(a, b)| [a, b]));
            }
            if let Some(what) = ids.into_iter().find_map(|id| named(id)) {
                return refuse(what, format!("pattern `{}` uses", pattern.id));
            }
        }
        for group in &self.groups {
            let open = group.open.iter().flat_map(|o| o.outside.iter().chain(&o.points).chain(&o.own));
            let mut ids = group
                .curves
                .iter()
                .chain([&group.axis])
                .chain(group.points.iter().map(|(p, _)| p))
                .chain(group.radii.iter().map(|(c, _)| c))
                .chain(&group.loose)
                .chain(open);
            if let Some(what) = ids.find_map(|id| named(id)) {
                return refuse(what, format!("group {} uses", group.label()));
            }
        }
        if let Some(what) = self.equations.iter().find_map(|e| named(&e.curve)) {
            return refuse(what, "an equation places".to_string());
        }
        for curve in removed.iter().filter_map(|c| self.curves.get(*c)) {
            if let Some((what, link)) = curve.link.as_ref().and_then(|link| named(&curve.id).zip(Some(link))) {
                return refuse(what, format!("link `{link}` owns"));
            }
        }
        for point in gone.iter().filter_map(|p| self.points.get(*p)) {
            if let Some((what, link)) = point.link.as_ref().and_then(|link| named(&point.id).zip(Some(link))) {
                return refuse(what, format!("link `{link}` owns"));
            }
        }
        for link in &self.links {
            if let LinkSource::Text { style, .. } = &link.source
                && let Some(what) = style.path.as_deref().and_then(named)
            {
                return refuse(what, format!("the text `{}` runs along", link.id));
            }
        }
        let sources = self
            .offsets
            .iter()
            .flat_map(|o| o.sources.iter().map(|(id, _)| id))
            .chain(self.freeform_offsets.iter().map(|o| &o.source))
            .chain(self.freeform_chain_offsets.iter().flat_map(|o| o.sources.iter().map(|(id, _)| id)));
        for source in sources {
            if let Some(what) = named(source) {
                return refuse(what, "another offset follows".to_string());
            }
        }
        Ok(())
    }
}
