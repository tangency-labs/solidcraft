//! Bead rows round a face turned about an axis (a shaft, a bore, a cone, a ball, a bent tube's
//! skin; B27-U1): every row a ring round the axis, all of them one profile turned once, so a layer
//! is one body with a face to a row.
//!
//! The profile is drawn along the face's section in a plane through the axis ([`Course`]): the
//! beads' arcs one after the other, each cut where the next one starts, over the layer below.

use std::f64::consts::{PI, TAU};

use cad_values::Plane;
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::curves as curve;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{
    AxialPiece, Body, BoolOp, CommonAxis, FaceSurface, PointClass, affine, common_axis, edge_circle, face_surface, revolved_face_section,
};

use super::lengths::{RowRead, joined, placed};
use super::{Result, Rows, SurfacingRefusal, bad};
use crate::weld_fillet::Row;
use crate::weld_seam::{add, len, scale, sub};

/// Beads that only touch side by side (an overlap of 0) are joined this deep (mm), the weld
/// tools' 0.01: a body whose pieces meet in a line only is none. So are beads that overlap too little
/// to meet as high: under 0.5 % for beads 12 wide and 1 high.
const JOIN: f64 = 0.01;
/// Rows cut to the smooth layer lie this share of their height under its top and start this share
/// under its foot: faces that touch along a line, or lie on each other, are the boolean's worst case.
const TOP_CLEAR: f64 = 0.001;
const FOOT_SUNK: f64 = 0.1;

/// The line the rows lie on, in a plane through the axis: `s` along the face, `h` off it.
#[derive(Clone, Copy)]
enum Course {
    Line {
        from: [f64; 3],
        along: [f64; 3],
        out: [f64; 3],
    },
    /// From `start` (a unit direction from the centre) counter-clockwise about `turn`; `sense`: 1
    /// where the face looks away from the centre, else -1.
    Arc {
        centre: [f64; 3],
        turn: [f64; 3],
        start: [f64; 3],
        radius: f64,
        sense: f64,
    },
}

impl Course {
    fn out(&self, s: f64) -> Result<[f64; 3]> {
        Ok(match *self {
            Course::Line { out, .. } => out,
            Course::Arc { turn, start, radius, sense, .. } => {
                scale(affine::apply_point(&affine::rotation([0.0; 3], turn, s / radius)?, start), sense)
            }
        })
    }

    fn at(&self, s: f64, h: f64) -> Result<[f64; 3]> {
        let out = self.out(s)?;
        Ok(match *self {
            Course::Line { from, along, .. } => add(add(from, scale(along, s)), scale(out, h)),
            Course::Arc { centre, radius, sense, .. } => add(centre, scale(out, sense * radius + h)),
        })
    }
}

/// A picked face turned about an axis, as its rows are laid on it.
pub(super) struct Turned {
    origin: [f64; 3],
    axis: [f64; 3],
    /// The way out from the axis, in the course's plane.
    radial: [f64; 3],
    course: Course,
    /// The face's own stretch of the course, its first row on its start.
    length: f64,
    /// Whether the face is that stretch turned all the way round, with nothing cut out of it.
    whole: bool,
    /// Whether the course closes on itself (a bent tube's skin).
    ring: bool,
}

/// Reads the face of `part` picked at `point`, `faces` its pieces ([`super::whole_face`]), the one picked
/// first; `None` where it is not turned about an axis in a way rows are laid on (a spline, a bent tube's
/// bore).
pub(super) fn turned(part: &Body, faces: &[usize], point: [f64; 3]) -> Result<Option<Turned>> {
    let Some(&face) = faces.first() else { return Ok(None) };
    // whether `way` at `p` on the face leads out of the part
    let outward = |p: [f64; 3], way: [f64; 3]| -> Result<bool> { Ok(part.classify_point(add(p, scale(way, JOIN)).into())? == PointClass::Outside) };
    let closed = |e: &usize| edge_circle(part, *e).is_some_and(|c| (c.angle - TAU).abs() < 1e-9);
    let rims = part.rim_edges(faces)?;
    if let Some(FaceSurface::Sphere { center, radius }) = face_surface(part, face) {
        // (about the axis of a rim, which passes through the centre, from the pole on the pick's side)
        let origin: [f64; 3] = center.into();
        let axis = rims.iter().find_map(|e| edge_circle(part, *e)).map_or([0.0, 0.0, 1.0], |c| c.axis.vec().into());
        let axis = if affine::distance_along(origin, axis, point) < 0.0 { scale(axis, -1.0) } else { axis };
        let to = sub(point, origin);
        let Some(way) = affine::directed_unit(to) else { return Ok(None) };
        let sense = if outward(point, way)? { 1.0 } else { -1.0 };
        let [axis, radial] = affine::orthonormal_axes(axis, to)?;
        let plane = Plane { origin: center, x: axis.into(), y: radial.into() };
        let course = Course::Arc { centre: origin, turn: normal(&plane), start: axis, radius, sense };
        return Ok(Some(Turned { origin, axis, radial, course, length: PI * radius, whole: rims.is_empty(), ring: false }));
    }
    let CommonAxis::About { origin, axis, .. } = common_axis(&[(part, face)])? else { return Ok(None) };
    let [axis, radial] = affine::orthonormal_axes(axis, sub(point, origin))?;
    let plane = Plane { origin: origin.into(), x: radial.into(), y: axis.into() };
    let Some(pieces) = revolved_face_section(part, face, &plane)? else { return Ok(None) };
    let side = |p: [f64; 3]| affine::distance_along(origin, radial, p);
    // the pieces on the pick's side of the axis
    let mut near = Vec::new();
    for piece in pieces {
        let on = match piece {
            AxialPiece::Line { start, end } => side(start) + side(end) > 0.0,
            AxialPiece::Arc { centre, .. } | AxialPiece::Circle { centre, .. } => side(centre) > 0.0,
        };
        if on {
            near.push(piece);
        }
    }
    // (the section is the picked piece's: of a face in pieces the rows are cut to the smooth layer)
    let whole = faces.len() == 1 && near.len() == 1 && rims.iter().all(closed);
    let Some(first) = near.first() else { return Ok(None) };
    let (course, length, whole, ring) = match *first {
        AxialPiece::Line { start, end } => {
            let Some(along) = affine::directed_unit(sub(end, start)) else { return Ok(None) };
            let out = affine::apply_point(&affine::rotation([0.0; 3], normal(&plane), PI / 2.0)?, along);
            let middle = scale(add(start, end), 0.5);
            let out = if outward(middle, out)? { out } else { scale(out, -1.0) };
            (Course::Line { from: start, along, out }, len(sub(end, start)), whole, false)
        }
        AxialPiece::Arc { centre, start, end } => {
            let turn = normal(&plane);
            let radius = len(sub(start, centre));
            let (Some(from), Some(to)) = (affine::directed_unit(sub(start, centre)), affine::directed_unit(sub(end, centre))) else {
                return Ok(None);
            };
            let sense = if outward(start, from)? { 1.0 } else { -1.0 };
            let sweep = affine::signed_unit_angle(turn, from, to)?.rem_euclid(TAU);
            let course = Course::Arc { centre, turn, start: from, radius, sense };
            // (cut out of, or turned part of the way: rows over the whole tube, cut to the face)
            if !whole && (sense < 0.0 || side(centre) <= radius) {
                return Ok(None);
            }
            (course, if whole { sweep * radius } else { TAU * radius }, whole, !whole)
        }
        AxialPiece::Circle { centre, radius } => {
            let start = radial;
            let sense = if outward(add(centre, scale(start, radius)), start)? { 1.0 } else { -1.0 };
            // shortcut: a bent tube's bore takes a smooth layer; rows there need a profile of two loops
            if sense < 0.0 || side(centre) <= radius {
                return Ok(None);
            }
            (Course::Arc { centre, turn: normal(&plane), start, radius, sense }, TAU * radius, false, true)
        }
    };
    Ok(Some(Turned { origin, axis, radial, course, length, whole, ring }))
}

fn normal(plane: &Plane) -> [f64; 3] {
    plane.normal().into()
}

impl Turned {
    /// Whether the face runs all the way round with nothing cut out of it.
    pub(super) fn whole(&self) -> bool {
        self.whole
    }

    /// The rows round the face, standing `base` off it and `t` high. `room`: the smooth layer they
    /// replace, which they are cut to; only a face turned whole and picked alone needs no cut (`alone`).
    /// `turns`: the lengths they are laid in ([`Self::turns`]).
    pub(super) fn rows(&self, room: &Body, [base, t]: [f64; 2], rows: Rows, alone: bool, turns: &[[f64; 2]]) -> Result<Body> {
        let cut = !(alone && self.whole);
        let (top, foot) = if cut { (t * (1.0 - TOP_CLEAR), base - FOOT_SUNK * t) } else { (t, base) };
        let pitch = rows.width * (1.0 - rows.overlap);
        // (a closed course takes whole rows only, a little closer where they do not come out)
        let pitch = if self.ring { self.length / (self.length / pitch).ceil().max(3.0) } else { pitch };
        let [lo, hi] = self.stretch(room, foot, base + top, cut)?;
        let bead = Bead::new(&self.course, base, top, rows.width)?;
        let (first, last) = ((lo / pitch + 0.5).floor(), (hi / pitch - 0.5).ceil());
        if !(last - first).is_finite() || last - first > 10_000.0 {
            return bad("bead rows so narrow that the face has too many");
        }
        let mut profile = Vec::new();
        let point = |s: f64, h: f64| self.course.at(s, base + h);
        if self.ring {
            let count = (self.length / pitch).round() as usize;
            let valley = bead.height(&self.course, pitch / 2.0)?;
            let start = point(-pitch / 2.0, valley)?;
            let mut from = start;
            for i in 0..count {
                let mid = i as f64 * pitch;
                let to = if i + 1 == count { start } else { point(mid + pitch / 2.0, valley)? };
                profile.extend(arc(from, point(mid, top)?, to)?);
                from = to;
            }
        } else {
            profile.extend(open_profile(&self.course, &bead, [lo, hi], [first, last], pitch, foot)?);
        }
        let mut pieces = Vec::new();
        for &[from, by] in turns {
            let whole = by >= TAU;
            let place = if whole { None } else { Some(affine::rotation(self.origin, self.axis, from)?) };
            pieces.push(profiles::revolve_curves(&profile, self.origin, self.axis, if whole { TAU } else { by }, true, place.as_ref())?);
        }
        let laid = joined(pieces)?;
        if !cut {
            return Ok(laid);
        }
        solidcraft_kernel::boolean(&laid, room, BoolOp::Intersect)?.ok_or(SurfacingRefusal::Invalid("bead rows left empty"))
    }

    /// How much of the face's end the rows leave bare: the rest of a last row that is none
    /// ([`is_row`]). For rows on a face turned whole and picked alone; others run past the face and are
    /// cut to it.
    pub(super) fn bare(&self, room: &Body, base: f64, t: f64, rows: Rows) -> Result<Option<f64>> {
        if self.ring {
            return Ok(None);
        }
        let pitch = rows.width * (1.0 - rows.overlap);
        let [lo, hi] = self.stretch(room, base, base + t, false)?;
        let bead = Bead::new(&self.course, base, t, rows.width)?;
        let mid = (hi / pitch - 0.5).ceil() * pitch;
        let from = (mid - pitch / 2.0).max(lo);
        let left = hi - from > profiles::zone_tolerance()? && !is_row(&self.course, &bead, mid, [from, hi], pitch)?;
        Ok(left.then_some(hi - from))
    }

    /// Whether every ring is as long as the next: the face is a cylinder.
    pub(super) fn even(&self) -> bool {
        matches!(self.course, Course::Line { along, .. } if affine::distance_along([0.0; 3], self.radial, along).abs() <= 1e-9)
    }

    /// The lengths of `row` round this face (`faces` of `part`, its pieces): where each starts and how far
    /// it turns, in radians about the axis from the pick, and how the rings run. They start at a side of
    /// a face that does not run all the way round, else at the pick. Whole rings where no row is asked.
    // shortcut: the same angles on every ring, measured round the widest one, so on a cone, a ball or a
    // bend the other rings' lengths are shorter (told); turn each ring on its own when someone needs that
    pub(super) fn turns(&self, part: &Body, faces: &[usize], row: Option<&Row>) -> Result<(Vec<[f64; 2]>, RowRead)> {
        let widest = self.widest()?;
        let [from, round] = self.sweep(part, faces, widest)?;
        let (spans, read) = placed(row, round * widest, round >= TAU)?;
        if row.is_none() {
            return Ok((vec![[0.0, TAU]], read));
        }
        // (past both sides of the face, where its smooth layer cuts them: no face on a face)
        let past = ((TAU - round) / 2.0).min(1.0 / widest);
        let turn = |&[s, e]: &[f64; 2]| {
            // (all round there is no side to go past: one may run on over the start)
            if round >= TAU {
                return [from + s * TAU, if e - s < 1.0 - 1e-12 { (e - s) * TAU } else { TAU }];
            }
            let start = if s > 0.0 { s * round } else { -past };
            let end = if e < 1.0 { e * round } else { round + past };
            [from + start, end - start]
        };
        Ok((spans.iter().map(turn).collect(), read))
    }

    /// How far from the axis the face reaches along its course.
    fn widest(&self) -> Result<f64> {
        let off = |s: f64| -> Result<f64> { Ok(affine::distance_along(self.origin, self.radial, self.course.at(s, 0.0)?)) };
        let mut most = off(0.0)?.max(off(self.length)?);
        if let Course::Arc { turn, start, radius, .. } = self.course {
            let s = affine::signed_unit_angle(turn, start, self.radial)?.rem_euclid(TAU) * radius;
            if s <= self.length {
                most = most.max(off(s)?);
            }
        }
        Ok(most)
    }

    /// Where the face starts round the axis and how far it goes on, in radians from the pick: from side
    /// to side, or all the way round from the pick. Its sides are those of the turn it has nothing in: at
    /// any other angle one of its edges passes, also over a window in it or a notch in its rim.
    fn sweep(&self, part: &Body, faces: &[usize], widest: f64) -> Result<[f64; 2]> {
        const AROUND: [f64; 2] = [0.0, TAU];
        if self.whole {
            return Ok(AROUND);
        }
        let angle = |p: [f64; 3]| -> Result<f64> {
            let [_, way] = affine::orthonormal_axes(self.axis, sub(p, self.origin))?;
            Ok(affine::signed_unit_angle(self.axis, self.radial, way)?.rem_euclid(TAU))
        };
        // where the edges along the face lie, and the turn each other edge passes over, on from its start
        let read = solidcraft_kernel::query::Query::of(part);
        let (mut sides, mut passed) = (Vec::new(), Vec::new());
        for edge in part.rim_edges(faces)? {
            if edge_circle(part, edge).is_some_and(|c| (c.angle - TAU).abs() < 1e-9) {
                // (a rim all the way round, whatever is cut out of the face)
                return Ok(AROUND);
            }
            let Some(points) = read.edge_points(edge, JOIN) else { return bad("a face with an edge the kernel cannot follow") };
            let (mut at, mut span): (Option<f64>, Option<[f64; 2]>) = (None, None);
            for (_, p) in points {
                let a = angle(p.into())?;
                // (the short way on from the point before)
                let a = at.map_or(a, |b| b + (a - b + PI).rem_euclid(TAU) - PI);
                at = Some(a);
                span = Some(span.map_or([a, a], |[lo, hi]| [lo.min(a), hi.max(a)]));
            }
            let Some([lo, hi]) = span else { continue };
            if (hi - lo) * widest <= JOIN {
                sides.push(((lo + hi) / 2.0).rem_euclid(TAU));
            } else {
                passed.push([lo, hi]);
            }
        }
        sides.sort_by(f64::total_cmp);
        let empty = |&[a, b]: &[f64; 2]| {
            let middle = (a + b) / 2.0;
            (b - a) * widest > JOIN && !passed.iter().any(|[lo, hi]| (middle - lo).rem_euclid(TAU) <= hi - lo)
        };
        let turns: Vec<[f64; 2]> = sides.iter().zip(sides.iter().skip(1)).map(|(&a, &b)| [a, b]).filter(empty).collect();
        Ok(match (turns.first(), turns.last()) {
            (Some([near, _]), Some([_, far])) => [far - TAU, near + TAU - far],
            _ => AROUND,
        })
    }

    /// The stretch of the course the rows cover: the face's own, or with `cut` all of `room`, never
    /// past the axis with what stands from `foot` to `top` off the face.
    fn stretch(&self, room: &Body, foot: f64, top: f64, cut: bool) -> Result<[f64; 2]> {
        let Course::Line { from, along, .. } = self.course else { return Ok([0.0, self.length]) };
        let (mut lo, mut hi) = (0.0, self.length);
        if cut {
            let b = room.exact_bounds()?;
            let [near, far] = affine::span_along([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z], from, along)?;
            // (past both ends: the smooth layer cuts them)
            (lo, hi) = (near - 1.0, far + 1.0);
        }
        let off = |h: f64| -> Result<f64> { Ok(affine::distance_along(self.origin, self.radial, self.course.at(0.0, h)?)) };
        let least = off(foot)?.min(off(top)?);
        let slope = affine::distance_along([0.0; 3], self.radial, along);
        let axis = (JOIN - least) / slope;
        if slope > 1e-9 {
            lo = lo.max(axis);
        } else if slope < -1e-9 {
            hi = hi.min(axis);
        }
        Ok([lo, hi])
    }
}

/// One bead across: the arc over the row on the course's start.
struct Bead {
    arc: solidcraft_kernel::api::record::brep::Curve,
    base: f64,
    join: f64,
}

impl Bead {
    fn new(course: &Course, base: f64, top: f64, width: f64) -> Result<Bead> {
        let arc = curve::arc_through([course.at(-width / 2.0, base)?, course.at(0.0, base + top)?, course.at(width / 2.0, base)?])?;
        Ok(Bead { arc, base, join: JOIN.min(top / 100.0) })
    }

    /// How high the bead stands `off` its middle.
    fn height(&self, course: &Course, off: f64) -> Result<f64> {
        let (from, out) = (course.at(off, self.base + self.join)?, course.out(off)?);
        let tol = profiles::zone_tolerance()?;
        let found = curve::closest_to_ray(&self.arc, from, out, tol)?.filter(|p| p.distance <= tol);
        Ok(found.map_or(self.join, |p| self.join + affine::distance_along(from, out, p.point)))
    }
}

/// The closed profile of rows `first` to `last`, one every `pitch`, over the stretch `lo` to `hi` of a
/// `course` that does not close on itself: their arcs one after the other, then back along `foot`.
fn open_profile(course: &Course, bead: &Bead, [lo, hi]: [f64; 2], [first, last]: [f64; 2], pitch: f64, foot: f64) -> Result<Vec<Curve>> {
    let point = |s: f64, h: f64| course.at(s, bead.base + h);
    let mut profile = Vec::new();
    // the stretch laid so far, and the point it ends in
    let mut laid: Option<([f64; 2], [f64; 3])> = None;
    let mut i = first;
    while i <= last {
        let mid = i * pitch;
        let (a, b) = ((mid - pitch / 2.0).max(lo), (mid + pitch / 2.0).min(hi));
        i += 1.0;
        if !is_row(course, bead, mid, [a, b], pitch)? {
            continue;
        }
        let height = |s: f64| bead.height(course, (s - mid).abs());
        let (near, start) = match laid {
            Some(([near, _], p)) => (near, p),
            None => {
                let p = point(a, height(a)?)?;
                profile.push(Curve::Line { start: course.at(a, foot)?, end: p });
                (a, p)
            }
        };
        let middle = (a + b) / 2.0;
        let end = point(b, height(b)?)?;
        profile.extend(arc(start, point(middle, height(middle)?)?, end)?);
        laid = Some(([near, b], end));
    }
    let Some(([near, stop], end)) = laid else { return bad("bead rows left empty") };
    // back along the foot, from under the last point
    let (back, far) = (course.at(near, foot)?, course.at(stop, foot)?);
    profile.push(Curve::Line { start: end, end: far });
    match course {
        Course::Line { .. } => profile.push(Curve::Line { start: far, end: back }),
        Course::Arc { .. } => profile.extend(arc(far, course.at((near + stop) / 2.0, foot)?, back)?),
    }
    Ok(profile)
}

/// Whether the stretch `a` to `b` of the row over `mid` is laid: no sliver, and one that rises over the
/// join of beads that only touch. Lower, the bead is no bead, and its three points lie on one line,
/// through which there is no arc.
fn is_row(course: &Course, bead: &Bead, mid: f64, [a, b]: [f64; 2], pitch: f64) -> Result<bool> {
    Ok(b - a >= 1e-3 * pitch && bead.height(course, ((a + b) / 2.0 - mid).abs())? > bead.join)
}

/// The straight rows of a flat face as one prism (W204): the profile of all of them, `width` across
/// from `from`, drawn `length` along the rows. They stand `t` up from their flat foot. Whole rows only,
/// the first and the last with their middle on or past a side: the smooth layer's footprint cuts them.
pub(super) fn straight(from: [f64; 3], [along, across, up]: [[f64; 3]; 3], [width, length]: [f64; 2], t: f64, rows: Rows) -> Result<Body> {
    let course = Course::Line { from, along: across, out: up };
    let pitch = rows.width * (1.0 - rows.overlap);
    let bead = Bead::new(&course, 0.0, t, rows.width)?;
    let last = (width / pitch).ceil();
    let stretch = [-pitch / 2.0, (last + 0.5) * pitch];
    Ok(profiles::extrude_curves(&open_profile(&course, &bead, stretch, [0.0, last], pitch, 0.0)?, along, length, true)?)
}

/// The arc from `a` over `m` to `b` as pieces of a profile.
fn arc(a: [f64; 3], m: [f64; 3], b: [f64; 3]) -> Result<Vec<Curve>> {
    Ok(profiles::curve_pieces(&curve::arc_through([a, m, b])?, [0.0, 1.0])?)
}
