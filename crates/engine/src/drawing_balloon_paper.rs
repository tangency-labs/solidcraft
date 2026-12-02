//! A drawing's balloons on paper (#3874): one group for each balloon, a circle round its number
//! at its place, with a leader from where its arrow ends now to the circle's rim, ending in a
//! dimension's arrowhead. Its number is set in the drawing's lettering by the dimension's text rule
//! ([`Text::set`]), at a dimension's cap height. The circle is [`RADIUS_MM`] in radius, or more when
//! its number needs it, a gap clear of the number's corners. Every balloon on a parts list is one
//! size, the size its widest number needs ([`one_size`]).
//!
//! A lost balloon keeps its circle and number where they are, with no leader, as a lost note keeps
//! its text. One with no row to read keeps an empty circle. A balloon is centred on its view, as the
//! view's lines are, and the scene moves it to the view's centre.
//!
//! Automatic balloons (#13067) go round their view in rows and columns ([`frame`]).

use std::collections::VecDeque;

use solidcraft_doc::drawing::balloon::Balloon;
use solidcraft_geom::Aabb2;
use solidcraft_geom::drawing_view::is_paper_coordinate;
use solidcraft_geom::fill::segments_meet;
use solidcraft_geom::paper::annotate::Leader;
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Loop2, Vec2};
use solidcraft_sketch::{PaperFonts, TextStyle};

use crate::drawing_dimension_paper::{ARROW, GAP_MM, Layout, OnPaper, TEXT_MM, Text, placed};

/// A balloon's radius, or more when its number needs it.
pub(crate) const RADIUS_MM: f64 = 5.0;
/// The most balloons [`frame`] places at once.
pub(crate) const MAX_FRAMED: usize = 1000;
/// The most passes of swaps in [`frame`]: a pass swaps every two crossing leaders it finds.
const MAX_PASSES: usize = 64;

/// Balloon places round a view ([`frame`]), and the leaders that still cross if the swaps ran out.
pub(crate) struct Framed {
    /// One centre for each tip, in the tips' order.
    pub(crate) places: Vec<Vec2>,
    /// How many leaders still cross another after [`MAX_PASSES`] passes: none unless the passes ran out.
    pub(crate) crossing: usize,
}

impl Framed {
    /// What a reply says when leaders still cross, so it never passes silently.
    pub(crate) fn warning(&self) -> Option<String> {
        (self.crossing > 0).then(|| format!("{} leaders still cross; move them by hand", self.crossing))
    }
}

/// The one radius of balloons showing `items`, set in `lettering`: the radius the widest of their
/// numbers needs, and never less than [`RADIUS_MM`]. The sheet draws every balloon on a parts list
/// at its list's size ([`balloon_group`]), and automatic balloons are spaced by it.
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

/// `balloon` showing `item` (none when it has no row to read), at its place from its view's centre,
/// `size` in radius (its list's [`one_size`]; never less than its own number needs), in lines
/// `line_mm` wide, its leader ending at `tip` when its edge was found: its group.
pub fn balloon_group(balloon: &Balloon, item: Option<&str>, size: f64, tip: Option<Vec2>, line_mm: f64, lettering: &PaperFonts) -> OnPaper {
    let centre = Vec2::new(balloon.at[0], balloon.at[1]);
    let text = number(item, lettering);
    let radius = radius(text.half).max(size);
    let mut items = vec![Item::Stroke { path: Loop2::circle(centre, radius).segs, closed: true, width_mm: line_mm, pattern: None }];
    let mut why = text.why;
    if let Some(tip) = tip {
        match leader(tip, centre, radius, line_mm) {
            Some(leader) => items.extend(leader),
            None => why = why.or_else(|| Some("its arrow ends too near its circle to draw".to_string())),
        }
    }
    items.extend(placed(text.runs, text.half, TEXT_MM, centre, Vec2::X));
    let group = Group { object: balloon.id, kind: ObjectKind::Balloon, items };
    OnPaper { group, fonts: text.fonts, why, pending: text.pending, layout: Layout::default() }
}

/// The leader from `tip` to the rim of the circle `radius` round `centre`, along the line to the
/// centre. None when `tip` is inside the circle or nearer its rim than an arrowhead.
fn leader(tip: Vec2, centre: Vec2, radius: f64, line_mm: f64) -> Option<Vec<Item>> {
    if tip.dist(centre) <= radius {
        return None;
    }
    let rim = centre + (tip - centre).normalized()? * radius;
    Leader { points: vec![tip, rim], landing_mm: None, terminator: ARROW, width_mm: line_mm }.items().ok()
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
/// - **No crossings.** Two leaders that cross swap balloons ([`uncross`]), for at most
///   [`MAX_PASSES`] passes; if leaders still cross then, [`Framed::crossing`] counts them.
///
/// Each place has room for a balloon `radius_mm` in radius, the widest the caller places: a swap
/// moves a balloon into another's place, so a place sized for a narrower one would let a wide one
/// touch its neighbours. Refused, with the reason, for more than [`MAX_FRAMED`] tips, a tip or
/// boundary off paper, and a radius or gap that isn't a size on paper.
pub(crate) fn frame(tips: &[Vec2], around: Aabb2, radius_mm: f64, gap_mm: f64) -> std::result::Result<Framed, &'static str> {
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
    let nearest = |t: &Vec2| {
        let away = [
            (Side::Top, around.max.y - t.y),
            (Side::Bottom, t.y - around.min.y),
            (Side::Left, t.x - around.min.x),
            (Side::Right, around.max.x - t.x),
        ];
        // `min_by` keeps the first of equals.
        away.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).map_or(Side::Top, |(side, _)| side)
    };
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
    let height = around.max.y - around.min.y;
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
    let crossing = uncross(tips, &mut at, MAX_PASSES);
    Ok(Framed { places: at, crossing })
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

/// Swaps the balloons of any two leaders (`tips` to `at`) that cross, for at most `passes` passes,
/// and gives how many leaders still cross another: none once a pass swaps nothing. What ends the
/// swaps is the pass count, and what it leaves is counted, so a crossing is never left silently.
/// In exact arithmetic each swap also makes the two leaders shorter together (the triangle
/// inequality), so the swaps would end by themselves; in floating point that can't be relied on
/// (two tips 1e-8 mm apart with balloons 2000 mm away sum the same either way), so the lengths
/// aren't compared. Leaders from one tip share their end and never swap. A leader drawn to a
/// balloon's rim is part of the one to its centre, so the drawn leaders don't cross either.
fn uncross(tips: &[Vec2], at: &mut [Vec2], passes: usize) -> usize {
    for _ in 0..passes {
        let mut swapped = false;
        for i in 0..at.len() {
            for j in i + 1..at.len() {
                if meets(tips, at, i, j) {
                    at.swap(i, j);
                    swapped = true;
                }
            }
        }
        if !swapped {
            return 0;
        }
    }
    // The passes ran out: count the leaders that still cross another, for the caller to report.
    let at: &[Vec2] = at;
    (0..at.len()).filter(|&i| (0..at.len()).any(|j| j != i && meets(tips, at, i, j))).count()
}

/// Whether leaders `i` and `j` (from `tips` to `at`) cross: leaders from one tip never do.
fn meets(tips: &[Vec2], at: &[Vec2], i: usize, j: usize) -> bool {
    let p = |v: Vec2| [v.x, v.y];
    match (tips.get(i), tips.get(j), at.get(i), at.get(j)) {
        (Some(&ti), Some(&tj), Some(&ai), Some(&aj)) => ti != tj && segments_meet(p(ti), p(ai), p(tj), p(aj)),
        _ => false,
    }
}

#[cfg(test)]
#[path = "drawing_balloon_paper_tests.rs"]
mod tests;
