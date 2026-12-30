//! A closed outline found in a picture, as the few shapes it was drawn with: a circle, or straight
//! sides, circular arcs and cubic curves joined end to end ([`outline_shapes`]). `SolidCraft`'s
//! Canvas to Sketch calls it for a light sketch.
//!
//! The outline's points lie about a pixel apart, a fraction of a pixel off the drawn edge, and the
//! smoothing of the picture has rounded every corner over the last few pixels. So a corner is where
//! the sides beside it meet, not the outline's own point there, and what lies within
//! [`ROUNDED`] of it says nothing about the sides. All lengths below are in pixels.
//!
//! Between corners the outline is cut into the longest lines and circles that follow it, their
//! ends are moved to where the two neighbours fit it best together, and a curved run that takes
//! more than [`MOST_ARCS`] of them is a free curve, fitted with cubics. Neighbours share their end
//! point exactly, so the shapes always close.
//!
//! References: P. J. Schneider, "An Algorithm for Automatically Fitting Digitized Curves",
//! Graphics Gems, 1990 (the cubics of [`fit_cubics`]).

use cad_values::Vec2;

use crate::plate_layout::circle_fit;
use crate::prelude::*;

/// One shape of an outline. Each starts where the one before it ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutlineShape {
    /// The whole outline: centre and radius.
    Circle(Vec2, f64),
    /// A straight side.
    Line(Vec2, Vec2),
    /// The circular arc from `from` to `to` about `center`, counter-clockwise when `ccw`.
    Arc {
        /// The centre.
        center: Vec2,
        /// Where it starts.
        from: Vec2,
        /// Where it ends.
        to: Vec2,
        /// Whether it runs counter-clockwise from `from` to `to`.
        ccw: bool,
    },
    /// A cubic Bézier by its control points.
    Cubic([Vec2; 4]),
}

/// How far a point may lie off the line, circle or cubic that stands for it. A picture without
/// soft edges leaves steps of up to half a pixel.
const TOLERANCE: f64 = 0.65;
/// How far a point may lie off a shape once its ends are moved to the neighbours'.
const MOVED_TOLERANCE: f64 = 1.2;
/// The length beside a corner that smoothing rounds.
const ROUNDED: f64 = 2.5;
/// The chord on each side of a point its turn is read over.
const CHORD: f64 = 5.0;
/// Cosine of the least turn of a corner, 35 degrees.
const CORNER_COS: f64 = 0.819_152;
/// How far smoothing draws a right-angled corner in, times the sine of half its angle.
const DRAWN_IN: f64 = 1.2;
/// The least length of a straight side beside a corner, and between two curves.
const SIDE_AT_CORNER: f64 = 8.0;
const SIDE_BETWEEN_CURVES: f64 = 20.0;
/// How many times longer a side must be in a run with a free curve, which has flat stretches too.
const SIDE_BY_FREE_CURVE: f64 = 3.0;
/// Cosine of the turn two sides that meet without a corner have at least, 10 degrees.
const CHORDS_COS: f64 = 0.984_808;
/// The most arcs a curved run is made of; one that takes more is a free curve.
const MOST_ARCS: usize = 2;
/// The fewest points an outline or a fitted piece has.
const FEWEST: usize = 4;

/// The shapes a closed outline was drawn with, in its order. `pixel` is the length of a pixel in
/// the units of `outline`. `None` when it is too small to tell, not finite, or no such shapes
/// follow it.
#[must_use]
pub fn outline_shapes(outline: &[Vec2], pixel: f64) -> Option<Vec<OutlineShape>> {
    let origin = *outline.first()?;
    if !(pixel.is_finite() && pixel > 0.0) {
        return None;
    }
    let mut points: Vec<Vec2> = Vec::with_capacity(outline.len());
    for q in outline {
        let q = (*q - origin) * (1.0 / pixel);
        if !(q.x.is_finite() && q.y.is_finite()) {
            return None;
        }
        if points.last().is_none_or(|l| l.dist(q) > 1e-3) {
            points.push(q);
        }
    }
    if points.len() < 3 * FEWEST {
        return None;
    }
    let area = signed_area(&points);
    let shapes = if let Some((c, r)) = whole_circle(&points, area) {
        vec![OutlineShape::Circle(c, r)]
    } else {
        let shapes = join(&parts(&points)?)?;
        // The shapes hold the area the outline does, to half a pixel along it.
        let length: f64 = pairs(&points).map(|(a, b)| a.dist(b)).sum();
        if (shapes_area(&shapes) - area).abs() > length * 0.5 {
            return None;
        }
        shapes
    };
    let back = |q: Vec2| origin + q * pixel;
    Some(
        shapes
            .into_iter()
            .map(|s| match s {
                OutlineShape::Circle(c, r) => OutlineShape::Circle(back(c), r * pixel),
                OutlineShape::Line(a, b) => OutlineShape::Line(back(a), back(b)),
                OutlineShape::Arc {
                    center,
                    from,
                    to,
                    ccw,
                } => OutlineShape::Arc {
                    center: back(center),
                    from: back(from),
                    to: back(to),
                    ccw,
                },
                OutlineShape::Cubic(p) => OutlineShape::Cubic(p.map(back)),
            })
            .collect(),
    )
}

/// The consecutive pairs of a closed row, the last with the first.
fn pairs(p: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    p.iter().copied().zip(p.iter().copied().cycle().skip(1))
}

fn signed_area(p: &[Vec2]) -> f64 {
    pairs(p).map(|(a, b)| a.cross(b)).sum::<f64>() * 0.5
}

/// The area the shapes go round: arcs and cubics by chords.
fn shapes_area(shapes: &[OutlineShape]) -> f64 {
    let mut p = Vec::new();
    for s in shapes {
        match *s {
            OutlineShape::Circle(..) => {}
            OutlineShape::Line(a, _) => p.push(a),
            OutlineShape::Arc {
                center,
                from,
                to,
                ccw,
            } => {
                let (u, v) = (from - center, to - center);
                let turn = arc_turn(u, v, ccw);
                p.extend((0..96).map(|i| {
                    let a = turn * f64::from(i) / 96.0;
                    let (s, c) = crate::det::sin_cos(a);
                    center + u * c + u.perp() * s
                }));
            }
            OutlineShape::Cubic(b) => p.extend((0..16).map(|i| cubic_at(&b, f64::from(i) / 16.0))),
        }
    }
    signed_area(&p)
}

/// The angle from `u` to `v` the way the arc runs, signed.
fn arc_turn(u: Vec2, v: Vec2, ccw: bool) -> f64 {
    let turn = crate::det::atan2(u.cross(v), u.dot(v));
    match (ccw, turn > 0.0) {
        (true, false) => turn + std::f64::consts::TAU,
        (false, true) => turn - std::f64::consts::TAU,
        _ => turn,
    }
}

/// The circle the whole outline is. A small square is near a circle too, so a small one must be
/// nearer to it.
fn whole_circle(p: &[Vec2], area: f64) -> Option<(Vec2, f64)> {
    let (c, r, off) = circle_fit(p)?;
    let round = area.abs() > 0.9 * std::f64::consts::PI * r * r;
    (round && off <= TOLERANCE.min(0.07 * r)).then_some((c, r))
}

/// What a run of points lies on.
#[derive(Clone, Copy, Debug)]
enum Form {
    /// Through the point, along the unit direction the outline runs.
    Line(Vec2, Vec2),
    Circle(Vec2, f64),
    Free,
}

impl Form {
    fn off(&self, q: Vec2) -> f64 {
        match *self {
            Form::Line(p, d) => (q - p).cross(d).abs(),
            Form::Circle(c, r) => (q.dist(c) - r).abs(),
            Form::Free => 0.0,
        }
    }

    fn farthest(&self, p: &[Vec2]) -> f64 {
        p.iter().map(|q| self.off(*q)).fold(0.0, f64::max)
    }
}

/// A run of the outline on one form, and where it starts: a corner, or a smooth change.
struct Part {
    form: Form,
    points: Vec<Vec2>,
    start: Vec2,
    corner: bool,
}

/// The least-squares line through the points, along the way they run.
fn line_fit(p: &[Vec2]) -> Option<Form> {
    let (first, last) = (*p.first()?, *p.last()?);
    let k = 1.0 / p.len() as f64;
    let mean = p.iter().fold(Vec2::new(0.0, 0.0), |s, q| s + *q) * k;
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for q in p {
        let d = *q - mean;
        sxx += d.x * d.x;
        syy += d.y * d.y;
        sxy += d.x * d.y;
    }
    let half = (sxx - syy) * 0.5;
    let root = (half * half + sxy * sxy).sqrt();
    let d = if half >= 0.0 {
        Vec2::new(half + root, sxy)
    } else {
        Vec2::new(sxy, root - half)
    }
    .normalized()?;
    Some(Form::Line(
        mean,
        if d.dot(last - first) < 0.0 {
            d * -1.0
        } else {
            d
        },
    ))
}

fn round_fit(p: &[Vec2]) -> Option<Form> {
    circle_fit(p).map(|(c, r, _)| Form::Circle(c, r))
}

/// The line, else the circle, the points lie on.
fn one_form(p: &[Vec2]) -> Option<Form> {
    let holds = |f: &Form| f.farthest(p) <= TOLERANCE;
    line_fit(p)
        .filter(holds)
        .or_else(|| round_fit(p).filter(holds))
}

/// A corner of the outline: the point of it nearest, and where the sides meet.
struct Corner {
    index: usize,
    at: Vec2,
}

/// The corners: points the outline turns sharply at, whose sides meet no farther from it than
/// smoothing would have drawn a sharp corner in. A small round stays a round.
fn corners(p: &[Vec2]) -> Vec<Corner> {
    let n = p.len();
    let at = |i: usize| p.get(i % n).copied().unwrap_or_default();
    // The first point at least `reach` away along the outline, forwards or back.
    let step = |i: usize, back: bool, reach: f64| {
        let (mut j, mut gone) = (i, 0.0);
        for _ in 0..n {
            if gone >= reach {
                break;
            }
            let k = if back { (j + n - 1) % n } else { (j + 1) % n };
            gone += at(j).dist(at(k));
            j = k;
        }
        j
    };
    // The cosine of the turn at each point, 1 for straight on.
    let turn: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b) = (
                at(i) - at(step(i, true, CHORD)),
                at(step(i, false, CHORD)) - at(i),
            );
            a.normalized()
                .zip(b.normalized())
                .map_or(1.0, |(a, b)| a.dot(b))
        })
        .collect();
    let turn_at = |i: usize| turn.get(i % n).copied().unwrap_or(1.0);
    let mut sharp: Vec<usize> = Vec::new();
    for i in 0..n {
        let t = turn_at(i);
        if t >= CORNER_COS {
            continue;
        }
        let (mut j, end) = (step(i, true, CHORD), step(i, false, CHORD));
        let mut best = true;
        while j != end {
            // The first of equal ones is the corner.
            if j != i && (turn_at(j) < t || (turn_at(j) <= t && j < i)) {
                best = false;
                break;
            }
            j = (j + 1) % n;
        }
        if best {
            sharp.push(i);
        }
    }
    let side = |i: usize, back: bool| {
        let (mut j, end) = (step(i, back, ROUNDED), step(i, back, ROUNDED + 2.0 * CHORD));
        let mut run = vec![at(j)];
        while j != end && run.len() < n {
            j = if back { (j + n - 1) % n } else { (j + 1) % n };
            // Not past the next corner.
            if sharp.contains(&j) {
                run.truncate(run.len().saturating_sub(2));
                break;
            }
            run.push(at(j));
        }
        run
    };
    let mut out = Vec::new();
    for &index in &sharp {
        let (before, after) = (side(index, true), side(index, false));
        let here = at(index);
        if before.len() < 3 || after.len() < 3 {
            out.push(Corner { index, at: here });
            continue;
        }
        let (Some(a), Some(b)) = (line_fit(&before), line_fit(&after)) else {
            continue;
        };
        let (Form::Line(_, u), Form::Line(_, v)) = (a, b) else {
            continue;
        };
        // `u` leads away from the corner, as `v` does.
        let half = ((1.0 - u.dot(v)) * 0.5).max(0.01).sqrt();
        if let Some(q) = meets(&a, &b)
            .into_iter()
            .min_by(|x, y| x.dist(here).total_cmp(&y.dist(here)))
            && q.dist(here) <= (DRAWN_IN / half).min(8.0)
        {
            out.push(Corner { index, at: q });
        }
    }
    out
}

/// The points two forms share.
fn meets(a: &Form, b: &Form) -> Vec<Vec2> {
    match (*a, *b) {
        (Form::Line(p, u), Form::Line(q, v)) => {
            let k = u.cross(v);
            if k.abs() < 1e-3 {
                Vec::new()
            } else {
                vec![p + u * ((q - p).cross(v) / k)]
            }
        }
        (Form::Line(p, d), Form::Circle(c, r)) | (Form::Circle(c, r), Form::Line(p, d)) => {
            let foot = p + d * (c - p).dot(d);
            let room = r * r - foot.dist(c) * foot.dist(c);
            if room < 0.0 {
                Vec::new()
            } else {
                vec![foot + d * room.sqrt(), foot - d * room.sqrt()]
            }
        }
        (Form::Circle(c, r), Form::Circle(e, s)) => {
            let gap = c.dist(e);
            let Some(u) = (e - c).normalized() else {
                return Vec::new();
            };
            let along = (gap * gap + r * r - s * s) / (2.0 * gap);
            let room = r * r - along * along;
            if room < 0.0 {
                Vec::new()
            } else {
                vec![
                    c + u * along + u.perp() * room.sqrt(),
                    c + u * along - u.perp() * room.sqrt(),
                ]
            }
        }
        _ => Vec::new(),
    }
}

/// Where two forms run smoothly into each other, when they come within `room` of touching.
fn touches(a: &Form, b: &Form, room: f64) -> Option<Vec2> {
    match (*a, *b) {
        (Form::Line(p, d), Form::Circle(c, r)) | (Form::Circle(c, r), Form::Line(p, d)) => {
            let foot = p + d * (c - p).dot(d);
            ((foot.dist(c) - r).abs() <= room).then_some(foot)
        }
        (Form::Circle(c, r), Form::Circle(e, s)) => {
            let gap = c.dist(e);
            let u = (e - c).normalized()?;
            if (gap - r - s).abs() <= room {
                return Some(c + u * (r + (gap - r - s) * 0.5));
            }
            // One inside the other: they touch on the far side of the smaller one's centre.
            ((gap - (r - s).abs()).abs() <= room)
                .then(|| if r >= s { c + u * r } else { e - u * s })
        }
        _ => None,
    }
}

/// The point two neighbours meet in: near `near`, their own or the outline's.
fn joint(a: &Form, b: &Form, near: Vec2, corner: bool) -> Vec2 {
    let size = [a, b]
        .iter()
        .map(|f| if let Form::Circle(_, r) = f { *r } else { 0.0 })
        .fold(0.0, f64::max);
    if !corner
        && let Some(q) = touches(a, b, 0.8)
        && q.dist(near) <= 4.0 + 2.0 * size.sqrt()
    {
        return q;
    }
    // Two sides that hold a small angle meet far from where smoothing leaves the corner.
    let reach = |q: Vec2| {
        let turned = |f: &Form| along(f, q, Vec2::X);
        let slant = turned(a)
            .zip(turned(b))
            .map_or(1.0, |(u, v)| u.cross(v).abs());
        if corner { 2.0 / slant.max(0.5) } else { 4.0 }
    };
    meets(a, b)
        .into_iter()
        .filter(|q| q.dist(near) <= reach(*q))
        .min_by(|x, y| x.dist(near).total_cmp(&y.dist(near)))
        .unwrap_or(near)
}

/// A piece of a run of points, `from..=to`.
#[derive(Clone, Copy, Debug)]
struct Piece {
    form: Form,
    from: usize,
    to: usize,
}

/// The end of the longest run from `from` that `fit` holds within the tolerance.
fn longest(
    p: &[Vec2],
    from: usize,
    fit: impl Fn(&[Vec2]) -> Option<Form>,
) -> Option<(Form, usize)> {
    let held = |to: usize| {
        let run = p.get(from..=to)?;
        fit(run).filter(|f| f.farthest(run) <= TOLERANCE)
    };
    let last = p.len().checked_sub(1)?;
    let mut good = (from + FEWEST - 1).min(last);
    let mut form = held(good)?;
    let mut bad = None;
    let mut step = FEWEST;
    while good < last && bad.is_none() {
        let to = (good + step).min(last);
        match held(to) {
            Some(f) => (form, good, step) = (f, to, step * 2),
            None => bad = Some(to),
        }
    }
    while let Some(b) = bad
        && b > good + 1
    {
        let to = good + (b - good) / 2;
        match held(to) {
            Some(f) => (form, good) = (f, to),
            None => bad = Some(to),
        }
    }
    Some((form, good))
}

/// The longest lines and circles, one after the other.
fn greedy(p: &[Vec2]) -> Vec<Piece> {
    let last = p.len().saturating_sub(1);
    let mut out: Vec<Piece> = Vec::new();
    let mut from = 0;
    while from < last {
        let line = longest(p, from, line_fit);
        let round = longest(p, from, round_fit);
        let next = match (line, round) {
            (Some(l), Some(r)) if (l.1 - from) as f64 >= 0.75 * (r.1 - from) as f64 => l,
            (_, Some(r)) => r,
            (Some(l), None) => l,
            (None, None) => (Form::Free, (from + FEWEST).min(last)),
        };
        // What is left over is too short to say anything.
        let to = if last - next.1 < FEWEST { last } else { next.1 };
        out.push(Piece {
            form: next.0,
            from,
            to,
        });
        from = to;
    }
    out
}

/// Fits each piece again to its middle, where its neighbours don't bend it.
fn refit(p: &[Vec2], piece: &mut Piece) {
    let trim = (piece.to - piece.from) * 3 / 20;
    let Some(run) = p.get(piece.from + trim..=piece.to - trim) else {
        return;
    };
    let fitted = match piece.form {
        Form::Line(..) => line_fit(run),
        Form::Circle(..) => round_fit(run),
        Form::Free => None,
    };
    if let Some(f) = fitted {
        piece.form = f;
    }
}

/// Moves the change from `a` to `b` to where the two together follow the points best.
fn shift(p: &[Vec2], a: &mut Piece, b: &mut Piece) {
    if matches!(a.form, Form::Free) || matches!(b.form, Form::Free) {
        return;
    }
    let (from, to) = (a.from.midpoint(a.to), b.from.midpoint(b.to));
    let Some(run) = p.get(from..=to) else { return };
    let square = |f: &Form, q: Vec2| f.off(q) * f.off(q);
    let mut sum: f64 = run.iter().map(|q| square(&b.form, *q)).sum();
    let (mut best, mut at) = (f64::INFINITY, a.to);
    for (i, q) in run.iter().enumerate() {
        sum += square(&a.form, *q) - square(&b.form, *q);
        if sum < best {
            (best, at) = (sum, from + i);
        }
    }
    let at = at.clamp(a.from + 1, b.to - 1);
    (a.to, b.from) = (at, at);
}

/// An arc too shallow to tell from a line, as one.
fn flattened(p: &[Vec2], x: &mut Piece) {
    if let Form::Circle(_, r) = x.form
        && let Some(run) = p.get(x.from..=x.to)
        && span(p, x) * span(p, x) < 8.0 * r * 2.0 * TOLERANCE
        && let Some(line) = line_fit(run).filter(|f| f.farthest(run) <= TOLERANCE)
    {
        x.form = line;
    }
}

/// The lines and circles that follow an open run of points.
fn pieces(p: &[Vec2]) -> Vec<Piece> {
    let last = p.len().saturating_sub(1);
    if let Some(form) = one_form(p) {
        return vec![Piece {
            form,
            from: 0,
            to: last,
        }];
    }
    let mut out = greedy(p);
    for _ in 0..4 {
        for x in &mut out {
            refit(p, x);
        }
        let mut rest = out.as_mut_slice();
        while let [a, b, ..] = rest {
            shift(p, a, b);
            rest = rest.get_mut(1..).unwrap_or_default();
        }
    }
    for x in &mut out {
        flattened(p, x);
    }
    // Two that are one, and a short one its neighbours do without.
    let mut i = 0;
    while let Some([a, b]) = out
        .get(i..i + 2)
        .and_then(|w| <[Piece; 2]>::try_from(w).ok())
    {
        if let Some(form) = p.get(a.from..=b.to).and_then(one_form) {
            out.splice(
                i..i + 2,
                [Piece {
                    form,
                    from: a.from,
                    to: b.to,
                }],
            );
            i = i.saturating_sub(1);
            continue;
        }
        if let Some(c) = out.get(i + 2).copied()
            && b.to - b.from <= 12
        {
            let middle = b.from.midpoint(b.to);
            let (mut a, mut c) = (Piece { to: middle, ..a }, Piece { from: middle, ..c });
            shift(p, &mut a, &mut c);
            let holds = |x: &Piece| {
                !matches!(x.form, Form::Free)
                    && p.get(x.from..=x.to)
                        .is_some_and(|r| x.form.farthest(r) <= TOLERANCE * 1.2)
            };
            if holds(&a) && holds(&c) {
                out.splice(i..i + 3, [a, c]);
                continue;
            }
        }
        i += 1;
    }
    out
}

/// The piece's length, end to end.
fn span(p: &[Vec2], x: &Piece) -> f64 {
    p.get(x.from)
        .zip(p.get(x.to))
        .map_or(0.0, |(a, b)| a.dist(*b))
}

/// Whether the line is a side of its own, and not the flat stretch of a curve.
fn is_side(p: &[Vec2], x: &Piece, count: usize, closed: bool, times: f64) -> bool {
    let end = !closed && (x.from == 0 || x.to + 1 >= p.len());
    let least = if count == 1 {
        0.0
    } else if end {
        SIDE_AT_CORNER
    } else {
        SIDE_BETWEEN_CURVES
    };
    matches!(x.form, Form::Line(..)) && span(p, x) >= least * times
}

/// The pieces of a run with every curved stretch of more than [`MOST_ARCS`] arcs made one free curve.
fn grouped(p: &[Vec2], closed: bool) -> Vec<Piece> {
    let all = pieces(p);
    // Two sides that hardly turn where they meet are chords of a curve.
    let chords = |w: &[Piece]| match w {
        [
            Piece {
                form: Form::Line(_, u),
                ..
            },
            Piece {
                form: Form::Line(_, v),
                ..
            },
        ] => u.dot(*v) > CHORDS_COS,
        _ => false,
    };
    if all.windows(2).any(chords) {
        return vec![Piece {
            form: Form::Free,
            from: 0,
            to: p.len().saturating_sub(1),
        }];
    }
    let out = grouped_by(p, &all, closed, 1.0);
    if out.len() > 1 && out.iter().any(|x| matches!(x.form, Form::Free)) {
        grouped_by(p, &all, closed, SIDE_BY_FREE_CURVE)
    } else {
        out
    }
}

fn grouped_by(p: &[Vec2], all: &[Piece], closed: bool, times: f64) -> Vec<Piece> {
    let side = |x: &Piece| is_side(p, x, all.len(), closed, times);
    let mut out = Vec::new();
    let mut rest = all;
    while let Some(first) = rest.first() {
        if side(first) {
            out.push(*first);
            rest = rest.get(1..).unwrap_or_default();
            continue;
        }
        let count = rest.iter().take_while(|x| !side(x)).count();
        let (curved, after) = rest.split_at(count);
        let Some(end) = curved.last() else { break };
        // A small round may be too short for a circle of its own; the sides beside it tell it.
        let round = out
            .last()
            .zip(after.first())
            .and_then(|(a, b): (&Piece, _)| {
                round_between(&a.form, &b.form, p.get(first.from..=end.to)?)
            });
        if let Some([from, _, center]) = round {
            out.push(Piece {
                form: Form::Circle(center, from.dist(center)),
                from: first.from,
                to: end.to,
            });
        } else if few_arcs(curved) {
            out.extend_from_slice(curved);
        } else {
            out.push(Piece {
                form: Form::Free,
                from: first.from,
                to: end.to,
            });
        }
        rest = after;
    }
    out
}

/// Whether lines and at most [`MOST_ARCS`] arcs make up the pieces.
fn few_arcs(x: &[Piece]) -> bool {
    let arcs = x
        .iter()
        .filter(|x| matches!(x.form, Form::Circle(..)))
        .count();
    (1..=MOST_ARCS).contains(&arcs) && !x.iter().any(|x| matches!(x.form, Form::Free))
}

/// The outline cut into runs on one form each, in order, its first where a side or a corner starts.
fn parts(p: &[Vec2]) -> Option<Vec<Part>> {
    let n = p.len();
    let mut out = Vec::new();
    let found = corners(p);
    if found.is_empty() {
        return Some(smooth_parts(p));
    }
    for (i, corner) in found.iter().enumerate() {
        let next = found.get((i + 1) % found.len())?;
        let count = (next.index + n - corner.index - 1) % n + 1;
        let run: Vec<Vec2> = p
            .iter()
            .cycle()
            .skip(corner.index)
            .take(count + 1)
            .copied()
            .collect();
        let inner = inner_run(&run);
        if inner.len() < FEWEST {
            let d = (next.at - corner.at).normalized()?;
            out.push(Part {
                form: Form::Line(corner.at, d),
                points: Vec::new(),
                start: corner.at,
                corner: true,
            });
            continue;
        }
        for x in grouped(inner, false) {
            let points = inner.get(x.from..=x.to)?.to_vec();
            let corner_here = x.from == 0;
            let start = if corner_here {
                corner.at
            } else {
                *points.first()?
            };
            out.push(Part {
                form: x.form,
                points,
                start,
                corner: corner_here,
            });
        }
    }
    Some(out)
}

/// The points of a run between two corners that smoothing left alone.
fn inner_run(run: &[Vec2]) -> &[Vec2] {
    let rounded = |points: &mut dyn Iterator<Item = &Vec2>| {
        let (mut gone, mut count, mut last) = (0.0, 0, None::<Vec2>);
        for q in points {
            gone += last.map_or(0.0, |l| l.dist(*q));
            if gone >= ROUNDED {
                break;
            }
            last = Some(*q);
            count += 1;
        }
        count
    };
    let (skip, drop) = (rounded(&mut run.iter()), rounded(&mut run.iter().rev()));
    run.get(skip..run.len().saturating_sub(drop))
        .unwrap_or_default()
}

/// The parts of an outline without a corner, which has no natural first point: it is read from the
/// middle of its longest straight side, or of its longest piece when it has none, so that every
/// change lies inside the run. The two halves of that piece are one again afterwards.
fn smooth_parts(p: &[Vec2]) -> Vec<Part> {
    let first = pieces(p);
    let longest = |side: bool| {
        let fits = |x: &&Piece| {
            !side || (matches!(x.form, Form::Line(..)) && span(p, x) >= SIDE_BETWEEN_CURVES)
        };
        first.iter().filter(fits).max_by_key(|x| x.to - x.from)
    };
    let side = longest(true);
    let start = side
        .or_else(|| longest(false))
        .map_or(0, |x| x.from.midpoint(x.to));
    let run: Vec<Vec2> = p
        .iter()
        .cycle()
        .skip(start)
        .take(p.len() + 1)
        .copied()
        .collect();
    let last = run.len() - 1;
    let mut found = if side.is_some() {
        grouped(&run, true)
    } else {
        pieces(&run)
    };
    // The two halves, and what they lie on.
    let halves = found
        .first()
        .zip(found.last())
        .map(|(a, b)| (*a, *b))
        .filter(|_| found.len() > 2);
    let whole = halves.and_then(|(a, b)| {
        let mut points = run.get(b.from..=b.to)?.to_vec();
        points.extend(run.get(a.from + 1..=a.to)?);
        let form = match (a.form, b.form) {
            (Form::Line(..), Form::Line(..)) => line_fit(&points),
            (Form::Circle(..), Form::Circle(..)) => round_fit(&points),
            _ => None,
        };
        Some(Part {
            form: form.filter(|f| f.farthest(&points) <= 1.5 * TOLERANCE)?,
            start: *points.first()?,
            points,
            corner: false,
        })
    });
    if side.is_none() && !(whole.is_some() && found.get(1..).is_some_and(few_arcs)) {
        found = vec![Piece {
            form: Form::Free,
            from: 0,
            to: last,
        }];
        return part_of(&run, found.iter());
    }
    match whole {
        Some(whole) => {
            let count = found.len();
            std::iter::once(whole)
                .chain(part_of(&run, found.iter().take(count - 1).skip(1)))
                .collect()
        }
        None => part_of(&run, found.iter()),
    }
}

fn part_of<'a>(run: &[Vec2], found: impl Iterator<Item = &'a Piece>) -> Vec<Part> {
    found
        .filter_map(|x| {
            let points = run.get(x.from..=x.to)?.to_vec();
            Some(Part {
                form: x.form,
                start: *points.first()?,
                points,
                corner: false,
            })
        })
        .collect()
}

/// The arc that runs smoothly out of the line `before` into the line `after`, as near the points as
/// one can: where it starts and ends, and its centre. `None` for sides that hardly turn, and when
/// it leaves the points.
fn round_between(before: &Form, after: &Form, points: &[Vec2]) -> Option<[Vec2; 3]> {
    let (Form::Line(_, u), Form::Line(_, v)) = (*before, *after) else {
        return None;
    };
    let corner = *meets(before, after).first()?;
    // Half the angle the two sides hold between them: the arc's apex is `r / sin - r` from the
    // corner, its ends `r / tan`.
    let turn = u.dot(v);
    let (sin, cos) = (
        ((1.0 + turn) * 0.5).max(0.0).sqrt(),
        ((1.0 - turn) * 0.5).max(0.0).sqrt(),
    );
    if cos < 0.05 || sin < 0.05 {
        return None;
    }
    let into = (v - u).normalized()?;
    // Each point near the apex tells the radius of the circle in the corner that goes through it.
    let middle = points.len() / 4..points.len() - points.len() / 4;
    let apex = points.get(middle)?;
    let gap = apex
        .iter()
        .map(|q| q.dist(corner))
        .fold(f64::INFINITY, f64::min);
    let mut radius = gap * sin / (1.0 - sin);
    for _ in 0..8 {
        let center = corner + into * (radius / sin);
        let off = apex.iter().map(|q| q.dist(center) - radius).sum::<f64>() / apex.len() as f64;
        // A larger radius moves the arc into the corner's inside by `1 / sin - 1`.
        radius -= off * sin / (1.0 - sin);
    }
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let (center, reach) = (corner + into * (radius / sin), radius * cos / sin);
    (Form::Circle(center, radius).farthest(points) <= 1.5 * TOLERANCE).then_some([
        corner - u * reach,
        corner + v * reach,
        center,
    ])
}

/// The parts as shapes that share their ends.
fn join(parts: &[Part]) -> Option<Vec<OutlineShape>> {
    let n = parts.len();
    let mut ends: Vec<Vec2> = parts
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let before = parts.get((i + n - 1) % n).map_or(Form::Free, |b| b.form);
            if n > 1 {
                joint(&before, &x.form, x.start, x.corner)
            } else {
                x.start
            }
        })
        .collect();
    let mut centers: Vec<Option<Vec2>> = vec![None; n];
    for (i, x) in parts.iter().enumerate() {
        let (before, after) = (parts.get((i + n - 1) % n)?, parts.get((i + 1) % n)?);
        if n > 2
            && matches!(x.form, Form::Circle(..))
            && !x.corner
            && !after.corner
            && let Some([from, to, center]) = round_between(&before.form, &after.form, &x.points)
        {
            *ends.get_mut(i)? = from;
            *ends.get_mut((i + 1) % n)? = to;
            *centers.get_mut(i)? = Some(center);
        }
    }
    let mut out = Vec::new();
    for (i, x) in parts.iter().enumerate() {
        let next = (i + 1) % n;
        let (a, b) = (*ends.get(i)?, *ends.get(next)?);
        let straight = |a: Vec2, b: Vec2| {
            (b - a)
                .normalized()
                .map_or(Form::Free, |d| Form::Line(a, d))
        };
        match x.form {
            Form::Line(_, d)
                if (b - a).dot(d) > 0.0
                    && straight(a, b).farthest(&x.points) <= MOVED_TOLERANCE =>
            {
                out.push(OutlineShape::Line(a, b));
            }
            Form::Circle(c, _)
                if arc_between(
                    a,
                    b,
                    centers.get(i).copied().flatten().unwrap_or(c),
                    &x.points,
                )
                .map(|s| out.push(s))
                .is_some() => {}
            _ => {
                let after = parts.get(next)?;
                let before = parts.get((i + n - 1) % n)?;
                let whole = n == 1 && !x.corner;
                let start = leaving(x, before, a, whole)?;
                let end = arriving(x, after, b, whole)?;
                // Points a smooth joint was moved past would turn the curve back.
                let behind = |q: &Vec2, end: Vec2, d: Vec2| (*q - end).dot(d) < 0.5;
                let points = x.points.iter();
                let skip = points
                    .clone()
                    .take_while(|q| !x.corner && behind(q, a, start));
                let drop = points
                    .rev()
                    .take_while(|q| !after.corner && behind(q, b, end));
                let (skip, drop) = if whole {
                    (1, 1)
                } else {
                    (skip.count().min(16), drop.count().min(16))
                };
                let last = x.points.len().saturating_sub(drop);
                let mut run: Vec<Vec2> = vec![a];
                run.extend(x.points.get(skip..last).unwrap_or_default());
                run.push(b);
                fit_cubics(&run, start, end, 0, &mut out);
            }
        }
    }
    Some(out)
}

/// The way a free curve leaves its first point: along a neighbour it runs smoothly out of.
fn leaving(x: &Part, before: &Part, a: Vec2, whole: bool) -> Option<Vec2> {
    if whole {
        // Across the point the outline was read from.
        let (next, last) = (
            x.points.get(3)?,
            x.points.get(x.points.len().checked_sub(4)?)?,
        );
        return (*next - *last).normalized();
    }
    let ahead = || {
        x.points
            .iter()
            .find(|q| q.dist(a) >= CHORD)
            .or_else(|| x.points.last())
            .and_then(|q| (*q - a).normalized())
    };
    if x.corner {
        return ahead();
    }
    along(&before.form, a, ahead()?)
}

/// The way back along a free curve from its last point.
fn arriving(x: &Part, after: &Part, b: Vec2, whole: bool) -> Option<Vec2> {
    if whole {
        return leaving(x, x, b, true).map(|d| d * -1.0);
    }
    let back = || {
        x.points
            .iter()
            .rev()
            .find(|q| q.dist(b) >= CHORD)
            .or_else(|| x.points.first())
            .and_then(|q| (*q - b).normalized())
    };
    if after.corner {
        return back();
    }
    along(&after.form, b, back()?)
}

/// The direction of a form at `q`, on the side of `way`.
fn along(form: &Form, q: Vec2, way: Vec2) -> Option<Vec2> {
    let d = match *form {
        Form::Line(_, d) => d,
        Form::Circle(c, _) => (q - c).perp().normalized()?,
        Form::Free => way,
    };
    Some(if d.dot(way) < 0.0 { d * -1.0 } else { d })
}

/// The arc from `a` to `b` about the centre nearest `c` that both lie on, when it follows `points`.
fn arc_between(a: Vec2, b: Vec2, c: Vec2, points: &[Vec2]) -> Option<OutlineShape> {
    let side = (b - a).normalized()?.perp();
    let middle = a.lerp(b, 0.5);
    let center = middle + side * (c - middle).dot(side);
    let radius = center.dist(a);
    if Form::Circle(center, radius).farthest(points) > MOVED_TOLERANCE {
        return None;
    }
    let turning: f64 = points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(p, q)| (*p - center).cross(*q - center))
        .sum();
    (turning != 0.0).then_some(OutlineShape::Arc {
        center,
        from: a,
        to: b,
        ccw: turning > 0.0,
    })
}

fn cubic_at(b: &[Vec2; 4], t: f64) -> Vec2 {
    let [a, p, q, z] = *b;
    let s = 1.0 - t;
    a * (s * s * s) + p * (3.0 * s * s * t) + q * (3.0 * s * t * t) + z * (t * t * t)
}

/// Cubics through the run's ends that follow it, leaving the first point along `start` and the last
/// one, backwards, along `end`; as few as the tolerance allows, each running smoothly into the next.
fn fit_cubics(run: &[Vec2], start: Vec2, end: Vec2, depth: usize, out: &mut Vec<OutlineShape>) {
    let (Some(&a), Some(&z)) = (run.first(), run.last()) else {
        return;
    };
    // The points' places along the cubic, by length at first.
    let mut t = Vec::with_capacity(run.len());
    let mut gone = 0.0;
    let mut last = a;
    for q in run {
        gone += last.dist(*q);
        last = *q;
        t.push(gone);
    }
    if gone <= 0.0 {
        return;
    }
    for x in &mut t {
        *x /= gone;
    }
    let third = gone / 3.0;
    let mut curve = [a, a + start * third, z + end * third, z];
    let (mut worst, mut at) = (f64::INFINITY, run.len() / 2);
    for _ in 0..12 {
        if run.len() > 2 {
            curve = least_cubic(run, &t, start, end, gone);
        }
        (worst, at) = (0.0, run.len() / 2);
        for (i, (q, x)) in run.iter().zip(&t).enumerate() {
            let off = cubic_at(&curve, *x).dist(*q);
            if off > worst {
                (worst, at) = (off, i);
            }
        }
        if worst <= TOLERANCE {
            break;
        }
        for (q, x) in run.iter().zip(&mut t) {
            *x = nearer(&curve, *q, *x);
        }
    }
    let at = at.clamp(2, run.len().saturating_sub(3).max(2));
    if worst <= TOLERANCE {
        out.push(OutlineShape::Cubic(curve));
        return;
    }
    if run.len() < 8 || depth > 40 {
        // Too short to cut again: the one of these that stays nearest the points.
        let k = a.dist(z) / 3.0;
        let handles = [a, a + start * k, z + end * k, z];
        let straight = [a, a.lerp(z, 1.0 / 3.0), z.lerp(a, 1.0 / 3.0), z];
        let nearest = [curve, handles, straight]
            .into_iter()
            .min_by(|x, y| strays(x, run).total_cmp(&strays(y, run)));
        out.extend(nearest.map(OutlineShape::Cubic));
        return;
    }
    let way =
        |k: usize| Some((*run.get(at + k)? - *run.get(at.checked_sub(k)?)?).normalized()).flatten();
    let (Some(d), Some(head), Some(tail)) = (
        way(4).or_else(|| way(2)).or_else(|| way(1)),
        run.get(..=at),
        run.get(at..),
    ) else {
        out.push(OutlineShape::Cubic(curve));
        return;
    };
    fit_cubics(head, start, d * -1.0, depth + 1, out);
    fit_cubics(tail, d, end, depth + 1, out);
}

/// How far the cubic strays from the points, and they from it.
fn strays(curve: &[Vec2; 4], run: &[Vec2]) -> f64 {
    let drawn: Vec<Vec2> = (0..=16)
        .map(|i| cubic_at(curve, f64::from(i) / 16.0))
        .collect();
    let far = |from: &[Vec2], to: &[Vec2]| {
        let off = |q: &Vec2| to.iter().map(|x| x.dist(*q)).fold(f64::INFINITY, f64::min);
        from.iter().map(off).fold(0.0, f64::max)
    };
    far(&drawn, run).max(far(run, &drawn))
}

/// The cubic nearest the points at `t`, its handles along `start` and `end`; handles a third of the
/// length long where the best ones would turn it back or loop it.
fn least_cubic(run: &[Vec2], t: &[f64], start: Vec2, end: Vec2, length: f64) -> [Vec2; 4] {
    let (a, z) = (
        run.first().copied().unwrap_or_default(),
        run.last().copied().unwrap_or_default(),
    );
    let (mut c00, mut c01, mut c11, mut x0, mut x1) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (q, t) in run.iter().zip(t) {
        let s = 1.0 - t;
        let (u, v) = (start * (3.0 * s * s * t), end * (3.0 * s * t * t));
        let rest = *q - a * (s * s * (s + 3.0 * t)) - z * (t * t * (t + 3.0 * s));
        c00 += u.dot(u);
        c01 += u.dot(v);
        c11 += v.dot(v);
        x0 += u.dot(rest);
        x1 += v.dot(rest);
    }
    let det = c00 * c11 - c01 * c01;
    let (mut i, mut j) = ((x0 * c11 - x1 * c01) / det, (c00 * x1 - c01 * x0) / det);
    let good = |k: f64| k.is_finite() && k > 0.02 * length && k < length;
    if !(good(i) && good(j)) {
        (i, j) = (a.dist(z) / 3.0, a.dist(z) / 3.0);
    }
    [a, a + start * i, z + end * j, z]
}

/// A Newton step from `t` towards the place on the cubic nearest `q`.
fn nearer(curve: &[Vec2; 4], q: Vec2, t: f64) -> f64 {
    let [a, b, c, d] = *curve;
    let s = 1.0 - t;
    let (e, f, g) = ((b - a) * 3.0, (c - b) * 3.0, (d - c) * 3.0);
    let first = e * (s * s) + f * (2.0 * s * t) + g * (t * t);
    let second = (f - e) * (2.0 * s) + (g - f) * (2.0 * t);
    let off = cubic_at(curve, t) - q;
    let slope = first.dot(first) + off.dot(second);
    if slope.abs() < 1e-12 {
        t
    } else {
        (t - off.dot(first) / slope).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points a pixel apart along the polygon's sides, its corners cut as smoothing cuts them, and
    /// each up to `noise` off its side.
    fn polygon(corners: &[(f64, f64)], cut: f64, noise: f64) -> Vec<Vec2> {
        let corners: Vec<Vec2> = corners.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        let mut out = Vec::new();
        for (a, b) in pairs(&corners) {
            let d = (b - a).normalized().unwrap();
            let count = (a.dist(b) - 2.0 * cut).floor() as usize;
            for i in 0..=count {
                let off = noise * if (i / 3) % 2 == 0 { 1.0 } else { -1.0 };
                out.push(a + d * (cut + i as f64) + d.perp() * off);
            }
        }
        out
    }

    /// Points along `at(angle)` once round, about a pixel apart for a size of `r`.
    fn round(r: f64, at: impl Fn(f64) -> Vec2) -> Vec<Vec2> {
        let count = (std::f64::consts::TAU * r).ceil();
        (0..count as usize)
            .map(|i| at(i as f64 * std::f64::consts::TAU / count))
            .collect()
    }

    fn unit(a: f64) -> Vec2 {
        Vec2::new(crate::det::cos(a), crate::det::sin(a))
    }

    /// Lines, arcs and cubics in the shapes, which must close.
    fn count(shapes: &[OutlineShape]) -> [usize; 3] {
        let ends = |s: &OutlineShape| match *s {
            OutlineShape::Circle(c, _) => (c, c),
            OutlineShape::Line(a, b) | OutlineShape::Cubic([a, _, _, b]) => (a, b),
            OutlineShape::Arc { from, to, .. } => (from, to),
        };
        let mut n = [0; 3];
        for (i, s) in shapes.iter().enumerate() {
            assert_eq!(
                ends(s).1,
                ends(&shapes[(i + 1) % shapes.len()]).0,
                "{shapes:?}"
            );
            match s {
                OutlineShape::Line(..) => n[0] += 1,
                OutlineShape::Arc { .. } => n[1] += 1,
                OutlineShape::Cubic(_) => n[2] += 1,
                OutlineShape::Circle(..) => {}
            }
        }
        n
    }

    #[test]
    fn a_plates_corners_are_sharp_again() {
        let plate = [(0.0, 0.0), (400.0, 0.0), (400.0, 240.0), (0.0, 240.0)];
        for noise in [0.0, 0.3] {
            // A tenth of a millimetre a pixel.
            let outline: Vec<Vec2> = polygon(&plate, 1.5, noise)
                .iter()
                .map(|q| *q * 0.1)
                .collect();
            let shapes = outline_shapes(&outline, 0.1).unwrap();
            assert_eq!(count(&shapes), [4, 0, 0], "{shapes:?}");
            for (x, y) in plate {
                let near = shapes.iter().any(|s| matches!(s, OutlineShape::Line(a, _) if a.dist(Vec2::new(x * 0.1, y * 0.1)) < 0.03));
                assert!(near, "({x}, {y}): {shapes:?}");
            }
        }
    }

    #[test]
    fn a_round_hole_is_a_circle_and_an_ellipse_is_not() {
        let hole =
            outline_shapes(&round(30.0, |a| Vec2::new(7.0, -5.0) + unit(a) * 30.0), 1.0).unwrap();
        let [OutlineShape::Circle(c, r)] = hole[..] else {
            panic!("{hole:?}")
        };
        assert!(
            c.dist(Vec2::new(7.0, -5.0)) < 1e-6 && (r - 30.0).abs() < 1e-6,
            "{hole:?}"
        );
        let ellipse = outline_shapes(
            &round(150.0, |a| Vec2::new(unit(a).x * 150.0, unit(a).y * 70.0)),
            1.0,
        )
        .unwrap();
        let [lines, arcs, cubics] = count(&ellipse);
        assert!((lines, arcs) == (0, 0) && cubics <= 10, "{ellipse:?}");
    }

    /// Either way round, and whatever point it starts at.
    #[test]
    fn a_rounded_plate_has_four_sides_and_four_tangent_arcs() {
        let mut outline = Vec::new();
        for (x, y, quarter) in [
            (130.0, 80.0, 0.0),
            (-130.0, 80.0, 1.0),
            (-130.0, -80.0, 2.0),
            (130.0, -80.0, 3.0),
        ] {
            let start = quarter * std::f64::consts::FRAC_PI_2;
            outline.extend((0..=31).map(|i| {
                Vec2::new(x, y)
                    + unit(start + f64::from(i) / 31.0 * std::f64::consts::FRAC_PI_2) * 20.0
            }));
            let (along, side) = (
                unit(start + std::f64::consts::PI),
                if quarter % 2.0 == 0.0 { 260.0 } else { 160.0 },
            );
            let last = *outline.last().unwrap();
            outline.extend((1..side as usize).map(|i| last + along * i as f64));
        }
        for start in [0, 15, 100, 500] {
            outline.rotate_left(start);
            outline.reverse();
            let shapes = outline_shapes(&outline, 1.0).unwrap();
            assert_eq!(count(&shapes), [4, 4, 0], "{start}: {shapes:?}");
            for s in &shapes {
                if let OutlineShape::Arc {
                    center, from, to, ..
                } = s
                {
                    assert!(
                        (center.dist(*from) - 20.0).abs() < 0.3
                            && (center.dist(*to) - 20.0).abs() < 0.3,
                        "{start}: {s:?}"
                    );
                    // Tangent: a side leaves square to the radius.
                    let square =
                        |q: &Vec2| (*q - *center).x.abs().min((*q - *center).y.abs()) < 0.02;
                    assert!(square(from) && square(to), "{start}: {s:?}");
                }
            }
        }
    }

    #[test]
    fn a_free_curve_is_cubics_that_stay_near_it() {
        let blob = |a: f64| {
            unit(a) * (110.0 + 25.0 * crate::det::sin(3.0 * a) + 12.0 * crate::det::sin(5.0 * a))
        };
        let outline = round(170.0, blob);
        let shapes = outline_shapes(&outline, 1.0).unwrap();
        let [lines, arcs, cubics] = count(&shapes);
        assert!((lines, arcs) == (0, 0) && cubics <= 24, "{shapes:?}");
        let drawn: Vec<Vec2> = shapes
            .iter()
            .flat_map(|s| match s {
                OutlineShape::Cubic(b) => {
                    (0..64).map(|i| cubic_at(b, f64::from(i) / 64.0)).collect()
                }
                _ => Vec::new(),
            })
            .collect();
        for q in &outline {
            let off = drawn
                .iter()
                .map(|d| d.dist(*q))
                .fold(f64::INFINITY, f64::min);
            assert!(off < 1.5, "{q:?} is {off} off");
        }
    }

    #[test]
    fn outlines_that_tell_nothing_give_nothing() {
        let square = polygon(&[(0.0, 0.0), (9.0, 0.0), (9.0, 9.0), (0.0, 9.0)], 1.5, 0.0);
        assert!(outline_shapes(&[], 1.0).is_none());
        for pixel in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(outline_shapes(&square, pixel).is_none(), "{pixel}");
        }
        assert!(outline_shapes(&vec![Vec2::new(3.0, 4.0); 50], 1.0).is_none());
        let line: Vec<Vec2> = (0..50).map(|i| Vec2::new(f64::from(i), 0.0)).collect();
        assert!(
            outline_shapes(&line, 1.0)
                .is_none_or(|s| s.iter().all(|s| !matches!(s, OutlineShape::Circle(..))))
        );
        let mut broken = square;
        broken[5].x = f64::NAN;
        assert!(outline_shapes(&broken, 1.0).is_none());
    }
}
