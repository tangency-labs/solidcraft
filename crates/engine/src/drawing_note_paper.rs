//! A drawing's notes on paper (#4896 W19i): one group for each note, its text starting at, centred on
//! or ending at its place by its alignment ([`HAlign`], #20122), each line standing that way too (a note
//! with no alignment, saved before them, is centred as a block with its lines starting at its left edge),
//! at its own cap height or a dimension's, set in the drawing's lettering by the dimension's text
//! rule ([`Text::set`]), with its own line breaks, and broken between words to its wrap width when it
//! sets one (#25829), and all of it turned about the place by the note's rotation (#34834), its
//! leaders' landings with it. A note that points at the model has a leader
//! from where each thing it points at is now to its text, ending as its sheet's dimensions end, with a
//! landing on the side of the text it comes from: drawn once on each side, where the other leaders
//! from that side meet it. It runs through its bends (#37703), straight or as one curve, and comes to
//! its text from the last of them. A lost reference has no leader; the text stays where it is. A note on a
//! view is centred on the view, as the view's lines are, and the scene moves it to the view's
//! centre; one on a sheet sits from the sheet's corner. Where its parts sit, as drawn, is its
//! layout, which `drawing.note.inspect` answers with. A view's label is set the same way, without
//! a leader ([`label_group`]).

use cad_values::{Seg2, Vec2};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::note::{LeaderRun, LeaderShape, Note, Resolved};
use solidcraft_feature_drawing::leader;
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::HAlign;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::annotate::{EndStyle, LANDING_PER_LINE_WIDTH, Leader};
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{PaperFonts, TextAlign, TextStyle};

use crate::drawing_dimension_paper::{GAP_MM, Layout, LineRole, OnPaper, TEXT_MM, Text, Turn, placed, terminator};

/// Where one leader of a note ends on the model now, on paper: its number ([`Note::leaders`]) and its
/// arrow's tip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tip {
    pub leader: usize,
    pub at: Vec2,
}

/// One leader of a note as it was laid out (#37703): what the grips that bend it need, and enough to
/// lay it out again for other bends without reading the model.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteLeader {
    /// Its number ([`Note::leaders`]).
    pub leader: usize,
    /// Its arrow's tip.
    pub tip: Vec2,
    /// The note's place, which its bends are measured from.
    pub place: Vec2,
    pub run: LeaderRun,
    /// Each piece drawn, in order from the arrow, its landing left out, with the number a bend added there
    /// takes.
    pub pieces: Vec<(usize, Seg2)>,
    /// The text's box, as its middle, its turn about that and half its size.
    centre: Vec2,
    turn: Turn,
    half: Vec2,
    line_mm: f64,
    ends: EndStyle,
    /// Whether a leader before it draws the landing on the text's left and on its right.
    landed: [bool; 2],
}

impl NoteLeader {
    /// Where its bends are on paper, in order from its arrow to its text.
    pub fn bends(&self) -> impl Iterator<Item = Vec2> {
        on_paper(self.place, &self.run)
    }

    /// The same leader moved `by` on paper, its text with it.
    pub fn moved(&self, by: Vec2) -> NoteLeader {
        let pieces = self.pieces.iter().map(|(bend, piece)| (*bend, piece.map_controls(|p| p + by))).collect();
        NoteLeader { tip: self.tip + by, place: self.place + by, centre: self.centre + by, pieces, ..self.clone() }
    }

    /// The number a bend added at `point` takes, when that is on one of its pieces, within `band`: on
    /// the nearest one. And how far `point` is from that piece.
    pub fn bend_at(&self, point: Vec2, band: f64) -> Option<(usize, f64)> {
        let near = self.pieces.iter().filter(|(_, piece)| piece.bounds().inflated(band).contains(point));
        let near = near.map(|(bend, piece)| (*bend, piece.distance_to(point))).filter(|(_, far)| *far <= band);
        near.min_by(|(_, a), (_, b)| a.total_cmp(b))
    }

    /// What it draws when it runs as `run` instead, its tip and its text where they are, as the sheet
    /// draws it once the note saves that: without a landing where a leader before it draws one. None
    /// when it is too short for its arrowhead.
    pub fn drawn_as(&self, run: &LeaderRun) -> Option<Vec<Item>> {
        let bends: Vec<Vec2> = on_paper(self.place, run).collect();
        let mut landed = self.landed;
        leader(self.tip, &bends, run.shape, (self.centre, self.turn, self.half), self.line_mm, self.ends, &mut landed).map(|laid| laid.items)
    }
}

/// The bends of `run` on paper, for a note at `place`.
fn on_paper(place: Vec2, run: &LeaderRun) -> impl Iterator<Item = Vec2> {
    run.bends.iter().map(move |bend| place + Vec2::from(*bend))
}

/// `note`, reading `text` (its content with its fields read), at its place (from its sheet's corner,
/// or from its view's centre as its view's lines are), in lines `line_mm` wide, a leader ending at
/// each of `tips`, the ends it points at that are found, and running as the note saves it: its group,
/// and where its leaders, their arrowheads and its text's box sit.
pub fn note_group(note: &Note, text: &str, tips: &[Tip], line_mm: f64, ends: EndStyle, lettering: &PaperFonts) -> OnPaper {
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
    let place = Vec2::from(note.at);
    for Tip { leader: number, at: tip } in tips {
        let run = note.run(*number);
        let bends: Vec<Vec2> = on_paper(place, &run).collect();
        let before = landed;
        let Some(Laid { items: drawn, pieces }) = leader(*tip, &bends, run.shape, (centre, turn, text.half), line_mm, ends, &mut landed) else {
            why = why.or_else(|| Some("its leader ends too near its text to draw".to_string()));
            continue;
        };
        let points = leader_points(*tip, &drawn);
        // Its arrowhead points at its tip from the next point, as the arrowhead is placed.
        layout.arrows.extend(points.get(1).and_then(|next| leader::arrow_direction(*tip, *next)).map(|dir| (*tip, dir)));
        layout.lines.push((LineRole::Leader, points));
        layout.leaders.push(NoteLeader {
            leader: *number,
            tip: *tip,
            place,
            run,
            pieces,
            centre,
            turn,
            half: text.half,
            line_mm,
            ends,
            landed: before,
        });
        items.extend(drawn);
    }
    if !text.runs.is_empty() {
        layout.text_boxes.push(crate::drawing_dimension_paper::text_box(centre, dir, text.half));
    }
    items.extend(placed(text.runs, text.half, cap_mm, centre, dir));
    OnPaper { group: Group { object: note.id, kind: ObjectKind::Note, items }, fonts: text.fonts, why, pending: text.pending, layout }
}

/// Where the ends `note` of `d`, read as `r`, points at that are found are on paper through `frame`
/// (centred on its view), each with its leader's number: its anchor's, then its branches', in order. A
/// hardware callout on a flat pattern view ends first on its hole's centre in the flat. A note's leaders
/// end there, on the sheet and in its layout; `cmd` names the command that asks.
pub fn note_tips(s: &crate::Session, d: &Drawing, note: &Note, r: &Resolved, frame: &ViewFrame, cmd: &str) -> Vec<Tip> {
    let ends = std::iter::once(&r.anchor).chain(&r.branches).enumerate();
    let mut tips: Vec<Tip> = ends.filter_map(|(leader, end)| Some(Tip { leader, at: frame.to_paper(end.point?) })).collect();
    if r.anchor.status == Status::Ok
        && let Some(at) = crate::drawing_hardware_callout::flat_tip(s, d, note, cmd)
    {
        tips.insert(0, Tip { leader: 0, at: frame.paper_map().apply(at) });
    }
    tips
}

/// A leader's points as `items` ([`Leader::items`]) draw its line, its landing's end included, from
/// `tip`, where its arrowhead points, rather than the arrowhead's base, where the line starts. A
/// curved one's are the points the curve runs through.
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

/// A leader as [`leader`] laid it out: what it draws, and [`NoteLeader::pieces`].
struct Laid {
    items: Vec<Item>,
    pieces: Vec<(usize, Seg2)>,
}

/// A leader from `tip` through `bends`, run as `shape`, to the text whose box is `text`: its middle, its
/// turn about that and half its size. The sides and the landings below are the text's own; the tip and the
/// bends are where they are on paper, however the text is turned. It comes to the text from the last
/// point before it: its last bend, or its tip. From
/// beside the text it ends with a landing on the side it comes from, unless one is drawn there
/// (`landed`, left then right): then it ends where that landing starts, a curve level with it. From over
/// or under it, where a landing would run back through it, straight to the nearer side. A bend that
/// leaves its piece no length, or no room for the arrowhead, is passed by, and the leader is laid out as
/// if it had no such bend. None when it is too short for its arrowhead without one.
fn leader(
    tip: Vec2,
    bends: &[Vec2],
    shape: LeaderShape,
    text: (Vec2, Turn, Vec2),
    line_mm: f64,
    ends: EndStyle,
    landed: &mut [bool; 2],
) -> Option<Laid> {
    let (centre, turn, half) = text;
    let level = turn == Turn::default();
    let landing = LANDING_PER_LINE_WIDTH * line_mm;
    let beside = half.x + GAP_MM;
    let (left, right) = (centre.x - beside, centre.x + beside);
    // The bend next to the arrow is the one passed by, never the end at the text, which follows from the
    // points that are left.
    (0..=bends.len()).find_map(|passed| {
        // Each point with the number a bend added before it takes: a bend's own, or the next for the end.
        let mut points = vec![(0, tip)];
        points.extend(bends.iter().copied().enumerate().skip(passed));
        let (_, from) = points.last().copied()?;
        // The point it comes from as the text sees it: laid out level round the same centre.
        let seen = if level { from } else { centre + turn.back(from - centre) };
        // Where it ends, and the way its landing goes on from there, along the text.
        let (end, way) = if seen.x < left - landing {
            (left - landing, Some(Vec2::X))
        } else if seen.x > right + landing {
            (right + landing, Some(-Vec2::X))
        } else {
            (if seen.x < centre.x { left } else { right }, None)
        };
        let end = if level { Vec2::new(end, centre.y) } else { centre + turn.on(Vec2::new(end - centre.x, 0.0)) };
        let way = way.map(|way| turn.on(way));
        points.push((bends.len(), end));
        points.dedup_by(|next, before| next.1 == before.1);
        let side = landed.get_mut(usize::from(seen.x > centre.x))?;
        let landing_mm = way.map(|_| landing).filter(|_| !*side);
        let through = points.iter().map(|(_, at)| *at).collect();
        // [`Leader`] draws its landing level, so a turned text's is added to its line below.
        let level_landing = landing_mm.filter(|_| level);
        let line = Leader { points: through, landing_mm: level_landing, terminator: terminator(ends, line_mm), width_mm: line_mm };
        let drawn = match shape {
            LeaderShape::Straight => line.items(),
            LeaderShape::Curve => line.curved(way),
        };
        let mut items = drawn.ok()?;
        *side |= landing_mm.is_some();
        let path = items.iter_mut().find_map(|item| if let Item::Stroke { path, .. } = item { Some(path) } else { None })?;
        if let (false, Some(mm), Some(way)) = (level, landing_mm, way) {
            path.push(Seg2::Line { a: end, b: end + way * mm });
        }
        // A piece runs to each point but the tip. The landing after the last is none of the leader's to bend.
        let pieces = points.iter().skip(1).map(|(bend, _)| *bend).zip(path.iter().copied()).collect();
        Some(Laid { items, pieces })
    })
}

#[cfg(test)]
#[path = "drawing_note_paper_tests.rs"]
mod tests;
