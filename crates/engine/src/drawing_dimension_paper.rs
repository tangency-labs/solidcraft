//! A drawing's dimensions on paper (#4896 W19g, #4894 WE6): one group for each dimension, its
//! extension and dimension lines and its arrowheads, laid out by [`dim_layout_sized`] in paper
//! millimetres, so a dimension is the same size at any view scale. [`paper_group`] lays one out
//! centred on its view, as a view's lines are, so moving the view moves it unchanged.
//!
//! Its text is set in the drawing font ([`paper_text`]) and measured there, so the arrows go inside
//! or outside by its real length. A text the font can't set leaves the lines and says why. An
//! ordinate set has no dimension lines: [`ordinate`] lays out its leaders and numbers itself.

use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

use solidcore_record::{Seg2, Vec2};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::{Dimension, DimensionKind, LabelKind, Resolved, TextPlace};
use solidcraft_doc::drawing::line_maths::{LineCoords, covers, spread_along};
use solidcraft_doc::drawing::measure::LinearDirection;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::gdt::Standard;
use solidcraft_geom::paper::annotate::{ArrowShape, Terminator};
use solidcraft_geom::paper::line::{LineGroup, LineKind};
use solidcraft_geom::paper::text::{Font, TextRun};
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{DimFrame, DimSizes, DimText, Outcome, PaperFonts, TextStyle, dim_layout_sized, encode_text};

/// A dimension's sizes on paper, defaulting to text above an unbroken line (ISO 129-1).
const SIZES: DimSizes = DimSizes { arrow: 3.0, gap: 1.0, overshoot: 2.0, offset: 10.0, above: true };

/// How a linear dimension's text sits on paper: aligned with and above an unbroken dimension line
/// (ISO 129-1), or horizontal inside a broken dimension line (unidirectional, ASME Y14.5-2018 §1.7.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextDirection {
    /// Aligned with, and above, an unbroken dimension line (ISO 129-1).
    Aligned,
    /// Horizontal, reading from the bottom of the sheet, inside a broken dimension line
    /// (ASME Y14.5-2018 §1.7.1).
    Unidirectional,
}

impl TextDirection {
    /// The dimension text direction for `drawing`: unidirectional under ASME Y14.5-2018 §1.7.1,
    /// aligned above an unbroken line under ISO 129-1.
    pub fn of(drawing: &Drawing) -> TextDirection {
        match drawing.gdt_standard_in_use() {
            Standard::AsmeY14_5_2018 => TextDirection::Unidirectional,
            Standard::Iso1101_2017Iso5459_2024 => TextDirection::Aligned,
        }
    }

    fn sizes(self) -> DimSizes {
        DimSizes { above: matches!(self, TextDirection::Aligned), ..SIZES }
    }
}
/// A filled arrowhead, its line stopped at its base by [`stop_at_base`]: a note's leader ends in it too.
pub(crate) const ARROW: Terminator = Terminator::Arrow { shape: ArrowShape::Filled, length_mm: SIZES.arrow, angle: PI / 9.0 };
/// [`ARROW`]'s length from tip to base, in paper millimetres.
pub(crate) const ARROW_LEN_MM: f64 = SIZES.arrow;
/// The gap between a text and the line beside it: a dimension's, a note's leader's and a balloon's circle's.
pub(crate) const GAP_MM: f64 = SIZES.gap;
/// The height of a dimension's capitals, and a note's unless it sets its own.
pub(crate) const TEXT_MM: f64 = 3.5;
/// The room one row of dimensions takes beside what it measures, on paper: its offset, and its text above its line.
pub(crate) const ROW_MM: f64 = SIZES.offset + GAP_MM + TEXT_MM;
/// The room two rows of dimensions take: one row and the second row's stack.
pub(crate) const BAND_MM: f64 = ROW_MM + STACK_MM;
/// How close two points of a layout are when they are one point.
const SAME_POINT_MM: f64 = 1e-6;
/// How far apart a baseline set's dimension lines stand on paper: room for a 3.5 mm text and its
/// gaps. Until the drafting profile (#4896, W09d) gives it.
const STACK_MM: f64 = 7.0;
/// How far short of the common line an ordinate leader whose number was moved turns towards it.
const JOG_MM: f64 = 2.0;

/// One laid-out piece of a dimension: a chain and a baseline set have one for each of their members.
/// An ordinate set has none ([`ordinate`]).
struct Piece {
    frame: DimFrame,
    /// Where the layout puts its text, from the frame's own origin.
    at: DimText,
    text: Text,
}

/// A text set once and measured, upright from the sheet's origin, for a layout to place
/// ([`placed`]): a dimension's, or a note's.
pub(crate) struct Text {
    pub(crate) runs: Vec<TextRun>,
    pub(crate) fonts: Vec<Font>,
    /// Half its size.
    pub(crate) half: Vec2,
    /// Why it isn't set, when it can't be.
    pub(crate) why: Option<String>,
    /// Whether it is unset only until the search for a font to fall back to answers.
    pub(crate) pending: bool,
}

impl Text {
    /// `text` in the drawing's `lettering`, its capitals `cap_mm` high, its lines standing by
    /// `style`'s alignment in a box that starts at 0 along the baseline.
    pub(crate) fn set(text: Option<&str>, cap_mm: f64, lettering: &PaperFonts, style: &TextStyle) -> Text {
        let unset = |why, pending| Text { runs: Vec::new(), fonts: Vec::new(), half: Vec2::new(0.0, cap_mm * 0.5), why, pending };
        match text.map(|text| Outcome::from(lettering.text(text, Vec2::ZERO, cap_mm, 0.0, style))) {
            None | Some(Outcome::Set(None)) => unset(None, false),
            Some(Outcome::Pending) => unset(None, true),
            Some(Outcome::Refused(why)) => unset(Some(why), false),
            Some(Outcome::Set(Some((mut runs, fonts)))) => {
                // A centred or right line starts before the anchor: the box is moved to start at 0.
                let start = runs.iter().map(|run| run.origin.x).fold(0.0, f64::min);
                let end = runs.iter().map(|run| run.origin.x + run.reach()).fold(0.0, f64::max);
                for run in &mut runs {
                    run.origin.x -= start;
                }
                // Its lines stand below the first one's baseline.
                let below = runs.iter().map(|run| -run.origin.y).fold(0.0, f64::max);
                Text { runs, fonts, half: Vec2::new(end - start, cap_mm + below) * 0.5, why: None, pending: false }
            }
        }
    }
}

/// What a line of a dimension's or a note's layout is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineRole {
    /// From near what it measures to past the dimension line.
    Extension,
    /// A dimension line or arc, from arrow tip to arrow tip, with any run-on to a text outside.
    Dimension,
    /// A note's leader, from its arrow's tip through its elbow to its end by the text, its landing
    /// included.
    Leader,
}

/// Where a dimension's or a note's parts sit, centred on its view as its group is (a note on a sheet,
/// from the sheet's corner): its lines as laid out, before an arrowhead stops one at its base, a
/// chain's shared extension line once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub lines: Vec<(LineRole, Vec<Vec2>)>,
    /// Painted dimension lines after arrowhead trimming, in the same local coordinates.
    pub painted_dimension_lines: Vec<Vec<Vec2>>,
    /// Each arrowhead's tip and the unit direction it points in.
    pub arrows: Vec<(Vec2, Vec2)>,
    /// Each set text's box: its lines' height and measured width, as the arrows fit by, its corners
    /// in reading order: start and end on the line's side, then end and start on the far side. A
    /// text that isn't set has none.
    pub text_boxes: Vec<[Vec2; 4]>,
}

/// A dimension's lines, arrowheads and texts as its layout gives them, before its lines are stroked,
/// and where they sit ([`Layout`]): laid out on its view's own axes, kept turned with the view.
#[derive(Default)]
struct Drawn {
    /// Its view's turn, which what is laid out on the view's own axes is kept through.
    turn: Turn,
    lines: Vec<Vec<Vec2>>,
    /// Each one's tip and the unit direction it points in.
    arrows: Vec<(Vec2, Vec2)>,
    texts: Vec<Item>,
    fonts: Vec<Font>,
    why: Option<String>,
    pending: bool,
    laid: Layout,
}

impl Drawn {
    /// `line`, a `role` one, unless a line already drawn covers it; a line it covers goes, in the
    /// layout as in the group. A chain's neighbours share an extension line, and a set's lines from
    /// its origin lie along each other.
    fn line(&mut self, role: LineRole, line: Vec<Vec2>) {
        let line: Vec<Vec2> = line.into_iter().map(|p| self.turn.on(p)).collect();
        if !self.lines.iter().any(|other| covers(&line, other, SAME_POINT_MM)) {
            self.lines.retain(|other| !covers(other, &line, SAME_POINT_MM));
            self.laid.lines.retain(|(_, other)| !covers(other, &line, SAME_POINT_MM));
            self.laid.lines.push((role, line.clone()));
            self.lines.push(line);
        }
    }

    /// `text` centred on `centre`, running along `dir`, with its box when it is set: placed again at
    /// its turned spot, reading as it did ([`Turn::reading`]).
    fn text(&mut self, text: Text, centre: Vec2, dir: Vec2) {
        let (centre, dir) = (self.turn.on(centre), self.turn.reading(dir));
        if !text.runs.is_empty() {
            self.laid.text_boxes.push(text_box(centre, dir, text.half));
        }
        self.texts.extend(placed(text.runs, text.half, TEXT_MM, centre, dir));
        self.fonts.extend(text.fonts);
        self.why = self.why.take().or(text.why);
        self.pending |= text.pending;
    }

    /// `arrows`, each its tip and the unit direction it points in.
    fn arrows(&mut self, arrows: Vec<(Vec2, Vec2)>) {
        let turn = self.turn;
        self.arrows.extend(arrows.into_iter().map(|(tip, dir)| (turn.on(tip), turn.on(dir))));
    }
}

/// A dimension or a note on paper.
pub struct OnPaper {
    pub group: Group,
    /// The fonts its text uses, in no order, the same one perhaps more than once.
    pub fonts: Vec<Font>,
    /// Why its text isn't there, when it can't be set.
    pub why: Option<String>,
    /// Whether its text isn't there only until the search for a font to fall back to answers.
    pub pending: bool,
    /// Where its parts sit ([`Layout`]): a balloon's is empty.
    pub layout: Layout,
}

/// `dimension`, read as `resolved`, on the view through `frame` (centred on the view, drawn turned by
/// `rotation` degrees, [`solidcraft_doc::drawing::view::ResolvedView::drawn`]), its lines in `group` and
/// its text in the drawing's `lettering`: its group, or `None` when what it measures has no place to
/// draw on the view: it wasn't found again, or it is a single point there. It is laid out on the view's
/// own axes, as its offset and its text's place are saved, then turned with the view about its centre.
pub fn paper_group(
    dimension: &Dimension,
    resolved: &Resolved,
    frame: &ViewFrame,
    rotation: f64,
    group: LineGroup,
    text_direction: TextDirection,
    lettering: &PaperFonts,
) -> Option<OnPaper> {
    let line_mm = LineKind::Thin.width_mm(group);
    let turn = Turn::of(rotation);
    let on: Vec<Vec2> = resolved.points.iter().map(|p| turn.back(frame.to_paper(*p))).collect();
    let set = |text: Option<&str>| Text::set(text, TEXT_MM, lettering, &TextStyle::default());
    let sizes = text_direction.sizes();
    // Unidirectional text stays horizontal on the sheet even on a rotated view, so non-ordinate
    // pieces are rotated onto paper axes before laying out the line break around the horizontal box.
    let in_paper = !sizes.above && !matches!(dimension.kind, DimensionKind::Ordinate { .. });
    let mut drawn = Drawn { turn: if in_paper { Turn::default() } else { turn }, ..Drawn::default() };
    if let DimensionKind::Ordinate { direction, .. } = &dimension.kind {
        ordinate(&on, *direction, dimension.offset_mm, resolved, &set, &mut drawn)?;
    } else {
        for piece in pieces(dimension, resolved, &on, &set)? {
            let piece = if in_paper { turn_piece(turn, rotation, piece) } else { piece };
            let layout = dim_layout_sized(&piece.frame, piece.at, &sizes, piece.text.half, [None, None]);
            drawn.text(piece.text, layout.text, layout.text_dir);
            for (i, line) in layout.lines.into_iter().enumerate() {
                drawn.line(if i < layout.extensions { LineRole::Extension } else { LineRole::Dimension }, line);
            }
            drawn.arrows(layout.arrows);
        }
    }
    let Drawn { mut lines, arrows, texts, fonts, why, pending, mut laid, .. } = drawn;
    laid.arrows.clone_from(&arrows);
    for (tip, dir) in &arrows {
        lines.iter_mut().for_each(|line| stop_at_base(line, *tip, *dir));
    }
    laid.painted_dimension_lines =
        laid.lines.iter().zip(&lines).filter(|((role, _), _)| *role == LineRole::Dimension).map(|(_, line)| line.clone()).collect();
    let mut items: Vec<Item> = lines.iter().filter_map(|line| stroke(line, line_mm)).collect();
    for (tip, dir) in &arrows {
        items.extend(ARROW.place(*tip, *tip - *dir, line_mm).ok()?.0);
    }
    items.extend(texts);
    Some(OnPaper { group: Group { object: dimension.id, kind: ObjectKind::Dimension, items }, fonts, why, pending, layout: laid })
}

/// The box of a text `half` in size centred on `centre` and running along `dir`, its corners as
/// [`Layout::text_boxes`] has them. For one line, its first corner is where [`placed`] starts the run.
pub(crate) fn text_box(centre: Vec2, dir: Vec2, half: Vec2) -> [Vec2; 4] {
    let (along, up) = (dir * half.x, dir.perp() * half.y);
    [centre - along - up, centre + along - up, centre + along + up, centre - along + up]
}

/// `runs` of a text `half` in size, its capitals `cap_mm` high, centred on `centre` and running along
/// `dir`.
pub(crate) fn placed(runs: Vec<TextRun>, half: Vec2, cap_mm: f64, centre: Vec2, dir: Vec2) -> impl Iterator<Item = Item> {
    let up = dir.perp();
    let start = centre - dir * half.x + up * (half.y - cap_mm);
    runs.into_iter().map(move |run| Item::Text(TextRun { origin: start + dir * run.origin.x + up * run.origin.y, angle: dir.angle(), ..run }))
}

/// What `dimension` lays out, from what it measures on paper (`on`, as [`Resolved::points`] orders
/// them), each text set by `set`.
fn pieces(dimension: &Dimension, resolved: &Resolved, on: &[Vec2], set: &impl Fn(Option<&str>) -> Text) -> Option<Vec<Piece>> {
    let (offset, place) = (dimension.offset_mm, &dimension.text);
    let text = || set(resolved.text.as_deref());
    match (&dimension.kind, on) {
        (DimensionKind::Linear { direction, .. } | DimensionKind::Length { direction, .. }, &[a, b]) => {
            let coords = LineCoords::forward(*direction, b - a)?;
            Some(vec![linear(a, b, coords, offset, place, text())])
        }
        (DimensionKind::Angle { other_side, .. }, &[a0, a1, b0, b1]) => Some(vec![angular([a0, a1], [b0, b1], *other_side, offset, place, text())?]),
        // As an angle's, between its silhouettes running out from the apex, whatever its size: the
        // larger side when they are more than a right angle apart.
        (DimensionKind::Cone { .. }, &[a0, a1, b0, b1]) => {
            Some(vec![angular([a0, a1], [b0, b1], (a1 - a0).dot(b1 - b0) < 0.0, offset, place, text())?])
        }
        (DimensionKind::Radial { diameter, .. }, &[centre, start, mid, end]) => {
            Some(vec![radial(centre, [start, mid, end], *diameter, offset, place, text())?])
        }
        (DimensionKind::Chain { direction, .. }, points) => chain(points, *direction, offset, resolved, set),
        (DimensionKind::Baseline { direction, .. }, points) => baseline(points, *direction, offset, resolved, set),
        // As a circle's or an arc's, on the arc of its contour it reads on.
        (DimensionKind::Sphere { .. }, &[centre, start, mid, end]) => {
            let diameter = resolved.label == Some(LabelKind::SphericalDiameter);
            Some(vec![radial(centre, [start, mid, end], diameter, offset, place, text())?])
        }
        (DimensionKind::Cylinder { .. }, &[a0, a1, b0, b1]) => across([a0, a1], [b0, b1], LinearDirection::Aligned, offset, place, text()),
        (DimensionKind::Silhouettes { direction, .. } | DimensionKind::Faces { direction, .. }, &[a0, a1, b0, b1]) => {
            across([a0, a1], [b0, b1], *direction, offset, place, text())
        }
        _ => None,
    }
}

/// A point a dimension is dragged to on paper, from its view's centre as its group is laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Drag {
    /// Where its text's centre goes.
    Text(Vec2),
    /// A point its dimension line passes through: an angle's arc, or the leader a radial one's text
    /// turns on.
    Line(Vec2),
}

impl Drag {
    /// The same point seen from `origin`: a point of the sheet, from its view's centre there.
    pub(crate) fn seen_from(self, origin: Vec2) -> Drag {
        match self {
            Drag::Text(p) => Drag::Text(p - origin),
            Drag::Line(p) => Drag::Line(p - origin),
        }
    }
}

/// Why a dimension can't be laid out where it is dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NotDragged {
    /// What it measures has no place on its view.
    NoPlace,
    /// A chain's texts each sit over their own member.
    ChainText,
    /// A baseline or ordinate set: dragging one isn't supported yet.
    Set,
    /// Between the ends of two silhouettes or faces: a line across them runs beyond one of them.
    BetweenEnds,
    /// Its text's size waits for a font to fall back to, and the drag needs it.
    TextWaits,
}

/// The offset and text place that lay `dimension` out where `drag` puts it ([`pieces`] turned round),
/// read as `resolved` on the view through `frame` (drawn turned by `rotation` degrees, as for
/// [`paper_group`]), its text in the drawing's `lettering`: its text's centre at a [`Drag::Text`]
/// point, its line through a [`Drag::Line`] one. A line drag keeps the text's place, but a radial
/// one's text turns with its leader; an angle's offset keeps its sign. Worked out on the view's own
/// axes, as its offset and text place are saved.
pub(crate) fn dragged(
    dimension: &Dimension,
    resolved: &Resolved,
    frame: &ViewFrame,
    rotation: f64,
    text_direction: TextDirection,
    lettering: &PaperFonts,
    drag: Drag,
) -> Result<(f64, TextPlace), NotDragged> {
    let sizes = text_direction.sizes();
    let turn = Turn::of(rotation);
    let on: Vec<Vec2> = resolved.points.iter().map(|p| turn.back(frame.to_paper(*p))).collect();
    let drag = match drag {
        Drag::Text(p) => Drag::Text(turn.back(p)),
        Drag::Line(p) => Drag::Line(turn.back(p)),
    };
    let (offset, place) = (dimension.offset_mm, dimension.text);
    // The text's half size, which a linear one's lift above its line depends on.
    let half = || {
        let text = Text::set(resolved.text.as_deref(), TEXT_MM, lettering, &TextStyle::default());
        if text.pending { Err(NotDragged::TextWaits) } else { Ok(text.half) }
    };
    match (&dimension.kind, on.as_slice(), drag) {
        (DimensionKind::Linear { direction, .. } | DimensionKind::Length { direction, .. }, &[a, b], _) => {
            let coords = LineCoords::forward(*direction, b - a).ok_or(NotDragged::NoPlace)?;
            linear_dragged(a, b, coords, place, &sizes, drag, &half)
        }
        (DimensionKind::Cylinder { .. }, &[a0, a1, b0, b1], _) => {
            across_dragged([a0, a1], [b0, b1], LinearDirection::Aligned, place, &sizes, drag, &half)
        }
        (DimensionKind::Silhouettes { direction, .. } | DimensionKind::Faces { direction, .. }, &[a0, a1, b0, b1], _) => {
            across_dragged([a0, a1], [b0, b1], *direction, place, &sizes, drag, &half)
        }
        (DimensionKind::Chain { .. }, _, Drag::Text(_)) => Err(NotDragged::ChainText),
        // Its members share the line `offset` from the middle of its two ends.
        (DimensionKind::Chain { direction, .. }, points, Drag::Line(p)) => {
            let (Some(first), Some(last)) = (points.first(), points.last()) else { return Err(NotDragged::NoPlace) };
            let coords = LineCoords::forward(*direction, *last - *first).ok_or(NotDragged::NoPlace)?;
            Ok((encode_text(&DimFrame::Linear { p0: *first, p1: *last, dir: coords.unit }, p).y, place))
        }
        // Its arc is the offset's size round the vertex, its text towards its place.
        (DimensionKind::Angle { .. } | DimensionKind::Cone { .. }, &[a0, a1, b0, b1], _) => {
            let vertex = meet([a0, a1], [b0, b1]).ok_or(NotDragged::NoPlace)?;
            Ok(match drag {
                Drag::Text(p) => (p.dist(vertex).copysign(offset), TextPlace::At([p.x, p.y])),
                Drag::Line(p) => (p.dist(vertex).copysign(offset), place),
            })
        }
        // Its text is the offset past the rim, towards its place.
        (DimensionKind::Radial { .. } | DimensionKind::Sphere { .. }, &[centre, start, _, _], _) => Ok(match drag {
            Drag::Text(p) => (p.dist(centre) - centre.dist(start), TextPlace::At([p.x, p.y])),
            Drag::Line(p) => (offset, TextPlace::At([p.x, p.y])),
        }),
        (DimensionKind::Baseline { .. } | DimensionKind::Ordinate { .. }, _, _) => Err(NotDragged::Set),
        _ => Err(NotDragged::NoPlace),
    }
}

/// A line from `a` to `b` along `coords` ([`linear`]) dragged: through a line point, or with its text's
/// centre on a text point, as far across as it is less the lift above the line the layout gives a text.
fn linear_dragged(
    a: Vec2,
    b: Vec2,
    coords: LineCoords,
    place: TextPlace,
    sizes: &DimSizes,
    drag: Drag,
    half: &dyn Fn() -> Result<Vec2, NotDragged>,
) -> Result<(f64, TextPlace), NotDragged> {
    let frame = DimFrame::Linear { p0: a, p1: b, dir: coords.unit };
    Ok(match drag {
        Drag::Line(p) => (encode_text(&frame, p).y, place),
        Drag::Text(p) => {
            // The layout's own lift ([`dim_layout_sized`]), read from a text placed on the line's middle.
            let lift = dim_layout_sized(&frame, DimText::At(Vec2::ZERO), sizes, half()?, [None, None]).text - (a + b) * 0.5;
            (encode_text(&frame, p - lift).y, TextPlace::At([p.x, p.y]))
        }
    })
}

/// A line across two silhouettes or faces ([`across`]) dragged: on the side whose ends give an offset of
/// that side's sign, as the layout picks the ends by the sign. Between them no offset draws it.
fn across_dragged(
    a: [Vec2; 2],
    b: [Vec2; 2],
    direction: LinearDirection,
    place: TextPlace,
    sizes: &DimSizes,
    drag: Drag,
    half: &dyn Fn() -> Result<Vec2, NotDragged>,
) -> Result<(f64, TextPlace), NotDragged> {
    for positive in [true, false] {
        let (p, q, coords) = across_ends(a, b, direction, positive).ok_or(NotDragged::NoPlace)?;
        let (offset, place) = linear_dragged(p, q, coords, place, sizes, drag, half)?;
        if (offset >= 0.0) == positive {
            return Ok((offset, place));
        }
    }
    Err(NotDragged::BetweenEnds)
}

/// `piece` rotated by `turn` (`rotation` degrees) onto paper axes, so unidirectional text stays
/// horizontal on the sheet and its dimension-line break matches the horizontal box even on a turned view.
fn turn_piece(turn: Turn, rotation: f64, piece: Piece) -> Piece {
    if turn.sin == 0.0 && turn.cos == 1.0 {
        return piece;
    }
    let delta = if rotation.is_finite() { rotation.to_radians() } else { 0.0 };
    let frame = match piece.frame {
        DimFrame::Linear { p0, p1, dir } => DimFrame::Linear { p0: turn.on(p0), p1: turn.on(p1), dir: turn.on(dir) },
        DimFrame::Angular { vertex, d0, sweep } => DimFrame::Angular { vertex: turn.on(vertex), d0: turn.on(d0), sweep },
        DimFrame::Radial { center, radius, diameter, arc } => {
            DimFrame::Radial { center: turn.on(center), radius, diameter, arc: arc.map(|(from, sweep)| (from + delta, sweep)) }
        }
        DimFrame::ArcLength { center, radius, start, sweep } => DimFrame::ArcLength { center: turn.on(center), radius, start: start + delta, sweep },
        DimFrame::HalfAxis { center, dir, len } => DimFrame::HalfAxis { center: turn.on(center), dir: turn.on(dir), len },
    };
    let at = match (piece.frame, piece.at) {
        (DimFrame::Linear { .. }, at) => at,
        (_, DimText::At(v)) => DimText::At(turn.on(v)),
        (_, at) => at,
    };
    Piece { frame, at, text: piece.text }
}

/// A view's turn on paper about its centre, as its picture is turned
/// ([`solidcraft_doc::drawing::view::turn_sin_cos`]).
#[derive(Clone, Copy)]
struct Turn {
    sin: f64,
    cos: f64,
}

impl Default for Turn {
    /// No turn.
    fn default() -> Turn {
        Turn::of(0.0)
    }
}

impl Turn {
    fn of(degrees: f64) -> Turn {
        let (sin, cos) = solidcraft_doc::drawing::view::turn_sin_cos(degrees);
        Turn { sin, cos }
    }

    /// A point or direction on the view's own axes, on paper.
    fn on(self, p: Vec2) -> Vec2 {
        if self.sin == 0.0 && self.cos == 1.0 {
            return p;
        }
        Vec2::new(self.cos * p.x - self.sin * p.y, self.sin * p.x + self.cos * p.y)
    }

    /// A point on paper, on the view's own axes.
    fn back(self, p: Vec2) -> Vec2 {
        Turn { sin: -self.sin, ..self }.on(p)
    }

    /// A text's direction on paper: turned with the view, and reversed where the turn would leave it
    /// reading backwards or upside down, so it still reads as it did. Its box keeps its centre.
    fn reading(self, dir: Vec2) -> Vec2 {
        let turned = self.on(dir);
        // Whether a direction reads forward: the way [`LineCoords::forward`] turns a line to run.
        let reads = |d: Vec2| LineCoords::forward(LinearDirection::Aligned, d).is_some_and(|line| line.along(d) > 0.0);
        if reads(dir) && !reads(turned) { -turned } else { turned }
    }
}

/// A line from `a` to `b` along `coords`, `across` from their middle. Its text is at its `place`, or
/// in the middle when it fits there, or else beyond an arrow ([`DimText::Across`]).
fn linear(a: Vec2, b: Vec2, coords: LineCoords, across: f64, place: &TextPlace, text: Text) -> Piece {
    let at = at_of(place).map_or(DimText::Across(across), |at| DimText::At(Vec2::new(coords.along(at - (a + b) * 0.5), across)));
    Piece { frame: DimFrame::Linear { p0: a, p1: b, dir: coords.unit }, at, text }
}

/// A line from `a` to `b` along `coords`, `across` from their middle, with its text in the middle
/// whether it fits there or not: a set's member, whose texts beside each other need a rule of their own.
fn centred(a: Vec2, b: Vec2, coords: LineCoords, across: f64, text: Text) -> Piece {
    Piece { frame: DimFrame::Linear { p0: a, p1: b, dir: coords.unit }, at: DimText::At(Vec2::new(0.0, across)), text }
}

/// A chain's members, each a line from one point to the next, all on one line `offset` from the
/// middle of the chain's two ends, each member's text set by `set`.
fn chain(points: &[Vec2], direction: LinearDirection, offset: f64, resolved: &Resolved, set: &impl Fn(Option<&str>) -> Text) -> Option<Vec<Piece>> {
    let (first, last) = (*points.first()?, *points.last()?);
    let coords = LineCoords::forward(direction, last - first)?;
    let line = coords.across((first + last) * 0.5) + offset;
    let member = |(i, (a, b)): (usize, (&Vec2, &Vec2))| {
        let text = resolved.members.get(i).map(|m| m.text.as_str());
        centred(*a, *b, coords, line - coords.across((*a + *b) * 0.5), set(text))
    };
    Some(points.iter().zip(points.iter().skip(1)).enumerate().map(member).collect())
}

/// A baseline set's members, each a line from the origin (`points`' first) to one target, stacked
/// [`STACK_MM`] apart, nearest target first, from `offset` past the outermost point on its side, so
/// every line clears what it measures. Targets that read the same keep their order.
fn baseline(
    points: &[Vec2],
    direction: LinearDirection,
    offset: f64,
    resolved: &Resolved,
    set: &impl Fn(Option<&str>) -> Text,
) -> Option<Vec<Piece>> {
    let (origin, targets) = points.split_first()?;
    let coords = LineCoords::forward(direction, *targets.last()? - *origin)?;
    let side = if offset < 0.0 { -1.0 } else { 1.0 };
    let outer = coords.reach(points, side);
    let value = |i: usize| resolved.members.get(i).map_or(0.0, |m| m.measured.value);
    let mut nearest_first: Vec<usize> = (0..targets.len()).collect();
    nearest_first.sort_by(|a, b| value(*a).total_cmp(&value(*b)));
    let member = |(k, i): (usize, usize)| {
        let target = *targets.get(i)?;
        let line = outer + offset + side * STACK_MM * k as f64;
        let text = resolved.members.get(i).map(|m| m.text.as_str());
        Some(centred(*origin, target, coords, line - coords.across((*origin + target) * 0.5), set(text)))
    };
    nearest_first.into_iter().enumerate().map(member).collect()
}

/// An ordinate set: the origin (the first of `points`), shown as 0, and each target, each with a
/// leader from a gap off its point out to one line `offset` past the outermost point on its side,
/// and its number past the leader's end, reading along it. Numbers that would overlap along the
/// set's line are moved apart as little as can be ([`spread_along`]); the leader of one that moved runs
/// straight to [`JOG_MM`] short of the line, then on a slant to its number.
fn ordinate(
    points: &[Vec2],
    direction: LinearDirection,
    offset: f64,
    resolved: &Resolved,
    set: &impl Fn(Option<&str>) -> Text,
    out: &mut Drawn,
) -> Option<()> {
    let (origin, targets) = points.split_first()?;
    let coords = LineCoords::forward(direction, *targets.last()? - *origin)?;
    let side = if offset < 0.0 { -1.0 } else { 1.0 };
    let end = coords.reach(points, side) + offset;
    let numbers = std::iter::once(Some("0")).chain((0..targets.len()).map(|i| resolved.members.get(i).map(|m| m.text.as_str())));
    let mut places: Vec<(Vec2, Text)> = points.iter().copied().zip(numbers.map(set)).collect();
    places.sort_by(|(p, _), (q, _)| coords.along(*p).total_cmp(&coords.along(*q)));
    // Each number's height lies along the set's line: the tallest one's, and a gap, apart.
    let pitch = places.iter().map(|(_, text)| text.half.y * 2.0).fold(0.0, f64::max) + SIZES.gap;
    let ideal: Vec<f64> = places.iter().map(|(p, _)| coords.along(*p)).collect();
    // A set is at most `MAX_SET_TARGETS` targets and its origin, so this refuses nothing a design holds.
    let spread = spread_along(&ideal, pitch).ok()?;
    let reading = LineCoords::forward(LinearDirection::Aligned, coords.normal)?.unit;
    let at = |along: f64, across: f64| coords.unit * along + coords.normal * across;
    for ((p, text), (&want, got)) in places.into_iter().zip(ideal.iter().zip(spread)) {
        let start = p + coords.normal * (side * SIZES.gap);
        let leader =
            if (got - want).abs() <= SAME_POINT_MM { vec![start, at(want, end)] } else { vec![start, at(want, end - side * JOG_MM), at(got, end)] };
        // Each leader projects its point out to the line, as an extension line does.
        out.line(LineRole::Extension, leader);
        let centre = at(got, end + side * (SIZES.gap + text.half.x));
        out.text(text, centre, reading);
    }
    Some(())
}

/// A line between two silhouettes or faces, each from one end to the other, at the ends on the side `offset`
/// is on, so a positive one clears what it measures. `Aligned` runs straight across them.
fn across(a: [Vec2; 2], b: [Vec2; 2], direction: LinearDirection, offset: f64, place: &TextPlace, text: Text) -> Option<Vec<Piece>> {
    let (p, q, coords) = across_ends(a, b, direction, offset >= 0.0)?;
    Some(vec![linear(p, q, coords, offset, place, text)])
}

/// The ends a line across two silhouettes or faces (each from one end to the other) runs between: on
/// the side a `positive` offset is on, or a negative one. With the line's coordinates.
fn across_ends(a: [Vec2; 2], b: [Vec2; 2], direction: LinearDirection, positive: bool) -> Option<(Vec2, Vec2, LineCoords)> {
    let [a0, a1] = a;
    let square = (a1 - a0).normalized()?.perp();
    let coords = LineCoords::forward(direction, square)?;
    let end = |[p, q]: [Vec2; 2]| if (coords.across(p) >= coords.across(q)) == positive { p } else { q };
    Some((end(a), end(b), coords))
}

/// Where two lines (each from one end to the other) meet on the view. `None` when they are parallel
/// there, as they then never meet.
fn meet(a: [Vec2; 2], b: [Vec2; 2]) -> Option<Vec2> {
    let [a0, a1] = a;
    let [b0, b1] = b;
    let (along_a, along_b) = ((a1 - a0).normalized()?, (b1 - b0).normalized()?);
    let turn = along_a.perp().dot(along_b);
    if turn.abs() < 1e-9 {
        return None;
    }
    Some(a0 + along_a * ((b0 - a0).perp().dot(along_b) / turn))
}

/// The angle between two lines (each from one end to the other), at the point they meet on the view,
/// `offset` out from it. Its text is towards its `place`, or else in the middle when it fits there, or
/// beyond an arrow ([`DimText::Across`]). `None` when they are parallel there, as they then never meet.
fn angular(a: [Vec2; 2], b: [Vec2; 2], other_side: bool, offset: f64, place: &TextPlace, text: Text) -> Option<Piece> {
    let [a0, a1] = a;
    let [b0, b1] = b;
    let vertex = meet(a, b)?;
    let ray = |p: Vec2, q: Vec2| (if p.dist(vertex) >= q.dist(vertex) { p } else { q } - vertex).normalized();
    let (from_a, from_b) = (ray(a0, a1)?, ray(b0, b1)?);
    // The smaller angle between the lines, or with `other_side` the larger: the rays' own, or one ray
    // turned round to make it so.
    let from_b = if (from_a.dot(from_b) < 0.0) != other_side { -from_b } else { from_b };
    let cross = from_a.perp().dot(from_b);
    let d0 = if cross >= 0.0 { from_a } else { from_b };
    let sweep = cross.abs().atan2(from_a.dot(from_b));
    // A place with no direction from the vertex (on it) gives none: the text goes as an unplaced one.
    let towards = at_of(place).and_then(|at| (at - vertex).normalized());
    let at = towards.map_or(DimText::Across(offset.abs()), |u| DimText::At(u * offset.abs()));
    Some(Piece { frame: DimFrame::Angular { vertex, d0, sweep }, at, text })
}

/// A circle's or an arc's radius or diameter, from its centre and the arc's start, middle and end,
/// with its leader `offset` past the rim, towards its text's place or else the arc's middle.
fn radial(centre: Vec2, arc: [Vec2; 3], diameter: bool, offset: f64, place: &TextPlace, text: Text) -> Option<Piece> {
    let [start, mid, end] = arc;
    let radius = centre.dist(start);
    let whole = start.dist(end) <= SAME_POINT_MM;
    let turned = if whole {
        None
    } else {
        let from = (start - centre).angle();
        let sweep = ((end - centre).angle() - from).rem_euclid(TAU);
        // Counter-clockwise from its start, unless its middle says it runs the other way.
        Some(if ((mid - centre).angle() - from).rem_euclid(TAU) <= sweep { (from, sweep) } else { ((end - centre).angle(), TAU - sweep) })
    };
    let default = if whole { Some(Vec2::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2)) } else { (mid - centre).normalized() };
    let towards = at_of(place).and_then(|at| (at - centre).normalized()).or(default)?;
    Some(Piece {
        frame: DimFrame::Radial { center: centre, radius, diameter, arc: turned },
        at: DimText::At(towards * (radius + offset).max(0.0)),
        text,
    })
}

/// A text's place on paper, when it has its own.
fn at_of(place: &TextPlace) -> Option<Vec2> {
    match place {
        TextPlace::At([x, y]) => Some(Vec2::new(*x, *y)),
        TextPlace::Centred => None,
    }
}

/// Ends `line` at the base of the arrowhead on its end, if it runs into one there, so no line shows
/// beside the arrowhead's tip. A line running on through a tip, to a tail, stays whole, and so does
/// an extension line that only starts where the arrow is, as its offset is so small.
fn stop_at_base(line: &mut Vec<Vec2>, tip: Vec2, dir: Vec2) {
    let runs_in = |ends: &mut dyn Iterator<Item = &Vec2>| {
        let end = ends.next().is_some_and(|p| p.dist(tip) <= SAME_POINT_MM);
        end && ends.next().and_then(|p| (tip - *p).normalized()).is_some_and(|u| u.dot(dir) > 0.5)
    };
    if runs_in(&mut line.iter().rev()) {
        // An arc's points under the arrowhead go too.
        while line.last().is_some_and(|p| p.dist(tip) < SIZES.arrow) {
            line.pop();
        }
        line.push(tip - dir * SIZES.arrow);
    } else if runs_in(&mut line.iter()) {
        line.reverse();
        stop_at_base(line, tip, dir);
    }
}

/// `line` as a stroke `width_mm` wide, or nothing when it has no length.
fn stroke(line: &[Vec2], width_mm: f64) -> Option<Item> {
    let pieces = line.iter().zip(line.iter().skip(1)).filter(|(a, b)| a != b);
    let path: Vec<Seg2> = pieces.map(|(a, b)| Seg2::Line { a: *a, b: *b }).collect();
    (!path.is_empty()).then_some(Item::Stroke { path, closed: false, width_mm, pattern: None })
}

#[cfg(test)]
#[path = "drawing_dimension_paper_tests.rs"]
pub(crate) mod tests;
