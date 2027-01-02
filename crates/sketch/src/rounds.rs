//! Rounded corners that change: another radius, or another shape at the same radius. The round grows
//! or shrinks in its corner, and the lines beside it stay on their supports. And chamfered corners
//! that a line beside them gets too short for.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::lead_in::{LEAD_IN, LeadIn};
use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::shape::intersect_infinite_lines;
use crate::{ConstraintKind, CurveKind, Sketch, SketchError};

/// A radius this close (mm) to its dimension is there already.
const SAME_RADIUS: f64 = 1e-9;

/// How many radii the centre of a rounded corner may be from the point where its two lines meet for
/// the arc to be scaled about that point: lines at 29 degrees or more. The arc's centre moves by as
/// many times the change of the radius. The round end of a tab whose sides are nearly parallel would
/// slide far along it, the lines meeting far away.
const CORNER_REACH: f64 = 4.0;

/// The corner of two lines that a curve rounds.
struct RoundedCorner {
    /// Where the lines meet.
    at: Vec2,
    /// The centre of the arc, or of the one a lead-in round touches.
    centre: Vec2,
    /// The round's own points, the corner aside: scaled about it they are the round of another radius.
    points: Vec<usize>,
    lines: [usize; 2],
}

/// The shape a corner of two lines is rounded with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoundShape {
    /// An arc, tangent to both lines.
    Arc,
    /// The curvature-continuous round that touches that arc in its middle and starts `reach` times
    /// as far from the corner ([`cad_geom::lead_in`]).
    LeadIn {
        /// Above 1.
        reach: f64,
    },
}

/// Why a round does not take another shape ([`Sketch::set_round_shape`]).
#[derive(Clone, Debug, PartialEq)]
pub enum RoundRefusal {
    /// The curve does not round the corner of two lines, tangent to both at its ends.
    NoCorner,
    /// The round would take `needs` of a line that has `room` up to the corner, and has to leave a
    /// part of it.
    NoRoom {
        /// How far from the corner it would start.
        needs: f64,
        /// How far from the corner the line's other end is.
        room: f64,
    },
    /// Point `.0` would have to move and is held.
    Held(String),
    /// Constraint `.0` holds the round by something the other shape does not have.
    Constraint(String),
    /// The curve `.0` belongs to a pattern or an offset, which makes its copies of one shape.
    Copied(String),
    /// The arc's centre belongs to something else too.
    CentreShared,
    /// The point `.0`, which only the old shape has, is an end of something else too.
    Shared(String),
    /// The sketch takes no more geometry.
    Sketch(SketchError),
}

impl From<SketchError> for RoundRefusal {
    fn from(e: SketchError) -> Self {
        RoundRefusal::Sketch(e)
    }
}

/// A rounded corner asked for a larger radius than the lines beside it have room for.
#[derive(Clone, Debug, PartialEq)]
pub struct TightRound {
    /// The arc of the corner.
    pub arc: String,
    /// The radius it is asked for.
    pub radius: f64,
    /// The radius at which a line beside it has no length left.
    pub largest: f64,
}

/// The length (mm) under which a line beside a chamfer counts as used up: well over the rounding of
/// a solve. One limit for before and after an edit, so that several small edits can't get past it.
const LINE_USED_UP: f64 = 1e-5;

/// A line beside a chamfer that is too short for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsedUpLine {
    /// The chamfer's line.
    pub chamfer: String,
    /// The line beside it: the chamfer takes all of it, or ends past its far end.
    pub line: String,
}

/// One side of a chamfer of two lines: curves and points by index.
struct ChamferSide {
    chamfer: usize,
    line: usize,
    /// The sharp corner where the two lines' extensions meet.
    corner: usize,
    /// Where the chamfer meets the line, and the line's other end.
    cut: usize,
    far: usize,
}

impl Sketch {
    /// The chamfer that a value edit from this solved sketch to the solved `after` left no room for:
    /// a line beside it had a length and now has none, or runs back from the chamfer's end. Such a
    /// chamfer still meets its dimensions, so the solve alone doesn't tell.
    pub fn chamfer_without_room(&self, after: &Sketch) -> Option<UsedUpLine> {
        // How far the line runs on from the chamfer, away from the corner.
        let left = |sk: &Sketch, side: &ChamferSide| {
            let place = |p: usize| sk.points.get(p).filter(|q| self.points.get(p).is_some_and(|was| was.id == q.id)).map(|q| q.pos);
            let (corner, cut, far) = (place(side.corner)?, place(side.cut)?, place(side.far)?);
            cad_geom::sketch::room_past_cut(corner, cut, far)
        };
        let tight = self
            .chamfer_sides()
            .into_iter()
            .find(|side| left(self, side).is_some_and(|was| was >= LINE_USED_UP) && left(after, side).is_some_and(|now| now < LINE_USED_UP))?;
        Some(UsedUpLine { chamfer: self.curves.get(tight.chamfer)?.id.clone(), line: self.curves.get(tight.line)?.id.clone() })
    }

    /// The sides of the sketch's chamfers of two lines: a line from one of them to the other, and a
    /// driving distance to one of its ends from the corner that both are held on.
    fn chamfer_sides(&self) -> Vec<ChamferSide> {
        let driving = || self.constraints.iter().filter(|c| !c.driven).map(|c| &c.kind);
        let held: BTreeSet<(usize, usize)> =
            driving().filter_map(|k| if let ConstraintKind::PointOnCurve { p, c } = k { Some((*p, *c)) } else { None }).collect();
        if held.is_empty() {
            return Vec::new();
        }
        // The lines that end at each point, each with its other end.
        let mut lines: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for line in 0..self.curves.len() {
            if let Some((a, b)) = self.line_points(line) {
                lines.entry(a).or_default().push((line, b));
                lines.entry(b).or_default().push((line, a));
            }
        }
        let ending_at = |p: usize| lines.get(&p).into_iter().flatten().copied();
        let beside = |corner: usize, cut: usize| ending_at(cut).find(|(line, _)| held.contains(&(corner, *line)));
        let mut sides = Vec::new();
        for kind in driving() {
            let ConstraintKind::Distance { p, q, .. } = *kind else { continue };
            for (corner, cut) in [(p, q), (q, p)] {
                let Some((line, far)) = beside(corner, cut) else { continue };
                for (chamfer, other_cut) in ending_at(cut).filter(|(l, _)| *l != line && !held.contains(&(corner, *l))) {
                    if let Some((other, other_far)) = beside(corner, other_cut).filter(|(l, _)| *l != line) {
                        sides.push(ChamferSide { chamfer, line, corner, cut, far });
                        sides.push(ChamferSide { chamfer, line: other, corner, cut: other_cut, far: other_far });
                    }
                }
            }
        }
        sides
    }

    /// The rounded corner that has no room for the radius `asked` gives it, the lines of this solved
    /// sketch staying where they are. `asked` is the same sketch with new dimension values. `None`
    /// when every corner has room, or when the corners that change do not all grow to one radius:
    /// there is no single largest one then.
    ///
    /// An arc tangent to two lines scales about the point where they meet, so each end of a line
    /// moves along it in proportion to the radius: the length left is linear in the radius.
    pub fn round_without_room(&self, asked: &Sketch) -> Option<TightRound> {
        // Per line end at a growing arc: the arc, the point its lines meet at and its radius.
        let mut ends: BTreeMap<usize, (usize, Vec2, f64)> = BTreeMap::new();
        let mut lines = std::collections::BTreeSet::new();
        let mut radius: Option<f64> = None;
        for (arc, wanted) in asked.dimensioned_radii() {
            let Some(CurveKind::Arc { a, b, .. }) = self.curves.get(arc).map(|x| x.kind.clone()) else { continue };
            let Some(now) = self.radius(arc).filter(|r| *r > SAME_RADIUS) else { continue };
            if (wanted - now).abs() <= SAME_RADIUS {
                continue;
            }
            let (Some(first), Some(second)) = (self.tangent_line_at(arc, a), self.tangent_line_at(arc, b)) else { continue };
            let Some(corner) = self.lines_corner(first, second) else { continue };
            if wanted < now || radius.is_some_and(|r| (r - wanted).abs() > SAME_RADIUS) {
                return None;
            }
            radius = Some(wanted);
            for p in [a, b] {
                ends.insert(p, (arc, corner, now));
            }
            lines.extend([first, second]);
        }
        let radius = radius?;
        let mut tight: Option<(usize, f64)> = None;
        for line in lines {
            let (a, b) = self.line_points(line)?;
            let rounds = [a, b].map(|p| ends.get(&p));
            let Some(&(arc, ..)) = rounds.into_iter().flatten().next() else { continue };
            let line = [self.point(a)?, self.point(b)?];
            let limit = cad_geom::sketch::radius_using_up_line(line, rounds.map(|r| r.map(|&(_, corner, now)| (corner, now))));
            if let Some(limit) = limit.filter(|l| *l < radius && tight.is_none_or(|(_, least)| *l < least)) {
                tight = Some((arc, limit));
            }
        }
        let (arc, largest) = tight?;
        Some(TightRound { arc: self.curves.get(arc)?.id.clone(), radius, largest })
    }

    /// Puts each arc that rounds the corner of two lines, tangent to both at its ends, at the radius
    /// its dimension gives (its own, or through Equal constraints), and the ends of the two lines
    /// with it: the arc is scaled about the point where the lines meet, so the lines only get longer
    /// or shorter. So is a lead-in round. An arc more than [`CORNER_REACH`] radii from that point is left as it is.
    /// Returns whether any arc changed. Where a line has no room for the new arc, or a
    /// point that would move is held, nothing does and the answer is `false`.
    ///
    /// Other constraints are not looked at: solve the sketch afterwards.
    pub fn fit_rounds_to_radii(&mut self) -> bool {
        let radii = self.dimensioned_radii();
        let locked = self.locked_points();
        let mut moved: BTreeMap<usize, Vec2> = BTreeMap::new();
        let mut lines = Vec::new();
        for (&round, &radius) in &radii {
            let Some(now) = self.round_radius(round) else { continue };
            if (radius - now).abs() <= SAME_RADIUS || now <= SAME_RADIUS {
                continue;
            }
            let Some(corner) = self.rounded_corner(round) else { continue };
            if corner.centre.dist(corner.at) > CORNER_REACH * now {
                continue;
            }
            for p in corner.points {
                let Some(at) = self.point(p) else { return false };
                let to = corner.at + (at - corner.at) * (radius / now);
                if locked.get(p) != Some(&false) || !to.is_finite() || moved.insert(p, to).is_some() {
                    return false;
                }
            }
            lines.extend(corner.lines);
        }
        let new = |p: usize| moved.get(&p).copied().or_else(|| self.point(p));
        let room = lines.iter().all(|&l| {
            let Some((a, b)) = self.line_points(l) else { return false };
            matches!((self.point(a), self.point(b), new(a), new(b)), (Some(a), Some(b), Some(na), Some(nb)) if (nb - na).dot(b - a) > 0.0)
        });
        if moved.is_empty() || !room {
            return false;
        }
        for (p, to) in moved {
            if let Some(point) = self.points.get_mut(p) {
                point.pos = to;
            }
        }
        true
    }

    /// The shape of the round `round` makes of the corner of two lines; `None` for a curve that does
    /// not round one. The mirror image of a round has the shape of that.
    pub fn round_shape(&self, round: usize) -> Option<RoundShape> {
        let source = self.round_source(round)?;
        let lead_in = self.curves.get(source)?.kind.lead_in();
        Some(lead_in.map_or(RoundShape::Arc, |points| RoundShape::LeadIn { reach: points.reach }))
    }

    /// Gives the round `round` of the corner of two lines another shape at the radius it has. It
    /// stays the same curve, so its dimension, a round equal to it and what is built from it keep it,
    /// and the two lines get longer or shorter to its new ends. The constraints that hold it are the
    /// new shape's: tangencies for an arc, the corner on both lines for a lead-in. What else the
    /// other shape has no place for is dropped if it only mirrors the round's own points; the ids of
    /// those are the answer. A round and its mirror images change together, whichever is named.
    ///
    /// Other constraints are not looked at: solve the sketch afterwards.
    ///
    /// # Errors
    /// Why not, the sketch left as it was.
    pub fn set_round_shape(&mut self, round: usize, shape: RoundShape) -> Result<Vec<String>, RoundRefusal> {
        if self.round_shape(round) == Some(shape) {
            return Ok(Vec::new());
        }
        let source = self.round_source(round).ok_or(RoundRefusal::NoCorner)?;
        // It and its images, each image with the one it mirrors and the line it does in.
        let mut group = vec![(source, None)];
        let mut next = 0;
        while let Some(&(of, _)) = group.get(next) {
            next += 1;
            for (image, line) in self.round_images(of) {
                if group.iter().all(|(seen, _)| *seen != image) {
                    group.push((image, Some((of, line))));
                }
            }
        }
        let mut sk = self.clone();
        // A symmetry between two of them is not something that is lost: they stay images.
        let points: std::collections::BTreeSet<usize> =
            group.iter().filter_map(|(c, _)| self.curves.get(*c)).flat_map(|c| c.kind.point_ids()).collect();
        let between = |k: &ConstraintKind| matches!(k, ConstraintKind::Symmetric { p, q, .. } if points.contains(p) && points.contains(q));
        let ties: std::collections::BTreeSet<String> = self.constraints.iter().filter(|k| between(&k.kind)).map(|k| k.id.clone()).collect();
        if shape == RoundShape::Arc {
            // Nor does it keep the corners, which an arc has none of.
            let corners: Vec<usize> = group.iter().filter_map(|(c, _)| Some(self.curves.get(*c)?.kind.lead_in()?.corner)).collect();
            sk.constraints.retain(|k| !matches!(k.kind, ConstraintKind::Symmetric { p, q, .. } if corners.contains(&p) && corners.contains(&q)));
        }
        let mut dropped = Vec::new();
        for (curve, via) in group {
            match via.filter(|_| sk.rounded_corner(curve).is_none()) {
                Some((of, line)) => dropped.extend(sk.reshape_image(curve, of, line)?),
                None => dropped.extend(sk.reshape_round(curve, shape)?),
            }
        }
        dropped.retain(|id| !ties.contains(id));
        *self = sk;
        Ok(dropped)
    }

    /// The round `round` is, or is the mirror image of: the one its lines hold.
    fn round_source(&self, round: usize) -> Option<usize> {
        let mut seen = vec![round];
        let mut next = 0;
        while let Some(&curve) = seen.get(next) {
            next += 1;
            if self.rounded_corner(curve).is_some() {
                return Some(curve);
            }
            for (image, _) in self.round_images(curve) {
                if !seen.contains(&image) {
                    seen.push(image);
                }
            }
        }
        None
    }

    /// The ends of an arc or a lead-in round and the point that shapes it between them, the arc's
    /// centre or the corner.
    fn round_points(&self, round: usize) -> Option<([usize; 2], usize)> {
        let kind = &self.curves.get(round)?.kind;
        if let CurveKind::Arc { c, a, b } = *kind {
            return Some(([a, b], c));
        }
        kind.lead_in().map(|points| (points.ends(), points.corner))
    }

    /// The points that symmetry about a line ties to `p`, each with that line.
    fn symmetric_to(&self, p: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.constraints.iter().filter_map(move |k| match k.kind {
            ConstraintKind::Symmetric { p: a, q: b, l } if a != b && !k.driven => {
                if a == p {
                    Some((b, l))
                } else {
                    (b == p).then_some((a, l))
                }
            }
            _ => None,
        })
    }

    /// The curves that are mirror images of arc or lead-in round `round`, point for point, each with
    /// the line they are mirrored in.
    fn round_images(&self, round: usize) -> Vec<(usize, usize)> {
        let Some(([a, b], shaped)) = self.round_points(round) else { return Vec::new() };
        let arc = |curve: usize| self.curves.get(curve).is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. }));
        let mut images = Vec::new();
        for (to, line) in self.symmetric_to(a) {
            let image = |p: usize| self.symmetric_to(p).find(|(_, l)| *l == line).map(|(q, _)| q);
            let (Some(other), Some(shapes)) = (image(b), image(shaped)) else { continue };
            images.extend(
                (0..self.curves.len())
                    .filter(|&c| c != round && arc(c) == arc(round))
                    .filter(|&c| self.round_points(c).is_some_and(|([p, q], s)| s == shapes && ([p, q] == [to, other] || [q, p] == [to, other])))
                    .map(|c| (c, line)),
            );
        }
        images
    }

    /// Where the mirror image of `p` in line `line` is.
    fn mirrored_in(&self, p: Vec2, line: usize) -> Option<Vec2> {
        let (a, b) = self.line_points(line)?;
        let (a, b) = (self.point(a)?, self.point(b)?);
        Some(crate::loci::reflected(p, a, cad_geom::sketch::line_direction(a, b)?))
    }

    /// Makes `image` the mirror image in `line` of the round `of` again, which has another shape now:
    /// the ids of the constraints that go with the points it no longer has.
    fn reshape_image(&mut self, image: usize, of: usize, line: usize) -> Result<Vec<String>, RoundRefusal> {
        let (ends, shaped) = self.round_points(of).ok_or(RoundRefusal::NoCorner)?;
        let own = self.lead_in_own_points();
        let was = self.curves.get(image).ok_or(RoundRefusal::NoCorner)?.kind.clone();
        let locked = self.locked_points();
        let seen = |sk: &Sketch, p: usize| sk.point(p).and_then(|at| sk.mirrored_in(at, line)).ok_or(RoundRefusal::NoCorner);
        let mut images = Vec::new();
        for end in ends {
            let q = self.symmetric_to(end).find(|(_, l)| *l == line).map(|(q, _)| q).ok_or(RoundRefusal::NoCorner)?;
            let at = seen(self, end)?;
            let point = self.points.get_mut(q).ok_or(RoundRefusal::NoCorner)?;
            if locked.get(q) != Some(&false) {
                return Err(RoundRefusal::Held(point.id.clone()));
            }
            point.pos = at;
            images.push(q);
        }
        let reach = self.curves.get(of).and_then(|c| c.kind.lead_in()).map(|points| points.reach);
        if let (Some(reach), Some(points)) = (reach, was.lead_in()) {
            self.free_to_move(&points.inner(), &locked)?;
            self.set_lead_in(image, &points, reach)?;
            return Ok(Vec::new());
        }
        // The other kind of round: its centre or corner is the image of that one's.
        let known = self.symmetric_to(shaped).find(|(_, l)| *l == line).map(|(q, _)| q);
        let shapes = match known {
            Some(q) => q,
            None => {
                let at = seen(self, shaped)?;
                let q = self.add_point(at, None)?;
                self.add_constraint(ConstraintKind::Symmetric { p: shaped, q, l: line }, None)?;
                q
            }
        };
        let [first, last] = images[..] else { return Err(RoundRefusal::NoCorner) };
        let (kind, gone) = match (reach, &was) {
            (Some(reach), CurveKind::Arc { c, a, b }) => (self.lead_in_kind(shapes, *a, *b, reach)?, vec![*c]),
            // Mirrored, an arc runs the other way round.
            (None, _) => {
                let points = was.lead_in().ok_or(RoundRefusal::NoCorner)?;
                let corner = own.contains(&points.corner).then_some(points.corner);
                (CurveKind::Arc { c: shapes, a: last, b: first }, points.inner().into_iter().chain(corner).collect())
            }
            _ => return Err(RoundRefusal::NoCorner),
        };
        self.change_round(image, kind);
        self.leave_centre(&was)?;
        self.unused(&gone)?;
        Ok(self.remove_round_points(&gone))
    }

    /// Gives the round `round` the curve `kind`, whose start and end keep the names they were drawn
    /// with when it is stored the other way round.
    fn change_round(&mut self, round: usize, kind: CurveKind) {
        if let Some(curve) = self.curves.get_mut(round) {
            curve.reversed ^= curve.kind.ends() != kind.ends();
            curve.kind = kind;
        }
    }

    /// Refuses to move `points` when the sketch holds one of them.
    fn free_to_move(&self, points: &[usize], locked: &[bool]) -> Result<(), RoundRefusal> {
        match points.iter().find(|&&p| locked.get(p) != Some(&false)) {
            Some(&p) => Err(RoundRefusal::Held(self.points.get(p).map(|point| point.id.clone()).unwrap_or_default())),
            None => Ok(()),
        }
    }

    /// Refuses to remove `points` while a curve is on one: it would go along.
    fn unused(&self, points: &[usize]) -> Result<(), RoundRefusal> {
        match points.iter().find(|&&p| self.curves.iter().any(|curve| curve.kind.uses(p))) {
            Some(&p) => Err(RoundRefusal::Shared(self.points.get(p).map(|point| point.id.clone()).unwrap_or_default())),
            None => Ok(()),
        }
    }

    /// Whether the centre of the arc `was`, which is no arc any more, can go: nothing else is drawn
    /// from it or held to it.
    fn leave_centre(&self, was: &CurveKind) -> Result<(), RoundRefusal> {
        let CurveKind::Arc { c, .. } = *was else { return Ok(()) };
        if c == 0 || self.curves.iter().any(|k| k.kind.uses(c)) || self.points.get(c).is_some_and(|p| p.fixed || p.exprs.is_some()) {
            return Err(RoundRefusal::CentreShared);
        }
        let mirrors = |k: &ConstraintKind| matches!(k, ConstraintKind::Symmetric { .. });
        match self.constraints.iter().find(|k| k.kind.refers_to_point(c) && !mirrors(&k.kind)) {
            Some(held) => Err(RoundRefusal::Constraint(held.id.clone())),
            None => Ok(()),
        }
    }

    /// [`Sketch::set_round_shape`], which a refusal may leave half done.
    fn reshape_round(&mut self, round: usize, shape: RoundShape) -> Result<Vec<String>, RoundRefusal> {
        let corner = self.rounded_corner(round).ok_or(RoundRefusal::NoCorner)?;
        let radius = self.round_radius(round).ok_or(RoundRefusal::NoCorner)?;
        let curve = self.curves.get(round).ok_or(RoundRefusal::NoCorner)?;
        let (id, kind) = (curve.id.clone(), curve.kind.clone());
        let patterned = self.patterns.iter().any(|p| p.entities.contains(&id) || p.instances.iter().any(|i| i.curves.contains(&id)));
        if patterned || self.offsets.iter().any(|o| o.sources.iter().any(|(s, _)| *s == id) || o.owns_output(&id)) {
            return Err(RoundRefusal::Copied(id));
        }
        let own = self.lead_in_own_points();
        let (a, b) = kind.ends().ok_or(RoundRefusal::NoCorner)?;
        let at = |sk: &Sketch, p: usize| sk.point(p).ok_or(RoundRefusal::NoCorner);
        let v = corner.at;
        let (pa, pb) = (at(self, a)?, at(self, b)?);
        // A lead-in starts `reach` times as far out as the arc.
        let start = match shape {
            RoundShape::Arc => LeadIn::at(v, pa, pb, LEAD_IN).ok_or(RoundRefusal::NoCorner)?.start(radius) / LEAD_IN,
            RoundShape::LeadIn { reach } => LeadIn::at(v, pa, pb, reach).ok_or(RoundRefusal::NoCorner)?.start(radius),
        };
        // The new ends, on the lines, each leaving a part of its line: the shorter one says what fits.
        let mut least = f64::INFINITY;
        for (end, now, line) in [(a, pa, corner.lines[0]), (b, pb, corner.lines[1])] {
            let (from, to) = self.line_points(line).ok_or(RoundRefusal::NoCorner)?;
            let far = at(self, if from == end { to } else { from })?;
            let room = far.dist(v);
            // The line has to run on from the round, away from the corner.
            if room <= now.dist(v) || room <= far.dist(now) {
                return Err(RoundRefusal::NoCorner);
            }
            least = least.min(room);
        }
        if start + crate::ENDPOINT_JOIN_TOL >= least {
            return Err(RoundRefusal::NoRoom { needs: start, room: least });
        }
        let locked = self.locked_points();
        self.free_to_move(&[a, b], &locked)?;
        for (end, now) in [(a, pa), (b, pb)] {
            if let Some(point) = self.points.get_mut(end) {
                point.pos = v + (now - v) * (start / now.dist(v));
            }
        }
        let dropped = match shape {
            RoundShape::Arc => self.lead_in_to_arc(round, &corner, [a, b], &own)?,
            RoundShape::LeadIn { reach } => match kind {
                CurveKind::Arc { c, .. } => self.arc_to_lead_in(round, &corner, [a, b], c, reach)?,
                _ => {
                    let points = kind.lead_in().ok_or(RoundRefusal::NoCorner)?;
                    self.free_to_move(&points.inner(), &locked)?;
                    self.set_lead_in(round, &points, reach)?;
                    Vec::new()
                }
            },
        };
        // What else holds the curve has to be able to hold it as it is now.
        let round_now = self.curve_index(&id).ok_or(RoundRefusal::NoCorner)?;
        for c in &self.constraints {
            if c.kind.indices().1.contains(&round_now) && self.validate(&c.kind).is_err() {
                return Err(RoundRefusal::Constraint(c.id.clone()));
            }
        }
        Ok(dropped)
    }

    /// The arc `round` of centre `c` turned into the lead-in round between `ends`, already moved.
    fn arc_to_lead_in(&mut self, round: usize, corner: &RoundedCorner, ends: [usize; 2], c: usize, reach: f64) -> Result<Vec<String>, RoundRefusal> {
        let [a, b] = ends;
        // The point that stands for the sharp corner, where the sketch has one already.
        let on = |p: usize, line: usize| {
            self.constraints.iter().any(|k| !k.driven && matches!(k.kind, ConstraintKind::PointOnCurve { p: q, c } if q == p && c == line))
        };
        let there = (0..self.points.len()).find(|&p| corner.lines.iter().all(|&line| on(p, line)));
        let v = match there {
            Some(v) => v,
            None => self.add_point(corner.at, None)?,
        };
        let kind = self.lead_in_kind(v, a, b, reach)?;
        if let Some(curve) = self.curves.get_mut(round) {
            curve.kind = kind;
        }
        self.constraints.retain(|k| {
            let ConstraintKind::Tangent { a, b } = k.kind else { return true };
            !corner.lines.iter().any(|&line| (a, b) == (round, line) || (b, a) == (round, line))
        });
        for line in corner.lines {
            self.add_constraint(ConstraintKind::PointOnCurve { p: v, c: line }, None)?;
        }
        // Nothing is left of the arc's centre.
        self.leave_centre(&CurveKind::Arc { c, a, b })?;
        Ok(self.remove_round_points(&[c]))
    }

    /// The lead-in round `round` turned into the arc between `ends`, already moved. `own`: the
    /// points that were only lead-in rounds' own.
    fn lead_in_to_arc(
        &mut self,
        round: usize,
        corner: &RoundedCorner,
        ends: [usize; 2],
        own: &std::collections::BTreeSet<usize>,
    ) -> Result<Vec<String>, RoundRefusal> {
        let points = self.curves.get(round).and_then(|c| c.kind.lead_in()).ok_or(RoundRefusal::NoCorner)?;
        let [a, b] = ends;
        let c = self.add_point(corner.centre, None)?;
        let at = |p: usize| self.point(p).ok_or(RoundRefusal::NoCorner);
        let (_, sweep) = cad_geom::lead_in::round_arc(corner.at, corner.centre, at(a)?, at(b)?);
        // An arc runs anticlockwise from its first end.
        let kind = if sweep > 0.0 { CurveKind::Arc { c, a, b } } else { CurveKind::Arc { c, a: b, b: a } };
        self.change_round(round, kind);
        for line in corner.lines {
            self.add_constraint(ConstraintKind::Tangent { a: line, b: round }, None)?;
        }
        let mut gone = points.inner().to_vec();
        self.unused(&gone)?;
        gone.extend(own.contains(&points.corner).then_some(points.corner));
        Ok(self.remove_round_points(&gone))
    }

    /// Removes a round's own points with the constraints on them, but the ones that held it: the ids
    /// of the others.
    fn remove_round_points(&mut self, gone: &[usize]) -> Vec<String> {
        let dropped = self
            .constraints
            .iter()
            .filter(|k| gone.iter().any(|&p| k.kind.refers_to_point(p)) && !matches!(k.kind, ConstraintKind::PointOnCurve { .. }))
            .map(|k| k.id.clone())
            .collect();
        self.remove_points(gone);
        dropped
    }

    /// The radius of each curve a driving radius or diameter gives, directly or through Equal.
    fn dimensioned_radii(&self) -> BTreeMap<usize, f64> {
        let driving = || self.constraints.iter().filter(|c| !c.driven);
        let mut radii: BTreeMap<usize, f64> = driving()
            .filter_map(|c| match c.kind {
                ConstraintKind::Radius { c, value } => Some((c, value)),
                ConstraintKind::Diameter { c, value } => Some((c, value / 2.0)),
                _ => None,
            })
            .filter(|(_, r)| r.is_finite() && *r > 0.0)
            .collect();
        if radii.is_empty() {
            return radii;
        }
        let equal: Vec<(usize, usize)> =
            driving().filter_map(|c| if let ConstraintKind::Equal { a, b } = c.kind { Some((a, b)) } else { None }).collect();
        loop {
            let known = radii.len();
            for &(a, b) in &equal {
                match (radii.get(&a).copied(), radii.get(&b).copied()) {
                    (Some(r), None) => radii.insert(b, r),
                    (None, Some(r)) => radii.insert(a, r),
                    _ => None,
                };
            }
            if radii.len() == known {
                return radii;
            }
        }
    }

    /// The corner an arc or a lead-in round rounds.
    fn rounded_corner(&self, round: usize) -> Option<RoundedCorner> {
        let kind = &self.curves.get(round)?.kind;
        if let CurveKind::Arc { c, a, b } = *kind {
            let lines = [self.tangent_line_at(round, a)?, self.tangent_line_at(round, b)?];
            return Some(RoundedCorner { at: self.lines_corner(lines[0], lines[1])?, centre: self.point(c)?, points: vec![c, a, b], lines });
        }
        let points = kind.lead_in()?;
        let [a, b] = points.ends();
        let lines = [self.line_through(points.corner, a)?, self.line_through(points.corner, b)?];
        let (centre, _) = self.lead_in_round(round)?;
        Some(RoundedCorner { at: self.point(points.corner)?, centre, points: points.sides.to_vec(), lines })
    }

    /// The line that ends at `end` and has `corner` held on it.
    fn line_through(&self, corner: usize, end: usize) -> Option<usize> {
        self.constraints.iter().filter(|c| !c.driven).find_map(|c| {
            let ConstraintKind::PointOnCurve { p, c: line } = c.kind else { return None };
            let (from, to) = self.line_points(line)?;
            (p == corner && (from == end || to == end)).then_some(line)
        })
    }

    /// The line that ends at `p`, an end of `arc`, tangent to it.
    fn tangent_line_at(&self, arc: usize, p: usize) -> Option<usize> {
        self.constraints.iter().filter(|c| !c.driven).find_map(|c| {
            let ConstraintKind::Tangent { a, b } = c.kind else { return None };
            let line = if a == arc { b } else { (b == arc).then_some(a)? };
            let (from, to) = self.line_points(line)?;
            (from == p || to == p).then_some(line)
        })
    }

    fn line_points(&self, line: usize) -> Option<(usize, usize)> {
        match self.curves.get(line)?.kind {
            CurveKind::Line { a, b } => Some((a, b)),
            _ => None,
        }
    }

    /// Where the supports of two lines meet.
    fn lines_corner(&self, first: usize, second: usize) -> Option<Vec2> {
        let ((a, b), (c, d)) = (self.line_points(first)?, self.line_points(second)?);
        let (a, b, c, d) = (self.point(a)?, self.point(b)?, self.point(c)?, self.point(d)?);
        intersect_infinite_lines(a, b - a, c, d - c)
    }
}
