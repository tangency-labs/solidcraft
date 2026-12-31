//! Where a set of labels goes around a part, so that none covers another: boxes that keep their
//! places in a group (a size, its tolerance frame and its datum), leaders from them to fixed
//! points, and the lines that come with a place (a dimension's). Plain 2D geometry, y up, in any
//! unit.
//!
//! The same input always gives the same places: nothing is random, and nothing depends on where a
//! label stood before. What a label is, and what the places it can have are worth, belongs to the
//! caller.

use cad_values::Vec2;

use crate::label_place::segment_meets_box;
use crate::vec_geom::Vec2Geom as _;
use crate::Aabb2;

/// One place a label can have, with everything as it stands there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    /// The place itself, for the caller to read back.
    pub at: Vec2,
    /// The label's boxes as they stand there.
    pub boxes: Vec<Aabb2>,
    /// Lines drawn with it at this place, that no other label's box may cover.
    pub lines: Vec<[Vec2; 2]>,
    /// How far this place is from the best one, for a label without a leader to measure it by.
    pub reach: f64,
}

/// A line from a label's box `from` (its index) to the point `to` it is about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leader {
    /// The box it starts from.
    pub from: usize,
    /// Where it ends.
    pub to: Vec2,
}

/// A label to place: the places it can have, and its leaders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Label {
    /// The places it can have.
    pub spots: Vec<Spot>,
    /// Its leaders, the same at every place.
    pub leaders: Vec<Leader>,
}

/// A label where it stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placed {
    /// Its boxes.
    pub boxes: Vec<Aabb2>,
    /// The lines drawn with it that aren't leaders.
    pub lines: Vec<[Vec2; 2]>,
    /// Each from its box to the point it is about.
    pub leaders: Vec<[Vec2; 2]>,
}

/// What the labels go around.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    /// The part's own box.
    pub outline: Aabb2,
    /// The part of the plane that is seen, when labels are to stay in it.
    pub within: Option<Aabb2>,
    /// The least distance between two boxes.
    pub gap: f64,
}

/// The rows and columns [`around`] lays places out in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// From one column to the next.
    pub column: f64,
    /// From one row to the next.
    pub row: f64,
    /// How many rows and columns there are on each side.
    pub rings: usize,
}

/// The point of box `b`'s rim that a leader to `end` starts from: straight above or below it when
/// `end` is, a corner when `end` is past one, else the middle of the side that faces it.
#[must_use]
pub fn leader_start(b: &Aabb2, end: Vec2) -> Vec2 {
    let middle = b.center().y;
    let y = if end.y > b.max.y {
        b.max.y
    } else if end.y < b.min.y {
        b.min.y
    } else {
        middle
    };
    Vec2::new(end.x.max(b.min.x).min(b.max.x), y)
}

/// Label `boxes`, `lines` as placed, with `leaders` drawn from them.
#[must_use]
pub fn placed(boxes: &[Aabb2], lines: &[[Vec2; 2]], leaders: &[Leader]) -> Placed {
    let drawn = leaders.iter().filter_map(|l| {
        let from = boxes.get(l.from)?;
        Some([leader_start(from, l.to), l.to])
    });
    Placed {
        boxes: boxes.to_vec(),
        lines: lines.to_vec(),
        leaders: drawn.collect(),
    }
}

/// The places in rows and columns around `field`'s outline for a group whose boxes together take up
/// `size`, a box measured from the group's place. Beside the outline they stand in columns from its top
/// down, above and below it in rows, everywhere at least two gaps from it. `straight`: a point the
/// group is also offered square to, so that its leader meets a side at a right angle.
#[must_use]
pub fn around(field: &Field, size: &Aabb2, grid: &Grid, straight: Option<Vec2>) -> Vec<Vec2> {
    let o = &field.outline;
    let whole = size.size();
    if o.is_empty() || size.is_empty() || !(grid.column > 0.0 && grid.row > 0.0) {
        return Vec::new();
    }
    let margin = 2.0 * field.gap;
    let rings = grid.rings.clamp(1, 64);
    let step = |n: usize, by: f64| n as f64 * by;
    // The lower edges of the rows above the outline, and of those below it.
    let above: Vec<f64> = (0..rings)
        .map(|k| o.max.y + margin + step(k, grid.row))
        .collect();
    let below: Vec<f64> = (0..rings)
        .map(|k| o.min.y - margin - step(k, grid.row) - whole.y)
        .collect();
    let within_rows = ((o.max.y - o.min.y) / grid.row).clamp(0.0, 256.0) as usize;
    let beside = (0..=within_rows).map(|j| o.max.y - step(j, grid.row) - whole.y);
    let level = straight.map(|p| p.y - whole.y / 2.0);
    let rows: Vec<f64> = beside
        .chain(level)
        .chain(above.iter().copied())
        .chain(below.iter().copied())
        .collect();
    let mut lower: Vec<Vec2> = Vec::new();
    for k in 0..rings {
        let right = o.max.x + margin + step(k, grid.column);
        let left = o.min.x - margin - step(k, grid.column) - whole.x;
        lower.extend(
            rows.iter()
                .flat_map(|y| [Vec2::new(right, *y), Vec2::new(left, *y)]),
        );
    }
    let half = grid.column / 2.0;
    let along = ((o.max.x - o.min.x) / half).clamp(0.0, 256.0) as usize;
    let columns = (0..=along).map(|i| o.min.x + step(i, half));
    let square = straight.map(|p| p.x - whole.x / 2.0);
    for x in columns.chain(square) {
        lower.extend(above.iter().chain(&below).map(|y| Vec2::new(x, *y)));
    }
    // Where labels are to stay in what is seen, all of it is offered: the part can fill it.
    if let Some(seen) = field.within.filter(|seen| !seen.is_empty()) {
        let room = seen.size() - whole;
        let count = |room: f64, by: f64| (room / by).clamp(0.0, 256.0) as usize;
        for j in 0..=count(room.y - 2.0 * field.gap, grid.row) {
            let y = seen.max.y - field.gap - step(j, grid.row) - whole.y;
            let across = 0..=count(room.x - 2.0 * field.gap, half);
            lower.extend(across.map(|i| Vec2::new(seen.min.x + field.gap + step(i, half), y)));
        }
    }
    lower.into_iter().map(|corner| corner - size.min).collect()
}

/// What stands badly, in gaps: each many times worse than the next, so that a label goes further
/// away before its leader crosses another, and over the part before it covers one. One that isn't seen
/// can't be read at all.
const UNSEEN: f64 = 1e7;
const COVERS: f64 = 1e6;
const ON_PART: f64 = 1e4;
const CROSSING: f64 = 1e3;
const UNDER: f64 = 1e2;
const LINES: f64 = 10.0;
/// How near two lines may end to each other without crossing, in gaps.
const TOUCH: f64 = 1e-6;

/// Whether the segments `a` and `b` cross, each with its ends at least `tol` to either side of the
/// other: two leaders to one point, or two lines from one corner, don't.
fn cross(a: &[Vec2; 2], b: &[Vec2; 2], tol: f64) -> bool {
    let apart = |[p, q]: &[Vec2; 2], [r, s]: &[Vec2; 2]| {
        let along = *q - *p;
        let least = tol * (along.x.abs() + along.y.abs());
        let (r, s) = (along.cross(*r - *p), along.cross(*s - *p));
        (r > least && s < -least) || (r < -least && s > least)
    };
    apart(a, b) && apart(b, a)
}

/// How many segments of `p` cross one of `q`, counted for each pair.
fn crossings(p: &[[Vec2; 2]], q: &[[Vec2; 2]], tol: f64) -> usize {
    p.iter()
        .map(|l| q.iter().filter(|m| cross(l, m, tol)).count())
        .sum()
}

fn meet(a: &Aabb2, b: &Aabb2) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
}

/// What of `b` a box of `a` covers, each box taken `margin` larger all round.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Covered {
    /// A box.
    Box,
    /// The point a leader ends at.
    LeaderEnd,
    /// One of its lines.
    Line,
}

/// What of `b` the boxes of `a` cover, worst first, when each is `margin` larger all round.
#[must_use]
pub fn covers(a: &Placed, b: &Placed, margin: f64) -> Option<Covered> {
    let grown = |b: &Aabb2| b.inflated(margin);
    let over = |test: &dyn Fn(&Aabb2) -> bool| a.boxes.iter().map(grown).any(|b| test(&b));
    if over(&|own| b.boxes.iter().any(|other| meet(own, &grown(other)))) {
        Some(Covered::Box)
    } else if over(&|own| b.leaders.iter().any(|[_, end]| own.contains(*end))) {
        Some(Covered::LeaderEnd)
    } else if over(&|own| {
        b.lines
            .iter()
            .any(|[p, q]| segment_meets_box(*p, *q, own.min, own.max))
    }) {
        Some(Covered::Line)
    } else {
        None
    }
}

/// Whether a leader of `a` crosses one of `b`.
#[must_use]
pub fn leaders_cross(a: &Placed, b: &Placed) -> bool {
    a.leaders
        .iter()
        .any(|l| b.leaders.iter().any(|m| cross(l, m, 1e-9)))
}

fn hull(p: &Placed) -> Aabb2 {
    let corners = p.boxes.iter().flat_map(|b| [b.min, b.max]);
    let ends = p.lines.iter().chain(&p.leaders).flatten().copied();
    corners.chain(ends).fold(Aabb2::EMPTY, |mut all, p| {
        all.add(p);
        all
    })
}

struct Search<'a> {
    labels: &'a [Label],
    field: &'a Field,
    fixed: &'a [Placed],
    fixed_hulls: Vec<Aabb2>,
    /// Of each label, its places by what they cost on their own, the best first.
    ranked: Vec<Vec<(f64, usize)>>,
    /// Of each label, the place it has, and how it stands there.
    chosen: Vec<Option<Choice>>,
}

#[derive(Clone)]
struct Choice {
    spot: usize,
    cost: f64,
    placed: Placed,
    hull: Aabb2,
}

impl Search<'_> {
    /// What label `label` costs at `spot` on its own.
    fn alone(&self, label: &Label, spot: &Spot) -> f64 {
        let p = placed(&spot.boxes, &spot.lines, &label.leaders);
        let gap = self.field.gap;
        let leaders = p.leaders.iter().map(|[a, b]| (*b - *a).length());
        let mut cost = spot.reach + leaders.sum::<f64>();
        let count = |n: usize, each: f64| n as f64 * each * gap;
        let on_part = p.boxes.iter().filter(|b| meet(b, &self.field.outline));
        cost += count(on_part.count(), ON_PART);
        if let Some(seen) = &self.field.within {
            let out = |b: &&Aabb2| !(seen.contains(b.min) && seen.contains(b.max));
            cost += count(p.boxes.iter().filter(out).count(), UNSEEN);
        }
        for (i, own) in p.boxes.iter().enumerate() {
            let grown = own.inflated(gap / 4.0);
            let ends = p.leaders.iter().filter(|[_, end]| grown.contains(*end));
            cost += count(ends.count(), COVERS);
            // The first box is the value its lines run up to.
            if i > 0 {
                let lines = p
                    .lines
                    .iter()
                    .filter(|[a, b]| segment_meets_box(*a, *b, own.min, own.max));
                cost += count(lines.count(), UNDER);
            }
            let under =
                label.leaders.iter().zip(&p.leaders).filter(|(l, [a, b])| {
                    l.from != i && segment_meets_box(*a, *b, own.min, own.max)
                });
            cost += count(under.count(), UNDER);
        }
        // Its leaders cross one another: each pair once.
        for (i, own) in p.leaders.iter().enumerate() {
            let after = p.leaders.get(i + 1..).unwrap_or_default();
            cost += count(crossings(&[*own], after, gap * TOUCH), CROSSING);
        }
        cost
    }

    /// Every label but `g` and those of `without` where it stands, and the box around all of it.
    fn standing<'b>(
        &'b self,
        g: usize,
        without: &'b [usize],
    ) -> impl Iterator<Item = (&'b Placed, &'b Aabb2)> + 'b {
        let chosen = self.chosen.iter().enumerate().filter_map(move |(i, c)| {
            let c = c.as_ref().filter(|_| i != g && !without.contains(&i))?;
            Some((&c.placed, &c.hull))
        });
        self.fixed.iter().zip(&self.fixed_hulls).chain(chosen)
    }

    /// A box with the room it needs around it.
    fn apart(&self, own: &Aabb2) -> Aabb2 {
        own.inflated(self.field.gap * 0.999)
    }

    /// What `a` standing beside `b` costs.
    fn between(&self, a: &Placed, b: &Placed) -> f64 {
        let gap = self.field.gap;
        let mut worst = 0.0;
        for own in &a.boxes {
            let apart = self.apart(own);
            worst += COVERS * b.boxes.iter().filter(|o| meet(&apart, o)).count() as f64;
        }
        for (x, y) in [(a, b), (b, a)] {
            for own in &x.boxes {
                let near = own.inflated(gap / 4.0);
                let ends = y.leaders.iter().filter(|[_, end]| near.contains(*end));
                worst += COVERS * ends.count() as f64;
                let hit = |[p, q]: &&[Vec2; 2]| segment_meets_box(*p, *q, near.min, near.max);
                worst += COVERS * y.lines.iter().filter(hit).count() as f64;
                worst += UNDER * y.leaders.iter().filter(hit).count() as f64;
            }
        }
        let tol = gap * TOUCH;
        let crossings = |p: &[[Vec2; 2]], q: &[[Vec2; 2]]| crossings(p, q, tol) as f64;
        worst += CROSSING * crossings(&a.leaders, &b.leaders);
        worst += LINES
            * (crossings(&a.lines, &b.lines)
                + crossings(&a.leaders, &b.lines)
                + crossings(&a.lines, &b.leaders));
        worst * gap
    }

    /// The best place for label `g` among what stands now, but for those of `without`,
    /// when it costs less than `least`.
    fn best(&self, g: usize, without: &[usize], mut least: f64) -> Option<Choice> {
        let label = self.labels.get(g)?;
        let mut best: Option<Choice> = None;
        for &(alone, spot) in self.ranked.get(g)? {
            // The places come by what they cost alone: no later one can be better.
            if alone >= least {
                break;
            }
            let Some(place) = label.spots.get(spot) else {
                continue;
            };
            let p = placed(&place.boxes, &place.lines, &label.leaders);
            let reach = hull(&p).inflated(self.field.gap);
            let mut cost = alone;
            // A place that is taken is out before anything else is looked at.
            let apart: Vec<Aabb2> = p.boxes.iter().map(|b| self.apart(b)).collect();
            let boxes = self
                .standing(g, without)
                .flat_map(|(other, _)| &other.boxes);
            let taken = boxes.filter(|b| apart.iter().any(|own| meet(own, b)));
            if cost + taken.count() as f64 * COVERS * self.field.gap >= least {
                continue;
            }
            for (other, theirs) in self.standing(g, without) {
                if meet(&reach, theirs) {
                    cost += self.between(&p, other);
                    if cost >= least {
                        break;
                    }
                }
            }
            if cost < least {
                least = cost;
                best = Some(Choice {
                    spot,
                    cost,
                    hull: hull(&p),
                    placed: p,
                });
            }
        }
        best
    }

    fn put(&mut self, g: usize, choice: Option<Choice>) {
        if let (Some(slot), Some(choice)) = (self.chosen.get_mut(g), choice) {
            *slot = Some(choice);
        }
    }

    /// What label `g` costs where it stands, beside every label but those of `without`.
    fn now(&self, g: usize, without: &[usize]) -> f64 {
        let Some(Some(own)) = self.chosen.get(g) else {
            return f64::INFINITY;
        };
        let alone = self
            .ranked
            .get(g)
            .and_then(|r| r.iter().find(|(_, spot)| *spot == own.spot));
        let mut cost = alone.map_or(0.0, |(alone, _)| *alone);
        let reach = own.hull.inflated(self.field.gap);
        for (other, theirs) in self.standing(g, without) {
            if meet(&reach, theirs) {
                cost += self.between(&own.placed, other);
            }
        }
        cost
    }

    /// What the labels of `set` cost where they stand, each pair of them counted once.
    fn together(&self, set: &[usize]) -> f64 {
        let each = set.iter().enumerate();
        each.map(|(i, g)| self.now(*g, set.get(i + 1..).unwrap_or_default()))
            .sum()
    }

    /// Takes the labels of `set` out and puts them back one by one, each at the best place left. They
    /// stay there when that costs less than where they stood.
    fn put_again(&mut self, set: &[usize]) -> bool {
        let before: Vec<Option<Choice>> = set
            .iter()
            .map(|g| self.chosen.get(*g).cloned().flatten())
            .collect();
        let mut left = self.together(set) - 1e-9 * self.field.gap;
        for (i, g) in set.iter().enumerate() {
            let later = set.get(i + 1..).unwrap_or_default();
            let Some(best) = self.best(*g, later, left) else {
                for (g, old) in set.iter().zip(before) {
                    self.put(*g, old);
                }
                return false;
            };
            left -= best.cost;
            self.put(*g, Some(best));
        }
        true
    }

    /// The labels in the way of the place label `g` would take without them, when it stands worse than
    /// there.
    fn in_the_way(&self, g: usize) -> Vec<usize> {
        let first = self.ranked.get(g).and_then(|ranked| ranked.first());
        let (Some(label), Some((alone, spot))) = (self.labels.get(g), first) else {
            return Vec::new();
        };
        let Some(place) = label.spots.get(*spot) else {
            return Vec::new();
        };
        if self.now(g, &[]) <= alone + self.field.gap {
            return Vec::new();
        }
        let p = placed(&place.boxes, &place.lines, &label.leaders);
        let reach = hull(&p).inflated(self.field.gap);
        let others = self
            .chosen
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != g);
        others
            .filter_map(|(other, choice)| Some((other, choice.as_ref()?)))
            .filter(|(_, c)| meet(&reach, &c.hull) && self.between(&p, &c.placed) > self.field.gap)
            .map(|(other, _)| other)
            .collect()
    }

    /// Label `g` gets the place it would take alone, and the one that stands there another, when that
    /// is better for the two together: the other can have a place as good.
    fn make_room(&mut self, g: usize) -> bool {
        self.in_the_way(g)
            .into_iter()
            .any(|other| self.put_again(&[g, other]))
    }

    /// Two labels that cover each other or whose leaders cross get new places together, and with a
    /// third one when that doesn't help: a label between them can hold both where they are.
    fn settle(&mut self, a: usize, b: usize) -> bool {
        let clash = match (self.chosen.get(a), self.chosen.get(b)) {
            (Some(Some(x)), Some(Some(y))) => {
                meet(&x.hull, &y.hull)
                    && self.between(&x.placed, &y.placed) >= CROSSING * self.field.gap
            }
            _ => false,
        };
        if !clash {
            return false;
        }
        if self.put_again(&[a, b]) || self.put_again(&[b, a]) {
            return true;
        }
        let count = self.labels.len();
        count <= THIRD_UP_TO
            && (0..count).filter(|c| *c != a && *c != b).any(|c| {
                [[a, b, c], [b, a, c], [a, c, b], [b, c, a]]
                    .iter()
                    .any(|set| self.put_again(set))
            })
    }
}

/// Where each of `labels` goes among `fixed` ones, as the index of its spot (none for a label
/// without one): no box over another label's box, line or leader end where there is a place, off the
/// outline where there is room, then with short leaders that don't cross.
///
/// Each label takes the best place left, those with the fewest to choose from first, and moves to a
/// better one as long as there is one, alone or together with a label it is in the way of.
#[must_use]
pub fn arrange(labels: &[Label], fixed: &[Placed], field: &Field) -> Vec<Option<usize>> {
    let mut search = Search {
        labels,
        field,
        fixed,
        fixed_hulls: fixed.iter().map(hull).collect(),
        ranked: Vec::new(),
        chosen: vec![None; labels.len()],
    };
    search.ranked = labels
        .iter()
        .map(|label| {
            let costs = label.spots.iter().map(|spot| search.alone(label, spot));
            let mut ranked: Vec<(f64, usize)> = costs.zip(0..).collect();
            ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            ranked
        })
        .collect();
    let mut order: Vec<usize> = (0..labels.len()).collect();
    order.sort_by_key(|g| (labels.get(*g).map_or(0, |l| l.spots.len()), *g));
    for g in &order {
        let best = search.best(*g, &[], f64::INFINITY);
        search.put(*g, best);
    }
    for _ in 0..PASSES {
        let mut moved = false;
        for g in &order {
            let least = search.now(*g, &[]) - 1e-9 * field.gap;
            if let Some(best) = search.best(*g, &[], least) {
                search.put(*g, Some(best));
                moved = true;
            }
        }
        for (i, a) in order.iter().enumerate() {
            for b in order.iter().skip(i + 1) {
                moved |= search.settle(*a, *b);
            }
        }
        if !moved && labels.len() <= THIRD_UP_TO {
            for g in &order {
                moved |= search.make_room(*g);
            }
        }
        if !moved {
            break;
        }
    }
    search
        .chosen
        .iter()
        .map(|c| c.as_ref().map(|c| c.spot))
        .collect()
}

/// How often every label is looked at again. A settled layout ends it sooner.
const PASSES: usize = 6;
/// Up to so many labels, a third one is moved too to undo a crossing, and one makes room for another.
const THIRD_UP_TO: usize = 64;

/// How many rows and columns on each side of `outline` hold `count` groups three times over, so that
/// a label has a choice.
#[must_use]
pub fn rings_for(count: usize, outline: &Aabb2, column: f64, row: f64) -> usize {
    let size = outline.size();
    let cells = |length: f64, by: f64| (length / by).clamp(0.0, 256.0) as usize + 1;
    let (across, down) = (cells(size.x, column), cells(size.y, row));
    let places = |rings: usize| 2 * rings * (down + 2 * rings) + 2 * rings * across;
    (2..64)
        .find(|rings| places(*rings) >= 3 * count + 8)
        .unwrap_or(64)
}

#[cfg(test)]
#[path = "label_layout_tests.rs"]
mod tests;
