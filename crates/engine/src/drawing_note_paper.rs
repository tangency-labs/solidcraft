//! A drawing's notes on paper (#4896 W19i): one group for each note, its text starting at, centred on
//! or ending at its place by its alignment ([`HAlign`], #20122), each line standing that way too (a note
//! with no alignment, saved before them, is centred as a block with its lines starting at its left edge),
//! at its own cap height or a dimension's, set in the drawing's lettering by the dimension's text
//! rule ([`Text::set`]), with its own line breaks, and broken between words to its wrap width when it
//! sets one (#25829). A note that points at the model has a leader
//! from where each thing it points at is now to its text, ending as its sheet's dimensions end, with a
//! landing on the side of the text it comes from: drawn once on each side, where the other leaders
//! from that side meet it. A lost reference has no leader; the text stays where it is. A note on a
//! view is centred on the view, as the view's lines are, and the scene moves it to the view's
//! centre; one on a sheet sits from the sheet's corner. Where its parts sit, as drawn, is its
//! layout, which `drawing.note.inspect` answers with. A view's label is set the same way, without
//! a leader ([`label_group`]).

use cad_values::{Seg2, Vec2};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::note::{Note, Resolved};
use solidcraft_feature_drawing::leader;
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::{Content, HAlign};
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::annotate::{EndStyle, LANDING_PER_LINE_WIDTH, Leader};
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{PaperFonts, Paragraph, Rich, RichStroke, Run, TextAlign, TextStyle};

use crate::drawing_dimension_paper::{GAP_MM, Layout, LineRole, OnPaper, TEXT_MM, Text, placed, terminator};

/// `note`, reading `text` (its content with its fields read), at its place (from its sheet's corner,
/// or from its view's centre as its view's lines are), in lines `line_mm` wide, a leader ending at
/// each of `tips`, the ends it points at that are found: its group, and where its leaders, their
/// arrowheads and its text's box sit.
pub fn note_group(note: &Note, text: &str, tips: &[Vec2], line_mm: f64, ends: EndStyle, lettering: &PaperFonts) -> OnPaper {
    let cap_mm = note.cap_mm.unwrap_or(TEXT_MM);
    let text = Text::set_within(Some(text), cap_mm, note.wrap_mm, lettering, &style(note));
    group_of(note, text, Vec::new(), tips, line_mm, ends, cap_mm)
}

/// [`note_group`] for styled text `rich` (its fields read): unstyled, exactly the plain text's group;
/// styled, its runs in their faces, sizes and baselines and its underlines and strikethroughs, in a
/// box that holds them, which its leaders and landings meet (#27221).
pub fn note_group_rich(note: &Note, rich: &Rich<String>, tips: &[Vec2], line_mm: f64, ends: EndStyle, lettering: &PaperFonts) -> OnPaper {
    if rich.is_unstyled() {
        return note_group(note, &rich.text(), tips, line_mm, ends, lettering);
    }
    let cap_mm = note.cap_mm.unwrap_or(TEXT_MM);
    let (text, strokes) = Text::set_rich(rich, cap_mm, note.wrap_mm, lettering, &style(note));
    group_of(note, text, strokes, tips, line_mm, ends, cap_mm)
}

/// `note`'s group from its set `text` and the `strokes` its styles draw, with a leader to each of `tips`.
fn group_of(note: &Note, text: Text, strokes: Vec<RichStroke>, tips: &[Vec2], line_mm: f64, ends: EndStyle, cap_mm: f64) -> OnPaper {
    // A note is its text: one whose text can't be set draws nothing, leaders included, and says why,
    // so the scene leaves it out rather than drawing an empty note.
    if text.why.is_some() {
        let group = Group { object: note.id, kind: ObjectKind::Note, items: Vec::new() };
        return OnPaper { group, fonts: Vec::new(), why: text.why, pending: false, layout: Layout::default() };
    }
    // The text's box stands from its place by the alignment, level with it; its leaders, its landings
    // and its group are laid out from the box.
    let centre = box_centre(note, text.half);
    let mut why = text.why;
    let (mut items, mut layout) = (Vec::new(), Layout::default());
    // Whether a leader has drawn the landing on the text's left and on its right.
    let mut landed = [false; 2];
    for tip in tips {
        let Some(drawn) = leader(*tip, centre, text.half, line_mm, ends, &mut landed) else {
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
        layout.text_boxes.push(crate::drawing_dimension_paper::text_box(centre, Vec2::X, text.half));
    }
    items.extend(placed(text.runs, text.half, cap_mm, centre, Vec2::X));
    // Its strokes, placed as its runs are ([`placed`]): from the box's start, its first baseline
    // `cap_mm` below the box's top.
    let start = centre - Vec2::new(text.half.x, cap_mm - text.half.y);
    items.extend(strokes.into_iter().map(|stroke| Item::Stroke {
        path: vec![Seg2::Line { a: start + stroke.a, b: start + stroke.b }],
        closed: false,
        width_mm: stroke.width,
        pattern: None,
    }));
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
/// starts at the place for left, is centred on it, or ends at it for right. The one rule the group, its
/// leaders and [`text_box`] share.
fn box_centre(note: &Note, half: Vec2) -> Vec2 {
    let reach = match note.align {
        Some(HAlign::Left) => half.x,
        Some(HAlign::Centre) | None => 0.0,
        Some(HAlign::Right) => -half.x,
    };
    Vec2::new(note.at[0] + reach, note.at[1])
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

/// What `note`'s fields are read from, each as a sheet reads it ([`crate::title_block_text`]): its
/// whole content, as few parts as say it, when it has no style; else each run's content alone, in
/// order. [`note_text`] makes its text from what each says.
pub fn note_contents(note: &Note) -> Vec<Content> {
    if note.content.is_unstyled() {
        return vec![note.content.joined()];
    }
    note.content.rich().paragraphs.iter().flat_map(|p| p.runs.iter().map(|run| Content(vec![run.content.clone()]))).collect()
}

/// `note`'s text, from `read`, what each of its [`note_contents`] says on its sheet: unstyled, the
/// plain text a line a paragraph, as plain notes were always set; styled, each run saying what its
/// content says in its own style, a line break in what a field says starting the next paragraph in
/// the same paragraph style. A content `read` doesn't reach says nothing.
pub fn note_text(note: &Note, read: Vec<String>) -> Rich<String> {
    let mut read = read.into_iter();
    if note.content.is_unstyled() {
        return Rich::plain(&read.next().unwrap_or_default());
    }
    let mut paragraphs = Vec::new();
    for p in &note.content.rich().paragraphs {
        let empty = || Paragraph { runs: Vec::new(), align: p.align, list: p.list, indent: p.indent, line_spacing: p.line_spacing };
        let mut here = empty();
        for run in &p.runs {
            let said = read.next().unwrap_or_default();
            let mut lines = said.split('\n');
            if let Some(first) = lines.next() {
                here.runs.push(Run { content: first.to_string(), style: run.style });
            }
            for line in lines {
                paragraphs.push(std::mem::replace(&mut here, empty()));
                here.runs.push(Run { content: line.to_string(), style: run.style });
            }
        }
        paragraphs.push(here);
    }
    Rich { paragraphs }
}

/// The box `note`'s text, reading `text`, takes at its place by its alignment (from its sheet's corner, or from
/// its view's centre), set in `lettering` as [`note_group`] sets it; None while it isn't set.
pub fn text_box(note: &Note, text: &Rich<String>, lettering: &PaperFonts) -> Option<Aabb2> {
    let cap_mm = note.cap_mm.unwrap_or(TEXT_MM);
    let set = if text.is_unstyled() {
        Text::set_within(Some(&text.text()), cap_mm, note.wrap_mm, lettering, &style(note))
    } else {
        Text::set_rich(text, cap_mm, note.wrap_mm, lettering, &style(note)).0
    };
    if set.runs.is_empty() {
        return None;
    }
    let centre = box_centre(note, set.half);
    Some(Aabb2 { min: centre - set.half, max: centre + set.half })
}

/// A leader from `tip` to the text `half` in size round `centre`. From beside the text it ends with a
/// landing on the side it comes from, unless one is drawn there (`landed`, left then right): then it
/// ends where that landing starts. From over or under it, where a landing would run back through it,
/// straight to the nearer side. None when it is too short for its arrowhead.
fn leader(tip: Vec2, centre: Vec2, half: Vec2, line_mm: f64, ends: EndStyle, landed: &mut [bool; 2]) -> Option<Vec<Item>> {
    let landing = LANDING_PER_LINE_WIDTH * line_mm;
    let beside = half.x + GAP_MM;
    let (left, right) = (centre.x - beside, centre.x + beside);
    let (end, landing_mm) = if tip.x < left - landing {
        (left - landing, Some(landing))
    } else if tip.x > right + landing {
        (right + landing, Some(landing))
    } else {
        (if tip.x < centre.x { left } else { right }, None)
    };
    let side = landed.get_mut(usize::from(tip.x > centre.x))?;
    let landing_mm = landing_mm.filter(|_| !*side);
    let items =
        Leader { points: vec![tip, Vec2::new(end, centre.y)], landing_mm, terminator: terminator(ends, line_mm), width_mm: line_mm }.items().ok()?;
    *side |= landing_mm.is_some();
    Some(items)
}

#[cfg(test)]
#[path = "drawing_note_paper_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "drawing_note_rich_tests.rs"]
mod rich_tests;
