//! What holds the sketch of a [`Profile`]: its constraints and dimensions, with a choice of which
//! dimensions drive ([`Profile::rules`]).
//!
//! One outline can be dimensioned in many ways: a side with a rounded end by the overall size, the
//! straight stretch then being what is left, or by the straight stretch, the overall size then
//! growing with the round. A dimension is taken here only if it still settles something: each one
//! is a row of derivatives over the outline's coordinates, and a row that depends on those taken
//! before it says nothing new. So the ones asked for go first, the sketch always ends up fully
//! held and never held twice, and what is left over follows.

use cad_values::Vec2;

use crate::prism::{At, Curve, Profile, Side};
use crate::turned::Tolerance;
use crate::vec_geom::Vec2Geom;

/// What a dimension measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Measure {
    /// The whole size along x.
    Width,
    /// The whole size along y.
    Height,
    /// The length of a straight side.
    Straight,
    /// The radius of an arc.
    Radius,
    /// The diameter of a circle.
    Diameter,
    /// How far a wall, or a round side's centre, is from the y axis.
    X,
    /// How far it is from the x axis.
    Y,
    /// How far a side's start is from the y axis.
    StartX,
    /// How far it is from the x axis.
    StartY,
}

/// A dimension's place: what it measures, and on which side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    /// What it measures.
    pub what: Measure,
    /// The side. For the whole size, the side furthest out.
    pub on: At,
}

/// What of its side a dimension is measured to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// The side alone: a length, a radius, a diameter.
    Own,
    /// From the axis to the straight side.
    Side,
    /// From the axis to the far edge of the round side.
    Far,
    /// From the axis to the round side's centre.
    Centre,
    /// From the axis to where the side starts.
    Start,
}

/// A dimension of the outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dimension {
    /// What it is.
    pub size: Size,
    /// What it is measured to.
    pub hold: Hold,
    /// The dimension that could hold the outline in its place: the straight stretch for the whole
    /// size, and the other way round.
    pub instead: Option<Size>,
    /// Its value.
    pub measured: f64,
    /// Whether it holds the outline; if not, it follows from those that do.
    pub drives: bool,
    /// Where to draw it.
    pub line: [Vec2; 2],
}

/// A constraint of the outline. Sides that follow each other share their point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// A straight side along x.
    Horizontal(At),
    /// A straight side along y.
    Vertical(At),
    /// A straight side on the x axis.
    OnX(At),
    /// A straight side on the y axis.
    OnY(At),
    /// Two straight sides on one line.
    Collinear(At, At),
    /// A side that goes on into the next without a corner.
    Tangent(At, At),
    /// A round side that touches the x axis.
    TouchX(At),
    /// A round side that touches the y axis.
    TouchY(At),
    /// A side that starts on the x axis.
    StartOnX(At),
    /// A side that starts on the y axis.
    StartOnY(At),
}

/// What holds the outline.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    /// The constraints.
    pub rules: Vec<Rule>,
    /// The dimensions that drive, and those worth showing that follow from them.
    pub dimensions: Vec<Dimension>,
}

/// Directions already settled, each of length 1 and square to the others.
#[derive(Clone, Default)]
struct Settled(Vec<Vec<f64>>);

impl Settled {
    /// What `row` adds, of length 1; `None` if it depends on what is there.
    fn new_in(&self, row: &[f64]) -> Option<Vec<f64>> {
        let length = |v: &[f64]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
        let whole = length(row);
        if !(whole.is_finite() && whole > 0.0) {
            return None;
        }
        let mut left: Vec<f64> = row.iter().map(|x| x / whole).collect();
        // Twice: once leaves rounding behind.
        for _ in 0..2 {
            for known in &self.0 {
                let on: f64 = known.iter().zip(&left).map(|(a, b)| a * b).sum();
                for (l, k) in left.iter_mut().zip(known) {
                    *l -= on * k;
                }
            }
        }
        let rest = length(&left);
        (rest > 1e-7).then(|| left.iter().map(|x| x / rest).collect())
    }

    /// Takes all of `rows`, or none if one of them says nothing new.
    fn take(&mut self, rows: &[Vec<f64>]) -> bool {
        let had = self.0.len();
        for row in rows {
            let Some(new) = self.new_in(row) else {
                self.0.truncate(had);
                return false;
            };
            self.0.push(new);
        }
        !rows.is_empty()
    }
}

/// The outline's coordinates in one row: each side's start, then each round side's centre and
/// radius.
struct Layout<'a> {
    of: &'a Profile,
    /// Within how much two places are one.
    near: f64,
    starts: Vec<usize>,
    count: usize,
}

type Row = Vec<f64>;

impl<'a> Layout<'a> {
    fn new(of: &'a Profile, near: f64) -> Layout<'a> {
        let mut starts = Vec::new();
        let mut n = 0;
        for l in &of.loops {
            starts.push(n);
            n += l.len();
        }
        Layout {
            of,
            near,
            starts,
            count: 5 * n,
        }
    }

    fn index(&self, at: At) -> usize {
        self.starts.get(at.0).map_or(0, |s| s + at.1)
    }

    fn after(&self, at: At) -> At {
        let n = self.of.loops.get(at.0).map_or(1, Vec::len).max(1);
        (at.0, (at.1 + 1) % n)
    }

    fn row(&self, parts: &[(usize, f64)]) -> Row {
        let mut row = vec![0.0; self.count];
        for (i, v) in parts {
            if let Some(r) = row.get_mut(*i) {
                *r += v;
            }
        }
        row
    }

    /// Of a side's start.
    fn start(&self, at: At, d: Vec2) -> [(usize, f64); 2] {
        let i = 5 * self.index(at);
        [(i, d.x), (i + 1, d.y)]
    }

    fn end(&self, at: At, d: Vec2) -> [(usize, f64); 2] {
        self.start(self.after(at), d)
    }

    fn centre(&self, at: At, d: Vec2) -> [(usize, f64); 2] {
        let i = 5 * self.index(at) + 2;
        [(i, d.x), (i + 1, d.y)]
    }

    fn radius(&self, at: At, v: f64) -> (usize, f64) {
        (5 * self.index(at) + 4, v)
    }

    /// That a round side's ends are on it, and that a straight side has no centre and radius, nor a
    /// circle a start.
    fn given(&self, at: At, s: &Side) -> Vec<Row> {
        let own = |k: usize| self.row(&[(5 * self.index(at) + k, 1.0)]);
        match s.curve {
            Curve::Line => vec![own(2), own(3), own(4)],
            Curve::Circle { .. } => vec![own(0), own(1)],
            Curve::Arc { centre, radius, .. } => {
                let on = |p: Vec2, point: &dyn Fn(Vec2) -> [(usize, f64); 2]| {
                    let u = (p - centre) / radius;
                    let mut parts = point(u).to_vec();
                    parts.extend(self.centre(at, u * -1.0));
                    parts.push(self.radius(at, -1.0));
                    self.row(&parts)
                };
                vec![
                    on(s.a, &|u| self.start(at, u)),
                    on(s.b, &|u| self.end(at, u)),
                ]
            }
        }
    }

    /// That side `at` goes on into the next without a corner; `None` where it does not.
    fn tangent(&self, at: At, tol: &Tolerance) -> Option<Row> {
        let next = self.after(at);
        let (s, n) = (self.of.side(at)?, self.of.side(next)?);
        let p = s.b;
        let mut parts = Vec::new();
        // A line meets a round where the line from the centre to their point is square to it.
        let mut on_line = |line: At, l: &Side, arc: At, centre: Vec2| -> Option<f64> {
            let long = l.a.dist(l.b);
            let u = (l.b - l.a).normalized()?;
            let across = u.perp();
            parts.extend(self.centre(arc, u));
            parts.extend(self.start(next, u * -1.0));
            let turn = (centre - p).dot(across) / long;
            parts.extend(self.end(line, across * turn));
            parts.extend(self.start(line, across * -turn));
            Some((centre - p).dot(u).abs())
        };
        let off = match (s.curve, n.curve) {
            (Curve::Line, Curve::Arc { centre, .. }) => on_line(at, s, next, centre)?,
            (Curve::Arc { centre, .. }, Curve::Line) => on_line(next, n, at, centre)?,
            (Curve::Arc { centre: c, .. }, Curve::Arc { centre: d, .. }) if at != next => {
                // Both centres and their point are on one line.
                let (v, w) = (c - p, d - p);
                parts.extend(self.centre(at, w.perp() * -1.0));
                parts.extend(self.centre(next, v.perp()));
                parts.extend(self.start(next, w.perp() - v.perp()));
                v.cross(w).abs() / v.len().max(w.len()).max(1e-12)
            }
            _ => return None,
        };
        let least = [s, n]
            .iter()
            .filter_map(|s| s.curve.round())
            .map(|(_, r)| r)
            .fold(f64::INFINITY, f64::min);
        (off <= tol.length + least * tol.angle).then(|| self.row(&parts))
    }

    /// The row of a dimension.
    fn size(&self, size: Size) -> Option<Row> {
        let at = size.on;
        let s = self.of.side(at)?;
        let (x, y) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        let across = |along: Vec2| -> Vec<(usize, f64)> {
            match s.curve {
                Curve::Line => self.start(at, along).to_vec(),
                _ => self.centre(at, along).to_vec(),
            }
        };
        let whole = |along: Vec2| match self.hold(size) {
            Hold::Far => {
                let mut parts = self.centre(at, along).to_vec();
                parts.push(self.radius(at, 1.0));
                parts
            }
            _ => self.start(at, along).to_vec(),
        };
        Some(self.row(&match size.what {
            Measure::Width => whole(x),
            Measure::Height => whole(y),
            Measure::X => across(x),
            Measure::Y => across(y),
            Measure::StartX => self.start(at, x).to_vec(),
            Measure::StartY => self.start(at, y).to_vec(),
            Measure::Radius | Measure::Diameter => vec![self.radius(at, 1.0)],
            Measure::Straight => {
                let u = (s.b - s.a).normalized()?;
                let mut parts = self.end(at, u).to_vec();
                parts.extend(self.start(at, u * -1.0));
                parts
            }
        }))
    }

    /// What `size` is measured to.
    fn hold(&self, size: Size) -> Hold {
        let round = self.of.side(size.on).and_then(|s| s.curve.round());
        let whole = |d: Vec2| self.furthest(d).map_or(Hold::Start, |(_, hold)| hold);
        match size.what {
            Measure::Straight | Measure::Radius | Measure::Diameter => Hold::Own,
            Measure::StartX | Measure::StartY => Hold::Start,
            Measure::X | Measure::Y if round.is_some() => Hold::Centre,
            Measure::X | Measure::Y => Hold::Side,
            Measure::Width => whole(Vec2::new(1.0, 0.0)),
            Measure::Height => whole(Vec2::new(0.0, 1.0)),
        }
    }

    /// The side furthest out along `d`, and what of it: a straight one square to it if there is
    /// one, else one that starts there, else the edge of a round one.
    fn furthest(&self, d: Vec2) -> Option<(At, Hold)> {
        let far = |s: &Side| match s.curve.round() {
            Some((c, r)) if s.passes(d.angle()) => (c.dot(d) + r, Hold::Far),
            _ if matches!(s.curve, Curve::Line) && (s.b - s.a).dot(d).abs() <= 1e-9 => {
                (s.a.dot(d), Hold::Side)
            }
            _ => (s.a.dot(d), Hold::Start),
        };
        let order = |h: Hold| match h {
            Hold::Side => 0_u8,
            Hold::Start => 1,
            _ => 2,
        };
        let out = self
            .of
            .sides()
            .map(|(_, s)| far(s).0)
            .fold(f64::NEG_INFINITY, f64::max);
        self.of
            .sides()
            .map(|(at, s)| (at, far(s)))
            .filter(|(_, (v, _))| out - v <= self.near.max(1e-12 * out.abs()))
            .min_by_key(|(at, (_, hold))| (order(*hold), *at))
            .map(|(at, (_, hold))| (at, hold))
    }
}

/// Which axis a straight side runs along: 0 for x, 1 for y.
fn runs_along(s: &Side, tol: &Tolerance) -> Option<usize> {
    if !matches!(s.curve, Curve::Line) {
        return None;
    }
    let u = (s.b - s.a).normalized()?;
    let slack = tol.angle.max(tol.length / s.a.dist(s.b));
    [u.y, u.x].iter().position(|c| c.abs() <= slack)
}

impl Profile {
    /// Its outline with every side that runs along x or y within `tol` exactly so.
    #[must_use]
    pub fn squared(&self, tol: &Tolerance) -> Profile {
        let mut out = self.clone();
        for l in &mut out.loops {
            let n = l.len();
            for k in 0..n {
                let Some(way) = l.get(k).and_then(|s| runs_along(s, tol)) else {
                    continue;
                };
                let Some((a, b)) = l.get(k).map(|s| (s.a, s.b)) else {
                    continue;
                };
                let mid = a.lerp(b, 0.5);
                let set = |p: Vec2| {
                    if way == 0 {
                        Vec2::new(p.x, mid.y)
                    } else {
                        Vec2::new(mid.x, p.y)
                    }
                };
                let (a, b) = (set(a), set(b));
                if let Some(s) = l.get_mut(k) {
                    (s.a, s.b) = (a, b);
                }
                if let Some(s) = l.get_mut((k + n - 1) % n) {
                    s.b = a;
                }
                if let Some(s) = l.get_mut((k + 1) % n) {
                    s.a = b;
                }
            }
        }
        out
    }

    /// A dimension's value in this profile; `None` where the side is of another kind.
    #[must_use]
    pub fn measure(&self, size: Size) -> Option<f64> {
        let s = self.side(size.on)?;
        let at = match s.curve.round() {
            Some((c, _)) => c,
            None => s.a.lerp(s.b, 0.5),
        };
        let round = s.curve.round().map(|(_, r)| r);
        match size.what {
            Measure::Width => Some(self.size()[0]),
            Measure::Height => Some(self.size()[1]),
            Measure::Straight => matches!(s.curve, Curve::Line).then(|| s.length()),
            Measure::Radius => round,
            Measure::Diameter => round.map(|r| 2.0 * r),
            Measure::X => Some(at.x.abs()),
            Measure::Y => Some(at.y.abs()),
            Measure::StartX => Some(s.a.x.abs()),
            Measure::StartY => Some(s.a.y.abs()),
        }
    }

    /// What holds the outline. The dimensions in `drive` go before all others; without any, the
    /// whole width and height and every radius, diameter and centre drive. `None` if the outline
    /// could not be held.
    #[must_use]
    pub fn rules(&self, drive: &[Size], tol: &Tolerance) -> Option<Rules> {
        let square = self.squared(tol);
        let layout = Layout::new(&square, tol.length);
        let mut settled = Settled::default();
        for (at, s) in square.sides() {
            settled.take(&layout.given(at, s));
        }
        let mut out = Rules::default();
        for (rule, rows) in constraints(&square, &layout, tol) {
            if settled.take(&rows) {
                out.rules.push(rule);
            }
        }
        let held = settled.clone();
        let (mut main, last) = candidates(&square, &layout, tol);
        let spare = straights(&square, &layout, &held, &main, tol);
        // Held by a stretch of it, the whole size is what comes of that and the rounds.
        if !drive.is_empty() {
            main.sort_by_key(|s| matches!(s.what, Measure::Width | Measure::Height));
        }
        let asked = drive.iter().map(|s| (*s, true));
        let rest = main.iter().chain(spare.iter().map(|(_, s)| s));
        let rest = rest.map(|s| (*s, true));
        let last = last.into_iter().map(|s| (s, false));
        for (size, shown) in asked.chain(rest).chain(last) {
            if out.dimensions.iter().any(|d| d.size == size) {
                continue;
            }
            let (Some(row), Some(measured)) = (layout.size(size), square.measure(size)) else {
                continue;
            };
            let drives = measured > tol.length && settled.take(std::slice::from_ref(&row));
            let follows = !matches!(size.what, Measure::X | Measure::Y);
            if drives || (shown && follows) {
                out.dimensions.push(Dimension {
                    size,
                    hold: layout.hold(size),
                    instead: None,
                    measured: self.measure(size).unwrap_or(measured),
                    drives,
                    line: mark(&square, size),
                });
            }
        }
        for (whole, straight) in &spare {
            let place = |s: &Size| out.dimensions.iter().position(|d| d.size == *s);
            let (Some(a), Some(b)) = (place(whole), place(straight)) else {
                continue;
            };
            let drives = |i: usize| out.dimensions.get(i).is_some_and(|d| d.drives);
            if drives(a) != drives(b) {
                for (i, other) in [(a, straight), (b, whole)] {
                    if let Some(d) = out.dimensions.get_mut(i) {
                        d.instead = Some(*other);
                    }
                }
            }
        }
        (settled.0.len() == layout.count).then_some(out)
    }
}

/// Every constraint the outline has, those of more weight first.
fn constraints(p: &Profile, layout: &Layout, tol: &Tolerance) -> Vec<(Rule, Vec<Row>)> {
    let mut out = Vec::new();
    let (x, y) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
    let near = 2.0 * tol.length;
    let mut lines: Vec<(usize, At, f64)> = Vec::new();
    for (at, s) in p.sides() {
        let Some(way) = runs_along(s, tol) else {
            continue;
        };
        let (across, place) = if way == 0 { (y, s.a.y) } else { (x, s.a.x) };
        let ends = [
            layout.row(&layout.start(at, across)),
            layout.row(&layout.end(at, across)),
        ];
        let mut level = layout.end(at, across).to_vec();
        level.extend(layout.start(at, across * -1.0));
        let level = vec![layout.row(&level)];
        let [on, runs] = if way == 0 {
            [Rule::OnX(at), Rule::Horizontal(at)]
        } else {
            [Rule::OnY(at), Rule::Vertical(at)]
        };
        if place.abs() <= near {
            out.push((on, ends.to_vec()));
        }
        out.push((runs, level));
        // On one line with a side before it: one dimension then holds both.
        let same = |(w, _, v): &&(usize, At, f64)| *w == way && (v - place).abs() <= tol.length;
        if let Some((_, first, _)) = lines.iter().find(same) {
            let mut one = layout.start(at, across).to_vec();
            one.extend(layout.start(*first, across * -1.0));
            out.push((Rule::Collinear(*first, at), vec![layout.row(&one)]));
        } else {
            lines.push((way, at, place));
        }
    }
    for (at, _) in p.sides() {
        if let Some(row) = layout.tangent(at, tol) {
            out.push((Rule::Tangent(at, layout.after(at)), vec![row]));
        }
    }
    for (at, s) in p.sides() {
        for (d, touch, start) in [
            (y, Rule::TouchX(at), Rule::StartOnX(at)),
            (x, Rule::TouchY(at), Rule::StartOnY(at)),
        ] {
            if let Some((c, r)) = s.curve.round()
                && s.passes((d * -1.0).angle())
                && (c.dot(d) - r).abs() <= near
            {
                let mut parts = layout.centre(at, d).to_vec();
                parts.push(layout.radius(at, -1.0));
                out.push((touch, vec![layout.row(&parts)]));
            }
            if s.a.dot(d).abs() <= near && !matches!(s.curve, Curve::Circle { .. }) {
                out.push((start, vec![layout.row(&layout.start(at, d))]));
            }
        }
    }
    out
}

/// The dimensions to hold the outline with: those wanted, and those to settle what is left.
fn candidates(p: &Profile, layout: &Layout, tol: &Tolerance) -> (Vec<Size>, Vec<Size>) {
    let size = |what, on| Size { what, on };
    let mut main = Vec::new();
    for (d, what) in [
        (Vec2::new(1.0, 0.0), Measure::Width),
        (Vec2::new(0.0, 1.0), Measure::Height),
    ] {
        main.extend(layout.furthest(d).map(|(at, _)| size(what, at)));
    }
    for (at, s) in p.sides() {
        match s.curve {
            Curve::Line => {}
            Curve::Arc { .. } => main.push(size(Measure::Radius, at)),
            Curve::Circle { .. } => {
                main.extend([Measure::Diameter, Measure::X, Measure::Y].map(|w| size(w, at)));
            }
        }
    }
    let mut last = Vec::new();
    for (at, s) in p.sides() {
        match runs_along(s, tol) {
            Some(0) => last.push(size(Measure::Y, at)),
            Some(_) => last.push(size(Measure::X, at)),
            None => {}
        }
    }
    let round = |s: &Side| matches!(s.curve, Curve::Arc { .. });
    for (at, _) in p.sides().filter(|(_, s)| round(s)) {
        last.extend([Measure::X, Measure::Y].map(|w| size(w, at)));
    }
    for (at, s) in p.sides() {
        if !matches!(s.curve, Curve::Circle { .. }) {
            last.extend([Measure::StartX, Measure::StartY].map(|w| size(w, at)));
        }
    }
    (main, last)
}

/// For the width and the height, each with the longest straight side with a rounded end that
/// settles it as well: what may drive in its place.
fn straights(
    p: &Profile,
    layout: &Layout,
    held: &Settled,
    main: &[Size],
    tol: &Tolerance,
) -> Vec<(Size, Size)> {
    let mut out = Vec::new();
    for (way, what) in [(0, Measure::Width), (1, Measure::Height)] {
        let Some(whole) = main.iter().find(|s| s.what == what) else {
            continue;
        };
        let Some(over) = layout.size(*whole) else {
            continue;
        };
        // With every round held, does the straight side leave the whole size nothing to say?
        let mut known = held.clone();
        for s in main.iter().filter(|s| s.what == Measure::Radius) {
            if let Some(row) = layout.size(*s) {
                known.take(&[row]);
            }
        }
        if known.new_in(&over).is_none() {
            continue;
        }
        let mut found: Vec<(f64, Size)> = p
            .sides()
            .filter(|(_, s)| runs_along(s, tol) == Some(way))
            .map(|(on, s)| {
                let what = Measure::Straight;
                (s.length(), Size { what, on })
            })
            .filter(|(long, size)| {
                let short = p.measure(*whole).is_some_and(|w| w - long > tol.length);
                let mut with = known.clone();
                short
                    && layout.size(*size).is_some_and(|row| with.take(&[row]))
                    && with.new_in(&over).is_none()
            })
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.extend(found.first().map(|(_, s)| (*whole, *s)));
    }
    out
}

/// Where a dimension is drawn: beside the outline for the whole size, else on what it measures.
fn mark(p: &Profile, size: Size) -> [Vec2; 2] {
    let [w, h] = p.size();
    let gap = 0.12 * w.max(h);
    let zero = Vec2::new(0.0, 0.0);
    let Some(s) = p.side(size.on) else {
        return [zero; 2];
    };
    let at = s.curve.round().map_or_else(|| s.middle(), |(c, _)| c);
    match size.what {
        Measure::Width => [Vec2::new(0.0, -gap), Vec2::new(w, -gap)],
        Measure::Height => [Vec2::new(-gap, 0.0), Vec2::new(-gap, h)],
        Measure::Straight => {
            let out = (s.b - s.a).normalized().map_or(zero, |u| u.perp() * -0.5);
            [s.a + out * gap, s.b + out * gap]
        }
        Measure::Radius => [at, s.middle()],
        Measure::Diameter => {
            let r = s.curve.round().map_or(0.0, |(_, r)| r);
            [at - Vec2::new(r, 0.0), at + Vec2::new(r, 0.0)]
        }
        Measure::X => [Vec2::new(0.0, at.y), at],
        Measure::Y => [Vec2::new(at.x, 0.0), at],
        Measure::StartX => [Vec2::new(0.0, s.a.y), s.a],
        Measure::StartY => [Vec2::new(s.a.x, 0.0), s.a],
    }
}

#[cfg(test)]
#[path = "prism_rules_tests.rs"]
mod tests;
