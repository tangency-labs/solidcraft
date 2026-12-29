//! What is told of a part by formula from its faces: which points lie deep in it, and how much of a
//! bead's ends lies out of sight in it. The kernel was asked point by point, and cut away what need
//! not have been sewn (W205). And the bead in cells, for telling that it is clear of a part.

use std::ops::Range;

use cad_geom::Aabb3;
use cad_geom::about_line::{lean, off_line, same_line};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, PointClass};

use crate::section::{Section, Tracer};
use crate::surf::Surf;
use crate::{COARSE, Cover, ON_BOUND, Place, SHORT, SNAP, UNDER, read_place};

/// The most (mm) between two points round a section.
const STEP: f64 = 0.25;
/// How deep a bead may dip under a part's skin and still be clear of the part, as a share of its
/// smaller leg: a layer twice that all along one side of a fillet is a hundredth of its volume, from
/// which a part is cut out of a bead (the weld builder's `INSIDE_SHARE`).
const SLACK: f64 = 0.0025;
/// Two planes whose normals are nearer than this (one less their cosine) lie alike.
const ALIKE: f64 = 1e-12;

/// How deep (mm) a bead whose smaller leg is `leg` may dip under a part's skin and be clear of it.
pub fn slack(leg: f64) -> f64 {
    UNDER.min(SLACK * leg)
}

/// Points on from `from` to `to`, that one included, no further apart than [`STEP`].
fn walk(from: Vec3, to: Vec3, out: &mut Vec<Vec3>) {
    let steps = ((to - from).len() / STEP).ceil().clamp(1.0, 4096.0) as usize;
    steps_on(from, to, steps, out);
}

fn steps_on(from: Vec3, to: Vec3, steps: usize, out: &mut Vec<Vec3>) {
    out.extend((1..=steps).map(|k| from + (to - from) * (k as f64 / steps as f64)));
}

/// Whether `a` and `b` are one surface with its material on the same side.
pub(crate) fn alike(a: &Surf, b: &Surf) -> bool {
    match (*a, *b) {
        (Surf::Plane { normal: n, .. }, Surf::Plane { point, normal: m }) => 1.0 - lean(n, m) < ALIKE && a.off(point).abs() <= ON_BOUND,
        (Surf::Cylinder { origin: p, axis: u, radius: r, out: s }, Surf::Cylinder { origin: q, axis: v, radius: w, out: o }) => {
            same_line((p, u), (q, v), 1e-9, ON_BOUND) && (r - w).abs() <= ON_BOUND && s == o
        }
        (Surf::Round { form, out: s }, Surf::Round { form: other, out: o }) => form.same(&other, ON_BOUND) && s == o,
        _ => false,
    }
}

impl Cover {
    /// Whether a bead cut off at the cutter has nothing left in the part itself: the closed part has
    /// no face of its own, and lacks only faces of the hollow (its cylinders, and the flats that run
    /// on from them). A bar put in for a part that would not close (see `closed`) lacks any other
    /// face the part has, and does not tell.
    pub(crate) fn fills(&self) -> bool {
        let Ok(skin) = self.skin() else { return true };
        if skin.same_shape(&self.body) {
            return true;
        }
        let (own, made) = (&self.place().surfs, &self.cutter_place().surfs);
        let among = |s: &Surf, others: &[Option<Surf>]| others.iter().flatten().any(|o| alike(s, o));
        if !made.iter().all(|s| s.is_some_and(|s| among(&s, own))) {
            return false;
        }
        let lost: Vec<Option<Surf>> = own.iter().copied().filter(|s| !s.is_some_and(|s| among(&s, made))).collect();
        let hollow = |s: &Surf| matches!(s, Surf::Cylinder { out, .. } if *out < 0.0);
        let runs_on = |flat: &Surf| {
            lost.iter().flatten().any(|s| match *s {
                Surf::Cylinder { origin, radius, out, .. } => out < 0.0 && (flat.off(origin).abs() - radius).abs() <= ON_BOUND,
                Surf::Plane { .. } | Surf::Round { .. } => false,
            })
        };
        lost.iter().all(|s| s.is_some_and(|s| hollow(&s) || (matches!(s, Surf::Plane { .. }) && runs_on(&s))))
    }

    /// The part as what cuts a bead off: with its hollow closed, or as it is where that failed.
    fn cutter(&self) -> &Body {
        self.skin().as_ref().unwrap_or(&self.body)
    }

    /// The faces of [`Cover::cutter`] as read: the part's own where it had no hollow to close.
    fn cutter_place(&self) -> &Place {
        match self.skin() {
            Ok(skin) if !skin.same_shape(&self.body) => self.skin_place.get_or_init(|| read_place(skin)),
            _ => self.place(),
        }
    }

    /// The surfaces of the cutter's faces that may come within `reach` of the box of `points`, by the
    /// kernel's own boxes of them, so that a face between two of the points is among them. `None`
    /// where one of them is neither a plane nor a cylinder, or the kernel gives no boxes.
    fn faces_by(&self, points: &[Vec3], reach: f64) -> Option<Vec<Surf>> {
        let surfs = &self.cutter_place().surfs;
        let boxes = self.skin_boxes.get_or_init(|| self.cutter().face_boxes()).as_ref()?;
        if boxes.len() != surfs.len() {
            return None;
        }
        let around = points.iter().copied().collect::<Aabb3>().inflated(reach);
        surfs.iter().zip(boxes).filter(|(_, b)| b.meets(&around)).map(|(surf, _)| *surf).collect()
    }

    /// For each of `points` whether it lies in the cutter deeper than [`UNDER`]; `None` where only
    /// the kernel can tell. Two points with none of the faces near them between them are both in it
    /// or both out, so the kernel is asked about one (a call with many points was 15 ms and
    /// a fifth of the cutting's time, one with one point 1.2 ms: run 13 on Test_Frame).
    pub(crate) fn deep(&self, points: &[Vec3]) -> Vec<Option<bool>> {
        let Some(near) = self.faces_by(points, 2.0 * UNDER) else { return vec![None; points.len()] };
        let under = |p: Vec3| near.iter().all(|s| s.off(p) < -UNDER);
        let Some(first) = points.iter().copied().find(|p| under(*p)) else { return vec![None; points.len()] };
        let Some(inside) = self.has(first) else { return vec![None; points.len()] };
        // planes and outsides hold the way from one point under them to the next; a hollow may lie
        // across it
        let beside = |p: Vec3| {
            near.iter().all(|s| match *s {
                Surf::Cylinder { origin, axis, radius, out } if out < 0.0 => {
                    Vec3::ZERO.dist_to_segment(off_line(p, origin, axis), off_line(first, origin, axis)) > radius
                }
                _ => true,
            })
        };
        points.iter().map(|p| (under(*p) && beside(*p)).then_some(inside)).collect()
    }

    /// Whether the kernel has `p`, a point off every face, in the cutter.
    fn has(&self, p: Vec3) -> Option<bool> {
        self.cutter().classify_points(&[p]).ok()?.first().map(|class| *class == PointClass::Inside)
    }

    /// Whether all of a bead between the sections with the points `points` lies in the cutter: each
    /// deeper than two sections are apart, so that what lies between them is too, but for a face a
    /// leg lies in (`flats`, the planes of the legs): a bead laid on it is on the one side of it. By
    /// formula alone, unless `ask`ed for sure: one question to the kernel.
    fn buries(&self, points: &[Vec3], flats: &[Surf], ask: bool) -> bool {
        // (no hollow is closed for a bead that is nowhere near)
        if !self.hull().is_some_and(|hull| points.iter().all(|p| hull.holds(*p))) {
            return false;
        }
        let Some(near) = self.faces_by(points, COARSE) else { return false };
        let holds = |s: &Surf| match *s {
            Surf::Cylinder { out, .. } if out < 0.0 => false,
            Surf::Round { .. } => false,
            Surf::Plane { normal, .. } => {
                let laid = |flat: &Surf| match *flat {
                    Surf::Plane { point, normal: n } => 1.0 - lean(n, normal).abs() < ALIKE && s.off(point).abs() <= ON_BOUND,
                    Surf::Cylinder { .. } | Surf::Round { .. } => false,
                };
                let most = if flats.iter().any(laid) { ON_BOUND } else { -COARSE };
                points.iter().all(|p| s.off(*p) <= most)
            }
            Surf::Cylinder { .. } => points.iter().all(|p| s.off(*p) <= -COARSE),
        };
        if !near.iter().all(holds) {
            return false;
        }
        let under = |p: &&Vec3| near.iter().all(|s| s.off(**p) < -UNDER);
        !ask || points.iter().find(under).and_then(|p| self.has(*p)).unwrap_or(false)
    }
}

impl Section {
    /// Points round the section: along its legs, on their own faces, and across the bead's face.
    pub(crate) fn outline(&self, tracer: &Tracer<'_>) -> Vec<Vec3> {
        let mut out = vec![self.r];
        for (part, leg) in [(&tracer.wall, &self.wall), (tracer.seat_of(self.on), &self.seat)] {
            for (ends, face) in leg.pts.windows(2).zip(&leg.faces) {
                let first = out.len();
                walk(ends[0], ends[1], &mut out);
                if let Some(surf) = part.face(*face).surf {
                    out.iter_mut().skip(first).for_each(|p| *p = surf.onto(*p));
                }
            }
        }
        for ends in self.face.windows(2) {
            walk(ends[0], ends[1], &mut out);
        }
        out
    }

    /// Points round the section, on from its root: up the wall leg, across the face and back along the
    /// seat leg, each leg's pieces in `steps`, on their own faces.
    fn round(&self, tracer: &Tracer<'_>, steps: usize) -> Vec<Vec3> {
        let along = |part: &crate::stock::Part<'_>, leg: &crate::section::Leg| {
            let mut out: Vec<Vec3> = Vec::new();
            for (ends, face) in leg.pts.windows(2).zip(&leg.faces) {
                let first = out.len();
                steps_on(ends[0], ends[1], steps, &mut out);
                if let Some(surf) = part.face(*face).surf {
                    out.iter_mut().skip(first).for_each(|p| *p = surf.onto(*p));
                }
            }
            out
        };
        let mut out = vec![self.r];
        out.extend(along(&tracer.wall, &self.wall));
        out.extend(self.face.iter().skip(1).copied());
        out.extend(along(tracer.seat_of(self.on), &self.seat).into_iter().rev().skip(1));
        out
    }

    /// The planes the section's legs lie in.
    fn flats(&self, tracer: &Tracer<'_>) -> Vec<Surf> {
        let on = |part: &crate::stock::Part<'_>, faces: &[usize]| -> Vec<Surf> {
            faces.iter().filter_map(|f| part.face(*f).surf).filter(|s| matches!(s, Surf::Plane { .. })).collect()
        };
        let mut out = on(&tracer.wall, &self.wall.faces);
        out.extend(on(tracer.seat_of(self.on), &self.seat.faces));
        out
    }
}

/// The sections of `span` (with their `outlines`) a bead is sewn along: without those at its two ends
/// that lie deep in one of `others`, but for the innermost of them, which its flat end is made on.
/// The cut takes that stretch away whole, and its time goes by the piece: on Test_Frame's upper
/// joint 4 of the 20 beads that were cut lost more than half of what was sewn (run 13). Of a bead
/// that lies in them all along, two sections.
// shortcut: only at the ends, and not on a root that closes; a middle stretch left out would make two
// beads of one before the cut tells which pieces are the bead's.
pub(crate) fn in_sight(tracer: &Tracer<'_>, span: &[Section], outlines: &[Vec<Vec3>], others: &[&Cover]) -> Range<usize> {
    let all = 0..span.len();
    let (mut from, mut to) = (0, span.len());
    for cover in others {
        let buried = |k: usize| span.get(k).zip(outlines.get(k)).is_some_and(|(s, points)| cover.buries(points, &s.flats(tracer), false));
        // (section by section, then all of them at once: a face of the part may lie between two)
        let together = |run: Range<usize>| {
            let points: Vec<Vec3> = outlines.iter().take(run.end).skip(run.start).flatten().copied().collect();
            let flats = |k: usize| span.get(k).map(|s| s.flats(tracer)).unwrap_or_default();
            // (planes both ends of the run have their legs in)
            let shared: Vec<Surf> = flats(run.start).into_iter().filter(|f| flats(run.end - 1).contains(f)).collect();
            cover.buries(&points, &shared, true)
        };
        let head = all.clone().take_while(|k| buried(*k)).count();
        if head > from + 1 && together(0..head) {
            from = head - 1;
        }
        let tail = all.clone().rev().take_while(|k| buried(*k)).count();
        if tail > 1 && span.len() - tail + 1 < to && together(span.len() - tail..span.len()) {
            to = span.len() - tail + 1;
        }
    }
    // (a shaped end is fitted from its tip: whole, or not at all)
    if span.get(from).is_some_and(|s| s.shaped.is_some()) {
        from = 0;
    }
    if to.checked_sub(1).and_then(|k| span.get(k)).is_some_and(|s| s.shaped.is_some()) {
        to = span.len();
    }
    let long = |run: Range<usize>| -> f64 { span.get(run).map_or(0.0, |s| s.windows(2).map(|w| (w[1].r - w[0].r).len()).sum()) };
    if from + 1 < to && long(from..to) > SHORT {
        return from..to;
    }
    let pairs = (0..span.len().saturating_sub(1)).filter(|&k| {
        span.get(k).zip(span.get(k + 1)).is_some_and(|(p, q)| p.sig() == q.sig() && p.shaped.is_none()) && long(k..k + 2) > SHORT
    });
    pairs.map(|k| k..k + 2).next().unwrap_or(all)
}

/// The bead along `span` in cells, each the corners of a piece of it: the triangle from the middle of
/// its face to two neighbouring points round it, from one section to the next. All of the bead lies in
/// them but for a dip of at most `slack`; so where every cell has all of a part behind one plane, no
/// part of it is in the bead, however thin: a sheet between two sections has them on either side.
/// `None` where the bead bows out further than that between two sections or may, in a shaped end, or its
/// sections do not match.
pub(crate) fn cells(tracer: &Tracer<'_>, span: &[Section], slack: f64) -> Option<Vec<Vec<Vec3>>> {
    let steps = (tracer.legs[0].max(tracer.legs[1]) / STEP).ceil().clamp(1.0, 256.0) as usize;
    let rounds: Vec<Vec<Vec3>> = span.iter().map(|s| s.round(tracer, steps)).collect();
    // (the middle of the face, as `Section::probes` has it)
    let middle = |s: &Section| s.probes()[5];
    let mut out = Vec::new();
    for (ends, points) in span.windows(2).zip(rounds.windows(2)) {
        let ([s, t], [a, b]) = (ends, points) else { return None };
        if (t.r - s.r).len() <= SNAP && a.len() != b.len() {
            // the two sides of one change of the faces under the legs
            continue;
        }
        if a.len() != b.len() || s.face.len() != t.face.len() {
            return None;
        }
        // (a shaped end's legs change along it on a curve of their own, which nothing here bounds)
        if s.shaped.is_some() || t.shaped.is_some() {
            return None;
        }
        let far = a.iter().zip(b).map(|(p, q)| (*q - *p).len()).fold(0.0, f64::max);
        // (an arc bows an eighth of its chord times its turn off it)
        if far * (t.tan - s.tan).len() / 8.0 > slack {
            return None;
        }
        let (m, n) = (middle(s), middle(t));
        let next = |points: &[Vec3], k: usize| points.get(k + 1).or(points.first()).copied();
        for (k, (p, q)) in a.iter().zip(b).enumerate() {
            out.push(vec![m, *p, next(a, k)?, n, *q, next(b, k)?]);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::BoolOp;

    /// A 40 mm block with a round notch (r 12) along y in its top: what formula tells of a point is
    /// what the kernel does, on both sides of the notch and past a hollow's faces.
    #[test]
    fn deep_points_are_told_as_the_kernel_tells_them_w205() {
        let block = solidcraft_kernel::box_solid(Vec3::new(-20.0, -20.0, -40.0), Vec3::new(20.0, 20.0, 0.0)).unwrap();
        let round = solidcraft_kernel::cylinder(Vec3::new(0.0, -30.0, 0.0), Vec3::Y, 12.0, 60.0).unwrap();
        let notched = solidcraft_kernel::boolean(&block, &round, BoolOp::Cut).unwrap().unwrap();
        let rod = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, -40.0), Vec3::Z, 15.0, 40.0).unwrap();
        for (part, told_all) in [(&block, true), (&rod, true), (&notched, false)] {
            let cover = Cover::new(part);
            let grid: Vec<Vec3> = (0..9)
                .flat_map(|i| (0..9).map(move |k| Vec3::new(-21.0 + 5.25 * f64::from(i), 1.3, -41.0 + 5.25 * f64::from(k))))
                .collect();
            let told = cover.deep(&grid);
            let classes = part.classify_points(&grid).unwrap();
            let on = part.points_within_faces(&grid, UNDER).unwrap();
            for (((p, told), class), on) in grid.iter().zip(&told).zip(classes).zip(on) {
                let kernel = class == PointClass::Inside && !on;
                assert!(told.is_none_or(|t| t == kernel), "{p:?}: {told:?}, the kernel {kernel}");
            }
            // (no hollow between two points: every one deep in it is told)
            let deep = |p: &Vec3| part.classify_point(*p).unwrap() == PointClass::Inside && !part.points_within_faces(&[*p], UNDER).unwrap()[0];
            let missed = grid.iter().zip(&told).filter(|(p, told)| told.is_none() && deep(p)).count();
            assert!(!told_all || missed == 0, "{missed} left for the kernel");
        }
        // beside the notch and under it, 4 and 8 mm from the nearest face
        let cover = Cover::new(&notched);
        assert_eq!(cover.deep(&[Vec3::new(16.0, 0.0, -4.0), Vec3::new(0.0, 0.0, -20.0)]), [Some(true); 2]);
        // in the notch's hollow the formula does not say
        assert_eq!(cover.deep(&[Vec3::new(0.0, 0.0, -20.0), Vec3::new(0.0, 0.0, -5.0)]), [Some(true), None]);
    }
}
