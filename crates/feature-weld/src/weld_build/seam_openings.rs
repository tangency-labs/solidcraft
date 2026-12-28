//! A seam over a hole or a notch in one of its flat sheets (B35-9): the run stops before it and starts
//! again after it, as a fillet and a butt weld do.

use std::f64::consts::{PI, TAU};

use cad_geom::track::Track;
use solidcraft_kernel::{Body, EdgeCurveKind};

use super::{
    BuiltWeld, Picked, Result, TOUCH, WeldBuildRefusal, WeldNote, WeldNotice, arr, cross, dot, met_under, run_length, spot_stack, two_largest, vadd,
    vscale, vsub,
};
use crate::weld_seam::{Laid, SeamPiece, lay};

/// How many pieces an edge is read in beside the path. Only where a run ends is read off them, the
/// seam's width before the opening; that the run fits there the seam's own site proves on the exact edges.
const STEPS: u32 = 64;
/// How many places along each piece of the path the sheets are looked for at.
const PLACES: u32 = 16;
/// How far before the picked face a line into it starts (mm).
const BEFORE: f64 = 0.01;
/// The rounding (mm) two numbers read off the parts for one place may differ by.
const HAIR: f64 = 1e-6;
/// Why a seam or a length of it that lies all over openings is refused.
pub(super) const ALL_OPEN: &str = "a hole or a notch interrupts the seam all along the length set: nothing is left to weld there";

/// A seam's start and its path from there.
pub(super) type Run = ([f64; 3], Vec<SeamPiece>);

/// What the openings in its sheets leave of a seam.
pub(super) struct Left {
    /// The runs clear of them; none where they take all of it.
    pub(super) runs: Vec<Run>,
    /// How long the runs are together (mm).
    length: f64,
    /// The sheets with an opening there.
    by: Vec<usize>,
}

/// What the user is told of the openings the lengths of a seam stop at.
#[derive(Default)]
pub(super) struct Stops {
    by: Vec<usize>,
    beads: usize,
    length: f64,
}

/// One piece of a path as a line beside which edges are read.
struct Course {
    track: Track,
    length: f64,
    /// The length of one unit of the track's place: 1, or an arc's radius.
    per: f64,
}

/// A flat face the seam lies on: its sheet, a point on it and its unit normal.
struct Level {
    sheet: usize,
    face: usize,
    on: [f64; 3],
    normal: [f64; 3],
}

/// A stretch of a piece of the path with an edge of sheet `sheet` within the seam's band. `rim`: the
/// edge is of the face's outline, not of a hole in it.
struct Near {
    at: [f64; 2],
    sheet: usize,
    rim: bool,
}

impl Course {
    fn of(piece: &Laid, out: [f64; 3]) -> Self {
        match *piece {
            Laid::Line { a, t, length, .. } => Self { track: Track::Straight { root: a, along: t, way: cross(out, t), off: 0.0 }, length, per: 1.0 },
            Laid::Arc { c, axis, u, radius, sweep, .. } => {
                Self { track: Track::OnFlat { centre: c, n: axis, y: u[0], radius }, length: radius * sweep, per: radius }
            }
        }
    }

    /// The place `t` of the track as a length along the piece from its start; before an arc's start it is
    /// negative.
    fn along(&self, t: f64) -> f64 {
        let s = t * self.per;
        let round = TAU * self.per;
        if matches!(self.track, Track::OnFlat { .. }) && s > 0.5 * (self.length + round) { s - round } else { s }
    }

    /// How far along the piece `p` lies and how far to its side.
    fn place(&self, p: [f64; 3]) -> [f64; 2] {
        let [t, side, _] = self.track.place(p);
        [self.along(t), side]
    }

    fn at(&self, s: f64) -> [f64; 3] {
        self.track.at(s / self.per)
    }

    /// The line `off` to the side of the piece; none within an arc's centre.
    fn beside(&self, off: f64) -> Option<Track> {
        match self.track {
            Track::Straight { root, along, way, .. } => Some(Track::Straight { root, along, way, off }),
            Track::OnFlat { centre, n, y, radius } => (radius + off > 0.0).then_some(Track::OnFlat { centre, n, y, radius: radius + off }),
            Track::OnWall { .. } => None,
        }
    }

    /// The part of the edge piece from `p` to `q` (places) nearer the path than `half`.
    fn clipped(&self, [p, q]: [[f64; 2]; 2], half: f64) -> Option<[f64; 2]> {
        // (a step over the far side of an arc's circle, where its places start again)
        if matches!(self.track, Track::OnFlat { .. }) && (q[0] - p[0]).abs() > PI * self.per {
            return None;
        }
        let rise = q[1] - p[1];
        let [mut from, mut to] = [0.0_f64, 1.0_f64];
        for (room, slope) in [(half - p[1], rise), (half + p[1], -rise)] {
            if slope.abs() < 1e-12 {
                if room <= 0.0 {
                    return None;
                }
            } else if slope > 0.0 {
                to = to.min(room / slope);
            } else {
                from = from.max(room / slope);
            }
        }
        let on = |t: f64| p[0] + (q[0] - p[0]) * t;
        (to > from).then(|| [on(from).min(on(to)), on(from).max(on(to))])
    }

    /// Where the edges of `level`'s face come nearer the piece than `half`. `None` where an edge has no
    /// curve to read.
    fn edges_near(&self, body: &Body, level: &Level, half: f64) -> Option<Vec<Near>> {
        // each loop of the face: the size of its box, and its edges' stretches
        let mut loops: Vec<(f64, Vec<[f64; 2]>)> = Vec::new();
        for edges in body.topology().face_edge_loops(level.face)? {
            let mut near = Vec::new();
            let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
            for (e, _) in edges {
                let e = e as usize;
                let curve = body.edge_curve(e)?;
                let [a, b] = curve.interval();
                let mut places = Vec::new();
                for i in 0..=STEPS {
                    let p = arr(curve.point(a + (b - a) * f64::from(i) / f64::from(STEPS))?);
                    low = [0, 1, 2].map(|k| low[k].min(p[k]));
                    high = [0, 1, 2].map(|k| high[k].max(p[k]));
                    places.push(self.place(p));
                }
                near.extend(places.windows(2).filter_map(|w| self.clipped([w[0], w[1]], half)));
                // exactly where it comes in and goes out, and where it only dips in between two places
                let straight = matches!(body.edge_curve_kind(e), EdgeCurveKind::Line);
                for track in [-half, half].into_iter().filter_map(|off| self.beside(off)) {
                    let met = track.crossings(straight, [a, b], |t| curve.point(t).map(arr))?;
                    near.extend(met.into_iter().map(|t| [self.along(t); 2]));
                }
            }
            loops.push((run_length([low, high]), near));
        }
        // the outline holds the holes, so its box is the largest
        let outline = loops.iter().map(|l| l.0).fold(0.0, f64::max);
        let near = |(size, near): (f64, Vec<[f64; 2]>)| near.into_iter().map(move |at| Near { at, sheet: level.sheet, rim: size >= outline });
        Some(loops.into_iter().flat_map(near).collect())
    }

    /// The stretches of the piece a seam `w` wide fits on, each ending `w` before an opening as it does
    /// before a sheet's end, and the sheets with an opening. `None` where an outline ends the piece: the
    /// path runs off the sheet, or beside its edge, which is no opening. `goes_on`: it is part of a path
    /// that no outline ends, so each opening here is one the path runs on past.
    fn clear(&self, sheets: &[&Body], levels: &[Level], out: [f64; 3], w: f64, goes_on: bool) -> Option<(Vec<[f64; 2]>, Vec<usize>)> {
        // (an edge just at the band's own rim fits)
        let half = w / 2.0 - HAIR;
        let [first, last] = [-half, self.length + half];
        let mut near = Vec::new();
        for level in levels {
            near.extend(self.edges_near(sheets.get(level.sheet)?, level, half)?);
        }
        near.retain(|n| n.at[1] > first && n.at[0] < last);
        near.sort_by(|a, b| a.at[0].total_cmp(&b.at[0]));
        let mut by: Vec<usize> = near.iter().map(|n| n.sheet).collect();
        let mut open: Vec<[f64; 2]> = Vec::new();
        let mut from = first;
        for [next, end] in near.iter().map(|n| n.at).chain([[last, last]]) {
            if next - from > HAIR {
                // between two edges: on the sheets, or over an opening
                let middle = self.at(0.5 * (from + next));
                // (every sheet with the opening: one it takes a whole length of has no edge beside it)
                let off: Vec<usize> = levels.iter().filter(|level| !level.holds(sheets, middle, out)).map(|level| level.sheet).collect();
                if off.is_empty() {
                    open.push([from, next]);
                }
                by.extend(off);
            }
            from = from.max(end);
        }
        let [begins, ends] = [open.first().map_or(last, |o| o[0]), open.last().map_or(first, |o| o[1])];
        if !goes_on && near.iter().any(|n| n.rim && (open.is_empty() || n.at[1] <= begins || n.at[0] >= ends)) {
            return None;
        }
        let held = |[a, b]: [f64; 2]| [if a <= first { 0.0 } else { a + w }, if b >= last { self.length } else { b - w }];
        Some((open.into_iter().map(held).filter(|[a, b]| b - a > TOUCH).collect(), by))
    }
}

impl Level {
    /// Whether the face lies under `p` along the line `out`.
    fn holds(&self, sheets: &[&Body], p: [f64; 3], out: [f64; 3]) -> bool {
        let down = dot(vsub(self.on, p), self.normal) / dot(out, self.normal);
        sheets.get(self.sheet).is_some_and(|b| b.point_lies_on_face(self.face, vadd(p, vscale(out, down)).into(), TOUCH).ok().flatten().is_some())
    }
}

/// Both faces of every sheet the seam goes through, from the first of `places` on the picked face clear of
/// an opening: through a hole the line meets something farther down, or nothing; down a hole's wall, just on
/// its rim, it may meet that wall, and the place is passed over. `None` where one is not flat, or not level
/// with the picked face, at every place.
fn levels(sheets: &[&Body], (picked, face): (usize, usize), out: [f64; 3], places: &[[f64; 3]]) -> Option<Vec<Level>> {
    let level = |(sheet, face): (usize, usize)| {
        let plane = sheets.get(sheet)?.planar_face(face)?;
        let normal = cross(arr(plane.x), arr(plane.y));
        (dot(normal, out).abs() > 0.999).then_some(Level { sheet, face, on: arr(plane.origin), normal })
    };
    let crossed = |&at: &[f64; 3]| -> Option<(f64, Vec<Level>)> {
        let mut deepest = 0.0_f64;
        let mut faces = Vec::new();
        for (sheet, body) in sheets.iter().enumerate() {
            let mut hits = body.face_hits_by_ray(vadd(at, vscale(out, BEFORE)), vscale(out, -1.0)).ok()?;
            hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
            let near = if sheet == picked { hits.iter().position(|h| h.face == face)? } else { 0 };
            let (near, far) = (hits.get(near)?, hits.get(near + 1)?);
            deepest = deepest.max(far.distance);
            faces.extend([(sheet, near.face), (sheet, far.face)]);
        }
        Some((deepest, faces.into_iter().map(level).collect::<Option<Vec<Level>>>()?))
    };
    places.iter().filter_map(crossed).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, levels)| levels)
}

/// The way out of the flat face `face` of `body`.
fn way_out(body: &Body, face: usize) -> Option<[f64; 3]> {
    let plane = body.planar_face(face)?;
    Some(cross(arr(plane.x), arr(plane.y)))
}

/// The pieces of the path of a run on a face that looks along `out`.
fn courses((start, path): (&[f64; 3], &[SeamPiece]), out: [f64; 3]) -> Option<Vec<Course>> {
    Some(lay(*start, path, vscale(out, -1.0), HAIR).ok()?.iter().map(|piece| Course::of(piece, out)).collect())
}

/// The places along `courses` the sheets are looked for at.
fn places(courses: &[Course]) -> Vec<[f64; 3]> {
    courses.iter().flat_map(|c| (0..=PLACES).map(|k| c.at(c.length * f64::from(k) / f64::from(PLACES)))).collect()
}

/// What holes and notches in `sheets` leave of a seam `w` wide along `path` from `start` on face `face` of
/// sheet `picked`. `None` where none lies in its way, and where a sheet is not flat or its outline ends the
/// path: the seam's own refusal stands. `whole`: the path as picked, which a From/To or a length is a part
/// of: one that starts or ends in a notch, or lies all in an opening, is no end of the sheet where the path
/// runs on past it.
pub(super) fn left(
    sheets: &[&Body],
    (picked, face): (usize, usize),
    (start, path): (&[f64; 3], &[SeamPiece]),
    whole: Option<(&[f64; 3], &[SeamPiece])>,
    w: f64,
) -> Option<Left> {
    let out = way_out(sheets.get(picked)?, face)?;
    let whole = whole.filter(|whole| *whole != (start, path));
    let goes_on = whole.is_some_and(|whole| left(sheets, (picked, face), whole, None, w).is_some());
    let courses = courses((start, path), out)?;
    let found = |at: &[[f64; 3]]| levels(sheets, (picked, face), out, at);
    let levels = found(&places(&courses)).or_else(|| found(&places(&self::courses(whole?, out)?)))?;
    let mut left = Left { runs: Vec::new(), length: 0.0, by: Vec::new() };
    // whether the last run goes on into the next piece
    let mut on = false;
    for (course, piece) in courses.iter().zip(path) {
        let (clear, by) = course.clear(sheets, &levels, out, w, goes_on)?;
        left.by.extend(by);
        let mut whole_end = false;
        for [a, b] in clear {
            whole_end = b >= course.length;
            let to = if whole_end { piece.to() } else { course.at(b) };
            let next = match *piece {
                SeamPiece::Line { .. } => SeamPiece::Line { to },
                SeamPiece::Arc { center, turn, .. } => SeamPiece::Arc { center, to, turn },
            };
            match left.runs.last_mut() {
                Some(run) if on && a <= 0.0 => run.1.push(next),
                _ => left.runs.push((course.at(a), vec![next])),
            }
            left.length += b - a;
        }
        on = whole_end;
    }
    if left.by.is_empty() {
        return None;
    }
    // round a closed path the last run goes on into the first
    let closed = path.last().is_some_and(|piece| run_length([piece.to(), *start]) <= HAIR);
    if on && closed && left.runs.len() > 1 && left.runs.first().is_some_and(|run| run_length([run.0, *start]) <= HAIR) {
        let first = left.runs.remove(0);
        if let Some(last) = left.runs.last_mut() {
            last.1.extend(first.1);
        }
    }
    Some(left)
}

/// The sheets under a seam clicked on the top sheet alone whose start lies over a hole, `top` first: the
/// ones lapped under it farther along, or else along the path as picked, `whole`. `None` where openings are
/// not why none lies under the start.
pub(super) fn stack_past(
    parts: &[(&str, &Body)],
    top: &Picked,
    (start, path): (&[f64; 3], &[SeamPiece]),
    whole: (&[f64; 3], &[SeamPiece]),
    w: f64,
) -> Option<Vec<usize>> {
    let out = way_out(parts.get(top.part)?.1, top.index)?;
    let lapped = |at: [f64; 3]| {
        let (hit, under) = met_under(top.part, top.index, at, parts).ok()?.into_iter().next()?;
        if !two_largest(parts.get(under)?.1).contains(&hit.face) {
            return None;
        }
        spot_stack(top.part, top.index, &[], at, parts).ok().filter(|order| order.len() > 1)
    };
    let order = places(&courses((start, path), out)?).into_iter().chain(places(&courses(whole, out)?)).find_map(lapped)?;
    let sheets = order.iter().map(|&i| parts.get(i).map(|p| p.1)).collect::<Option<Vec<_>>>()?;
    left(&sheets, (0, top.index), (start, path), Some(whole), w).map(|_| order)
}

/// Adds the seam `one` to the others of its weld. What is told of the sheets is the same for every
/// length: told once.
pub(super) fn join(all: &mut BuiltWeld, one: BuiltWeld) {
    all.bodies.extend(one.bodies);
    for notice in one.notices {
        // (a gap read on a curved face differs in its last digits from length to length)
        let read_again = matches!(notice, WeldNotice::FitUp { .. }) && all.notices.iter().any(|told| told.to_string() == notice.to_string());
        if !read_again && !all.notices.contains(&notice) {
            all.notices.push(notice);
        }
    }
}

impl Stops {
    /// Counts a length no opening is in the way of.
    pub(super) fn whole(&mut self, (start, path): (&[f64; 3], &[SeamPiece]), body: &Body, face: usize) {
        self.beads += 1;
        self.length += way_out(body, face).and_then(|out| courses((start, path), out)).map_or(0.0, |all| all.iter().map(|c| c.length).sum::<f64>());
    }

    /// Counts what openings leave of a length.
    pub(super) fn cut(&mut self, left: &Left) {
        self.beads += left.runs.len();
        self.length += left.length;
        self.by.extend(&left.by);
    }

    /// What the user, the weld list and the symbol are told, the seam's sheets being `order` of `parts`: nothing where no
    /// opening is in its way.
    ///
    /// # Errors
    /// [`WeldBuildRefusal::Picks`] where openings take all of it.
    pub(super) fn told(mut self, order: &[usize], parts: &[(&str, &Body)]) -> Result<Vec<WeldNotice>> {
        if self.by.is_empty() {
            return Ok(Vec::new());
        }
        if self.beads == 0 {
            return Err(WeldBuildRefusal::Picks(ALL_OPEN));
        }
        self.by.sort_unstable();
        self.by.dedup();
        let names: Vec<&str> = self.by.iter().filter_map(|&k| Some(parts.get(*order.get(k)?)?.0)).collect();
        let beads = match self.beads {
            1 => "1 bead".to_owned(),
            n => format!("{n} beads"),
        };
        let text = format!(
            "a hole or a notch in {} interrupts the seam: the weld stops at it and starts again after it, {beads}, {:.2} mm in all",
            names.join(" and "),
            self.length
        );
        let laid = WeldNotice::BeadsLaid { beads: self.beads, length: self.length };
        Ok(vec![WeldNotice::Groove(WeldNote { text, warning: false }), laid])
    }
}
