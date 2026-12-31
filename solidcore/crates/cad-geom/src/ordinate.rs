//! Ordinate dimensions: each number stands at the end of one line from the point it measures, the
//! numbers of one direction in a row past the drawn shape, and the lines bend where the points are
//! closer together than their numbers. Plain 2D numbers, in any unit: sketch units on screen,
//! millimetres on a drawing's paper.
//!
//! Inside, a place is (along, across): along the measured direction, which the row runs in, and
//! across it, the way the lines run.

use core::fmt;

use cad_values::Vec2;

use crate::aabb2::Aabb2;
use crate::vec_geom::Vec2Geom as _;

/// How far apart two spread places may fall short of the pitch, as a share of their size. A place
/// is a mean plus `pitch * k`, within one `EPSILON` of its size, so a gap (a difference of two) is
/// within three; this is the power of two above that, so the size refusal can name what fits.
const GAP_ROUNDING: f64 = 4.0 * f64::EPSILON;

/// How much harder a number placed by hand holds its place than the others: they make room for it.
const PLACED_HOLD: f64 = 1e6;

/// How long the bends are for the farthest moved number of a row, as a share of how far it moved:
/// the flattest a slanted line gets, about 20 degrees, so neighbouring ones stay apart.
const FAN: f64 = 0.35;

/// The shortest a direction is taken to look beside the longer one, and the flattest the two are
/// taken to cross. Nearly edge-on, sizes that followed the view to the end would grow without limit.
const LEAST_SEEN: f64 = 0.25;

/// The most lines of each direction compared to choose the sides of the rows: a sample of more.
const MOST_COMPARED: usize = 256;

/// Why numbers can't be spread along a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpreadError {
    /// The pitch is not a finite number above 0.
    Pitch,
    /// A place is not finite.
    NotFinite,
    /// The places don't come least first.
    Order,
    /// A place is 2^50 pitches or more, too large to keep the pitch at.
    TooLarge,
}

impl fmt::Display for SpreadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SpreadError::Pitch => "a pitch is finite and more than 0",
            SpreadError::NotFinite => "a place is finite",
            SpreadError::Order => "places come least first",
            SpreadError::TooLarge => "a pitch fits where the places are under 2^50 times it",
        })
    }
}

impl core::error::Error for SpreadError {}

/// Places along one line for texts whose ideal places are `ideal` (least first), at least `pitch`
/// apart and moved as little as can be in all (least squares under their order).
///
/// Pool adjacent violators (Best and Chakravarti 1990) on the places less their spacing: texts that
/// would overlap pool into blocks, each centred on its members' ideal places, and every other text
/// stays where it is. O(n). Consecutive places come out `pitch` apart or more, less at most
/// [`GAP_ROUNDING`] of their size.
pub fn spread_along(ideal: &[f64], pitch: f64) -> Result<Vec<f64>, SpreadError> {
    if ideal.windows(2).any(|w| matches!(w, [a, b] if a > b)) {
        return Err(SpreadError::Order);
    }
    spread_held(ideal.iter().map(|&x| (x, 1.0)), pitch)
}

/// [`spread_along`] for texts that each hold their ideal place by a weight (above 0): the heavier,
/// the more the others move instead. They keep the order they are given in, whatever their ideals.
fn spread_held(
    ideal: impl ExactSizeIterator<Item = (f64, f64)> + Clone,
    pitch: f64,
) -> Result<Vec<f64>, SpreadError> {
    if !(pitch.is_finite() && pitch > 0.0) {
        return Err(SpreadError::Pitch);
    }
    if !ideal.clone().all(|(x, _)| x.is_finite()) {
        return Err(SpreadError::NotFinite);
    }
    let size =
        ideal.clone().fold(0.0, |m: f64, (x, _)| m.max(x.abs())) + pitch * ideal.len() as f64;
    if size * GAP_ROUNDING >= pitch {
        return Err(SpreadError::TooLarge);
    }
    // Each block: the weighted sum of its members' places less their spacing, their weight, and how
    // many they are.
    let mut blocks: Vec<(f64, f64, usize)> = Vec::with_capacity(ideal.len());
    for (i, (x, weight)) in ideal.enumerate() {
        blocks.push(((x - pitch * i as f64) * weight, weight, 1));
        while let [.., (a, m, count), (b, k, more)] = blocks[..] {
            if a / m <= b / k {
                break;
            }
            blocks.truncate(blocks.len() - 2);
            blocks.push((a + b, m + k, count + more));
        }
    }
    let shifted = blocks
        .into_iter()
        .flat_map(|(sum, weight, count)| core::iter::repeat_n(sum / weight, count));
    Ok(shifted
        .enumerate()
        .map(|(i, place)| place + pitch * i as f64)
        .collect())
}

/// Where a row of numbers ends the lines that run to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    /// The side of the points the row is on: 1 or -1.
    pub side: f64,
    /// How far across the lines end.
    pub end: f64,
    /// How far short of that a line whose number moved turns towards it.
    pub jog: f64,
    /// Between a line's end and its number.
    pub gap: f64,
    /// A number moved no farther than this keeps its line straight.
    pub same: f64,
}

/// The end of one ordinate line and its number, as (along, across).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leader {
    /// Where the line turns towards a number that moved.
    pub knee: Option<Vec2>,
    /// Where it ends.
    pub tip: Vec2,
    /// The middle of its number, which reads along the line.
    pub centre: Vec2,
}

impl Leader {
    /// The leader in the plane whose unit directions `along` and `across` its places are in.
    #[must_use]
    pub fn in_plane(self, along: Vec2, across: Vec2) -> Leader {
        let at = |p: Vec2| along * p.x + across * p.y;
        Leader {
            knee: self.knee.map(at),
            tip: at(self.tip),
            centre: at(self.centre),
        }
    }
}

impl Row {
    /// The line of a number wanted at `want` along the row, over its point, that got the place
    /// `got`: `half` is half the number's length.
    #[must_use]
    pub fn leader(&self, want: f64, got: f64, half: f64) -> Leader {
        let knee = ((got - want).abs() > self.same)
            .then(|| Vec2::new(want, self.end - self.side * self.jog));
        let tip = if knee.is_some() { got } else { want };
        Leader {
            knee,
            tip: Vec2::new(tip, self.end),
            centre: Vec2::new(got, self.end + self.side * (self.gap + half)),
        }
    }
}

/// `p` as (along, across) of a row that measures upright (`upright`) or level, and back.
fn turned(p: Vec2, upright: bool) -> Vec2 {
    if upright { Vec2::new(p.y, p.x) } else { p }
}

/// Whether the unit direction `dir` measures upright (true) or level (false): the two an ordinate
/// number can. `None` for a slanted one.
#[must_use]
pub fn upright(dir: Vec2) -> Option<bool> {
    const STRAIGHT: f64 = 1e-6;
    match (dir.x.abs() <= STRAIGHT, dir.y.abs() <= STRAIGHT) {
        (false, true) => Some(false),
        (true, false) => Some(true),
        _ => None,
    }
}

/// One dimension to show as an ordinate number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Number {
    /// The two points it measures between. Either can be the zero.
    pub ends: [Vec2; 2],
    /// It measures up and down, not left and right.
    pub upright: bool,
    /// Where its middle was put by hand.
    pub placed: Option<Vec2>,
    /// Half its length, across its row, and half its height, along it.
    pub half: Vec2,
}

/// The sizes ordinate numbers are laid out with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    /// Points this close along the measured direction are at one place, whatever size they are
    /// drawn at.
    pub same_place: f64,
    /// The sizes of the numbers that measure left and right.
    pub level: RowSizes,
    /// The sizes of those that measure up and down.
    pub upright: RowSizes,
}

impl Sizes {
    fn of(&self, upright: bool) -> &RowSizes {
        if upright { &self.upright } else { &self.level }
    }
}

/// The sizes of one direction's numbers, in the units of their points. Seen at a slant, one length
/// on screen is another along the row than across it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowSizes {
    /// One gap on screen, along the row (between two numbers) and across it (between a point and
    /// its line, and a line and its number).
    pub gap: Vec2,
    /// The shortest bend, across the row.
    pub jog: f64,
    /// A number moved no farther than this along the row keeps its line straight.
    pub same: f64,
    /// Half the length of a zero, across the row, and half its height, along it.
    pub zero: Vec2,
}

/// How long a pixel of the screen is, in the units of the points, for one direction's numbers. The
/// two ways differ where the points are seen at a slant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowScale {
    /// Along the row, square to the lines on screen.
    pub along: f64,
    /// Along the lines.
    pub across: f64,
    /// How far along its line a number's box reaches past its length for each pixel of its height,
    /// where the row doesn't run square to the lines on screen.
    lean: f64,
}

impl RowScale {
    /// The scales of the level numbers and of the upright ones round `at`. `to` takes a point to
    /// the screen, where a pixel is `px` long in the direction that looks longer. `None` where `at`
    /// is not on the screen.
    pub fn seen(at: Vec2, px: f64, to: impl Fn(Vec2) -> Option<Vec2>) -> Option<[RowScale; 2]> {
        let origin = to(at)?;
        let [x, y] = [Vec2::X, Vec2::Y].map(|d| to(at + d).map_or(Vec2::ZERO, |p| p - origin));
        let [level, upright] = [x, y].map(|d| (d.len() * px).clamp(LEAST_SEEN, 1.0));
        let square = x.len() * y.len();
        let sine = if square > 0.0 {
            (x.cross(y).abs() / square).clamp(LEAST_SEEN, 1.0)
        } else {
            1.0
        };
        let lean = (1.0 - sine * sine).sqrt() / sine;
        let scale = |along: f64, across: f64| RowScale {
            along: px / (along * sine).max(LEAST_SEEN),
            across: px / across,
            lean,
        };
        Some([scale(level, upright), scale(upright, level)])
    }

    /// The scale that leaves room for numbers seen at either.
    #[must_use]
    pub fn larger(self, other: RowScale) -> RowScale {
        RowScale {
            along: self.along.max(other.along),
            across: self.across.max(other.across),
            lean: self.lean.max(other.lean),
        }
    }

    fn half(&self, px: Vec2) -> Vec2 {
        Vec2::new((px.x + self.lean * px.y) * self.across, px.y * self.along)
    }

    fn sizes(&self, px: &RowSizes, same_place: f64) -> RowSizes {
        RowSizes {
            gap: Vec2::new(px.gap.x * self.along, px.gap.y * self.across),
            jog: px.jog * self.across,
            same: same_place.max(px.same * self.along),
            zero: self.half(px.zero),
        }
    }
}

/// A number and its line as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    /// The line, from the point it measures to its number.
    pub line: Vec<Vec2>,
    /// The middle of the number.
    pub centre: Vec2,
    /// The way the number reads: along its line.
    pub reads: Vec2,
}

/// What [`lay_out`] draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    /// Each number, in the order they were given.
    pub numbers: Vec<Placed>,
    /// One zero for each place numbers are measured from.
    pub zeros: Vec<Drawn>,
}

/// A number as drawn, and the end it measures to.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    /// The number and its line.
    pub drawn: Drawn,
    /// The one of its two points that is not at the zero.
    pub point: Vec2,
}

impl Placed {
    /// Where moving this number brings it straight over its point, for moves that end within
    /// `reach` of there.
    #[must_use]
    pub fn straight(&self, reach: f64) -> Straight {
        let along = turned(self.drawn.reads, true);
        Straight {
            along,
            off: (self.drawn.centre - self.point).dot(along),
            reach,
        }
    }
}

/// How far a number is from straight over its point ([`Placed::straight`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Straight {
    along: Vec2,
    off: f64,
    reach: f64,
}

impl Straight {
    /// The move `by`, ending straight over the point when it ends near there.
    #[must_use]
    pub fn snapped(&self, by: Vec2) -> Vec2 {
        let left = self.off + by.dot(self.along);
        if left.abs() <= self.reach {
            by - self.along * left
        } else {
            by
        }
    }
}

/// The numbers measured from one place in one direction.
struct Set {
    members: Vec<Member>,
    /// Where the zero is: the points at it, as (along, across).
    starts: Vec<Vec2>,
}

struct Member {
    /// The number's index.
    number: usize,
    /// Which of its two points it measures to.
    end: usize,
    /// That point, as (along, across).
    point: Vec2,
}

/// One number of a row, or a zero.
struct Item {
    /// The number's index; none for a zero.
    number: Option<usize>,
    /// The point it measures, as (along, across).
    point: Vec2,
    /// Where along the row it should go: over its point, or where it was put.
    ideal: f64,
    /// Where its line ends across, when that was decided by hand.
    tip: Option<f64>,
    half: Vec2,
}

impl Item {
    /// Whether it is a number put somewhere by hand.
    fn by_hand(&self) -> bool {
        self.number.is_some() && self.tip.is_some()
    }
}

/// Which of its two points each number measures to, 0 or 1: the one that is not at the zero. The
/// zero is at whichever end more of the numbers that measure the same way share, places within
/// `same_place` being one.
#[must_use]
pub fn measured_ends(numbers: &[Number], same_place: f64) -> Vec<usize> {
    let mut ends = vec![1; numbers.len()];
    let sets = [false, true]
        .into_iter()
        .flat_map(|upright| sets(numbers, upright, same_place));
    for member in sets.flat_map(|s| s.members) {
        if let Some(end) = ends.get_mut(member.number) {
            *end = member.end;
        }
    }
    ends
}

/// Lays out `numbers` as ordinate dimensions clear of `outline`, the boxes of what is drawn.
///
/// The numbers of one direction measured from one place are a set, with one zero. A set's numbers
/// stand in a row past the outline, on the side where the fewest lines cross and then where the
/// lines are shortest; a direction's second set takes the other side, so each row reads from one
/// zero. Numbers that would touch move apart along the row no more than they must, those put by
/// hand least, and keep the order of their points, so lines of a row don't cross. A row also moves
/// out past a number of the other direction it would run into.
///
/// Every length the points don't decide is one of `sizes` or a number's own, so the rows look alike
/// at every scale and change without a jump as it changes.
#[must_use]
pub fn lay_out(numbers: &[Number], outline: &[Aabb2], sizes: &Sizes) -> Drawing {
    let level = sets(numbers, false, sizes.same_place);
    let upright = sets(numbers, true, sizes.same_place);
    let sides = choose_sides(&level, &upright, outline, sizes);
    let mut out = Rows {
        numbers,
        outline,
        sizes,
        drawn: vec![None; numbers.len()],
        zeros: Vec::new(),
        level: Vec::new(),
        taken: numbers
            .iter()
            .filter(|n| n.upright)
            .filter_map(|n| Some(box_round(n.placed?, n.half, true)))
            .collect(),
    };
    for (sets, upright, first) in [(&level, false, sides[0]), (&upright, true, sides[1])] {
        let mut boxes = Vec::new();
        for side in [-1.0, 1.0] {
            boxes.extend(out.lay_row(sets, upright, first, side));
        }
        // What the next direction's rows stand clear of.
        out.taken = boxes;
    }
    let ends = measured_ends(numbers, sizes.same_place);
    let points = numbers
        .iter()
        .zip(ends)
        .map(|(n, end)| if end == 0 { n.ends[0] } else { n.ends[1] });
    let nowhere = |point: Vec2| Drawn {
        line: Vec::new(),
        centre: point,
        reads: Vec2::X,
    };
    let numbers = out.drawn.into_iter().zip(points);
    let numbers = numbers.map(|(drawn, point)| Placed {
        drawn: drawn.unwrap_or_else(|| nowhere(point)),
        point,
    });
    Drawing {
        numbers: numbers.collect(),
        zeros: out.zeros,
    }
}

/// [`lay_out`] for numbers of one size on a screen, however the points are seen there: `row` and
/// each number's `half` are in pixels, and `scales` say how long one is for the level numbers and
/// for the upright ones.
#[must_use]
pub fn lay_out_on_screen(
    numbers: &[Number],
    outline: &[Aabb2],
    same_place: f64,
    row: &RowSizes,
    scales: [RowScale; 2],
) -> Drawing {
    let [level, upright] = scales;
    let numbers: Vec<Number> = numbers
        .iter()
        .map(|n| Number {
            half: if n.upright { upright } else { level }.half(n.half),
            ..*n
        })
        .collect();
    let sizes = Sizes {
        same_place,
        level: level.sizes(row, same_place),
        upright: upright.sizes(row, same_place),
    };
    lay_out(&numbers, outline, &sizes)
}

/// The numbers that measure `upright` or level, by where they start, the most numbers first. A
/// number starts at whichever of its ends more of them share.
fn sets(numbers: &[Number], upright: bool, same_place: f64) -> Vec<Set> {
    let ours: Vec<(usize, [Vec2; 2])> = numbers
        .iter()
        .enumerate()
        .filter(|(_, n)| n.upright == upright)
        .map(|(i, n)| (i, n.ends.map(|p| turned(p, upright))))
        .collect();
    let mut places: Vec<f64> = ours
        .iter()
        .flat_map(|(_, ends)| ends.map(|p| p.x))
        .collect();
    places.sort_by(f64::total_cmp);
    places.dedup_by(|b, a| *b - *a <= same_place);
    let place = |p: Vec2| places.partition_point(|x| *x <= p.x).saturating_sub(1);
    // How many numbers have an end there, and how many have their first.
    let mut shared = vec![(0_usize, 0_usize); places.len()];
    for (_, [first, last]) in &ours {
        for (p, firsts) in [(*first, 1), (*last, 0)] {
            if let Some(count) = shared.get_mut(place(p)) {
                *count = (count.0 + 1, count.1 + firsts);
            }
        }
    }
    let rank = |p: Vec2| shared.get(place(p)).copied().unwrap_or_default();
    let mut found: std::collections::BTreeMap<usize, Set> = std::collections::BTreeMap::new();
    for (i, [first, last]) in ours {
        let (start, end, point) = if rank(last) > rank(first) {
            (last, 0, first)
        } else {
            (first, 1, last)
        };
        let set = found.entry(place(start)).or_insert_with(|| Set {
            members: Vec::new(),
            starts: Vec::new(),
        });
        set.members.push(Member {
            number: i,
            end,
            point,
        });
        set.starts.push(start);
    }
    let mut sets: Vec<Set> = found.into_values().collect();
    sets.sort_by_key(|s| core::cmp::Reverse(s.members.len()));
    sets
}

/// The side a direction's `k`-th set takes when its first takes `first`.
fn side_of_set(first: f64, k: usize) -> f64 {
    if k.is_multiple_of(2) { first } else { -first }
}

/// How far across the outline and `points` reach, least and most, where they lie along between the
/// first and the last of the points.
fn reach(
    points: impl Iterator<Item = Vec2> + Clone,
    outline: &[Aabb2],
    upright: bool,
) -> (f64, f64) {
    let mut held: Aabb2 = points.collect();
    let (from, to) = (held.min.x, held.max.x);
    for b in outline.iter().filter(|b| !b.is_empty()) {
        let (low, high) = (turned(b.min, upright), turned(b.max, upright));
        if low.x <= to && high.x >= from {
            held.min.y = held.min.y.min(low.y);
            held.max.y = held.max.y.max(high.y);
        }
    }
    (held.min.y, held.max.y)
}

/// The sides of the first level set and the first upright one: where the fewest lines of the two
/// directions cross, then where they are shortest; below and to the left when that is all the same.
/// Only the points decide, so neither the zoom nor a number put by hand changes sides.
fn choose_sides(level: &[Set], upright: &[Set], outline: &[Aabb2], sizes: &Sizes) -> [f64; 2] {
    // Every line's point, as (x, y), and the set it is of.
    let points = |sets: &[Set], is_upright: bool| -> Vec<(usize, Vec2)> {
        let all: Vec<_> = sets
            .iter()
            .enumerate()
            .flat_map(|(k, s)| {
                s.members
                    .iter()
                    .map(move |m| (k, turned(m.point, is_upright)))
            })
            .collect();
        let step = all.len().div_ceil(MOST_COMPARED).max(1);
        all.into_iter().step_by(step).collect()
    };
    let (ups, acrosses) = (points(level, false), points(upright, true));
    let crossings = |first: f64, second: f64| {
        let crosses = |(k, p): &(usize, Vec2), (j, q): &(usize, Vec2)| {
            side_of_set(first, *k) * (q.y - p.y) > sizes.same_place
                && side_of_set(second, *j) * (p.x - q.x) > sizes.same_place
        };
        ups.iter()
            .map(|p| acrosses.iter().filter(|q| crosses(p, q)).count())
            .sum::<usize>()
    };
    let length = |sets: &[Set], is_upright: bool, first: f64| -> f64 {
        sets.iter()
            .enumerate()
            .map(|(k, s)| {
                let ends = s.members.iter().map(|m| m.point);
                let (low, high) = reach(
                    ends.clone().chain(s.starts.iter().copied()),
                    outline,
                    is_upright,
                );
                let away = |p: Vec2| {
                    if side_of_set(first, k) > 0.0 {
                        high - p.y
                    } else {
                        p.y - low
                    }
                };
                ends.map(away).sum::<f64>()
            })
            .sum()
    };
    let mut best = ([-1.0, -1.0], (usize::MAX, f64::INFINITY));
    for sides in [[-1.0, -1.0], [-1.0, 1.0], [1.0, -1.0], [1.0, 1.0]] {
        let score = (
            crossings(sides[0], sides[1]),
            length(level, false, sides[0]) + length(upright, true, sides[1]),
        );
        if score.0 < best.1.0 || (score.0 == best.1.0 && score.1 < best.1.1 - sizes.same_place) {
            best = (sides, score);
        }
    }
    best.0
}

/// The box of a number of half size `half` about `centre`.
fn box_round(centre: Vec2, half: Vec2, upright: bool) -> Aabb2 {
    let half = turned(Vec2::new(half.y, half.x), upright);
    [centre - half, centre + half].into_iter().collect()
}

/// The rows being laid out.
struct Rows<'a> {
    numbers: &'a [Number],
    outline: &'a [Aabb2],
    sizes: &'a Sizes,
    drawn: Vec<Option<Drawn>>,
    zeros: Vec<Drawn>,
    /// How far each row of level numbers reaches along, least and most: the upright rows stand
    /// past them, so the two never meet at a corner.
    level: Vec<(f64, f64)>,
    /// The boxes of the other direction's numbers whose places are known.
    taken: Vec<Aabb2>,
}

impl Rows<'_> {
    /// What stands in the row on `side`, in the order of the points.
    fn items(&self, sets: &[Set], upright: bool, first: f64, side: f64) -> Vec<Item> {
        let RowSizes { gap, zero, .. } = *self.sizes.of(upright);
        let mut items = Vec::new();
        for (k, set) in sets.iter().enumerate() {
            let mut placed = Vec::new();
            for &Member {
                number: i, point, ..
            } in &set.members
            {
                let Some(number) = self.numbers.get(i) else {
                    continue;
                };
                let put = number.placed.map(|at| turned(at, upright));
                let on = put.map_or_else(
                    || side_of_set(first, k),
                    |at| {
                        if at.y < point.y { -1.0 } else { 1.0 }
                    },
                );
                let tip = put.map(|at| at.y - on * (gap.y + number.half.x));
                placed.extend(tip.map(|tip| (on, tip)));
                if on == side {
                    let ideal = put.map_or(point.x, |at| at.x);
                    items.push(Item {
                        number: Some(i),
                        point,
                        ideal,
                        tip,
                        half: number.half,
                    });
                }
            }
            // The zero stands with its numbers. When all of them were put somewhere by hand, it
            // goes to the side most are on, level with the nearest.
            let free = placed.len() < set.members.len();
            let ahead = placed.iter().filter(|(on, _)| *on > 0.0).count();
            let zero_side = match ahead.cmp(&(placed.len() - ahead)) {
                _ if free => side_of_set(first, k),
                core::cmp::Ordering::Greater => 1.0,
                core::cmp::Ordering::Less => -1.0,
                core::cmp::Ordering::Equal => side_of_set(first, k),
            };
            let start = set
                .starts
                .iter()
                .copied()
                .reduce(|a, b| if side * b.y > side * a.y { b } else { a });
            if let Some(point) = start.filter(|_| zero_side == side) {
                let tips = placed
                    .iter()
                    .filter(|(on, _)| *on == side)
                    .map(|(_, tip)| *tip);
                let tip = if free {
                    None
                } else {
                    tips.reduce(|a, b| if side * b < side * a { b } else { a })
                };
                items.push(Item {
                    number: None,
                    point,
                    ideal: point.x,
                    tip,
                    half: zero,
                });
            }
        }
        items.sort_by(|a, b| {
            a.point
                .x
                .total_cmp(&b.point.x)
                .then(a.ideal.total_cmp(&b.ideal))
        });
        items
    }

    /// Where the lines of a row that would end at `end` end instead, so that none of its numbers,
    /// at `got`, runs into one of the other direction.
    fn clear_of_taken(
        &self,
        items: &[Item],
        got: &[f64],
        upright: bool,
        side: f64,
        end: f64,
    ) -> f64 {
        let gap = self.sizes.of(upright).gap;
        // For each box, the ends that put a number of the row on it: measured out from the points,
        // from the first to the last.
        let mut barred: Vec<(f64, f64)> = Vec::new();
        for b in &self.taken {
            let (low, high) = (turned(b.min, upright), turned(b.max, upright));
            let meets = |(item, at): &(&Item, &f64)| {
                let reach = item.half.y + gap.x;
                item.tip.is_none() && *at + reach > low.x && *at - reach < high.x
            };
            let longest = items
                .iter()
                .zip(got)
                .filter(meets)
                .map(|(i, _)| i.half.x)
                .reduce(f64::max);
            if let Some(half) = longest {
                let (near, far) = if side > 0.0 {
                    (low.y, high.y)
                } else {
                    (-high.y, -low.y)
                };
                barred.push((near - 2.0 * (gap.y + half), far + gap.y));
            }
        }
        barred.sort_by(|a, b| a.0.total_cmp(&b.0));
        let clear = barred.into_iter().fold(
            side * end,
            |end, (from, to)| {
                if end > from { end.max(to) } else { end }
            },
        );
        side * clear
    }

    /// Lays out the row on `side`, and gives the boxes of its numbers and zeros.
    fn lay_row(&mut self, sets: &[Set], upright: bool, first: f64, side: f64) -> Vec<Aabb2> {
        let items = self.items(sets, upright, first, side);
        if items.is_empty() {
            return Vec::new();
        }
        let RowSizes { gap, jog, same, .. } = *self.sizes.of(upright);
        let pitch = items.iter().map(|i| i.half.y * 2.0).fold(0.0, f64::max) + gap.x;
        let held = items
            .iter()
            .map(|i| (i.ideal, if i.by_hand() { PLACED_HOLD } else { 1.0 }));
        let got =
            spread_held(held, pitch).unwrap_or_else(|_| items.iter().map(|i| i.ideal).collect());
        let (low, high) = reach(items.iter().map(|i| i.point), self.outline, upright);
        let mut outer = if side > 0.0 { high } else { low };
        if upright {
            for (from, to) in self
                .level
                .iter()
                .filter(|(from, to)| *from <= high && *to >= low)
            {
                outer = if side > 0.0 {
                    outer.max(*to)
                } else {
                    outer.min(*from)
                };
            }
        } else if let (Some(least), Some(most)) = (got.first(), got.last()) {
            self.level.push((least - pitch * 0.5, most + pitch * 0.5));
        }
        // One bend for the whole row: every line turns at one level and ends at another, so lines
        // in the order of their points never cross.
        let moved = items
            .iter()
            .zip(&got)
            .filter(|(i, _)| !i.by_hand())
            .map(|(i, got)| (got - i.ideal).abs())
            .fold(0.0, f64::max);
        // `gap` is one length both ways, so its ratio makes the slant look the same at any angle.
        let jog = jog.max(moved * FAN * gap.y / gap.x);
        let end = outer + side * (gap.y * 2.0 + jog);
        let row = Row {
            side,
            end: self.clear_of_taken(&items, &got, upright, side, end),
            jog,
            gap: gap.y,
            same,
        };
        let mut boxes = Vec::with_capacity(items.len());
        for (item, got) in items.iter().zip(got) {
            let drawn = draw(&row, item, got, upright);
            boxes.push(box_round(drawn.centre, item.half, upright));
            match item.number {
                Some(i) => {
                    if let Some(place) = self.drawn.get_mut(i) {
                        *place = Some(drawn);
                    }
                }
                None => self.zeros.push(drawn),
            }
        }
        boxes
    }
}

/// `item` at `got` along `row`: its line runs through the row's bend, on to where it was put when
/// that is farther out, and only as far as that when it is nearer.
fn draw(row: &Row, item: &Item, got: f64, upright: bool) -> Drawn {
    let beyond = item.tip.filter(|tip| row.side * (tip - row.end) > 0.0);
    let nearer = item.tip.filter(|_| beyond.is_none() && item.by_hand());
    let bent = nearer.map_or(*row, |tip| Row {
        end: tip,
        jog: row.jog.min((row.side * (tip - item.point.y)).max(0.0)),
        ..*row
    });
    let mut leader = bent.leader(item.point.x, got, item.half.x);
    let turn = leader.knee.unwrap_or(leader.tip).y;
    let start = item.point.y + (turn - item.point.y).max(-row.gap).min(row.gap);
    let mut line = vec![Vec2::new(item.point.x, start)];
    line.extend(leader.knee);
    line.push(leader.tip);
    if let Some(tip) = beyond {
        leader.centre.y += tip - row.end;
        line.push(Vec2::new(leader.tip.x, tip));
    }
    Drawn {
        line: line.into_iter().map(|p| turned(p, upright)).collect(),
        centre: turned(leader.centre, upright),
        reads: turned(Vec2::Y, upright),
    }
}

#[cfg(test)]
#[path = "ordinate_tests.rs"]
mod tests;
