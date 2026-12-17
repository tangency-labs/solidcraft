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
use solidcraft_kernel::api::record::{Loop2, Vec2};
use solidcraft_sketch::{PaperFonts, TextStyle};

use crate::drawing_dimension_paper::{GAP_MM, Layout, LineRole, OnPaper, TEXT_MM, Text, placed, terminator};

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
    let mut layout = Layout { circle: Some((centre, radius)), ..Layout::default() };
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
    let (rim, dir) = rim(tip, centre, radius)?;
    let items = Leader { points: vec![tip, rim], landing_mm: None, terminator: terminator(style, line_mm), width_mm: line_mm }.items().ok()?;
    Some((items, rim, dir))
}

/// Where a leader to `tip` leaves the rim of the circle `radius` round `centre`, along the line to
/// the centre, and the unit way from the centre to `tip`. None when `tip` is inside the circle. The
/// sheet page previews a tip being dragged with it.
pub fn rim(tip: Vec2, centre: Vec2, radius: f64) -> Option<(Vec2, Vec2)> {
    if tip.dist(centre) <= radius {
        return None;
    }
    let dir = (tip - centre).normalized()?;
    Some((centre + dir * radius, dir))
}

#[cfg(test)]
#[path = "drawing_balloon_paper_tests.rs"]
mod tests;
