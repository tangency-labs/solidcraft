//! A drawing's weld symbols on paper (W50, #24180): one group for each, the weld's own symbol drawn
//! from its elbow ([`Weld::draw`]), with a leader from the elbow to where its arrow lands on the
//! weld's joint, ending in its sheet's end style, as a balloon's leader does. Its words are set in
//! the drawing's lettering by the dimension's text rule ([`Text::set`]), at a dimension's cap
//! height.
//!
//! - The symbol reads along the sheet's x, its words upright, as ISO 2553 and AWS A2.4 want them,
//!   wherever the arrow is. Its reference line runs from the elbow away from the arrow: left when the
//!   arrow is right of the elbow ([`Runs::Left`]), so it never runs back across the joint.
//! - A symbol whose joint is lost or not seen keeps its symbol where it is, with no leader, as a lost
//!   balloon keeps its circle.
//! - The leader of an all-round weld ends at its circle, so the circle stays open.
//! - A symbol is centred on its view, as the view's lines are, and the scene moves it to the view's
//!   centre.

use solidcraft_doc::display_units::{NumberFormat, format_number};
use solidcraft_feature_weld::symbol_drawing::{self as weld, Convention, Runs, Weld};
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Seg2, Vec2};
use solidcraft_sketch::{PaperFonts, TextStyle};

use crate::drawing_dimension_paper::{Layout, LineRole, OnPaper, TEXT_MM, Text, placed};

/// How near a line of the view must pass to where the arrow lands, on paper, to show the joint
/// there.
pub const SEEN_MM: f64 = 0.3;

/// How far along a joint seen side-on [`seen_at`] looks for the line that shows it, paper mm.
pub const ALONG_MM: f64 = 1.0;

/// The points on paper that show a joint running from `joint[0]` to `joint[1]` at `along` (0 to 1)
/// where one line passes them all ([`seen_at`]): that point, and for a joint seen side-on two more
/// toward its middle, half of [`ALONG_MM`] and all of it further along the joint, so that only a line
/// running along the joint passes all three. A joint seen end-on is a point, and has only the one.
pub fn joint_samples(joint: [Vec2; 2], along: f64) -> Vec<Vec2> {
    let run = Seg2::Line { a: joint[0], b: joint[1] };
    let length = joint[0].dist(joint[1]);
    if length <= SEEN_MM {
        return vec![run.point_at(along)];
    }
    let step = ALONG_MM.min(length / 2.0) / length;
    let toward = if along <= 0.5 { step } else { -step };
    vec![run.point_at(along), run.point_at(along + toward / 2.0), run.point_at(along + toward)]
}

/// Whether `lines` (a view's group, centred on the view) show a joint at `samples` ([`joint_samples`],
/// where the view draws them): `Some(true)` where one piece of a solid line (what the view sees)
/// passes within [`SEEN_MM`] of every one, `Some(false)` where only a dashed one does (a hidden line,
/// or a centre line), none where no line does. A line that only crosses a joint seen side-on misses
/// the points further along it, as a plate's edge at the joint's end does, and so does a small circle
/// beside it.
pub fn seen_at(lines: &Group, samples: &[Vec2]) -> Option<bool> {
    let mut dashed = false;
    for item in &lines.items {
        let Item::Stroke { path, pattern, .. } = item else { continue };
        if path.iter().any(|seg| samples.iter().all(|point| seg.distance_to(*point) <= SEEN_MM)) {
            if pattern.is_none() {
                return Some(true);
            }
            dashed = true;
        }
    }
    dashed.then_some(false)
}

/// A weld size as the sheet writes it: in `number`'s decimal sign, up to `decimals` places with no
/// trailing zeros, and the value it reads as ([`Weld::draw`]'s `format_number`).
pub fn size_text(value: f64, decimals: u8, number: &NumberFormat) -> weld::Result<(String, f64)> {
    let shown = format_number(value, decimals, &NumberFormat { trailing_zeros: false, groups: false, ..*number })
        .map_err(|_| weld::Invalid("a weld size can't be written"))?;
    Ok((shown.text, shown.value))
}

/// Weld symbol `id` saying `symbol` in `convention`, its elbow at `elbow` from its view's centre, in
/// lines `line_mm` wide, its leader ending at `arrow` in `ends` (its sheet's end style, as a
/// balloon's leader ends) when its joint is found and seen there: its group. `sizes` writes its
/// sizes ([`size_text`]).
pub fn weld_symbol_group(
    id: u64,
    symbol: &Weld,
    convention: Convention,
    elbow: Vec2,
    arrow: Option<Vec2>,
    line_mm: f64,
    ends: EndStyle,
    lettering: &PaperFonts,
    sizes: impl Fn(f64) -> weld::Result<(String, f64)>,
) -> OnPaper {
    let style = weld::Style { height_mm: TEXT_MM, width_mm: line_mm.clamp(0.01, TEXT_MM / 4.0) };
    let mut fonts = Vec::new();
    let mut why = None;
    let mut pending = false;
    // Each text measured as the sheet sets it, so the symbol leaves room for what is printed.
    let measure = |text: &str, height: f64| {
        let set = Text::set(Some(text), height, lettering, &TextStyle::default());
        if set.runs.is_empty() { 0.6 * height * text.chars().count().max(1) as f64 } else { set.half.x * 2.0 }
    };
    // Its reference line runs away from its arrow, never back across the joint.
    let runs = if arrow.is_some_and(|arrow| arrow.x > elbow.x) { Runs::Left } else { Runs::Right };
    let drawn = match symbol.draw_running(runs, convention, style, sizes, measure) {
        Ok(drawn) => drawn,
        Err(e) => {
            let group = Group { object: id, kind: ObjectKind::WeldSymbol, items: Vec::new() };
            return OnPaper { group, fonts, why: Some(format!("its weld's symbol can't be drawn: {}", e.0)), pending, layout: Layout::default() };
        }
    };
    // The symbol is drawn from its elbow at the origin.
    let mut items = crate::drawing_scene::moved(&Group { object: id, kind: ObjectKind::WeldSymbol, items: drawn.items.clone() }, elbow).items;
    for text in &drawn.text {
        let set = Text::set(Some(&text.text), text.height_mm, lettering, &TextStyle::default());
        why = why.or(set.why);
        pending |= set.pending;
        fonts.extend(set.fonts);
        // `placed` centres the text: its first line's baseline starts at `baseline`.
        let start = elbow + Vec2::new(text.baseline.x, text.baseline.y);
        let centre = start + Vec2::new(set.half.x, text.height_mm - set.half.y);
        items.extend(placed(set.runs, set.half, text.height_mm, centre, Vec2::X));
    }
    let mut layout = Layout::default();
    if let Some(arrow) = arrow {
        // An all-round weld's leader stops at its circle, round the elbow, as a balloon's does.
        let round = drawn.items.iter().find_map(full_circle_radius).unwrap_or(0.0);
        match crate::drawing_balloon_paper::leader(arrow, elbow, round, line_mm, ends) {
            Some((leader, to, dir)) => {
                items.extend(leader);
                layout.lines.push((LineRole::Leader, vec![arrow, to]));
                layout.arrows.push((arrow, dir));
            }
            None => why = why.or_else(|| Some("its arrow lands too near its elbow to draw".to_string())),
        }
    }
    let group = Group { object: id, kind: ObjectKind::WeldSymbol, items };
    OnPaper { group, fonts, why, pending, layout }
}

/// The radius of a full circle round the origin: the all-round mark at a symbol's elbow.
fn full_circle_radius(item: &Item) -> Option<f64> {
    let Item::Stroke { path, .. } = item else { return None };
    match path.as_slice() {
        [Seg2::Arc { center, radius, sweep, .. }] if center.len() < 1e-9 && sweep.abs() >= std::f64::consts::TAU - 1e-9 => Some(*radius),
        _ => None,
    }
}

#[cfg(test)]
#[path = "drawing_weld_paper_tests.rs"]
mod tests;
