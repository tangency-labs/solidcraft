//! A drawing's balloons on paper (#3874): one group for each balloon, a circle round its number
//! at its place, with a leader from where its arrow ends now to the circle's rim, ending as its
//! sheet's dimensions end. Its number is set in the drawing's lettering by the dimension's text rule
//! ([`Text::set`]), at a dimension's cap height. The circle is [`RADIUS_MM`] in radius, or more when
//! its number needs it, a gap clear of the number's corners.
//!
//! A lost balloon keeps its circle and number where they are, with no leader, as a lost note keeps
//! its text. One with no row to read keeps an empty circle. A balloon is centred on its view, as the
//! view's lines are, and the scene moves it to the view's centre.

use solidcraft_doc::drawing::balloon::Balloon;
use solidcraft_geom::paper::annotate::{EndStyle, Leader};
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, drawing_view::is_paper_coordinate};
use solidcraft_kernel::api::record::{Loop2, Vec2};
use solidcraft_sketch::{PaperFonts, TextStyle};
use std::collections::VecDeque;

use crate::drawing_dimension_paper::{ARROW_LEN_MM, GAP_MM, Layout, LineRole, OnPaper, TEXT_MM, Text, placed, terminator};

/// A balloon's radius, or more when its number needs it.
const RADIUS_MM: f64 = 5.0;

/// `balloon` showing `item` (none when it has no row to read), at its place from its view's centre,
/// in lines `line_mm` wide, its leader ending at `tip` when its edge was found: its group.
pub fn balloon_group(balloon: &Balloon, item: Option<&str>, tip: Option<Vec2>, line_mm: f64, style: EndStyle, lettering: &PaperFonts) -> OnPaper {
    let centre = Vec2::new(balloon.at[0], balloon.at[1]);
    let text = Text::set(item, TEXT_MM, lettering, &TextStyle::default());
    // Round the number's corners, a gap clear of them.
    let radius = RADIUS_MM.max(text.half.len() + GAP_MM);
    let mut items = vec![Item::Stroke { path: Loop2::circle(centre, radius).segs, closed: true, width_mm: line_mm, pattern: None }];
    let mut why = text.why;
    let mut layout = Layout::default();
    if let Some(tip) = tip {
        match leader(tip, centre, radius, line_mm, style) {
            Some((leader_items, rim, dir)) => {
                items.extend(leader_items);
                layout.lines.push((LineRole::Leader, vec![tip, rim]));
                layout.arrows.push((tip, dir));
            }
            None => why = why.or_else(|| Some("its arrow ends too near its circle to draw".to_string())),
        }
    }
    items.extend(placed(text.runs, text.half, TEXT_MM, centre, Vec2::X));
    let group = Group { object: balloon.id, kind: ObjectKind::Balloon, items };
    OnPaper { group, fonts: text.fonts, why, pending: text.pending, layout }
}

/// The leader from `tip` to the rim of the circle `radius` round `centre`, along the line to the
/// centre. None when `tip` is inside the circle or nearer its rim than an arrowhead.
fn leader(tip: Vec2, centre: Vec2, radius: f64, line_mm: f64, style: EndStyle) -> Option<(Vec<Item>, Vec2, Vec2)> {
    if tip.dist(centre) <= radius {
        return None;
    }
    let dir = (tip - centre).normalized()?;
    let rim = centre + dir * radius;
    let items = Leader { points: vec![tip, rim], landing_mm: None, terminator: terminator(style, line_mm), width_mm: line_mm }.items().ok()?;
    Some((items, rim, dir))
}

/// The most balloons [`frame`] places at once.
pub(crate) const MAX_FRAMED: usize = 1000;
/// The clearance radius for balloons showing `items`, set in `lettering`: the radius the widest of their
/// numbers needs, and never less than [`RADIUS_MM`].
pub(crate) fn one_size<'a>(items: impl IntoIterator<Item = &'a str>, lettering: &PaperFonts) -> f64 {
    items.into_iter().map(|item| radius(number(Some(item), lettering).half)).fold(RADIUS_MM, f64::max)
}

/// A balloon's number set in `lettering` at a dimension's cap height.
fn number(item: Option<&str>, lettering: &PaperFonts) -> Text {
    Text::set(item, TEXT_MM, lettering, &TextStyle::default())
}

/// The radius of a balloon round a number `half` its size: [`RADIUS_MM`], or a gap clear of the
/// number's corners when that is more.
fn radius(half: Vec2) -> f64 {
    RADIUS_MM.max(half.len() + GAP_MM)
}

/// A side of a view's boundary, where automatic balloons line up ([`frame`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

/// Where automatic balloons go round a view: the centres of balloons `radius_mm` in radius whose
/// leaders end at `tips`, round `around` (the view's boundary), one for each tip in its order. All
/// on paper, in millimetres, in the view's frame. Part references go in rows and columns, with
/// leaders that don't cross and are as short as they can be (ISO 6433).
///
/// - **Rows and columns.** A row above the boundary, a row below it and a column on each side, each
///   `gap_mm` outside it. A column stays between the boundary's top and bottom, so its balloons
///   never reach a row's, at the corners too.
/// - **Nearest side.** Each balloon goes to the side its tip is nearest, at the tip's own place
///   along that side. A tip as near two sides takes the first of top, bottom, left and right.
/// - **Push apart.** Neighbours along a side are pushed apart to a pitch (two radii and the gap),
///   each moving as little as it can ([`spread`]).
/// - **Overflow.** A column with more balloons than fit beside the boundary passes its outer ones
///   to the row at their end, the one further from the column's middle first.
///
/// The resulting slots seed the search. Only [`choose_placements`] accepts a complete layout.
pub(crate) fn frame(tips: &[Vec2], around: Aabb2, radius_mm: f64, gap_mm: f64) -> std::result::Result<Vec<Vec2>, &'static str> {
    let on_paper = |p: Vec2| is_paper_coordinate(p.x) && is_paper_coordinate(p.y);
    if tips.len() > MAX_FRAMED {
        return Err("at most 1000 balloons are placed at once");
    }
    if !tips.iter().all(|t| on_paper(*t)) {
        return Err("a leader's tip isn't on paper");
    }
    if around.is_empty() || !on_paper(around.min) || !on_paper(around.max) {
        return Err("the view's boundary isn't on paper");
    }
    if !(is_paper_coordinate(radius_mm) && radius_mm > 0.0 && is_paper_coordinate(gap_mm) && gap_mm >= 0.0) {
        return Err("a balloon's radius and gap aren't sizes on paper");
    }
    let pitch = 2.0 * radius_mm + gap_mm;
    let nearest = |t: &Vec2| perimeter(*t, around).first().map_or(Side::Top, |(side, _)| *side);
    let mut sides: Vec<Side> = tips.iter().map(nearest).collect();
    let row = |side: Side| matches!(side, Side::Top | Side::Bottom);
    let along = |side: Side, i: usize| tips.get(i).map_or(0.0, |t| if row(side) { t.x } else { t.y });
    // A side's balloons, as indices into `tips`, in their tips' order along it.
    let on = |sides: &[Side], side: Side| {
        let mut on: Vec<usize> = (0..tips.len()).filter(|i| sides.get(*i) == Some(&side)).collect();
        on.sort_by(|a, b| along(side, *a).total_cmp(&along(side, *b)));
        on
    };
    // A column holds as many balloons as fit beside the boundary, a pitch apart.
    let height = around.size().y;
    let fits = if height < 2.0 * radius_mm { 0 } else { ((height + gap_mm) / pitch).floor() as usize };
    let middle = around.center().y;
    for column in [Side::Left, Side::Right] {
        let mut held: VecDeque<usize> = on(&sides, column).into();
        while held.len() > fits {
            let (Some(&low), Some(&high)) = (held.front(), held.back()) else { break };
            let upper = along(column, high) - middle >= middle - along(column, low);
            let (out, to) = if upper { (held.pop_back(), Side::Top) } else { (held.pop_front(), Side::Bottom) };
            if let Some(side) = out.and_then(|i| sides.get_mut(i)) {
                *side = to;
            }
        }
    }
    let mut at = vec![Vec2::ZERO; tips.len()];
    let column = Some((around.min.y + radius_mm, around.max.y - radius_mm));
    for (side, line, between) in [
        (Side::Top, around.max.y + gap_mm + radius_mm, None),
        (Side::Bottom, around.min.y - gap_mm - radius_mm, None),
        (Side::Left, around.min.x - gap_mm - radius_mm, column),
        (Side::Right, around.max.x + gap_mm + radius_mm, column),
    ] {
        let on = on(&sides, side);
        let targets: Vec<f64> = on.iter().map(|i| along(side, *i)).collect();
        for (i, place) in on.into_iter().zip(spread(&targets, pitch, between)) {
            if let Some(centre) = at.get_mut(i) {
                *centre = if row(side) { Vec2::new(place, line) } else { Vec2::new(line, place) };
            }
        }
    }
    Ok(at)
}

/// `targets`, in order, moved apart to `pitch` at least, each as little as it can: a run too close
/// together is centred where its own targets are (pooled adjacent violators). With `between`
/// (lowest, highest), each also stays between them; [`frame`] gives a column no more than fit.
fn spread(targets: &[f64], pitch: f64, between: Option<(f64, f64)>) -> Vec<f64> {
    // Less k pitches, the k-th place never goes down along the side.
    let mut blocks: Vec<(f64, usize)> = Vec::with_capacity(targets.len());
    for (k, x) in targets.iter().enumerate() {
        let mut block = (x - k as f64 * pitch, 1);
        while let Some(&(mean, count)) = blocks.last().filter(|(mean, _)| *mean > block.0) {
            blocks.pop();
            let total = count + block.1;
            block = ((mean * count as f64 + block.0 * block.1 as f64) / total as f64, total);
        }
        blocks.push(block);
    }
    // Held between the ends, it still never goes down, so neighbours stay a pitch apart.
    let last = targets.len().saturating_sub(1) as f64 * pitch;
    let held = |y: f64| between.map_or(y, |(lowest, highest)| y.min(highest - last).max(lowest));
    blocks.iter().flat_map(|&(mean, count)| std::iter::repeat_n(mean, count)).enumerate().map(|(k, y)| held(y) + k as f64 * pitch).collect()
}
/// A candidate on the sheet. The leader ends at the rim, as it does in the exported group.
/// All candidates and existing balloons must be expressed in the same paper frame.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    tip: Vec2,
    rim: Vec2,
    centre: Vec2,
    radius: f64,
}

/// Perpendicular choices on the four boundary lines. Equal distances keep the same
/// top, bottom, left, right ordering for both initial placement and replanning.
fn perimeter(tip: Vec2, bounds: Aabb2) -> [(Side, Vec2); 4] {
    let mut places = [
        (Side::Top, Vec2::new(tip.x, bounds.max.y)),
        (Side::Bottom, Vec2::new(tip.x, bounds.min.y)),
        (Side::Left, Vec2::new(bounds.min.x, tip.y)),
        (Side::Right, Vec2::new(bounds.max.x, tip.y)),
    ];
    places.sort_by(|(_, a), (_, b)| a.dist(tip).total_cmp(&b.dist(tip)));
    places
}

pub(crate) fn sides(tip: Vec2, boundary: Aabb2, radius: f64, gap: f64) -> [Vec2; 4] {
    perimeter(tip, boundary.inflated(radius + gap)).map(|(_, p)| p)
}

impl Placement {
    pub(crate) fn new(tip: Vec2, centre: Vec2, radius: f64, stroke: &cad_values::Seg2, origin: Vec2) -> Option<Self> {
        let (_, rim, dir) = leader(tip, centre, radius, 0.25, EndStyle::FilledArrow)?;
        // A leader running along the picked outline hides its arrow. Require the base
        // of the head to clear the visible stroke by at least the line width.
        if stroke.distance_to(tip - dir * ARROW_LEN_MM) <= 0.25 {
            return None;
        }
        Some(Self { tip: tip + origin, rim: rim + origin, centre: centre + origin, radius })
    }

    pub(crate) fn fits(&self, room: &crate::drawing_view::Room, obstacles: &[Aabb2]) -> bool {
        let disc = Aabb2 { min: self.centre, max: self.centre }.inflated(self.radius + 0.25);
        room.holds(&disc)
            && room.space.contains(self.tip)
            && obstacles
                .iter()
                .chain(room.block.iter())
                .all(|area| !area.meets(&disc) && !crate::drawing_dimension_paper::crosses_inside(self.tip, self.rim, area))
    }

    /// Use the same lettering and leader as the drawing, including a wide item's larger circle.
    pub fn from_paper(on: &OnPaper) -> Option<Self> {
        if on.why.is_some() || on.pending || on.group.kind != ObjectKind::Balloon {
            return None;
        }
        let [(LineRole::Leader, points)] = on.layout.lines.as_slice() else { return None };
        let &[tip, rim] = points.as_slice() else { return None };
        let Item::Stroke { path, closed: true, .. } = on.group.items.first()? else { return None };
        let solidcraft_kernel::api::record::Seg2::Arc { center, radius, .. } = path.first()? else { return None };
        Some(Self { tip, rim, centre: *center, radius: *radius })
    }

    fn clear_of(&self, other: &Self) -> bool {
        use cad_geom::profile::segment_distance;
        let misses = |a: &Self, b: &Self| segment_distance(a.tip, a.rim, b.centre, b.centre) > b.radius + 0.25;
        self.centre.dist(other.centre) >= self.radius + other.radius + 2.0 - 1e-8
            && segment_distance(self.tip, self.rim, other.tip, other.rim) > 0.25
            && misses(self, other)
            && misses(other, self)
    }
}

/// Why [`choose_placements`] has no layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoLayout {
    /// Every combination was ruled out: there is no room.
    NoRoom,
    /// The search ended at its limit. There may still be room.
    SearchLimit,
}

/// Choose a complete set of placements, one per row, each row's in the caller's preference order.
/// Exhaustion or a bounded search ending early yields no placements, so the caller never receives
/// a partial edit. The row with the least room left goes first ([`fewest_first`]); should that
/// search reach `budget` comparisons, the rows are gone through once more in their own order
/// ([`in_order`]), with as many.
pub fn choose_placements(rows: &[Vec<Placement>], existing: &[Placement], budget: usize) -> std::result::Result<Vec<usize>, NoLayout> {
    match fewest_first(rows, existing, budget) {
        Err(NoLayout::SearchLimit) => in_order(rows, existing, budget),
        done => done,
    }
}

/// A row given one of its places, the next of them to try, and every row's places still clear before it was.
struct Step {
    row: usize,
    next: usize,
    left: Vec<Vec<usize>>,
}

/// [`choose_placements`], taking next the row with the fewest places still clear, and dropping the
/// other rows' places a choice blocks as soon as it is made. A row that keeps losing its last
/// place counts as having fewer, so the choices it depends on come before it is lost again.
fn fewest_first(rows: &[Vec<Placement>], existing: &[Placement], mut budget: usize) -> std::result::Result<Vec<usize>, NoLayout> {
    let mut left = Vec::with_capacity(rows.len());
    for row in rows {
        budget = budget.checked_sub(row.len().saturating_mul(existing.len().max(1))).ok_or(NoLayout::SearchLimit)?;
        let clear: Vec<usize> = row.iter().enumerate().filter(|(_, p)| existing.iter().all(|e| p.clear_of(e))).map(|(at, _)| at).collect();
        if clear.is_empty() {
            return Err(NoLayout::NoRoom);
        }
        left.push(clear);
    }
    let mut chosen: Vec<Option<usize>> = vec![None; rows.len()];
    let mut lost = vec![1_u64; rows.len()];
    // The least of places left over times lost, without the division.
    let tightest = |left: &[Vec<usize>], chosen: &[Option<usize>], lost: &[u64]| {
        let open = left.iter().zip(lost).zip(chosen).enumerate().filter(|(_, (_, chosen))| chosen.is_none());
        let rows = open.map(|(row, ((left, lost), _))| (row, left.len() as u64, *lost));
        rows.min_by(|(_, a, lost_a), (_, b, lost_b)| a.saturating_mul(*lost_b).cmp(&b.saturating_mul(*lost_a))).map(|(row, ..)| row)
    };
    let Some(row) = tightest(&left, &chosen, &lost) else { return Ok(Vec::new()) };
    let mut steps = vec![Step { row, next: 0, left }];
    while let Some(step) = steps.last_mut() {
        let row = step.row;
        let place = step.left.get(row).and_then(|left| left.get(step.next)).copied();
        step.next += 1;
        if let Some(slot) = chosen.get_mut(row) {
            *slot = place;
        }
        let Some(placed) = place.and_then(|at| rows.get(row)?.get(at)) else {
            steps.pop();
            continue;
        };
        let mut left = Vec::with_capacity(rows.len());
        let mut blocked = None;
        for (other, (places, before)) in rows.iter().zip(&step.left).enumerate() {
            if chosen.get(other).is_some_and(Option::is_some) {
                left.push(Vec::new());
                continue;
            }
            budget = budget.checked_sub(before.len()).ok_or(NoLayout::SearchLimit)?;
            let clear: Vec<usize> = before.iter().copied().filter(|at| places.get(*at).is_some_and(|p| p.clear_of(placed))).collect();
            if clear.is_empty() {
                blocked = Some(other);
                break;
            }
            left.push(clear);
        }
        if let Some(lost) = blocked.and_then(|other| lost.get_mut(other)) {
            *lost += 1;
            continue;
        }
        match tightest(&left, &chosen, &lost) {
            Some(row) => steps.push(Step { row, next: 0, left }),
            None => return chosen.into_iter().collect::<Option<Vec<_>>>().ok_or(NoLayout::NoRoom),
        }
    }
    Err(NoLayout::NoRoom)
}

/// [`choose_placements`], taking the rows in their own order and stepping back one row at a time.
fn in_order(rows: &[Vec<Placement>], existing: &[Placement], mut budget: usize) -> std::result::Result<Vec<usize>, NoLayout> {
    let mut selected: Vec<(usize, &Placement)> = Vec::new();
    let mut next = 0;
    while let Some(row) = rows.get(selected.len()) {
        let mut found = None;
        for (index, candidate) in row.iter().enumerate().skip(next) {
            budget = budget.checked_sub(1).ok_or(NoLayout::SearchLimit)?;
            let mut clear = true;
            for other in existing.iter().chain(selected.iter().map(|&(_, placement)| placement)) {
                budget = budget.checked_sub(1).ok_or(NoLayout::SearchLimit)?;
                if !candidate.clear_of(other) {
                    clear = false;
                    break;
                }
            }
            if clear {
                found = Some((index, candidate));
                break;
            }
        }
        if let Some(index) = found {
            selected.push(index);
            next = 0;
        } else {
            next = selected.pop().ok_or(NoLayout::NoRoom)?.0 + 1;
        }
    }
    Ok(selected.into_iter().map(|(index, _)| index).collect())
}

#[cfg(test)]
#[path = "drawing_balloon_paper_tests.rs"]
mod tests;
