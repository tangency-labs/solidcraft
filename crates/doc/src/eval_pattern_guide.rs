//! What a drag handle on a circular pattern's total angle, or on a Pattern on Path's spacing or
//! distance, moves on: the axis or the path as the pattern's build reads it ([`pattern_axis`],
//! [`pattern_course`]), so the handle stands where the copies do and stops where they must.

use solidcraft_sketch::PatternAlignment;

use super::*;

/// What a pattern's drag handle moves on.
#[derive(Clone, Debug, PartialEq)]
pub enum PatternGuide {
    /// The end of a circular pattern's total angle turns about its axis.
    Turn(PatternTurn),
    /// The copy a Pattern on Path's spacing or distance places slides along the path.
    Run(PatternRun),
}

/// The instances of a circular pattern round its axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PatternTurn {
    /// A point on the axis.
    pub origin: Vec3,
    /// The axis's direction (unit).
    pub axis: Vec3,
    /// How many instances there are, the original among them.
    pub count: usize,
    pub alignment: PatternAlignment,
    pub reversed: bool,
}

/// The arc a total angle covers, in radians about the axis from the original.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PatternArc {
    /// Where the instances start: the original, or with instances on both sides of it the last one
    /// the other way.
    pub start: f64,
    /// Where they end; a whole turn on from the start for a total of a whole turn.
    pub end: f64,
    /// The total angle for each radian `end` stands from the original: how much the total grows as
    /// `end` moves on. A whole turn with instances on both sides ends on the first of them, further
    /// on than the last one, so its share is smaller than that of a total just short of it.
    pub per_end: f64,
}

impl PatternTurn {
    /// The arc of the total angle `total` (radians); `None` for a pattern of one instance, which
    /// has no arc.
    #[must_use]
    pub fn arc(&self, total: f64) -> Option<PatternArc> {
        let heading = if self.alignment.multiplier(1, self.reversed) < 0.0 { -1.0 } else { 1.0 };
        let steps = (0..self.count).map(|i| self.alignment.multiplier(i, self.reversed) * heading);
        let (behind, ahead) = steps.fold((0.0_f64, 0.0_f64), |(behind, ahead), m| (behind.max(-m), ahead.max(m)));
        if !(ahead > 0.0 && total.is_finite()) {
            return None;
        }
        let start = -heading * behind * circular_step(total, self.count);
        let end = start + heading * total;
        // A total of nothing ends on the original.
        let per_end = Some(total / end).filter(|share| share.is_finite()).unwrap_or(heading * (ahead + behind) / ahead);
        Some(PatternArc { start, end, per_end })
    }
}

/// Where the copy that a Pattern on Path's spacing (the second one) or distance (the last one)
/// places can start.
#[derive(Clone, Debug, PartialEq)]
pub struct PatternRun {
    /// Each value of the spacing or distance (mm, rising) with the point it puts that copy's start
    /// at. The path runs straight enough from one to the next to read the values between.
    pub points: Vec<(f64, Vec3)>,
    /// How far on the points come round again, on a closed path.
    pub lap: Option<f64>,
}

/// How many even steps a run is read in, beside the ends of the path's curves.
const RUN_STEPS: usize = 192;
/// In how many steps a curve that bends is read, on a path of at most [`RUN_CURVES`] curves.
const BEND_STEPS: usize = 8;
const RUN_CURVES: usize = 64;

/// What the drag handle of a pattern's total angle, or of its spacing or distance along a path,
/// moves on, in the frame of `component`. `None` where such a value has no effect or is worked out
/// by the pattern: a pattern of one instance, even spacing, and a distance measured straight, which
/// more than two copies share out in straight lines. The arguments are
/// [`pattern_marker_info_within`]'s.
#[allow(clippy::too_many_arguments)]
pub fn pattern_guide_within(
    doc: &Document,
    st: &ModelState,
    component: u64,
    pattern: &PatternKind,
    features: &[FeatureId],
    bodies: &[crate::BodyName],
    placements: &[Vec<u64>],
    copier: Option<usize>,
) -> Result<Option<PatternGuide>> {
    let vals = doc.evaluation_values();
    match pattern {
        // Components that follow another pattern have its count and spacing: no value here to pull.
        PatternKind::Rectangular { .. } | PatternKind::Follow { .. } => Ok(None),
        PatternKind::Circular { count, alignment, reversed, .. } => {
            let count = pattern_count(&vals, count)?;
            if count < 2 {
                return Ok(None);
            }
            let (origin, axis) = pattern_axis(doc, &vals, st, component, pattern)?;
            let turn = |axis| PatternGuide::Turn(PatternTurn { origin, axis, count, alignment: *alignment, reversed: *reversed });
            Ok(cad_geom::vector::unit(axis.into()).map(|axis| turn(axis.into())))
        }
        PatternKind::Path { count, extent, even_spacing, straight_spacing, .. } => {
            let count = pattern_count(&vals, count)?;
            if count < 2 || *even_spacing || (*straight_spacing && *extent && count > 2) {
                return Ok(None);
            }
            let path_names = pattern_path_names(copier.and_then(|i| doc.features.get(i)), pattern);
            let sources = PatternSources { features, bodies, placements, seed: None, path_names, copier, closed_path: None };
            let course = pattern_course(doc, &vals, st, component, pattern, &sources)?;
            // Along the path every copy keeps its share of the length left; a straight line's is
            // not known before the copies are placed.
            let shares = if *extent || *straight_spacing { 1.0 } else { (count - 1) as f64 };
            Ok(course.run(shares, *straight_spacing).map(PatternGuide::Run))
        }
    }
}

impl PatternCourse {
    /// The run of a copy's start along the path, for a value that goes `shares` times into the
    /// length the copies take; `straight` for one measured in a straight line from the original.
    fn run(&self, shares: f64, straight: bool) -> Option<PatternRun> {
        let (total, from) = (self.total, self.from);
        if !(total > 1e-9 && total.is_finite() && from.is_finite()) {
            return None;
        }
        let (lo, hi) = if self.closed {
            (-total, total)
        } else if self.measured {
            // The copies carry on straight past the path's ends: as far again as it is long.
            (-(from + total), 2.0 * total - from)
        } else {
            (-from / shares, (total - from) / shares)
        };
        let lo = if straight { 0.0 } else { lo };
        let mut starts = Vec::with_capacity(self.segs.len());
        let mut joints = vec![lo, 0.0, hi];
        let laps: &[f64] = if self.closed { &[-1.0, 0.0, 1.0] } else { &[0.0] };
        let mut reached = 0.0;
        for seg in &self.segs {
            starts.push(reached);
            let length = seg_len(seg);
            let bends = self.segs.len() <= RUN_CURVES && !matches!(seg, kernel::PathSeg::Line { .. });
            let steps = if bends { BEND_STEPS } else { 1 };
            for k in 1..=steps {
                let at = reached + length * k as f64 / steps as f64;
                joints.extend(laps.iter().map(|lap| at - from + lap * total));
            }
            reached += length;
        }
        joints.extend(laps.iter().map(|lap| lap * total - from));
        joints.extend((1..RUN_STEPS).map(|k| lo + (hi - lo) * k as f64 / RUN_STEPS as f64));
        joints.retain(|v| v.is_finite() && (lo..=hi).contains(v));
        joints.sort_by(f64::total_cmp);
        joints.dedup_by(|b, a| *b - *a < 1e-9);
        let ends = (path_tangent(&self.segs, 0.0), path_tangent(&self.segs, total));
        let point = |v: f64| self.point(&starts, ends, from + v);
        let mut points: Vec<(f64, Vec3)> = Vec::with_capacity(joints.len());
        if straight {
            // The next copy starts where the path first comes the spacing away, so the values end
            // where the path turns back.
            let original = point(0.0)?;
            for at in joints.into_iter().filter_map(point) {
                let away = original.dist(at);
                match points.last() {
                    Some((last, _)) if away <= *last => break,
                    _ => points.push((away, at)),
                }
            }
        } else {
            points.extend(joints.into_iter().filter_map(|v| Some((v, point(v)?))));
        }
        (points.len() > 1).then_some(PatternRun { points, lap: (self.closed && !straight).then_some(total) })
    }

    /// [`PatternCourse::place`]'s point, for many of them: `starts` is where along the path each
    /// curve starts, and `ends` the path's directions at its two ends.
    fn point(&self, starts: &[f64], ends: (Vec3, Vec3), d: f64) -> Option<Vec3> {
        let d = self.station(d);
        let on = d.clamp(0.0, self.total);
        let i = starts.partition_point(|start| *start <= on).checked_sub(1)?;
        let (seg, start) = (self.segs.get(i)?, starts.get(i)?);
        let (at, _) = seg_at(seg, (on - start).min(seg_len(seg)));
        let past = if self.measured && !self.closed { d - on } else { 0.0 };
        let at = at + if past < 0.0 { ends.0 } else { ends.1 } * past;
        at.is_finite().then_some(at)
    }
}
