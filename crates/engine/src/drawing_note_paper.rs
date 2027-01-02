//! A drawing's notes on paper (#4896 W19i): one group for each note, its text starting at, centred on
//! or ending at its place by its alignment ([`HAlign`], #20122), each line standing that way too (a note
//! with no alignment, saved before them, is centred as a block with its lines starting at its left edge),
//! at its own cap height or a dimension's, set in the drawing's lettering by the dimension's text
//! rule ([`Text::set`]), with its own line breaks, and broken between words to its wrap width when it
//! sets one (#25829), and all of it turned about the place by the note's rotation (#34834), its
//! leaders' landings with it. A note that points at the model has a leader
//! from where each thing it points at is now to its text, ending as its sheet's dimensions end, with a
//! landing on the side of the text it comes from: drawn once on each side, where the other leaders
//! from that side meet it. A lost reference has no leader; the text stays where it is. A note on a
//! view is centred on the view, as the view's lines are, and the scene moves it to the view's
//! centre; one on a sheet sits from the sheet's corner. Where its parts sit, as drawn, is its
//! layout, which `drawing.note.inspect` answers with. A view's label is set the same way, without
//! a leader ([`label_group`]).

use cad_values::Vec2;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::note::{Note, Resolved};
use solidcraft_feature_drawing::leader;
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::HAlign;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::annotate::{EndStyle, LANDING_PER_LINE_WIDTH, Leader};
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{PaperFonts, TextAlign, TextStyle};

use crate::drawing_dimension_paper::{GAP_MM, Layout, LineRole, OnPaper, TEXT_MM, Text, Turn, placed, terminator};

/// `note`, reading `text` (its content with its fields read), at its place (from its sheet's corner,
/// or from its view's centre as its view's lines are), in lines `line_mm` wide, a leader ending at
/// each of `tips`, the ends it points at that are found: its group, and where its leaders, their
/// arrowheads and its text's box sit.
pub fn note_group(note: &Note, text: &str, tips: &[Vec2], line_mm: f64, ends: EndStyle, lettering: &PaperFonts) -> OnPaper {
    let cap_mm = note.cap_mm.unwrap_or(TEXT_MM);
    let text = Text::set_within(Some(text), cap_mm, note.wrap_mm, lettering, &style(note));
    // A note is its text: one whose text can't be set draws nothing, leaders included, and says why,
    // so the scene leaves it out rather than drawing an empty note.
    if text.why.is_some() {
        let group = Group { object: note.id, kind: ObjectKind::Note, items: Vec::new() };
        return OnPaper { group, fonts: Vec::new(), why: text.why, pending: false, layout: Layout::default() };
    }
    // The text's box stands from its place by the alignment, level with it or turned about it; its
    // leaders, its landings and its group are laid out from the box.
    let turn = Turn::of(note.rotation);
    let (centre, dir) = (box_centre(note, text.half), turn.on(Vec2::X));
    let mut why = text.why;
    let (mut items, mut layout) = (Vec::new(), Layout::default());
    // Whether a leader has drawn the landing on the text's left and on its right.
    let mut landed = [false; 2];
    for tip in tips {
        let Some(drawn) = leader(*tip, centre, turn, text.half, line_mm, ends, &mut landed) else {
            why = why.or_else(|| Some("its leader ends too near its text to draw".to_string()));
            continue;
        };
        let points = leader_points(*tip, &drawn);
        // Its arrowhead points at its tip from the next point, as the arrowhead is placed.
        layout.arrows.extend(points.get(1).and_then(|next| leader::arrow_direction(*tip, *next)).map(|dir| (*tip, dir)));
        layout.lines.push((LineRole::Leader, points));
        items.extend(drawn);
    }
    if !text.runs.is_empty() {
        layout.text_boxes.push(crate::drawing_dimension_paper::text_box(centre, dir, text.half));
    }
    items.extend(placed(text.runs, text.half, cap_mm, centre, dir));
    OnPaper { group: Group { object: note.id, kind: ObjectKind::Note, items }, fonts: text.fonts, why, pending: text.pending, layout }
}

/// Where the ends `note` of `d`, read as `r`, points at that are found are on paper through `frame`
/// (centred on its view): its anchor's, then its branches', in order. A hardware callout on a flat
/// pattern view ends first on its hole's centre in the flat. A note's leaders end there, on the sheet
/// and in its layout; `cmd` names the command that asks.
pub fn note_tips(s: &crate::Session, d: &Drawing, note: &Note, r: &Resolved, frame: &ViewFrame, cmd: &str) -> Vec<Vec2> {
    let mut tips: Vec<Vec2> = std::iter::once(&r.anchor).chain(&r.branches).filter_map(|end| end.point).map(|p| frame.to_paper(p)).collect();
    if r.anchor.status == Status::Ok
        && let Some(at) = crate::drawing_hardware_callout::flat_tip(s, d, note, cmd)
    {
        tips.insert(0, frame.paper_map().apply(at));
    }
    tips
}

/// The most times a leader that ends nearest the text is aimed: which side of the text it leaves
/// from hangs on where it ends, which settles within three.
const AIMS: usize = 4;

/// Ends the anchor's leader of `note` (reading `text`, read as `r`) nearest its text, when that is
/// where it ends ([`Resolved::nearest`], #44663): at the point of its edge `frame` shows nearest where
/// the leader leaves the text, so to a circle seen from the front it runs along a radius. The text is
/// set as [`note_group`] sets it, in lines `line_mm` wide; an empty one is a box with no size at its
/// place. The whole edge counts, also past the border of a detail view.
pub fn aim(note: &Note, text: &str, r: &mut Resolved, frame: &ViewFrame, line_mm: f64, lettering: &PaperFonts) {
    let Some(edge) = &r.nearest else { return };
    let half = Text::set_within(Some(text), note.cap_mm.unwrap_or(TEXT_MM), note.wrap_mm, lettering, &style(note)).half;
    let (centre, turn) = (box_centre(note, half), Turn::of(note.rotation));
    let mut from = centre;
    for _ in 0..AIMS {
        let Some(point) = edge.nearest(|p| frame.to_paper(p), from) else { return };
        r.anchor.point = Some(point);
        let (end, _) = leaves_at(seen_level(frame.to_paper(point), centre, turn), centre, half, line_mm);
        let end = centre + turn.on(Vec2::new(end - centre.x, 0.0));
        if end == from {
            return;
        }
        from = end;
    }
}

/// A leader's points as `items` ([`Leader::items`]) draw its line, its landing's end included, from
/// `tip`, where its arrowhead points, rather than the arrowhead's base, where the line starts.
fn leader_points(tip: Vec2, items: &[Item]) -> Vec<Vec2> {
    let line = items.iter().find_map(|item| if let Item::Stroke { path, .. } = item { Some(path) } else { None });
    std::iter::once(tip).chain(line.into_iter().flatten().map(|seg| seg.end())).collect()
}

/// How `note`'s lines stand in its box: by its alignment, or from the box's left edge for a note with none.
fn style(note: &Note) -> TextStyle {
    let align = match note.align {
        Some(HAlign::Centre) => TextAlign::Center,
        Some(HAlign::Right) => TextAlign::Right,
        Some(HAlign::Left) | None => TextAlign::Left,
    };
    TextStyle { align, ..TextStyle::default() }
}

/// The middle of the box a text `half` in size takes round `note`'s place by its alignment: the box
/// starts at the place for left, is centred on it, or ends at it for right, along the way it reads. The one rule the group, its
/// leaders and [`text_box`] share.
fn box_centre(note: &Note, half: Vec2) -> Vec2 {
    let reach = match note.align {
        Some(HAlign::Left) => half.x,
        Some(HAlign::Centre) | None => 0.0,
        Some(HAlign::Right) => -half.x,
    };
    let place = Vec2::new(note.at[0], note.at[1]);
    place + Turn::of(note.rotation).on(Vec2::new(reach, 0.0))
}

/// The height of a view label's capitals for ISO drawings: the ISO 3098-2 height after a
/// dimension's (at least 3.5 mm).
pub(crate) const ISO_LABEL_MM: f64 = 5.0;
/// The height of a view or section label's capitals for ASME drawings (ASME Y14.2-2014 Table 1:
/// at least 6 mm / 0.24 in on every sheet size).
pub(crate) const ASME_LABEL_MM: f64 = 6.0;

/// The capital height of a view or detail label for `standard`.
pub(crate) fn label_cap_mm(standard: solidcraft_geom::gdt::Standard) -> f64 {
    match standard {
        solidcraft_geom::gdt::Standard::Iso1101_2017Iso5459_2024 => ISO_LABEL_MM,
        solidcraft_geom::gdt::Standard::AsmeY14_5_2018 => ASME_LABEL_MM,
    }
}

/// View `view`'s label reading `text` (#13044), set as a note's text is, its capitals `cap_mm`
/// high, centred on the origin for the scene to place by its view: its group, and half its size.
pub fn label_group(view: u64, text: &str, cap_mm: f64, lettering: &PaperFonts) -> (OnPaper, Vec2) {
    let text = Text::set(Some(text), cap_mm, lettering, &TextStyle::default());
    let items = placed(text.runs, text.half, cap_mm, Vec2::ZERO, Vec2::X).collect();
    let group = Group { object: view, kind: ObjectKind::ViewLabel, items };
    (OnPaper { group, fonts: text.fonts, why: text.why, pending: text.pending, layout: Layout::default() }, text.half)
}

/// The upright box round `note`'s text, reading `text`, at its place by its alignment (from its sheet's corner, or from
/// its view's centre), set in `lettering` as [`note_group`] sets it; None while it isn't set.
pub fn text_box(note: &Note, text: &str, lettering: &PaperFonts) -> Option<Aabb2> {
    let set = Text::set_within(Some(text), note.cap_mm.unwrap_or(TEXT_MM), note.wrap_mm, lettering, &style(note));
    if set.runs.is_empty() {
        return None;
    }
    let dir = Turn::of(note.rotation).on(Vec2::X);
    Some(crate::drawing_dimension_paper::text_box(box_centre(note, set.half), dir, set.half).into_iter().collect())
}

/// `tip` as a text turned by `turn` about its `centre` sees it: laid out level round the same centre.
fn seen_level(tip: Vec2, centre: Vec2, turn: Turn) -> Vec2 {
    if turn == Turn::default() { tip } else { centre + turn.back(tip - centre) }
}

/// Where a leader from `seen`, its tip as the text sees it ([`seen_level`]), meets the text `half` in
/// size round `centre`, or its landing there, along the line its middle is on, and the landing's length
/// where the tip is far enough beside the text for one ([`leader`]).
fn leaves_at(seen: Vec2, centre: Vec2, half: Vec2, line_mm: f64) -> (f64, Option<f64>) {
    let landing = LANDING_PER_LINE_WIDTH * line_mm;
    let beside = half.x + GAP_MM;
    let (left, right) = (centre.x - beside, centre.x + beside);
    let (end, landing_mm) = if seen.x < left - landing {
        (left - landing, Some(landing))
    } else if seen.x > right + landing {
        (right + landing, Some(landing))
    } else {
        (if seen.x < centre.x { left } else { right }, None)
    };
    (end, landing_mm)
}

/// A leader from `tip` to the text `half` in size round `centre`, turned by `turn` about it: the sides
/// and the landings below are the text's own. From beside the text it ends with a
/// landing on the side it comes from, unless one is drawn there (`landed`, left then right): then it
/// ends where that landing starts. From over or under it, where a landing would run back through it,
/// straight to the nearer side. None when it is too short for its arrowhead.
fn leader(tip: Vec2, centre: Vec2, turn: Turn, half: Vec2, line_mm: f64, ends: EndStyle, landed: &mut [bool; 2]) -> Option<Vec<Item>> {
    let level = turn == Turn::default();
    // Laid out as the text sees it, and turned back on paper.
    let seen = seen_level(tip, centre, turn);
    let (end, landing_mm) = leaves_at(seen, centre, half, line_mm);
    let side = landed.get_mut(usize::from(seen.x > centre.x))?;
    let landing_mm = landing_mm.filter(|_| !*side);
    // [`Leader`] draws its landing level, so a turned text's is its line's last piece.
    let (points, level_landing) = if level {
        (vec![tip, Vec2::new(end, centre.y)], landing_mm)
    } else {
        let on_paper = |x: f64| centre + turn.on(Vec2::new(x - centre.x, 0.0));
        let way = if seen.x < centre.x { 1.0 } else { -1.0 };
        (std::iter::once(tip).chain([Some(end), landing_mm.map(|mm| end + way * mm)].into_iter().flatten().map(on_paper)).collect(), None)
    };
    let items = Leader { points, landing_mm: level_landing, terminator: terminator(ends, line_mm), width_mm: line_mm }.items().ok()?;
    *side |= landing_mm.is_some();
    Some(items)
}

#[cfg(test)]
#[path = "drawing_note_paper_tests.rs"]
mod tests;
