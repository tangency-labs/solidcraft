//! Flat pieces of a trimmed curved face, read from its exact surface.
//!
//! [`triangles`] draws lines across the face at fixed `u`, cut to the face's own outline, closer
//! together until the surface between two of them is nearly flat, and divides all of them in the
//! same number of steps along `v`. Both only ever halve, and a surface that repeats can look the
//! same at every place that halving finds: so what looks flat there is read off those places too
//! ([`ASIDE`]), and halved again if it isn't flat. Neighbouring lines are joined into triangles that
//! share their corners, so no gap is left between two of them. Each corner keeps the surface's true normal:
//! a flat piece near where the face turns over may lean the wrong way, and the true normals tell
//! which side it is on. Each triangle keeps the three that were read between its corners as well, for
//! a piece that holds a whole flank of a rib and has level corners. [`patches`] cuts the triangles
//! where that side changes.
//!
//! The work is bounded: [`COLUMNS`] columns are each halved at most [`MOST_HALVINGS`] times, by
//! an explicit stack of no more than the sum of the two, so a face has at most 32,769 lines. The
//! caller says how many triangles it takes at most. All lines held, those still waiting included,
//! have no more spans between them than that, of five corners each at first. The steps along `v`
//! double until the pieces are flat enough. How many triangles they give is worked out before any is
//! made, and before a line is read finer, so the doubling ends, and for each triangle allowed no more
//! than about 600 bytes of lines are held, lists included, beside the triangles themselves. Each time
//! the list of these grows, the old one is held beside the new one for a moment, half as large. A face
//! that still isn't flat enough then is not told. For each number of steps, two more places are read in
//! each step of a line and four in each cell between two lines, at most once.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion.

use std::cmp::Ordering;
use std::f64::consts::PI;

use cad_values::Vec3;

use super::strips::SAME_LIMIT;
use super::{Halt, Patch, Poll, Shape, around, finite};
use crate::det;
use crate::vec_geom::Vec3Geom as _;

/// The columns a face is cut into at first.
const COLUMNS: u32 = 8;

/// The most times a column is halved.
const MOST_HALVINGS: u32 = 12;

/// The steps a line is read in at first. Two lines are compared at the ends of these.
const FIRST_STEPS: usize = 4;

/// Where between two corners the surface is read as well, as parts of the way, once it is flat at all
/// places that halving finds. Ribs as even as those, an even number of them from one corner to the
/// next, are all met at the same spot there. Here one of the two places lies at least 0.09 of a rib
/// from that spot for up to 100 ribs, 0.015 for up to 4,096 and 0.0009 for up to 1,000,000: each even
/// number was tried. They are (3 √23 - 13) / 4 and (2 √7 - 1) / 6, among the best of some hundred
/// such roots each. A short decimal would be as blind again: 100 ribs hide from any whole hundredths.
const ASIDE: [f64; 2] = [0.34687364248453934, 0.7152504370215302];

/// What a face's surface is at one place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// The point.
    pub at: Vec3,
    /// The normal, out of the material.
    pub normal: Vec3,
    /// The area to one unit of (u, v): 0 where the surface runs together into a point.
    pub scale: f64,
}

/// A trimmed face that can be read from its surface.
pub trait Trimmed {
    /// The ranges of its parameters: `[[u_min, u_max], [v_min, v_max]]`.
    fn bounds(&self) -> [[f64; 2]; 2];
    /// The parts of the line at `u` that lie inside the outline, in order of `v`. An empty list
    /// is a line with nothing inside. `None` means that it can't be told, never that there is
    /// nothing.
    fn spans(&mut self, u: f64) -> Option<Vec<[f64; 2]>>;
    /// The surface at `[u, v]`, anywhere within the bounds, outside the outline too. `None` where
    /// it can't be read.
    fn read(&self, uv: [f64; 2]) -> Option<Reading>;
    /// The steps that asking for the spans of one line counts as, where that takes much longer
    /// than reading a place.
    fn line_steps(&self) -> u32 {
        1
    }
}

/// A corner of a piece: a point of the surface, and the surface's own normal there, of length
/// one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// The point.
    pub at: Vec3,
    /// The normal, out of the material.
    pub normal: Vec3,
}

/// A flat piece of a face between three corners on its surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle {
    /// Where it ends.
    pub corners: [Corner; 3],
    /// The surface's own normals at three places between them, of length one: one off the sides, and two on
    /// the side that it shares with the other triangle of its cell.
    pub inside: [Vec3; 3],
}

/// A trimmed face as flat triangles with their corners on its surface. Between two neighbouring
/// lines, and between two corners of a line, the surface is within `chord` of flat and turns by
/// no more than `turn` radians, as far as the places looked at tell. Between two lines as close as
/// they get only the `chord` is asked, of the lines and of what is read between them, and not the
/// `turn`: a sharp bend may run there, which no halving makes flat.
///
/// `Ok(None)` when the face answered `None` anywhere, or gave a number that can't be used: it is
/// unreadable, not smaller. So it is when `chord` or `turn` is not a finite number above 0.
/// Where two neighbouring lines, as close as they get, still differ in their number of spans, or
/// lie further than `chord` apart or from what is between them, that is left out: compare the area
/// with the face's own.
///
/// `Ok(None)` too when it would take more than `most` triangles, or lines with more than `most`
/// spans between them: such a face can't be told. It is never cut short.
///
/// It counts one step for each place read, and [`Trimmed::line_steps`] for each line.
///
/// # Errors
///
/// [`Halt`] when the poll says so.
pub fn triangles(
    face: &mut dyn Trimmed,
    chord: f64,
    turn: f64,
    most: usize,
    poll: &mut Poll<'_>,
) -> Result<Option<Vec<Triangle>>, Halt> {
    match cut(face, chord, turn, most, poll) {
        Ok(found) => Ok(Some(found)),
        Err(End::Unreadable) => Ok(None),
        Err(End::Halt(halt)) => Err(halt),
    }
}

/// Why a face was not read to its end.
enum End {
    /// It can't be read, or takes more triangles than allowed.
    Unreadable,
    Halt(Halt),
}

impl From<Halt> for End {
    fn from(halt: Halt) -> End {
        End::Halt(halt)
    }
}

fn cut(
    face: &mut dyn Trimmed,
    chord: f64,
    turn: f64,
    most: usize,
    poll: &mut Poll<'_>,
) -> Result<Vec<Triangle>, End> {
    let usable = |x: f64| x.is_finite() && x > 0.0;
    if !(usable(chord) && usable(turn) && most > 0) {
        return Err(End::Unreadable);
    }
    let flat = Flat {
        chord,
        cos: det::cos(turn.min(PI)),
    };
    let mut surface = Surface::new(face, most, poll)?;
    let mut lines = surface.lines(&flat, poll)?;
    let mut steps = 1;
    loop {
        steps = surface.steps(&mut lines, steps, &flat, poll)?;
        let split;
        (lines, split) = surface.split(lines, steps, &flat, poll)?;
        // A new line may need more steps than the others.
        if !split {
            break;
        }
    }

    let mut found = Vec::new();
    for (left, right) in columns(&lines) {
        for ([a, b, c, d], &[first, second, near, far]) in
            cells(left, right, steps).zip(&right.inside)
        {
            found.push(Triangle {
                corners: [a, b, c],
                inside: [first, near, far],
            });
            found.push(Triangle {
                corners: [a, c, d],
                inside: [second, near, far],
            });
        }
    }
    Ok(found)
}

/// How flat the surface between corners must be.
struct Flat {
    chord: f64,
    /// The cosine of the most that it may turn.
    cos: f64,
}

impl Flat {
    /// Whether the surface is flat enough from the first of a run of corners to the last, as told
    /// by all those between, which divide it evenly.
    fn along(&self, run: &[Corner]) -> bool {
        let [a, inside @ .., b] = run else {
            return true;
        };
        let parts = inside.len() as f64 + 1.0;
        self.near(a, b)
            && (1..)
                .zip(inside)
                .all(|(i, corner)| self.on_the_way([a, b], f64::from(i) / parts, corner))
    }

    /// Whether the surface turns little enough from one corner to another.
    fn near(&self, p: &Corner, q: &Corner) -> bool {
        p.normal.dot(q.normal) >= self.cos
    }

    /// Whether a corner that was read `way` of the way from one to another lies there.
    fn on_the_way(&self, [a, b]: [&Corner; 2], way: f64, corner: &Corner) -> bool {
        let straight = a.at.lerp(b.at, way);
        corner.at.dist(straight) <= self.chord && self.near(a, corner) && self.near(corner, b)
    }

    /// Whether four corners lie nearly in one plane. On a twisted surface every line may be
    /// straight, and the surface still lie far from a triangle: half way between the middles of
    /// the two diagonals, where it is little curved.
    fn across(&self, [a, b, c, d]: &[Corner; 4]) -> bool {
        let apart = (a.at + c.at - b.at - d.at) * 0.5;
        let normal = (a.normal + b.normal + c.normal + d.normal) * 0.25;
        0.5 * apart.dot(normal).abs() <= self.chord
    }
}

/// A line across the face at one `u`.
struct Line {
    u: f64,
    spans: Vec<Span>,
    /// Nothing is made between it and the line before it.
    apart: bool,
    /// How often the column between it and the line before it was halved.
    halved: u32,
    /// That column needs no halving, as told by its middle.
    settled: bool,
    /// The steps in which it was found flat off its lines too, 0 if it wasn't yet.
    sure: usize,
}

/// A part of a line inside the outline.
struct Span {
    from: f64,
    to: f64,
    /// Its corners, evenly from one end to the other.
    row: Vec<Corner>,
    /// Those at [`ASIDE`] of each step, once all of them were found on the way.
    aside: Vec<[Corner; 2]>,
    /// Of each cell between it and the span on the line before it, once all were found flat, the normals
    /// read in it: inside the triangle of the corners [a, b, c] that [`cells`] gives, inside that of
    /// [a, c, d], and two on the side a c that they share.
    inside: Vec<[Vec3; 4]>,
}

impl Span {
    /// The corners at the ends of `steps` even steps.
    fn ends(&self, steps: usize) -> impl Iterator<Item = &Corner> {
        let stride = self.row.len().saturating_sub(1) / steps.max(1);
        self.row.iter().step_by(stride.max(1))
    }

    /// The place on the line `way` of the way into a step.
    fn place(&self, step: usize, way: f64, steps: usize) -> f64 {
        part([self.from, self.to], (step as f64 + way) / steps as f64)
    }
}

/// Whether triangles are made between two neighbouring lines.
fn joined(left: &Line, right: &Line) -> bool {
    !right.apart && left.spans.len() == right.spans.len()
}

/// The line in the middle of a column and the one at its end, as the ends of its two halves.
fn halved(mut middle: Line, mut right: Line) -> [Line; 2] {
    right.halved += 1;
    right.settled = false;
    right.sure = 0;
    middle.halved = right.halved;
    [middle, right]
}

/// The spans that lie side by side on two neighbouring lines.
fn columns(lines: &[Line]) -> impl Iterator<Item = (&Span, &Span)> {
    let pairs = lines.iter().zip(lines.iter().skip(1));
    pairs
        .filter(|(left, right)| joined(left, right))
        .flat_map(|(left, right)| left.spans.iter().zip(&right.spans))
}

/// The four-sided cells between two spans, one for each step. The corners go round.
fn cells(left: &Span, right: &Span, steps: usize) -> impl Iterator<Item = [Corner; 4]> {
    let across = |skip: usize| {
        let of = |span: &'_ Span| -> Vec<Corner> { span.ends(steps).skip(skip).copied().collect() };
        of(left).into_iter().zip(of(right))
    };
    across(0)
        .zip(across(1))
        .map(|((a, b), (d, c))| [a, b, c, d])
}

/// A face being read.
struct Surface<'a> {
    face: &'a mut dyn Trimmed,
    bounds: [[f64; 2]; 2],
    /// The largest scale found inside: next to nothing of it is a place where the surface runs
    /// together.
    usual: f64,
    /// The most triangles it may take.
    most: usize,
    /// The spans of all lines held, those that wait to be looked at included.
    held: usize,
}

impl<'a> Surface<'a> {
    fn new(
        face: &'a mut dyn Trimmed,
        most: usize,
        poll: &mut Poll<'_>,
    ) -> Result<Surface<'a>, End> {
        let bounds = face.bounds();
        let proper = |[from, to]: [f64; 2]| from < to && (to - from).is_finite();
        if !bounds.into_iter().all(proper) {
            return Err(End::Unreadable);
        }
        let mut surface = Surface {
            face,
            bounds,
            usual: 0.0,
            most,
            held: 0,
        };
        // Off the middle and off each other, or a surface that repeats could hide itself.
        for along_u in [0.21, 0.5, 0.83] {
            for along_v in [0.23, 0.5, 0.79] {
                let [u, v] = surface.bounds;
                let at = [part(u, along_u), part(v, along_v)];
                let scale = surface.read(at, poll)?.scale;
                surface.usual = surface.usual.max(scale);
            }
        }
        Ok(surface)
    }

    fn read(&self, uv: [f64; 2], poll: &mut Poll<'_>) -> Result<Reading, End> {
        poll.tick(1)?;
        let reading = self.face.read(uv).ok_or(End::Unreadable)?;
        let usable = finite(reading.at) && finite(reading.normal) && reading.scale.is_finite();
        if usable {
            Ok(reading)
        } else {
            Err(End::Unreadable)
        }
    }

    fn corner(&self, u: f64, v: f64, poll: &mut Poll<'_>) -> Result<Corner, End> {
        let [us, vs] = self.bounds;
        // A place on the very end can fall outside by rounding.
        let keep = (vs[1] - vs[0]) * 1e-12;
        let v = v.max(vs[0] + keep).min(vs[1] - keep);
        let here = self.read([u, v], poll)?;
        // Where the surface runs together, as at the pole of a ball, its normal is noise: it is
        // taken from just beside. Along `v` first; a whole line that runs together is left
        // along `u`.
        let inward = |[from, to]: [f64; 2], at: f64| {
            let step = (to - from) * 1e-3;
            if at < part([from, to], 0.5) {
                at + step
            } else {
                at - step
            }
        };
        let together = |r: &Reading| r.scale < self.usual * 1e-6;
        let mut told = here;
        if together(&told) {
            told = self.read([u, inward(vs, v)], poll)?;
        }
        if together(&told) {
            told = self.read([inward(us, u), inward(vs, v)], poll)?;
        }
        Ok(Corner {
            at: here.at,
            normal: told.normal.normalized().ok_or(End::Unreadable)?,
        })
    }

    /// The line at `u`, read in [`FIRST_STEPS`]. On an end of the range there may be nothing
    /// inside: its spans are then those a little further in, along `inward` (1.0 or -1.0; 0.0
    /// for a line between the ends).
    fn line(&mut self, u: f64, inward: f64, poll: &mut Poll<'_>) -> Result<Line, End> {
        let [from, to] = self.bounds[0];
        let further: &[f64] = if inward == 0.0 {
            &[0.0]
        } else {
            &[0.0, 1e-7, 1e-5]
        };
        let mut inside = Vec::new();
        for by in further {
            poll.tick(self.face.line_steps())?;
            let at = u + inward * by * (to - from);
            inside = self.face.spans(at).ok_or(End::Unreadable)?;
            if !inside.is_empty() {
                break;
            }
        }
        self.held = self.held.saturating_add(inside.len());
        if self.held > self.most {
            return Err(End::Unreadable);
        }
        let mut spans = Vec::new();
        for span @ [from, to] in inside {
            if !(from.is_finite() && to.is_finite()) {
                return Err(End::Unreadable);
            }
            let mut row = Vec::new();
            for step in 0..=FIRST_STEPS {
                let v = part(span, step as f64 / FIRST_STEPS as f64);
                row.push(self.corner(u, v, poll)?);
            }
            row.shrink_to_fit();
            let aside = Vec::new();
            spans.push(Span {
                from,
                to,
                row,
                aside,
                inside: Vec::new(),
            });
        }
        spans.shrink_to_fit();
        Ok(Line {
            u,
            spans,
            apart: false,
            halved: 0,
            settled: false,
            sure: 0,
        })
    }

    /// The lines across the face, in order of `u`, each close enough to the next as told by the
    /// places that halving finds.
    fn lines(&mut self, flat: &Flat, poll: &mut Poll<'_>) -> Result<Vec<Line>, End> {
        let us = self.bounds[0];
        let first = self.line(us[0], 1.0, poll)?;
        let mut waiting = Vec::new();
        for column in (1..=COLUMNS).rev() {
            let last = column == COLUMNS;
            let u = if last {
                us[1]
            } else {
                part(us, f64::from(column) / f64::from(COLUMNS))
            };
            waiting.push(self.line(u, if last { -1.0 } else { 0.0 }, poll)?);
        }
        waiting.push(first);
        self.settle(waiting, 1, flat, poll)
    }

    /// Halves the columns between lines, the next one last, until the middle of each tells that it is
    /// flat. They take `steps` steps at least.
    fn settle(
        &mut self,
        mut waiting: Vec<Line>,
        steps: usize,
        flat: &Flat,
        poll: &mut Poll<'_>,
    ) -> Result<Vec<Line>, End> {
        let mut lines: Vec<Line> = Vec::new();
        // The columns so far.
        let mut found = 0_usize;
        while let Some(mut right) = waiting.pop() {
            let Some(left) = lines.last() else {
                lines.push(right);
                continue;
            };
            if !right.settled && right.halved == MOST_HALVINGS {
                // Their middle isn't looked at: what leaves two lines this close by more than the
                // chord, and is back at the next, would lie between the places read of any column.
                right.apart = !beside(left, &right, flat.chord);
            } else if !right.settled {
                let middle = self.line(part([left.u, right.u], 0.5), 0.0, poll)?;
                if !between(left, &middle, &right, flat) {
                    let [middle, right] = halved(middle, right);
                    waiting.push(right);
                    waiting.push(middle);
                    continue;
                }
                self.held = self.held.saturating_sub(middle.spans.len());
            }
            right.settled = true;
            if joined(left, &right) {
                found = found.saturating_add(right.spans.len());
            }
            // Each column gives two triangles at least for each step.
            if found.saturating_mul(2).saturating_mul(steps) > self.most {
                return Err(End::Unreadable);
            }
            lines.push(right);
        }
        Ok(lines)
    }

    /// Reads the lines finer until one number of steps, `steps` or more, is fine enough for all of
    /// them, and gives it. Only the triangles allowed bound the steps: what was not found flat enough
    /// is never given back.
    fn steps(
        &mut self,
        lines: &mut [Line],
        mut steps: usize,
        flat: &Flat,
        poll: &mut Poll<'_>,
    ) -> Result<usize, End> {
        // A line joined to neither of its neighbours is in no column. It need not be flat, and read
        // finer it would hold corners that nothing bounds.
        let pairs = lines.iter().zip(lines.iter().skip(1));
        let pairs: Vec<bool> = pairs.map(|(left, right)| joined(left, right)).collect();
        let before = std::iter::once(false).chain(pairs.iter().copied());
        let after = pairs.iter().copied().chain(std::iter::once(false));
        for (line, (before, after)) in lines.iter_mut().zip(before.zip(after)) {
            if !(before || after) {
                line.spans.clear();
            }
        }
        let each = columns(lines).count().saturating_mul(2);
        loop {
            if each.saturating_mul(steps) > self.most {
                return Err(End::Unreadable);
            }
            // The middle of each step must be there to look at.
            for line in lines.iter_mut() {
                for span in &mut line.spans {
                    while span.row.len() <= 2 * steps {
                        self.finer(line.u, span, poll)?;
                    }
                }
            }
            let mut rows = lines.iter().flat_map(|line| &line.spans);
            // Every corner that was read is an end of a step or lies inside one.
            let along = rows.all(|span| {
                let stride = span.row.len().saturating_sub(1) / steps;
                (0..steps).all(|step| {
                    let from = step * stride;
                    let run = span.row.get(from..=from + stride);
                    run.is_none_or(|run| flat.along(run))
                })
            });
            let across = || {
                columns(lines).all(|(left, right)| {
                    cells(left, right, steps).all(|corners| flat.across(&corners))
                })
            };
            if along && across() && self.aside(lines, steps, flat, poll)? {
                return Ok(steps);
            }
            steps *= 2;
        }
    }

    /// Whether the lines are flat at [`ASIDE`] of each step too. It ends at the first place that is
    /// not.
    fn aside(
        &self,
        lines: &mut [Line],
        steps: usize,
        flat: &Flat,
        poll: &mut Poll<'_>,
    ) -> Result<bool, End> {
        for line in lines {
            for span in &mut line.spans {
                if span.aside.len() == steps {
                    continue;
                }
                let mut aside = Vec::new();
                let ends = span.ends(steps).zip(span.ends(steps).skip(1));
                for (step, (a, b)) in ends.enumerate() {
                    let mut pair = [*a; 2];
                    for (corner, way) in pair.iter_mut().zip(ASIDE) {
                        *corner = self.corner(line.u, span.place(step, way, steps), poll)?;
                        if !flat.on_the_way([a, b], way, corner) {
                            return Ok(false);
                        }
                    }
                    aside.push(pair);
                }
                aside.shrink_to_fit();
                span.aside = aside;
            }
        }
        Ok(true)
    }

    /// Halves each column that isn't flat off its lines, and says whether there was one. The lines
    /// must be flat themselves in this number of steps.
    fn split(
        &mut self,
        lines: Vec<Line>,
        steps: usize,
        flat: &Flat,
        poll: &mut Poll<'_>,
    ) -> Result<(Vec<Line>, bool), End> {
        // Lines as close as they get may lie on either side of a sharp bend.
        let closest = Flat {
            chord: flat.chord,
            cos: f64::NEG_INFINITY,
        };
        let mut all: Vec<Line> = Vec::new();
        let mut split = false;
        for mut right in lines {
            if let Some(left) = all.last()
                && joined(left, &right)
                && right.sure != steps
            {
                let last = right.halved == MOST_HALVINGS;
                let flat = if last { &closest } else { flat };
                if self.inside(left, &mut right, steps, flat, poll)? {
                    right.sure = steps;
                } else if last {
                    right.apart = true;
                } else {
                    let middle = self.line(part([left.u, right.u], 0.5), 0.0, poll)?;
                    all.extend(halved(middle, right));
                    split = true;
                    continue;
                }
            }
            all.push(right);
        }
        if split {
            all.reverse();
            all = self.settle(all, steps, flat, poll)?;
        }
        Ok((all, split))
    }

    /// Whether each cell of a column is flat at four places that are neither on its lines nor at a
    /// place that halving finds along them: each [`ASIDE`] of the way from each place beside a step on
    /// the left line to its like on the right line, which were found to lie on the way themselves.
    fn inside(
        &self,
        left: &Line,
        right: &mut Line,
        steps: usize,
        flat: &Flat,
        poll: &mut Poll<'_>,
    ) -> Result<bool, End> {
        let us = [left.u, right.u];
        for (a, b) in left.spans.iter().zip(&mut right.spans) {
            let mut inside = Vec::new();
            for (step, (at_a, at_b)) in a.aside.iter().zip(&b.aside).enumerate() {
                let mut normals = [Vec3::default(); 4];
                for (along, (at_a, at_b)) in ASIDE.into_iter().zip(at_a.iter().zip(at_b)) {
                    let v = [a.place(step, along, steps), b.place(step, along, steps)];
                    for way in ASIDE {
                        let u = part(us, way);
                        let corner = self.corner(u, part(v, way), poll)?;
                        if !flat.on_the_way([at_a, at_b], way, &corner) {
                            return Ok(false);
                        }
                        let [first, second, near, far] = &mut normals;
                        let place = match way.total_cmp(&along) {
                            Ordering::Greater => first,
                            Ordering::Less => second,
                            // On the diagonal, in the near half of it or in the far one.
                            Ordering::Equal if way < 0.5 => near,
                            Ordering::Equal => far,
                        };
                        *place = corner.normal;
                    }
                }
                inside.push(normals);
            }
            // What a list has room for beyond what is in it would add up.
            inside.shrink_to_fit();
            b.inside = inside;
        }
        Ok(true)
    }

    /// Reads the middle of each step of a row as well.
    fn finer(&mut self, u: f64, span: &mut Span, poll: &mut Poll<'_>) -> Result<(), End> {
        let halves = 2.0 * span.row.len().saturating_sub(1) as f64;
        let mut row = Vec::new();
        for (i, &corner) in span.row.iter().enumerate() {
            if i > 0 {
                let way = (2.0 * i as f64 - 1.0) / halves;
                row.push(self.corner(u, part([span.from, span.to], way), poll)?);
            }
            row.push(corner);
        }
        row.shrink_to_fit();
        span.row = row;
        Ok(())
    }
}

/// The place `way` of the way from one end of a range to the other.
fn part([from, to]: [f64; 2], way: f64) -> f64 {
    from + (to - from) * way
}

/// Whether two lines lie side by side: no two places of theirs that belong together are further
/// than `chord` apart. As close in `u` as lines get, those of one outline do. A line that just
/// meets a tip may come back whole, and triangles between it and the tip would fill the hollow of
/// its arc.
fn beside(left: &Line, right: &Line, chord: f64) -> bool {
    let rows = left.spans.iter().zip(&right.spans);
    let mut places = rows.flat_map(|(a, b)| a.ends(FIRST_STEPS).zip(b.ends(FIRST_STEPS)));
    places.all(|(a, b)| a.at.dist(b.at) <= chord)
}

/// Whether the surface between two lines is flat enough, as told by the line in their middle.
fn between(left: &Line, middle: &Line, right: &Line, flat: &Flat) -> bool {
    let spans = [left, middle, right].map(|line| line.spans.len());
    spans[0] == spans[1]
        && spans[1] == spans[2]
        && left
            .spans
            .iter()
            .zip(&middle.spans)
            .zip(&right.spans)
            .all(|((a, m), b)| {
                // A line that was there before may have been read finer.
                let [a, m, b] = [a, m, b].map(|span| span.ends(FIRST_STEPS));
                let mut places = a.zip(m).zip(b);
                places.all(|((a, m), b)| flat.along(&[*a, *m, *b]))
            })
}

/// The triangles as patches of one face, each cut where the surface's own normals turn over as
/// seen along `up`. `error` is how far a piece may lie from the surface, and a normal within
/// `angle` radians of square to `up` is level: give the [`Tolerances::angle`](super::Tolerances)
/// that they are shaded with.
///
/// A corner exactly on that line belongs to both sides, so a triangle with no corner past it on
/// one side is not cut. Nor is one that holds a whole flank of a rib: it leans further than the surface
/// does at any corner, and so does the surface at all three places read between them, to the same side.
/// It looks that way. Without a direction at one of these places, the corners decide.
/// Any other with all three corners on the line is a wall. What is no wider than a hair is left out: it
/// has no direction of its own.
///
/// A triangle with a number that can't be used, or an `up` without a direction, can't be told: it
/// becomes a [`Shape::Box`], which [`shade`](super::shade) leaves unread. An `error` that is not
/// a finite number leaves every patch unread there.
#[must_use]
pub fn patches(
    face: usize,
    solid: usize,
    triangles: &[Triangle],
    up: Vec3,
    error: f64,
    angle: f64,
) -> Vec<Patch> {
    let mut found = Vec::new();
    let level = up.normalized();
    for Triangle { corners, inside } in triangles {
        let [a, b, c] = corners;
        let across = (b.at - a.at).cross(c.at - a.at);
        let usable = across.len().is_finite() && corners.iter().all(|c| finite(c.at));
        // A normal too short or too long to have a direction says as little as one that is no
        // number.
        let normals = corners.map(|corner| corner.normal.normalized());
        let (Some(up), [Some(out_a), Some(out_b), Some(out_c)], true) = (level, normals, usable)
        else {
            found.push(Patch {
                face,
                solid,
                shape: Shape::Box,
                rings: vec![corners.map(|corner| corner.at).to_vec()],
                error,
            });
            continue;
        };
        let Some(normal) = across.normalized() else {
            continue;
        };
        let share = |normal: Vec3| {
            let share = normal.dot(up);
            if share.abs() <= angle { 0.0 } else { share }
        };
        let shares = [
            (a.at, share(out_a)),
            (b.at, share(out_b)),
            (c.at, share(out_c)),
        ];
        // Out of the material, whichever way round the corners run.
        let normal = if normal.dot(out_a + out_b + out_c) < 0.0 {
            -normal
        } else {
            normal
        };
        let mut add = |normal: Vec3, faces: Vec3, ring: Vec<Vec3>| {
            if !is_hair(&ring) {
                found.push(Patch {
                    face,
                    solid,
                    shape: Shape::Piece { normal, faces },
                    rings: vec![ring],
                    error,
                });
            }
        };
        // The plane alone doesn't tell a flank from a wall with a step in it, lower than the chord, nor
        // from a narrow piece of a ball. The surface's own normals inside do. All of them must say so: at
        // one of them there may be a narrow band, and the rest of the surface looks as the corners do.
        let lean = normal.dot(up);
        let most = shares.iter().map(|(_, share)| share.abs());
        // An angle below 0 holds no share for level, as 0 does. One that is no number stays one, and then
        // nothing leans further.
        let most = most.fold(0.0, f64::max) + if angle < 0.0 { 0.0 } else { angle };
        let leans = |normal: &Vec3| {
            let normal = normal.normalized();
            normal.is_some_and(|n| n.dot(up) * lean.signum() > most)
        };
        if lean.abs() > most && inside.iter().all(leans) {
            add(normal, up * lean.signum(), corners.map(|c| c.at).to_vec());
            continue;
        }
        let mut edge_on = true;
        for side in [1.0, -1.0] {
            if shares.iter().any(|(_, share)| share * side > 0.0) {
                edge_on = false;
                add(normal, up * side, facing(&shares, side));
            }
        }
        if edge_on {
            // Its own plane may lean where the surface doesn't.
            let normal = (normal - up * lean).normalized().unwrap_or(normal);
            add(normal, normal, corners.map(|corner| corner.at).to_vec());
        }
    }
    found
}

/// The part of a triangle on one side of the line where its corners' shares change sign.
fn facing(corners: &[(Vec3, f64); 3], side: f64) -> Vec<Vec3> {
    let mut ring = Vec::new();
    for (&(p, at_p), &(q, at_q)) in around(corners) {
        if at_p * side >= 0.0 {
            ring.push(p);
        }
        // Always from the end above the line, so that both sides, and the triangle beyond this
        // edge, are cut at the same point.
        if at_p > 0.0 && at_q < 0.0 {
            ring.push(p.lerp(q, at_p / (at_p - at_q)));
        } else if at_p < 0.0 && at_q > 0.0 {
            ring.push(q.lerp(p, at_q / (at_q - at_p)));
        }
    }
    ring
}

/// Whether a flat ring without dents is so narrow that its two sides are taken as one line.
fn is_hair(ring: &[Vec3]) -> bool {
    let Some(&first) = ring.first() else {
        return true;
    };
    let twice = around(ring).fold(Vec3::default(), |sum, (p, q)| {
        sum + (*p - first).cross(*q - first)
    });
    let longest = around(ring).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max);
    twice.len() <= 2.0 * SAME_LIMIT * longest
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    use cad_values::Vec3;

    use super::super::strips::tests::{near, tolerances, v};
    use super::super::walls::is_wall;
    use super::super::{Halt, Part, Patch, Poll, Shade, Shape, outline_area, shade};
    use super::{ASIDE, Corner, Reading, Triangle, Trimmed, patches, triangles};
    use crate::det;
    use crate::vec_geom::Vec3Geom as _;

    const CHORD: f64 = 0.05;
    const TURN: f64 = 10.0 * PI / 180.0;
    const MOST: usize = 10_000;

    /// A surface by its formula: the point, the normal and the area to a unit of (u, v).
    type Formula = Box<dyn Fn(f64, f64) -> (Vec3, Vec3, f64)>;

    /// A face that is as hard to read as a real one: a line on either end of the range of `u`
    /// has nothing inside, and a point on either end of the range of `v` can't be read.
    struct Face {
        bounds: [[f64; 2]; 2],
        surface: Formula,
        /// The spans of a line that is not on an end.
        spans: fn(f64) -> Option<Vec<[f64; 2]>>,
    }

    impl Trimmed for Face {
        fn bounds(&self) -> [[f64; 2]; 2] {
            self.bounds
        }
        fn spans(&mut self, u: f64) -> Option<Vec<[f64; 2]>> {
            let [from, to] = self.bounds[0];
            if u <= from || u >= to {
                return Some(Vec::new());
            }
            (self.spans)(u)
        }
        fn read(&self, [u, v]: [f64; 2]) -> Option<Reading> {
            let [from, to] = self.bounds[1];
            let (at, normal, scale) = (self.surface)(u, v);
            (v > from && v < to).then_some(Reading { at, normal, scale })
        }
    }

    /// The whole ball about the origin, by longitude and latitude; `out` is 1.0 for the outside
    /// and -1.0 for a hollow. At the poles its normal is noise.
    fn ball(radius: f64, out: f64) -> Face {
        Face {
            bounds: [[0.0, TAU], [-FRAC_PI_2, FRAC_PI_2]],
            surface: Box::new(move |lon, lat| {
                let ((s, c), (up, level)) = (det::sin_cos(lon), det::sin_cos(lat));
                let to = v(level * c, level * s, up);
                let normal = if level < 1e-7 { v(s, 0.0, c) } else { to * out };
                (to * radius, normal, radius * radius * level)
            }),
            spans: |_| Some(vec![[-FRAC_PI_2, FRAC_PI_2]]),
        }
    }

    /// The same ball read the other way round: its poles are the ends of the range of `u`.
    fn ball_on_its_side(radius: f64) -> Face {
        let upright = ball(radius, 1.0).surface;
        Face {
            bounds: [[-FRAC_PI_2, FRAC_PI_2], [0.0, TAU]],
            surface: Box::new(move |lat, lon| upright(lon, lat)),
            spans: |_| Some(vec![[0.0, TAU]]),
        }
    }

    fn ring(large: f64, small: f64) -> Face {
        Face {
            bounds: [[0.0, TAU], [0.0, TAU]],
            surface: Box::new(move |a, b| {
                let ((sa, ca), (sb, cb)) = (det::sin_cos(a), det::sin_cos(b));
                let far = large + small * cb;
                let at = v(far * ca, far * sa, small * sb);
                (at, v(cb * ca, cb * sa, sb), far * small)
            }),
            spans: |_| Some(vec![[0.0, TAU]]),
        }
    }

    /// The level square of 10 × 10.
    fn square(spans: fn(f64) -> Option<Vec<[f64; 2]>>) -> Face {
        Face {
            bounds: [[0.0, 10.0], [0.0, 10.0]],
            surface: Box::new(|x, y| (v(x, y, 0.0), v(0.0, 0.0, 1.0), 1.0)),
            spans,
        }
    }

    fn read(mut face: Face) -> Option<Vec<Triangle>> {
        let stopped = || false;
        triangles(&mut face, CHORD, TURN, MOST, &mut Poll::new(&stopped, None)).unwrap()
    }

    /// The corners of the triangles.
    fn all_corners(triangles: &[Triangle]) -> impl Iterator<Item = &Corner> {
        triangles.iter().flat_map(|t| &t.corners)
    }

    /// The sides of the triangles, each as the corners it ends at.
    fn sides(triangles: &[Triangle]) -> impl Iterator<Item = (Corner, Corner)> {
        let of = |t: &Triangle| {
            let [a, b, c] = t.corners;
            [(a, b), (b, c), (c, a)]
        };
        triangles.iter().flat_map(of)
    }

    /// A triangle whose surface does inside what it does at the corners.
    fn even(corners: [Corner; 3]) -> Triangle {
        let [a, b, c] = corners.map(|corner| corner.normal);
        let inside = [(a + b + c) / 3.0; 3];
        Triangle { corners, inside }
    }

    fn area(triangles: &[Triangle]) -> f64 {
        let twice = |t: &Triangle| {
            let [a, b, c] = &t.corners;
            (b.at - a.at).cross(c.at - a.at).len()
        };
        0.5 * triangles.iter().map(twice).sum::<f64>()
    }

    fn patch_area<'a>(patches: impl IntoIterator<Item = &'a Patch>) -> f64 {
        let stopped = || false;
        let mut poll = Poll::new(&stopped, None);
        patches
            .into_iter()
            .map(|p| outline_area(p, &mut poll).unwrap().unwrap())
            .sum()
    }

    /// Whether a piece lies on the side of the direction.
    fn faces_along(patch: &Patch, up: Vec3) -> bool {
        match patch.shape {
            Shape::Piece { faces, .. } => faces.dot(up) > 0.0,
            _ => panic!("no piece: {patch:?}"),
        }
    }

    #[test]
    fn a_ball_needs_few_pieces() {
        for face in [ball(15.0, 1.0), ball_on_its_side(15.0)] {
            let got = read(face).unwrap();
            assert!(got.len() <= 10_000, "{}", got.len());
            // 4π × 15².
            near(area(&got), 2827.433, 28.27);
            // No corner keeps the noise at a pole: each normal is the way out from the middle,
            // but for the 0.1% of the range that it is read beside it.
            for corner in all_corners(&got) {
                assert!(corner.normal.dot(corner.at) > 15.0 * 0.9999, "{corner:?}");
            }
        }
    }

    #[test]
    fn cutting_at_the_turn_over_line_keeps_all_the_area() {
        let ball = read(ball(15.0, 1.0)).unwrap();
        let whole = area(&ball);
        for up in [v(0.0, 0.0, 1.0), v(0.3, 0.2, 1.0)] {
            let got = patches(4, 2, &ball, up, CHORD, 1e-6);
            assert!(
                got.iter()
                    .all(|p| (p.face, p.solid, p.error) == (4, 2, CHORD))
            );
            near(patch_area(&got), whole, 1e-6 * whole);
            let (above, below): (Vec<&Patch>, Vec<&Patch>) =
                got.iter().partition(|p| faces_along(p, up));
            // 2π × 15².
            near(patch_area(above), 1413.717, 14.14);
            near(patch_area(below), 1413.717, 14.14);
        }
    }

    /// A triangle of 10 × 10 / 2 on a slope of 45°, whose normals have these shares along Z.
    fn sloped(shares: [f64; 3]) -> [Corner; 3] {
        let at = [v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0), v(0.0, 10.0, 10.0)];
        let mut corners = at.into_iter().zip(shares);
        [(); 3].map(|()| {
            let (at, share) = corners.next().unwrap();
            let normal = v(0.0, -det::sqrt(1.0 - share * share), share);
            Corner { at, normal }
        })
    }

    #[test]
    fn a_corner_exactly_on_the_line_belongs_to_both_sides() {
        let up = v(0.0, 0.0, 1.0);
        let whole = 50.0 * det::sqrt(2.0);
        let one = patches(0, 0, &[even(sloped([0.0, -1.0, -1.0]))], up, CHORD, 1e-6);
        assert_eq!(one.len(), 1);
        near(patch_area(&one), whole, 1e-9);
        assert!(!faces_along(&one[0], up));

        let two = patches(0, 0, &[even(sloped([1.0, 0.0, -1.0]))], up, CHORD, 1e-6);
        assert_eq!(two.len(), 2);
        for piece in &two {
            near(patch_area([piece]), 0.5 * whole, 1e-9);
        }
        assert_ne!(faces_along(&two[0], up), faces_along(&two[1], up));
    }

    #[test]
    fn a_ring_is_covered() {
        // 4π² × 20 × 5.
        near(area(&read(ring(20.0, 5.0)).unwrap()), 3947.842, 39.47);
    }

    /// Where a ball turns over, its pieces lie up to the chord beside it. That must neither cover
    /// any of it from outside nor open a hollow, however the pieces lie to the direction.
    #[test]
    fn a_ball_turns_over_without_a_gap_or_a_shadow() {
        for radius in [0.5, 10.0, 40.0] {
            let whole = 4.0 * PI * radius * radius;
            for up in [v(0.0, 0.0, 1.0), v(1.0, 2.0, 3.0), v(0.7, 0.1, -0.2)] {
                // The pieces hold a little less than the ball, and all of them is free.
                let [above, below, covered] = shaded(ball(radius, 1.0), up);
                near(above + below, whole, 0.01 * whole);
                near(above, below, 1e-9 * whole);
                near(covered, 0.0, 0.0);
                let [.., covered] = shaded(ball(radius, -1.0), up);
                near(covered, whole, 0.01 * whole);
            }
        }
    }

    /// Where the outline runs to a tip, a line that only just meets it may come back whole, from
    /// one end of the range to the other. The narrow column beside it would fill the hollow of
    /// that arc with triangles.
    #[test]
    fn a_line_that_is_cut_wrong_at_a_tip_adds_nothing() {
        // The quarter tube of a ring that lies past the plane x = 24: its line at an angle a from
        // the middle starts where (20 + 5 cos b) cos a = 24, and at the tip cos a = 24 / 25.
        let tip = det::acos(24.0 / 25.0);
        let mut face = ring(20.0, 5.0);
        face.bounds = [[-tip, 0.0], [-det::acos(0.8), 0.0]];
        face.spans = |a| {
            let tip = det::acos(24.0 / 25.0);
            if a < -tip * (1.0 - 1.5e-5) {
                return Some(if a < -tip * (1.0 - 5e-6) {
                    Vec::new()
                } else {
                    vec![[-det::acos(0.8), 0.0]]
                });
            }
            let cos = (24.0 / det::cos(a) - 20.0) / 5.0;
            Some(vec![[-det::acos(cos.min(1.0)), 0.0]])
        };
        // ∫ 5 (20 b + 5 sin b) da over 0..tip, b = acos((24 / cos a - 20) / 5), in 1,000,000
        // steps by its middles.
        let steps = 1_000_000;
        let width = tip / f64::from(steps);
        let line = |i: u32| {
            let a = width * (f64::from(i) + 0.5);
            let b = det::acos(((24.0 / det::cos(a) - 20.0) / 5.0).min(1.0));
            5.0 * (20.0 * b + 5.0 * det::sin(b)) * width
        };
        let want: f64 = (0..steps).map(line).sum();
        near(area(&read(face).unwrap()), want, 0.01 * want);
    }

    #[test]
    fn a_piece_edge_on_to_the_view_is_a_wall() {
        let up = v(0.0, 0.0, 1.0);
        let at = |x: f64, z: f64| Corner {
            at: v(x, 0.0, z),
            normal: v(0.0, 1.0, 0.0),
        };
        // Its corners run the other way round than its normals say.
        let triangle = [at(0.0, 0.0), at(10.0, 0.0), at(0.0, 10.0)];
        let got = patches(0, 0, &[even(triangle)], up, CHORD, 1e-6);
        assert_eq!(got.len(), 1);
        near(patch_area(&got), 50.0, 1e-9);
        assert!(is_wall(&got[0].shape, up, 1e-6));
        // It is walked on the side that its normals are on.
        let Shape::Piece { normal, .. } = got[0].shape else {
            panic!("no piece")
        };
        assert!(normal.dist(v(0.0, 1.0, 0.0)) < 1e-12);
    }

    #[test]
    fn an_unreadable_line_is_not_an_empty_one() {
        let mut face = ball(15.0, 1.0);
        face.spans = |u| {
            let known = !(1.0..1.2).contains(&u);
            known.then(|| vec![[-FRAC_PI_2, FRAC_PI_2]])
        };
        assert!(read(face).is_none());

        // Nor is a point that can't be read, or a number that can't be used.
        for (at, scale) in [(f64::NAN, 1.0), (0.0, f64::INFINITY)] {
            let mut face = square(|_| Some(vec![[0.0, 10.0]]));
            face.surface = Box::new(move |x, y| (v(x, y, at), v(0.0, 0.0, 1.0), scale));
            assert!(read(face).is_none());
        }
        let mut face = square(|_| Some(vec![[0.0, 10.0]]));
        face.surface = Box::new(|x, y| (v(x, y, 0.0), v(0.0, 0.0, 0.0), 1.0));
        assert!(read(face).is_none());
        let mut face = square(|_| Some(vec![[0.0, 10.0]]));
        face.bounds[0][1] = f64::NAN;
        assert!(read(face).is_none());
        assert!(read(square(|_| Some(vec![[0.0, f64::NAN]]))).is_none());
    }

    /// The first and the last line find nothing inside, and the ends of each can't be read.
    #[test]
    fn a_flat_face_is_covered_from_end_to_end() {
        let got = read(square(|_| Some(vec![[0.0, 10.0]]))).unwrap();
        // 8 columns of one step.
        assert_eq!(got.len(), 16);
        near(area(&got), 100.0, 1e-9);
    }

    #[test]
    fn a_hole_in_a_face_is_left_out() {
        let holed = |x: f64| {
            let half = det::sqrt((9.0 - (x - 5.0) * (x - 5.0)).max(0.0));
            Some(if half > 0.0 {
                vec![[0.0, 5.0 - half], [5.0 + half, 10.0]]
            } else {
                vec![[0.0, 10.0]]
            })
        };
        // 10 × 10 less π × 3².
        near(area(&read(square(holed)).unwrap()), 71.726, 0.72);
    }

    /// Every line of it is straight either way, so only its twist tells how far off a flat
    /// piece is: 10 at one corner of 100 × 100, and all its normals are within 10° of each other.
    #[test]
    fn a_twisted_face_is_cut_until_its_pieces_lie_on_it() {
        let mut face = square(|_| Some(vec![[0.0, 100.0]]));
        face.bounds = [[0.0, 100.0]; 2];
        face.surface = Box::new(|x, y| {
            let out = v(-y * 1e-3, -x * 1e-3, 1.0);
            (v(x, y, x * y * 1e-3), out / out.len(), out.len())
        });
        for (p, q) in sides(&read(face).unwrap()) {
            let middle = (p.at + q.at) * 0.5;
            near(middle.z, middle.x * middle.y * 1e-3, CHORD);
        }
    }

    /// Read in four steps along v, its ridge shows at the first of them only, and what is on either
    /// side of it and half way along is flat.
    #[test]
    fn a_ridge_at_a_quarter_of_the_way_is_not_cut_off() {
        // 0.3 high at y = 2.5 and 0.5 wide.
        let height = |y: f64| 0.3 * det::exp(-((y - 2.5) / 0.5) * ((y - 2.5) / 0.5));
        let mut face = square(|_| Some(vec![[0.0, 10.0]]));
        face.surface = Box::new(move |x, y| {
            let out = v(0.0, height(y) * (y - 2.5) / 0.125, 1.0);
            (v(x, y, height(y)), out / out.len(), out.len())
        });
        let got = read(face).unwrap();
        assert!(got.len() > 16);
        let highest = all_corners(&got).map(|c| c.at.z).fold(0.0, f64::max);
        near(highest, 0.3, 1e-9);
        for (p, q) in sides(&got) {
            let middle = (p.at + q.at) * 0.5;
            near(middle.z, height(middle.y), CHORD);
        }
    }

    /// A surface over the square of 1 × 1 whose every line is whole.
    fn over_the_unit_square(surface: impl Fn(f64, f64) -> (Vec3, Vec3, f64) + 'static) -> Face {
        Face {
            bounds: [[0.0, 1.0]; 2],
            surface: Box::new(surface),
            spans: |_| Some(vec![[0.0, 1.0]]),
        }
    }

    /// A strip, 2 wide, of a shaft of radius 200 and 600 long, with `count` ribs along it: its
    /// radius is 200 + `height` × sin²(π `count` z / 600), which is 200 and level at the foot of
    /// each. The shaft's length runs along `v` or along `u`.
    fn ribs(count: f64, height: f64, along_v: bool) -> Face {
        over_the_unit_square(move |p, q| {
            let (round, way) = if along_v { (p, q) } else { (q, p) };
            let (s, c) = det::sin_cos(0.01 * round);
            let (wave, slope) = det::sin_cos(PI * count * way);
            let slope = height * 2.0 * wave * slope * PI * count / 600.0;
            let out = v(c, s, -slope);
            let far = rib(count, height, 600.0 * way);
            let scale = 0.01 * far * 600.0 * out.len();
            (v(far * c, far * s, 600.0 * way), out / out.len(), scale)
        })
    }

    /// The radius of that shaft at `z`.
    fn rib(count: f64, height: f64, z: f64) -> f64 {
        let wave = det::sin(PI * count * z / 600.0);
        200.0 + height * wave * wave
    }

    /// The triangles at a fineness of [`CHORD`] and [`TURN`], `None` if they are more than `most`.
    fn within(mut face: Face, most: usize) -> Option<Vec<Triangle>> {
        let running = || false;
        triangles(&mut face, CHORD, TURN, most, &mut Poll::new(&running, None)).unwrap()
    }

    /// How far off the surface the triangles lie at most, looked at where no corner is. `off` tells
    /// it of a point.
    fn furthest(triangles: &[Triangle], off: impl Fn(Vec3) -> f64) -> f64 {
        let ways = [
            [0.43, 0.57, 0.0],
            [0.0, 0.57, 0.43],
            [0.57, 0.0, 0.43],
            [0.21, 0.33, 0.46],
        ];
        let places = triangles.iter().flat_map(|t| {
            let [a, b, c] = &t.corners;
            ways.map(|[along_a, along_b, along_c]| a.at * along_a + b.at * along_b + c.at * along_c)
        });
        places.map(|p| off(p).abs()).fold(0.0, f64::max)
    }

    /// With 16 or 32 ribs, or 200, every place that halving finds at first is at the foot of one.
    #[test]
    fn ribs_as_even_as_the_places_read_are_found() {
        for (count, height) in [
            (16.0, 1.125),
            (32.0, 0.5625),
            (7.0, 1.125),
            (12.0, 1.125),
            (200.0, 0.3),
        ] {
            for along_v in [true, false] {
                let got = within(ribs(count, height, along_v), 200_000).unwrap();
                let off = furthest(&got, |p| {
                    det::sqrt(p.x * p.x + p.y * p.y) - rib(count, height, p.z)
                });
                assert!(off <= CHORD, "{count} ribs, along v: {along_v}: {off}");
            }
        }
        // They take 2 × 8 triangles at least for each step along them, and a step as long as a rib
        // lies on none of them.
        assert_eq!(within(ribs(16.0, 1.125, true), 16 * 16), None);
    }

    /// 16 ridges, 1 high and 62.5 apart, whose feet are level, and as many each way.
    #[test]
    fn ridges_as_even_as_the_places_read_are_found() {
        let height = |u: f64| {
            let t = (16.0 * u).fract();
            16.0 * t * t * (1.0 - t) * (1.0 - t)
        };
        let slope = |u: f64| {
            let t = (16.0 * u).fract();
            16.0 * 32.0 * t * (1.0 - t) * (1.0 - 2.0 * t) / 1000.0
        };
        let ridged = over_the_unit_square(move |p, q| {
            let out = v(-slope(p), 0.0, 1.0);
            let at = v(1000.0 * p, 1000.0 * q, height(p));
            (at, out / out.len(), 1e6 * out.len())
        });
        let got = within(ridged, 200_000).unwrap();
        let off = furthest(&got, |p| p.z - height(p.x / 1000.0));
        assert!(off <= CHORD, "{off}");

        // Every line at a 16th or an 8th is straight and level, whichever way it runs.
        let studded = over_the_unit_square(move |p, q| {
            let out = v(-slope(p) * height(q), -height(p) * slope(q), 1.0);
            let at = v(1000.0 * p, 1000.0 * q, height(p) * height(q));
            (at, out / out.len(), 1e6 * out.len())
        });
        let got = within(studded, 200_000).unwrap();
        let off = furthest(&got, |p| p.z - height(p.x / 1000.0) * height(p.y / 1000.0));
        // The chord along the lines, and as much across them.
        assert!(off <= 2.0 * CHORD, "{off}");
    }

    /// Bumps 1 high in each of the first 8 columns, which rise from level lines, and are level too at
    /// one place read off the lines across the column and at the other one along it.
    #[test]
    fn bumps_between_the_places_read_in_a_cell_are_found() {
        for [a, b] in [ASIDE, [ASIDE[1], ASIDE[0]]] {
            // Level where u is an 8th, and b of the way to the next.
            let across = move |u: f64| {
                let (edge, place) = (det::sin(8.0 * PI * u), det::sin(PI * (8.0 * u - b)));
                let height = edge * edge * place * place;
                let slope = det::sin(16.0 * PI * u) * place * place
                    + edge * edge * det::sin(2.0 * PI * (8.0 * u - b));
                (height, 8.0 * PI * slope)
            };
            // Level where v is a quarter, and at a.
            let along = move |v: f64| {
                let (edge, far) = (det::sin(4.0 * PI * v), v - a);
                let slope = 4.0 * PI * det::sin(8.0 * PI * v) * far * far + 2.0 * edge * edge * far;
                (edge * edge * far * far, slope)
            };
            let most = |height: &dyn Fn(f64) -> (f64, f64)| {
                let places = (0..=4000).map(|i| height(f64::from(i) / 4000.0).0);
                places.fold(0.0, f64::max)
            };
            let scale = 1.0 / (most(&across) * most(&along));
            let height = move |u: f64, v: f64| scale * across(u).0 * along(v).0;
            let bumpy = over_the_unit_square(move |p, q| {
                let ((f, df), (g, dg)) = (across(p), along(q));
                let out = v(-scale * df * g / 1000.0, -scale * f * dg / 1000.0, 1.0);
                let at = v(1000.0 * p, 1000.0 * q, scale * f * g);
                (at, out / out.len(), 1e6 * out.len())
            });
            let got = within(bumpy, 200_000).unwrap();
            // A triangle may be as wide as a column here, and the bump on it far smaller: it is looked
            // at in 20 parts each way.
            let parts = (0..20).flat_map(|i| (0..20 - i).map(move |j| [i, j]));
            let parts: Vec<[f64; 2]> = parts
                .map(|p| p.map(|n| (f64::from(n) + 0.3) / 20.0))
                .collect();
            let places = got.iter().flat_map(|t| {
                let [a, b, c] = &t.corners;
                let place = |[i, j]: &[f64; 2]| a.at * (1.0 - i - j) + b.at * *i + c.at * *j;
                parts.iter().map(place)
            });
            let off = places.map(|p| (p.z - height(p.x / 1000.0, p.y / 1000.0)).abs());
            let off = off.fold(0.0, f64::max);
            // The chord along the lines, and as much across them.
            assert!(off <= 2.0 * CHORD, "{off} in {} triangles", got.len());
        }
    }

    /// 1,000,000 ribs are met at their feet by any two places given in six decimals. They take more
    /// triangles than allowed.
    #[test]
    fn a_million_ribs_are_not_taken_for_none() {
        for along_v in [true, false] {
            assert_eq!(within(ribs(1e6, 0.3, along_v), MOST), None, "{along_v}");
        }
    }

    /// At the foot of 32,768 ribs the lines are as close as they get. What lies between them is
    /// left out.
    #[test]
    fn ribs_closer_than_the_lines_get_are_left_out() {
        let got = within(ribs(32_768.0, 1.0, false), 100_000);
        assert_eq!(got.map(|t| t.len()), Some(0));
    }

    #[test]
    fn reading_counts_its_steps_and_can_be_stopped() {
        let run = |poll: &mut Poll<'_>| triangles(&mut ball(15.0, 1.0), CHORD, TURN, MOST, poll);
        let (running, stopped) = (|| false, || true);
        let mut poll = Poll::new(&running, None);
        let full = run(&mut poll).unwrap().unwrap();
        let used = poll.used();
        // Each corner is read once at least.
        assert!(used > full.len() as u64 / 2, "{used}");
        assert_eq!(
            run(&mut Poll::new(&running, Some(used - 1))),
            Err(Halt::Spent)
        );
        assert!(run(&mut Poll::new(&running, Some(used))).is_ok());
        assert_eq!(run(&mut Poll::new(&stopped, None)), Err(Halt::Stopped));
    }

    /// The level square, whose lines take long to tell.
    struct Slow(Face);

    impl Trimmed for Slow {
        fn bounds(&self) -> [[f64; 2]; 2] {
            self.0.bounds()
        }
        fn spans(&mut self, u: f64) -> Option<Vec<[f64; 2]>> {
            self.0.spans(u)
        }
        fn read(&self, uv: [f64; 2]) -> Option<Reading> {
            self.0.read(uv)
        }
        fn line_steps(&self) -> u32 {
            1000
        }
    }

    #[test]
    fn a_line_counts_as_many_steps_as_the_face_says() {
        let running = || false;
        let used = |face: &mut dyn Trimmed| {
            let mut poll = Poll::new(&running, None);
            assert!(
                triangles(face, CHORD, TURN, MOST, &mut poll)
                    .unwrap()
                    .is_some()
            );
            poll.used()
        };
        let level = || square(|_| Some(vec![[0.0, 10.0]]));
        // 9 lines and the 8 between them; the two on the ends are asked for twice.
        let lines = 9 + 8 + 2;
        assert_eq!(
            used(&mut Slow(level())) - used(&mut level()),
            lines * (1000 - 1)
        );
    }

    #[test]
    fn a_fineness_that_cannot_be_used_reads_nothing() {
        let running = || false;
        for (chord, turn) in [
            (f64::NAN, TURN),
            (0.0, TURN),
            (CHORD, -1.0),
            (CHORD, f64::NAN),
        ] {
            let mut poll = Poll::new(&running, None);
            assert_eq!(
                triangles(&mut ball(15.0, 1.0), chord, turn, MOST, &mut poll),
                Ok(None)
            );
        }
    }

    /// The triangles, if there are no more than `most`, and the steps it took.
    fn at_most(mut face: Face, most: usize) -> (Option<usize>, u64) {
        let running = || false;
        let mut poll = Poll::new(&running, None);
        let got = triangles(&mut face, CHORD, TURN, most, &mut poll).unwrap();
        (got.map(|t| t.len()), poll.used())
    }

    #[test]
    fn a_face_of_too_many_pieces_is_not_told() {
        // 64 columns of 32 steps, and not one triangle fewer.
        for (most, want) in [
            (10_000, Some(4096)),
            (4096, Some(4096)),
            (4095, None),
            (0, None),
        ] {
            assert_eq!(at_most(ball(15.0, 1.0), most).0, want, "{most}");
        }

        // Its normals are noise everywhere, or along v only. The squares keep the noise from
        // repeating at the places read.
        let noisy = |along_u: f64| {
            let mut face = square(|_| Some(vec![[0.0, 10.0]]));
            face.surface = Box::new(move |x, y| {
                let (s, c) = det::sin_cos(x * x * along_u + y * y * 9876.54);
                (v(x, y, 0.0), v(s, c, 0.0), 1.0)
            });
            at_most(face, 100)
        };
        // 9 places for the scale, then 6 steps a line: its spans and 5 places. The two lines on
        // the ends ask for their spans twice. Of the lines, 9 are there at first.
        let first = 9 + 9 * 6 + 2;
        // The 51st column is one too many. With all of them halved 12 times, from the left, no
        // more than 50 + 12 lines were put in the middle of one.
        let (got, used) = noisy(12_345.678);
        assert!(got.is_none() && used <= first + 62 * 6, "{used}");
        // 8 columns, each looked at once in its middle. At 4 steps the 9 lines are read in 8, 4
        // places more; 8 steps would be 128 triangles.
        let (got, used) = noisy(0.0);
        assert!(got.is_none() && used <= first + 8 * 6 + 9 * 4, "{used}");
    }

    /// An upright cylinder, 10 high, its lines once round it.
    fn round(radius: f64) -> Face {
        Face {
            bounds: [[0.0, 10.0], [0.0, TAU]],
            surface: Box::new(move |z, a| {
                let (s, c) = det::sin_cos(a);
                (v(radius * c, radius * s, z), v(c, s, 0.0), radius)
            }),
            spans: |_| Some(vec![[0.0, TAU]]),
        }
    }

    /// A step over an angle t lies r (1 - cos(t / 2)) off the circle, and at 256 steps that is 1.0 for
    /// this radius. The pieces are within the chord or there are none.
    #[test]
    fn a_large_face_is_cut_until_its_pieces_lie_on_it() {
        let radius = 13_300.0;
        let running = || false;
        let cut = |most: usize| {
            let mut poll = Poll::new(&running, None);
            triangles(&mut round(radius), CHORD, TURN, most, &mut poll).unwrap()
        };
        // 2 × 8 columns. 1,024 steps lie 13,300 × (1 - cos(π / 1,024)) = 0.063 off, 2,048 a quarter
        // of that.
        let got = cut(16 * 2048).unwrap();
        assert_eq!(got.len(), 16 * 2048);
        for (p, q) in sides(&got) {
            let middle = (p.at + q.at) * 0.5;
            let far = det::sqrt(middle.x * middle.x + middle.y * middle.y);
            near(far, radius, CHORD);
        }
        for most in [16 * 2048 - 1, 16 * 256, 100] {
            assert_eq!(cut(most), None, "{most}");
        }
    }

    /// Lines that stay too far apart to be joined make no triangle, however many there are, so they
    /// need not be read finer.
    #[test]
    fn lines_that_are_all_apart_are_read_once() {
        for most in [100_000, 40_000] {
            let mut face = square(|_| Some(vec![[0.0, 10.0]]));
            // Each line lies at a height of its own, up to 1,000,000, and its normals are noise.
            face.surface = Box::new(|x, y| {
                let (s, c) = det::sin_cos(y * y * 9876.54);
                let height = 1e6 * det::sin(x * x * 12_345.678);
                (v(x, y, height), v(s, c, 0.0), 1.0)
            });
            let (got, used) = at_most(face, most);
            // The places for the scale, and of each line its spans and 5 places. The two lines on
            // the ends ask for their spans twice.
            assert_eq!(got, Some(0), "{most}");
            assert!(used <= 9 + 32_769 * 6 + 2, "{used}");
        }
    }

    #[test]
    fn a_line_of_too_many_spans_is_not_read() {
        let many = |_| {
            Some(
                (0..1000)
                    .map(|i| [f64::from(i), f64::from(i) + 0.5])
                    .collect(),
            )
        };
        let mut face = square(many);
        face.bounds[1] = [0.0, 1000.0];
        let (got, used) = at_most(face, 100);
        // The places for the scale, and the spans of the first line, asked for twice.
        assert!(got.is_none() && used <= 9 + 2, "{used}");
    }

    /// The lines still to be looked at hold as much as those that are kept.
    #[test]
    fn lines_that_wait_count_too() {
        let mut face = square(|_| Some((0..1000).map(f64::from).map(|v| [v, v + 0.5]).collect()));
        face.bounds[1] = [0.0, 1000.0];
        let (got, used) = at_most(face, 4000);
        // Each of the first 4 lines has 1000 spans of 5 places. The 5th is asked for its spans only.
        // The places for the scale, 5 lines, and again the two on the ends, twice at most.
        assert!(got.is_none() && used <= 9 + 5 + 4 + 4 * 5000, "{used}");
    }

    /// An upright wall has normals that are level but for rounding, and the caller says what is.
    #[test]
    fn a_normal_level_within_the_angle_faces_neither_way() {
        let triangle = |noise: f64| {
            let at = |x: f64, z: f64, noise: f64| Corner {
                at: v(x, 0.0, z),
                normal: v(0.0, 1.0, noise),
            };
            [
                at(0.0, 0.0, noise),
                at(10.0, 0.0, -noise),
                at(0.0, 10.0, 0.9 * noise),
            ]
        };
        // However long the direction is.
        for up in [v(0.0, 0.0, 1.0), v(0.0, 0.0, 1e12)] {
            for (noise, angle, level) in [
                (1e-16, 1e-6, true),
                (0.9e-6, 1e-6, true),
                (0.9e-6, 1e-7, false),
                (1.1e-6, 1e-6, false),
            ] {
                let got = patches(0, 0, &[even(triangle(noise))], up, CHORD, angle);
                let sides = |p: &Patch| match p.shape {
                    Shape::Piece { faces, .. } => faces.dist(v(0.0, 1.0, 0.0)) < 1e-12,
                    _ => panic!("no piece"),
                };
                assert_eq!(got.len(), if level { 1 } else { 2 }, "{noise}, {angle}");
                assert!(got.iter().all(|p| sides(p) == level), "{noise}, {angle}");
            }
        }
    }

    #[test]
    fn a_range_near_the_largest_number_is_read_as_any_other() {
        let mut face = square(|_| Some(vec![[0.9e308, 1.7e308]]));
        face.bounds = [[0.9e308, 1.7e308]; 2];
        face.surface = Box::new(|x, y| {
            let [x, y] = [x, y].map(|c| (c - 0.9e308) / 0.8e308 * 10.0);
            (v(x, y, 0.0), v(0.0, 0.0, 1.0), 1.0)
        });
        let got = read(face).unwrap();
        assert_eq!(got.len(), 16);
        near(area(&got), 100.0, 1e-9);
    }

    #[test]
    fn a_number_that_cannot_be_used_is_never_a_free_piece() {
        let up = v(0.0, 0.0, 1.0);
        let good = sloped([1.0, 0.5, -1.0]);
        let with = |change: fn(&mut Corner)| {
            let mut bad = good;
            change(&mut bad[1]);
            bad
        };
        let nan = f64::NAN;
        let cases = [
            (good, v(0.0, 0.0, 0.0), CHORD),
            (good, v(nan, 0.0, 1.0), CHORD),
            (good, v(0.0, 0.0, f64::INFINITY), CHORD),
            (good, up, nan),
            (good, up, f64::INFINITY),
            (with(|c| c.normal.z = f64::NAN), up, CHORD),
            (with(|c| c.normal.x = f64::INFINITY), up, CHORD),
            (with(|c| c.normal = v(0.0, 0.0, 0.0)), up, CHORD),
            (with(|c| c.normal = v(0.0, 0.0, 1e-300)), up, CHORD),
            (with(|c| c.normal = v(0.0, 0.0, 1e308)), up, CHORD),
            (with(|c| c.at.y = f64::NAN), up, CHORD),
            (with(|c| c.at.y = 1e200), up, CHORD),
        ];
        for (i, (triangle, along, error)) in cases.into_iter().enumerate() {
            let got = patches(0, 0, &[even(triangle)], along, error, 1e-6);
            assert!(!got.is_empty(), "case {i} is lost");
            let parts: Vec<Part> = got.into_iter().map(Part::Exact).collect();
            let running = || false;
            let mut poll = Poll::new(&running, None);
            let got = shade(&parts, up, &tolerances(), &mut poll).unwrap();
            assert!(got.parts.iter().all(|p| *p == Shade::Unread), "case {i}");
        }
    }

    /// From the foot of a rib to its top a piece has corners that are level, or off it by a hair, as on a
    /// fitted curve. It looks the way it leans, as long as the surface inside leans so too. Where a corner
    /// leans as much as the piece, the surface turns over on the way, and it is cut.
    #[test]
    fn a_flank_looks_the_way_it_leans_inside() {
        let up = v(0.0, 0.0, 1.0);
        let out = |share: f64| v(det::sqrt(1.0 - share * share), 0.0, share);
        for side in [1.0, -1.0] {
            // It rises outwards by 0.5 over 10, so it leans by 0.05 / √1.0025 = 0.0499 against `side`.
            // All of it is 50 × √1.0025. The shares of the foot, the top and the places between, and what
            // comes of it along `side`, against it, and as a wall.
            for (foot, top, inside, want) in [
                (0.0, 0.0, [-0.07; 3], [0, 1, 0]),
                (0.001, -0.001, [-0.07; 3], [0, 1, 0]),
                (0.001, 0.001, [-0.07; 3], [0, 1, 0]),
                (0.0, 0.001, [-0.07; 3], [0, 1, 0]),
                (0.045, -0.045, [-0.07; 3], [0, 1, 0]),
                (0.055, -0.045, [-0.07; 3], [1, 1, 0]),
                // The surface inside does what it does at the corners: the piece leans for a step in it.
                (0.01, 0.01, [0.01; 3], [1, 0, 0]),
                (0.0, 0.0, [0.0; 3], [0, 0, 1]),
                (0.01, -0.01, [0.0; 3], [1, 1, 0]),
                // So it does at one of the places, whichever.
                (0.01, 0.01, [0.01, -0.07, -0.07], [1, 0, 0]),
                (0.01, 0.01, [-0.07, 0.01, -0.07], [1, 0, 0]),
                (0.01, 0.01, [-0.07, -0.07, 0.01], [1, 0, 0]),
                // It leans further inside, but not as the piece does.
                (0.01, 0.01, [0.07; 3], [1, 0, 0]),
                // Nothing is known of one place.
                (0.01, 0.01, [-0.07, f64::NAN, -0.07], [1, 0, 0]),
            ] {
                let corner = |x: f64, y: f64, z: f64, share: f64| Corner {
                    at: v(x, y, z * side),
                    normal: out(share * side),
                };
                // However long the normals inside are, if that can be told.
                let long = if foot == 0.001 { 1e6 } else { 1.0 };
                let flank = Triangle {
                    corners: [
                        corner(0.0, 0.0, 0.0, foot),
                        corner(0.0, 10.0, 0.0, foot),
                        corner(0.5, 0.0, 10.0, top),
                    ],
                    inside: inside.map(|share| out(share * side) * long),
                };
                let got = patches(0, 0, &[flank], up, CHORD, 1e-6);
                let share = |patch: &Patch| match patch.shape {
                    Shape::Piece { faces, .. } => faces.dot(up * side),
                    _ => panic!("no piece: {patch:?}"),
                };
                let sides = [1.0, -1.0, 0.0].map(|s| got.iter().filter(|p| share(p) == s).count());
                assert_eq!(sides, want, "{foot}, {top}, {inside:?}");
                // A wall is measured upright.
                let whole = if want[2] == 1 {
                    50.0
                } else {
                    50.0 * det::sqrt(1.0025)
                };
                near(patch_area(&got), whole, 1e-9);
            }
        }
    }

    /// An angle below 0 is taken for none, and with one that is no number nothing leans further than its
    /// corners. An upright piece that is level all over stays a wall with any, and a flank looks the way it
    /// leans with the first.
    #[test]
    fn an_upright_piece_stays_a_wall_at_any_angle() {
        let up = v(0.0, 0.0, 1.0);
        let out = v(0.0, 1.0, 0.0);
        let level = |x: f64, y: f64, z: f64| Corner {
            at: v(x, y, z),
            normal: out,
        };
        // Of what faces which way, along Z.
        let looks = |back: f64, angle: f64| {
            let piece = even([
                level(0.0, 0.0, 0.0),
                level(10.0, 0.0, 0.0),
                level(0.0, back, 10.0),
            ]);
            let leaning = Triangle {
                inside: [v(0.0, 1.0, -back * 0.1); 3],
                ..piece
            };
            let got = patches(0, 0, &[leaning], up, CHORD, angle);
            let [
                Patch {
                    shape: Shape::Piece { faces, .. },
                    ..
                },
            ] = got[..]
            else {
                panic!("{got:?}")
            };
            faces.dot(up)
        };
        for angle in [
            1e-6,
            0.0,
            -1e-6,
            -1.0,
            f64::NEG_INFINITY,
            f64::NAN,
            f64::INFINITY,
        ] {
            near(looks(0.0, angle), 0.0, 0.0);
        }
        // It rises outwards by 0.5 over 10, and looks down.
        for (angle, want) in [
            (1e-6, -1.0),
            (0.0, -1.0),
            (-1e-6, -1.0),
            (-1.0, -1.0),
            (f64::NAN, 0.0),
        ] {
            near(looks(0.5, angle), want, 0.0);
        }
    }

    /// 32 ribs as high as 0.5625 are cut from foot to top. All of their 64 flanks but the lowest and the
    /// topmost lie between two others. The strip is 2 × 600, and up to 0.28% wider and 0.22% longer on
    /// the ribs.
    #[test]
    fn flanks_from_foot_to_top_are_covered() {
        let up = v(0.0, 0.0, 1.0);
        for along_v in [true, false] {
            let [above, below, covered] = shaded(ribs(32.0, 0.5625, along_v), up);
            assert!(
                (1200.0..1206.1).contains(&(covered * 64.0 / 62.0)),
                "{covered}"
            );
            near(above, 1203.0 / 64.0, 0.1);
            near(below, above, 1e-6);
        }
    }

    /// A strip 12 high and 10 wide that looks up by 0.01 wherever it is read, with a step out by 0.075 that is
    /// 0.001 high and lies between those places. The first piece leans down by 0.04 for it, over 1.5, and its
    /// corners and all that was read between them look up.
    #[test]
    fn a_piece_over_a_small_step_looks_as_the_surface_does() {
        let (from, high, out) = (0.45 * 1.5, 0.001, 0.05 * 1.5);
        for along_v in [false, true] {
            let face = over_the_unit_square(move |p, q| {
                let (p, q) = if along_v { (q, p) } else { (p, q) };
                let z = 12.0 * p;
                let past = ((z - from) / high).clamp(0.0, 1.0);
                let steep = past > 0.0 && past < 1.0;
                let slope = if steep { out / high } else { 0.0 } - 0.01;
                let normal = v(1.0, 0.0, -slope);
                let at = v(out * past - 0.01 * z, 10.0 * q, z);
                (at, normal / normal.len(), 120.0 * normal.len())
            });
            let [above, below, covered] = shaded(face, v(0.0, 0.0, 1.0));
            // 120 and next to nothing for the slopes, 0.01 and, in the first piece, 0.04. Only the step
            // itself looks down, 10 × 0.075, and no place read shows it.
            near(above, 120.0, 0.03);
            near(below, 0.0, 0.0);
            near(covered, 0.0, 0.0);
        }
    }

    /// The unit square, looking down by 0.007 but for a band 0.015 wide that looks up by 0.163, steep enough to
    /// lean the whole column it is in the other way. It lies where the surface is read inside one triangle of
    /// that column, and at one place on the diagonal, but not at the other one nor at a corner.
    #[test]
    fn a_band_at_one_place_inside_turns_no_piece_over() {
        for way in ASIDE {
            let from = 0.625 + way * 0.125 - 0.0075;
            let face = over_the_unit_square(move |p, q| {
                let past = (p - from).clamp(0.0, 0.015);
                let slope = if past > 0.0 && past < 0.015 {
                    -0.1655
                } else {
                    0.00698
                };
                let out = v(1.0, 0.0, -slope);
                let at = v(0.00698 * (p - past) - 0.1655 * past, q, p);
                (at, out / out.len(), out.len())
            });
            // The column goes back by 0.00698 × 0.11 - 0.1655 × 0.015 = -0.0017 over 0.125, so its plane looks
            // up by 0.014. Nothing but the band itself, 0.015 of the square, looks up in truth, and no corner
            // is in it. So all of 1 looks down, and nothing is over or under anything.
            let [above, below, covered] = shaded(face, v(0.0, 0.0, 1.0));
            assert_eq!([above, covered], [0.0, 0.0], "{way}: {below}");
            near(below, 1.0, 0.001);
        }
    }

    /// The normal inside a triangle is read on its own side of the cell's diagonal: closer to the corner off it
    /// than to the two on it. In the first triangle of a cell that is the second corner, and in the other
    /// one the last.
    #[test]
    fn the_normal_inside_a_triangle_is_read_there() {
        for face in [ball(15.0, 1.0), ball_on_its_side(15.0), ring(20.0, 5.0)] {
            for (i, triangle) in read(face).unwrap().iter().enumerate() {
                let [own, near_first, near_last] = triangle.inside;
                for normal in triangle.inside {
                    near(normal.len(), 1.0, 1e-12);
                }
                // The other two lie on the diagonal, one in either half.
                let [first, second, last] = triangle.corners.map(|corner| corner.normal);
                let end = if i % 2 == 0 { last } else { second };
                assert!(
                    near_first.dist(first) <= near_first.dist(end) + 1e-12,
                    "{i}"
                );
                assert!(near_last.dist(end) <= near_last.dist(first) + 1e-12, "{i}");
                let far = triangle.corners.map(|c| c.normal.dist(own));
                let off = far[1 + i % 2];
                assert!(
                    far.iter().all(|other| off <= *other + 1e-12),
                    "{i}: {far:?}"
                );
            }
        }
    }

    /// An upright wall that bends unevenly: its normals are square to no side that runs aslant, but all of
    /// them are level, and so is the piece but for rounding.
    #[test]
    fn a_wall_that_bends_unevenly_stays_a_wall() {
        let up = v(0.0, 0.0, 1.0);
        for noise in [0.0, 1e-9, -1e-9] {
            let corner = |x: f64, y: f64, z: f64, [along, across]: [f64; 2]| Corner {
                at: v(x, y, z),
                normal: v(along, across, 0.0),
            };
            let wall = [
                corner(0.0, 0.0, 0.0, [1.0, 0.0]),
                corner(-1.0, 5.0, 0.0, [0.8, 0.6]),
                corner(noise, 0.0, 10.0, [1.0, 0.0]),
            ];
            let got = patches(0, 0, &[even(wall)], up, CHORD, 1e-6);
            assert_eq!(got.len(), 1);
            let Shape::Piece { normal, faces } = got[0].shape else {
                panic!("no piece")
            };
            // Square to (-1, 5).
            let out = v(5.0, 1.0, 0.0) / det::sqrt(26.0);
            assert!(normal.dist(out) < 1e-8 && faces.dist(out) < 1e-8, "{got:?}");
        }
    }

    /// 32 ribs again, 0.45 high, so that each flank is one step from foot to top, and a little further along,
    /// so that no corner is level.
    #[test]
    fn ribs_a_little_off_the_steps_are_covered() {
        let up = v(0.0, 0.0, 1.0);
        for shift in [0.0, 0.02, 0.05, -0.05, 0.1] {
            let face = over_the_unit_square(move |p, q| {
                let z = 600.0 * p;
                let (wave, level) = det::sin_cos(PI * 32.0 * (z + shift) / 600.0);
                let slope = 0.45 * 2.0 * wave * level * PI * 32.0 / 600.0;
                let out = v(1.0, 0.0, -slope);
                let at = v(0.45 * wave * wave, 2.0 * q, z);
                (at, out / out.len(), 1200.0 * out.len())
            });
            // 2 × 600, and 0.14% longer on the ribs: the slope is 0.45 × 32 π / 600 = 0.0754 at most, so the
            // mean of its square is 0.00284, and half of that is added. 62 flanks of 64 lie between two
            // others.
            let want = 1201.7 * 62.0 / 64.0;
            near(shaded(face, up)[2], want, 0.005 * want);
        }
    }

    /// The areas of a face made of pieces: free along `up`, free the other way, covered.
    fn shaded(face: Face, up: Vec3) -> [f64; 3] {
        let pieces = patches(0, 0, &read(face).unwrap(), up, CHORD, 1e-6);
        let parts: Vec<Part> = pieces.into_iter().map(Part::Exact).collect();
        let stopped = || false;
        let got = shade(&parts, up, &tolerances(), &mut Poll::new(&stopped, None)).unwrap();
        got.parts.iter().fold([0.0; 3], |sum, part| {
            let Shade::Measured(s) = part else {
                panic!("a piece is {part:?}")
            };
            near(s.unsure, 0.0, 0.0);
            [sum[0] + s.up, sum[1] + s.down, sum[2] + s.blocked]
        })
    }

    #[test]
    fn a_ball_covers_nothing_and_a_hollow_all_of_itself() {
        for up in [v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0), v(1.0, 2.0, 3.0)] {
            // 2π × 8² each way.
            let [above, below, covered] = shaded(ball(8.0, 1.0), up);
            near(above, 402.124, 4.02);
            near(below, 402.124, 4.02);
            near(covered, 0.0, 1e-3);
            // 4π × 8², but for a band along the rim: seen from there the pieces fold a little
            // beside the line they are cut at, by the chord at most, and a ball lies within d of
            // its rim as seen over 4π × 8 × √(2 × 8 × d) of its surface. Along Z the lines run
            // along the rim, so none of it is lost.
            let rim = 4.0 * PI * 8.0 * det::sqrt(2.0 * 8.0 * CHORD);
            let [_, _, covered] = shaded(ball(8.0, -1.0), up);
            let within = if up.x == 0.0 { 8.04 } else { rim };
            near(covered, 804.248, within);
            // That is far more than it comes to. A face covered all over is known to read low by
            // 1 to 4%, an approximation of this method: no more than that may be lost.
            assert!(covered > 0.96 * 804.248, "{up:?}: {covered}");
        }
    }
}
