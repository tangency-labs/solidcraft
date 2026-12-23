//! A drawing's dimensions on paper (#4896 W19g, #4894 WE6): one group for each dimension, its
//! extension and dimension lines and its arrowheads, laid out by [`dim_layout_sized`] in paper
//! millimetres, so a dimension is the same size at any view scale. [`paper_group`] lays one out
//! centred on its view, as a view's lines are, so moving the view moves it unchanged.
//!
//! Its text is set in the drawing font ([`paper_text`]) and measured there, so the arrows go inside
//! or outside by its real length. A text the font can't set leaves the lines and says why. An
//! ordinate set has no dimension lines: [`ordinate`] lays out its leaders and numbers itself, clear of
//! what its view draws ([`ViewShape`]).

use cad_geom::circle_points;
use cad_geom::det::DetMath;
use cad_geom::in_line::in_line_reach;
use cad_geom::sketch;
use cad_geom::vec_geom::in_frame;
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::{
    Dimension, DimensionKind, DimensionRole, LabelKind, ModelPoint, Resolved, ResolvedTolerance, Shown, TextAlong, TextLine, TextPlace,
    at_pitch_centre, holds_symbol, shown_pieces,
};
use solidcraft_doc::drawing::flat_ref::FlatRef;
use solidcraft_doc::drawing::line_maths::{LineCoords, covers, side_of, spread_along};
use solidcraft_doc::drawing::measure::LinearDirection;
use solidcraft_geom::Similarity2;
use solidcraft_geom::drawing_break::BreakMap;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::gdt::{self, Characteristic, Style};
use solidcraft_geom::paper::annotate::{ArrowShape, DOT_PER_LINE_WIDTH, EndStyle, Terminator};
use solidcraft_geom::paper::line::{LineGroup, LineKind};
use solidcraft_geom::paper::text::{Font, TextRun};
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, EPS};
use solidcraft_sketch::{
    DimEnd, DimFrame, DimLayout, DimSizes, DimText, Outcome, PaperFonts, Rich, RichSet, RichStroke, TextStyle, dim_layout_sized, encode_text,
    turned_back,
};

/// How far a dimension's line stands past what it measures, on paper, where nothing gives its own
/// offset. A new one's place and where a dragged one snaps are the drawing's
/// ([`Drawing::dimension_spacing`]).
const PART_OFFSET_MM: f64 = 10.0;
/// A dimension's sizes on paper, defaulting to text above an unbroken line (ISO 129-1).
const SIZES: DimSizes = DimSizes { arrow: 3.0, gap: 1.0, text_gap: 1.0, overshoot: 2.0, offset: PART_OFFSET_MM, above: true };

/// How a dimension's text sits on paper, its own or the drawing's (`Dimension::text_direction`).
pub use solidcraft_doc::drawing::dimension::TextDirection;

/// The sizes `dimension` is laid out with on a drawing whose texts sit as `drawing` says: its own
/// text gap, when it sets one ([`text_gap_mm`]), and its text above its line or in a break of it, as
/// its own place in its line says (#27222), else its own direction, else the drawing's.
fn sizes(dimension: &Dimension, drawing: TextDirection) -> DimSizes {
    let above = match dimension.text_line {
        Some(TextLine::Above) => true,
        Some(TextLine::InLine) => false,
        None => matches!(dimension.text_direction.unwrap_or(drawing), TextDirection::Aligned),
    };
    DimSizes { above, text_gap: text_gap_mm(dimension), ..SIZES }
}
/// The text height `dimension`'s text is set at on paper: its own override when it sets one, else
/// the drawing's ([`solidcraft_doc::drawing::Dimension::text_height`]).
pub fn text_height_mm(drawing: &Drawing, dimension: &Dimension) -> f64 {
    dimension.text_height.unwrap_or(drawing.text_height)
}

/// The gap `dimension`'s text keeps from its line on paper: its own when it sets one (#32090), else
/// the one every dimension keeps ([`GAP_MM`]). Its extension lines keep their own gap from what they
/// measure either way.
pub fn text_gap_mm(dimension: &Dimension) -> f64 {
    dimension.text_gap_mm.unwrap_or(GAP_MM)
}

/// A filled arrowhead, its line stopped at its base by [`stop_at_base`]: what a drawing's lines end
/// in unless it chooses another style ([`terminator`]).
pub(crate) const ARROW: Terminator = Terminator::Arrow { shape: ArrowShape::Filled, length_mm: SIZES.arrow, angle: PI / 9.0 };
/// [`ARROW`]'s length from tip to base, in paper millimetres.
pub(crate) const ARROW_LEN_MM: f64 = SIZES.arrow;

/// What a dimension line or a leader `line_mm` wide ends in for `style`: an arrowhead of
/// [`ARROW`]'s size, an oblique stroke as long, or a dot or an open circle [`DOT_PER_LINE_WIDTH`]
/// line widths across. The layout doesn't change with it: the text and the arrows' sides are where a
/// filled arrowhead puts them.
pub(crate) fn terminator(style: EndStyle, line_mm: f64) -> Terminator {
    let Terminator::Arrow { length_mm, angle, .. } = ARROW else { return ARROW };
    style.terminator(length_mm, angle, DOT_PER_LINE_WIDTH * line_mm)
}
/// The gap between a text and the line beside it: a dimension's, a note's leader's and a balloon's circle's.
pub const GAP_MM: f64 = SIZES.text_gap;
/// The height of a dimension's capitals, and a note's unless it sets its own.
pub(crate) const TEXT_MM: f64 = 3.5;
/// The room one row of dimensions takes beside what it measures, on paper: its offset, and its text above its line.
pub(crate) const ROW_MM: f64 = SIZES.offset + GAP_MM + TEXT_MM;
/// The room two rows of dimensions take: one row and the second row's stack.
pub(crate) const BAND_MM: f64 = ROW_MM + STACK_MM;
/// The ISO 3098 height one step below [`TEXT_MM`] for stacked tolerances and limits.
const TOL_MM: f64 = 2.5;
/// Vertical gap between stacked upper and lower tolerance or limit lines.
const STACK_GAP_MM: f64 = 0.6;
/// Horizontal gap beside stacked deviations or suffixes.
const TOL_HORIZ_GAP_MM: f64 = 0.7;
/// Horizontal gap between an indicator prefix (like `Ø`) and stacked limits.
const LIMIT_PREFIX_GAP_MM: f64 = 0.4;
/// How close two points of a layout are when they are one point.
const SAME_POINT_MM: f64 = 1e-6;
/// How far apart a baseline set's dimension lines stand on paper: room for a 3.5 mm text and its
/// gaps. Until the drafting profile (#4896, W09d) gives it a rule of its own, a set's spacing
/// follows its dimension's text height ([`stack_mm_for`]).
const STACK_MM: f64 = 7.0;
/// A baseline set's line spacing and an ordinate set's nearest stand-off at `text_height_mm`:
/// [`STACK_MM`], room for a 3.5 mm text and its gaps, scaled with the text height. Also the spacing
/// a dragged dimension snaps to beside a parallel one (#29986).
pub(crate) fn stack_mm_for(text_height_mm: f64) -> f64 {
    STACK_MM * text_height_mm / TEXT_MM
}
/// How far short of the common line an ordinate leader whose number was moved turns towards it.
const JOG_MM: f64 = 2.0;
/// What an ordinate set's origin reads.
pub(crate) const ORIGIN_TEXT: &str = "0";

/// The room each way between an exact (basic) dimension's text and the box drawn round it, at
/// [`TEXT_MM`]; it grows with the text.
const BOX_PAD_MM: f64 = 1.0;
/// The nearest an ordinate set's line ever stands to its view's outline, whatever its offset: a gap
/// off the outline where its leaders start, room for a moved number's [`JOG_MM`], and a gap's length
/// of leader before it, so no leader ends where it starts or runs back towards its point.
const SHORTEST_SET_MM: f64 = SIZES.gap + JOG_MM + SIZES.gap;
/// How far to move a dimension set in at each try.
pub(crate) const SET_STEP_MM: f64 = 1.0;

/// What a dimension's view draws, centred on the view as its lines are (and turned with it), and the
/// other views on its sheet: what an ordinate set keeps clear of. The default knows nothing of them,
/// and lays a set out from its points.
#[derive(Clone, Copy, Default)]
pub struct ViewShape<'a> {
    /// The box round the view ([`crate::drawing_view::OnSheet::boundary`]).
    pub boundary: Option<Aabb2>,
    /// Its lines, as the view draws them: the solid ones are its visible outline.
    pub lines: Option<&'a Group>,
    /// The boxes of the other views on its sheet, and round its paper, on paper from this view's centre
    /// (not turned): what a set moved off its place keeps off, so it never lands over another view or
    /// off the paper.
    pub neighbours: &'a [Aabb2],
    /// Straight centre-mark and centreline strokes drawn on this view (view-local paper coordinates),
    /// so linear dimensions anchored to a circle or hole centre start their extension lines a gap
    /// past the end of the centre mark or centreline instead of from the centre.
    pub centre_strokes: &'a [(Vec2, Vec2)],
}

/// Whether a dimension of `kind` is laid out from its view's lines ([`ViewShape::lines`]): an ordinate
/// set's leaders keep clear of them, and a linear, length, flat length, chain or baseline dimension's extension
/// lines start past a visible edge in line with them ([`Edges`]). What a dimension laid out alone reads
/// its view for, so it is laid out as its sheet lays it out.
pub(crate) fn reads_view_lines(kind: &DimensionKind) -> bool {
    matches!(
        kind,
        DimensionKind::Ordinate { .. }
            | DimensionKind::Linear { .. }
            | DimensionKind::Length { .. }
            | DimensionKind::FlatLength { .. }
            | DimensionKind::Chain { .. }
            | DimensionKind::Baseline { .. }
    )
}

/// The visible edges a view draws (its [`ViewShape::lines`]: the solid strokes as wide as a visible
/// edge, so hidden, centre, thin and hatch lines are left out), read in place for the edge an extension
/// line would run along (#32542).
#[derive(Clone, Copy)]
struct Edges<'a> {
    lines: Option<&'a Group>,
    /// The view's turn: its lines are drawn turned, and a layout is worked out on its own axes.
    turn: Turn,
    /// A visible edge's width in the view's line group.
    width_mm: f64,
}

impl<'a> Edges<'a> {
    /// The visible edges in line with an extension line from `p` along `across` (a unit direction),
    /// chained end to end, on the view's own axes ([`in_line_reach`]): the extension line starts a gap
    /// past the end of them nearer its dimension line, so it is never drawn over an edge. None where
    /// no visible edge is in line, or the view's lines aren't known.
    fn reach(self, p: Vec2, across: Vec2) -> Option<(Vec2, Vec2)> {
        let visible = move |item: &'a Item| match item {
            Item::Stroke { path, width_mm, pattern: None, .. } if *width_mm >= self.width_mm => Some(path),
            _ => None,
        };
        let strokes = self.lines?.items.iter().filter_map(visible).flatten();
        let (a, b) = in_line_reach(self.turn.on(p), self.turn.on(across), &strokes)?;
        Some((self.turn.back(a), self.turn.back(b)))
    }
}

/// One laid-out piece of a dimension: a chain and a baseline set have one for each of their members.
/// An ordinate set has none ([`ordinate`]).
struct Piece {
    frame: DimFrame,
    /// Where the layout puts its text, from the frame's own origin.
    at: DimText,
    /// Optional projected segments for linear extension lines to start from (nearest point on the
    /// segment + gap) instead of the measured points.
    reach: [Option<(Vec2, Vec2)>; 2],
    /// Whether the layout gives the arrow at its second end first: a line runs right or up whichever
    /// of its points comes first, and an angle's arc anticlockwise whichever of its lines does.
    swapped: bool,
    text: Text,
}

/// Which end of a dimension line an arrow is at, by what the dimension measures and not by where it
/// is drawn: the first is at the first thing it names (a baseline set's origin, the link's earlier
/// point in a chain), and on a radius or a diameter at the rim nearest its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineEnd {
    First,
    Second,
}

impl LineEnd {
    /// This end's of `styles`, the first end's and the second's.
    fn of(self, styles: [EndStyle; 2]) -> EndStyle {
        let [first, second] = styles;
        match self {
            LineEnd::First => first,
            LineEnd::Second => second,
        }
    }
}

/// A text set once and measured, upright from the sheet's origin, for a layout to place
/// ([`placed`]): a dimension's, or a note's.
#[derive(Clone)]
pub(crate) struct Text {
    pub(crate) runs: Vec<TextRun>,
    pub(crate) fonts: Vec<Font>,
    /// Half its size.
    pub(crate) half: Vec2,
    /// Why it isn't set, when it can't be.
    pub(crate) why: Option<String>,
    /// Whether it is unset only until the search for a font to fall back to answers.
    pub(crate) pending: bool,
    /// A dimension's GD&T symbols (#32090): their strokes and fills in the text's own frame, as its
    /// runs' origins are ([`Text::set_marked`]). Empty for every other text.
    pub(crate) marks: Vec<Item>,
}

impl Text {
    /// Nothing set, half `half` in size: `why` not, or `pending` a font to fall back to.
    fn unset(half: Vec2, why: Option<String>, pending: bool) -> Text {
        Text { runs: Vec::new(), fonts: Vec::new(), half, why, pending, marks: Vec::new() }
    }

    /// `text` in the drawing's `lettering`, its capitals `cap_mm` high, its lines standing by
    /// `style`'s alignment in a box that starts at 0 along the baseline.
    pub(crate) fn set(text: Option<&str>, cap_mm: f64, lettering: &PaperFonts, style: &TextStyle) -> Text {
        Text::set_within(text, cap_mm, None, lettering, style)
    }

    /// A dimension's shown text ([`Resolved::text`], or the words beside its stacked tolerance) as
    /// [`Text::set`] sets it, each GD&T symbol in it (#32090) drawn with its feature control frame's
    /// own strokes ([`symbol_marks`]) where its mark stands: the words between symbols are set
    /// apart, one after the other along the line, each symbol in the room it takes. A text without
    /// a symbol is set as any other text is.
    pub(crate) fn set_marked(text: Option<&str>, cap_mm: f64, lettering: &PaperFonts) -> Text {
        let style = TextStyle::default();
        let Some(text) = text.filter(|text| holds_symbol(text)) else { return Text::set(text, cap_mm, lettering, &style) };
        let mut lines: Vec<Text> = text.split('\n').map(|line| marked_line(line, cap_mm, lettering)).collect();
        if lines.len() == 1
            && let Some(line) = lines.pop()
        {
            return line;
        }
        as_lines(lines, text, lettering, cap_mm)
    }

    /// [`Text::set`], its lines broken between words to stand at most `wrap_mm` wide when given (a
    /// word wider than that stands on a line of its own), as a title block's cell breaks them; its
    /// own line breaks stay either way.
    pub(crate) fn set_within(text: Option<&str>, cap_mm: f64, wrap_mm: Option<f64>, lettering: &PaperFonts, style: &TextStyle) -> Text {
        let unset = |why, pending| Text::unset(Vec2::new(0.0, cap_mm * 0.5), why, pending);
        let laid = |text: &str| match wrap_mm {
            None => lettering.text(text, Vec2::ZERO, cap_mm, 0.0, style),
            Some(width) => lettering.lines(text, cap_mm, Some(width), style).and_then(|lines| lines.set(Vec2::ZERO, 0.0)),
        };
        match text.map(|text| Outcome::from(laid(text))) {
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
                Text { runs, fonts, half: Vec2::new(end - start, cap_mm + below) * 0.5, why: None, pending: false, marks: Vec::new() }
            }
        }
    }

    /// Styled text `rich` set as [`Text::set_within`] sets plain text, in the same box, with the
    /// strokes its styles draw (underlines, strikethroughs) beside its runs, placed as its runs are.
    /// A first line whose capitals stand higher than `cap_mm` (a bigger size, a superscript) moves
    /// every line down by the difference, so the box's top stays `cap_mm` above the first baseline's
    /// place, as [`placed`] puts it, and the box holds the whole text.
    pub(crate) fn set_rich(
        rich: &Rich<String>,
        cap_mm: f64,
        wrap_mm: Option<f64>,
        lettering: &PaperFonts,
        style: &TextStyle,
    ) -> (Text, Vec<RichStroke>) {
        let unset = |why, pending| {
            (Text { runs: Vec::new(), fonts: Vec::new(), half: Vec2::new(0.0, cap_mm * 0.5), why, pending, marks: Vec::new() }, Vec::new())
        };
        let set = lettering.rich_lines(rich, cap_mm, wrap_mm, style).and_then(|lines| Ok((lines.span, lines.set(Vec2::ZERO, 0.0)?)));
        match Outcome::from(set) {
            Outcome::Set((_, None)) => unset(None, false),
            Outcome::Pending => unset(None, true),
            Outcome::Refused(why) => unset(Some(why), false),
            Outcome::Set((span, Some(RichSet { mut runs, fonts, mut strokes, .. }))) => {
                // A run's capitals' height: its font's, at its own scale.
                let cap_of = |run: &TextRun| {
                    fonts
                        .iter()
                        .find(|font| font.id == run.font)
                        .map(|font| f64::from(font.metrics.cap_height) * run.scale)
                        .filter(|cap| *cap > 0.0)
                        .unwrap_or(cap_mm)
                };
                let xs = runs.iter().flat_map(|run| [run.origin.x, run.origin.x + run.reach()]).chain(strokes.iter().flat_map(|s| [s.a.x, s.b.x]));
                // With a paragraph lined up another way, the box they line up in: the text keeps its place in it.
                let (start, end) = xs.fold(span.unwrap_or((0.0, 0.0)), |(lo, hi): (f64, f64), x| (lo.min(x), hi.max(x)));
                let top = runs.iter().map(|run| run.origin.y + cap_of(run)).fold(cap_mm, f64::max);
                let shift = Vec2::new(-start, cap_mm - top);
                for run in &mut runs {
                    run.origin += shift;
                }
                for stroke in &mut strokes {
                    (stroke.a, stroke.b) = (stroke.a + shift, stroke.b + shift);
                }
                // Its lines, and its strokes' far edges, stand below the first one's baseline.
                let below = runs.iter().map(|run| -run.origin.y).chain(strokes.iter().map(|s| s.width * 0.5 - s.a.y.min(s.b.y))).fold(0.0, f64::max);
                (Text { runs, fonts, half: Vec2::new(end - start, cap_mm + below) * 0.5, why: None, pending: false, marks: Vec::new() }, strokes)
            }
        }
    }
}

/// One line of a dimension's shown text with a GD&T symbol in it ([`Text::set_marked`]): its runs
/// of words set one after the other from 0 along the baseline, each symbol's strokes in the room
/// it takes between them. Unset as soon as any run of words can't be set.
fn marked_line(line: &str, cap_mm: f64, lettering: &PaperFonts) -> Text {
    let (mut runs, mut fonts, mut marks, mut x) = (Vec::new(), Vec::new(), Vec::new(), 0.0);
    for piece in shown_pieces(line) {
        match piece {
            Shown::Words(words) => {
                let set = Text::set(Some(words), cap_mm, lettering, &TextStyle::default());
                if set.pending || set.why.is_some() {
                    return Text::unset(Vec2::new(0.0, cap_mm * 0.5), set.why, set.pending);
                }
                runs.extend(set.runs.into_iter().map(|mut run| {
                    run.origin.x += x;
                    run
                }));
                fonts.push(set.fonts);
                x += set.half.x * 2.0;
            }
            Shown::Symbol(symbol) => {
                let Some((items, advance)) = symbol_marks(symbol, cap_mm) else {
                    let why = format!("its GD&T symbol can't be drawn with text {cap_mm} mm high");
                    return Text::unset(Vec2::new(0.0, cap_mm * 0.5), Some(why), false);
                };
                marks.extend(moved_marks(items, Vec2::new(x, 0.0)));
                x += advance;
            }
        }
    }
    Text { runs, fonts: merge_fonts(fonts), half: Vec2::new(x, cap_mm) * 0.5, why: None, pending: false, marks }
}

/// GD&T symbol `symbol` as its feature control frame draws it ([`gdt::symbol`], the one drawing of
/// it both tools use), for a text whose capitals are `cap_mm` high: the frame's symbol for lettering
/// as high, so its ink stands as high as the capitals and its lines are a tenth of that wide. It
/// takes the room of the frame's square (2 × `cap_mm`) from 0 along the baseline, the symbol
/// centred in it half a capital above the baseline. The frame lays a symbol out for lettering of
/// 1.8 to 20 mm only; for a text outside that, the symbol laid out at the frame's usual height is
/// scaled to it. Its strokes and fills, and the room it takes; none for a height that isn't a
/// finite number above 0.
fn symbol_marks(symbol: Characteristic, cap_mm: f64) -> Option<(Vec<Item>, f64)> {
    let own = Style { text_height_mm: cap_mm };
    let (layout, laid_mm) = match gdt::symbol(symbol, own) {
        Ok(layout) => (layout, cap_mm),
        Err(_) => (gdt::symbol(symbol, Style::default()).ok()?, Style::default().text_height_mm),
    };
    let scale = cap_mm / laid_mm;
    // The square's centre, (h, h) as laid out, goes to (cap, cap / 2).
    let map = Similarity2::new(scale, 0.0, Vec2::new(0.0, -cap_mm * 0.5))?;
    Some((layout.items.iter().map(|item| similar(item, &map)).collect(), layout.size_mm.x * scale))
}

/// A GD&T symbol's stroke or fill `item` mapped by `map`, a stroke's width scaled with it.
fn similar(item: &Item, map: &Similarity2) -> Item {
    let ring = |l: &Loop2| Loop2 { segs: l.segs.iter().map(|seg| seg.similar(map)).collect() };
    match item {
        Item::Stroke { path, closed, width_mm, pattern } => Item::Stroke {
            path: path.iter().map(|seg| seg.similar(map)).collect(),
            closed: *closed,
            width_mm: width_mm * map.scale(),
            pattern: pattern.clone(),
        },
        Item::Fill { region } => Item::Fill { region: Region2 { outer: ring(&region.outer), holes: region.holes.iter().map(ring).collect() } },
        other => other.clone(),
    }
}

/// `marks` (a text's GD&T symbols) moved `by` in the text's own frame, as its runs are.
fn moved_marks(marks: Vec<Item>, by: Vec2) -> Vec<Item> {
    match Similarity2::new(1.0, 0.0, by) {
        Some(map) => marks.iter().map(|item| similar(item, &map)).collect(),
        None => marks,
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
    /// Painted dimension lines after trimming for arrows and text, in the same local coordinates.
    pub painted_dimension_lines: Vec<Vec<Vec2>>,
    /// Each arrowhead's tip and the unit direction it points in.
    pub arrows: Vec<(Vec2, Vec2)>,
    /// The end each of a dimension's `arrows` is at, in their order. Empty for a note's.
    pub arrow_ends: Vec<LineEnd>,
    /// Each set text's box: its lines' height and measured width, as the arrows fit by, its corners
    /// in reading order: start and end on the line's side, then end and start on the far side. A
    /// text that isn't set has none.
    pub text_boxes: Vec<[Vec2; 4]>,
    /// The drawing's centre annotations the dimension measures, by id: its painted lines and text
    /// boxes never break them ([`DimensionKind::centre_annotations`]).
    pub measures: Vec<u64>,
}

/// A dimension's lines, arrowheads and texts as its layout gives them, before its lines are stroked,
/// and where they sit ([`Layout`]): laid out on its view's own axes, kept turned with the view.
#[derive(Default)]
struct Drawn {
    /// Its view's turn, which what is laid out on the view's own axes is kept through.
    turn: Turn,
    /// The capitals its texts are set at, in paper millimetres.
    text_mm: f64,
    lines: Vec<Vec<Vec2>>,
    /// Each one's tip and the unit direction it points in.
    arrows: Vec<(Vec2, Vec2)>,
    texts: Vec<Item>,
    fonts: Vec<Font>,
    why: Option<String>,
    pending: bool,
    laid: Layout,
    /// Whether each text it sets has a box drawn round it, an exact dimension's.
    framed: bool,
    /// The boxes drawn round its texts, each by its corners.
    frames: Vec<[Vec2; 4]>,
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
        // A text of a GD&T symbol alone has no runs, but a box all the same.
        if !text.runs.is_empty() || !text.marks.is_empty() {
            let text_box = text_box(centre, dir, text.half);
            self.laid.text_boxes.push(text_box);
            if self.framed {
                self.frames.push(text_box);
            }
        }
        self.texts.extend(placed(text.runs, text.half, self.text_mm, centre, dir));
        // Its symbols go where its runs go, turned with them.
        if let Some(map) = Similarity2::new(1.0, dir.angle(), text_start(text.half, self.text_mm, centre, dir)) {
            self.texts.extend(text.marks.iter().map(|item| similar(item, &map)));
        }
        self.fonts.extend(text.fonts);
        self.why = self.why.take().or(text.why);
        self.pending |= text.pending;
    }

    /// A cap can enter the label box in the white space between glyphs.
    /// Only consult the placed outlines when the box cannot rule out contact.
    fn clears_text(&self, p: Vec2, radius: f64) -> bool {
        let centre = self.turn.on(p);
        !self.texts.is_empty()
            && self.texts.iter().all(|item| {
                // A GD&T symbol's strokes have no glyph to read: its box answers for it.
                let Item::Text(run) = item else { return false };
                let Some(font) = solidcraft_geom::paper::text::font_in(&self.fonts, &run.font) else { return false };
                run.outlines(font)
                    .all(|ring| ring.segs.iter().all(|seg| seg.bounds().distance_to(centre) > radius || seg.distance_to(centre) > radius))
            })
    }

    /// `arrows`, each its tip and the unit direction it points in, the first at the dimension line's
    /// first end unless they are `swapped` ([`Piece::swapped`]).
    fn arrows(&mut self, arrows: Vec<(Vec2, Vec2)>, swapped: bool) {
        let turn = self.turn;
        let ends = if swapped { [LineEnd::Second, LineEnd::First] } else { [LineEnd::First, LineEnd::Second] };
        self.laid.arrow_ends.extend(arrows.iter().zip(ends).map(|(_, end)| end));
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
    /// Where its parts sit ([`Layout`]): a balloon's are its leader and, as its text box, the square
    /// round its circle.
    pub layout: Layout,
}

/// `dimension`, read as `resolved`, on the view through `frame` (centred on the view, drawn turned by
/// `rotation` degrees, [`solidcraft_doc::drawing::view::ResolvedView::drawn`]), its lines in `group`
/// ending in `ends` (its first end's style and its second's, [`LineEnd`]) and its text in the drawing's
/// `lettering`: its group, or `None` when what it measures has no place to draw on the view: it wasn't
/// found again, or it is a single point there. It is laid out on the view's own axes, as its offset and
/// its text's place are saved, then turned with the view about its centre.
/// An ordinate set keeps clear of what the view draws, `shape`, and a linear, length, chain or baseline
/// dimension's extension lines start past the visible edges of it they are in line with ([`Edges`]).
pub fn paper_group(
    dimension: &Dimension,
    resolved: &Resolved,
    frame: &ViewFrame,
    rotation: f64,
    breaks: Option<&BreakMap>,
    group: LineGroup,
    ends: [EndStyle; 2],
    text_direction: TextDirection,
    lettering: &PaperFonts,
    shape: ViewShape<'_>,
    text_height_mm: f64,
) -> Option<OnPaper> {
    // A member's text is a dimension's too: a GD&T symbol in it is drawn as everywhere else.
    let set = |text: Option<&str>| Text::set_marked(text, text_height_mm, lettering);
    let text = || set_dimension_text(resolved, dimension.role, lettering, text_height_mm);
    laid_out(dimension, resolved, frame, rotation, breaks, group, ends, text_direction, shape, text_height_mm, &set, &text)
}

/// [`paper_group`] with its texts from `set` (a chain's or a set's members', an ordinate set's numbers)
/// and `text` (its own, as [`set_dimension_text`] sets it): set now, or kept from a drag's pickup
/// ([`crate::cmd::DimensionDrag`]), so laying it out at another place sets no text again.
pub(crate) fn laid_out(
    dimension: &Dimension,
    resolved: &Resolved,
    frame: &ViewFrame,
    rotation: f64,
    breaks: Option<&BreakMap>,
    group: LineGroup,
    ends: [EndStyle; 2],
    text_direction: TextDirection,
    shape: ViewShape<'_>,
    text_height_mm: f64,
    set: &dyn Fn(Option<&str>) -> Text,
    text: &dyn Fn() -> Text,
) -> Option<OnPaper> {
    let line_mm = LineKind::Thin.width_mm(group);
    let turn = Turn::of(rotation);
    let on = anchor_points(resolved, frame, turn, breaks)?;
    // A break that turns one of an angle's lines, crossing it at a slant, leaves no place to show
    // the angle it reads (#34337); adding either is refused, but the model can move under them.
    if let (DimensionKind::Angle { .. }, Some(map)) = (&dimension.kind, breaks) {
        for &[a, b] in resolved.points.as_chunks::<2>().0 {
            if !solidcraft_feature_drawing::view_break::keeps_direction(frame, map, frame.to_paper(a), frame.to_paper(b)).ok()? {
                return None;
            }
        }
    }
    let reach = match &dimension.kind {
        DimensionKind::FlatDistance { a, b, direction, .. } => flat_reach(&on, [a, b], *direction, shape, turn),
        _ => reach_segments(resolved, frame, turn, breaks),
    };
    let sizes = sizes(dimension, text_direction);
    // Unidirectional text stays horizontal on the sheet even on a rotated view, so non-ordinate
    // pieces are rotated onto paper axes before laying out the line break around the horizontal box.
    let in_paper = !sizes.above && !matches!(dimension.kind, DimensionKind::Ordinate { .. });
    let mut round_stroke = None;
    let mut drawn = Drawn {
        turn: if in_paper { Turn::default() } else { turn },
        text_mm: text_height_mm,
        framed: dimension.role == DimensionRole::Exact,
        ..Drawn::default()
    };
    if let DimensionKind::Ordinate { direction, .. } = &dimension.kind {
        let outline = Outline::of(shape, turn);
        ordinate(&on, *direction, dimension.offset_mm, resolved, &outline, &set, stack_mm_for(text_height_mm), &mut drawn)?;
    } else {
        // A dimension from an older drawing starts its extension lines from its points, as it did.
        let lines = if dimension.extension_from_point { None } else { shape.lines };
        let edges = Edges { lines, turn, width_mm: LineKind::Visible.width_mm(group) };
        let centre_strokes: Vec<(Vec2, Vec2)> = if matches!(dimension.kind, DimensionKind::Linear { .. }) && !shape.centre_strokes.is_empty() {
            shape.centre_strokes.iter().map(|&(a, b)| (turn.back(a), turn.back(b))).collect()
        } else {
            Vec::new()
        };
        for piece in pieces(dimension, resolved, &on, &reach, &centre_strokes, edges, &set, text, text_height_mm)? {
            let piece = if in_paper { turn_piece(turn, rotation, piece) } else { piece };
            let piece = Piece { at: along_its_line(piece.at, dimension.text_along, &piece.frame, drawn.turn), ..piece };
            let swapped = piece.swapped;
            let half = piece.text.half;
            let mut layout = dim_layout_sized(&piece.frame, piece.at, &sizes, half, piece.reach);
            drawn.text(piece.text, layout.text, layout.text_dir);
            if matches!(dimension.kind, DimensionKind::Torus { .. }) && layout.extensions != 0 {
                round_stroke = point_at_round(piece.frame, &mut layout, half, line_mm, &drawn);
            }
            for (i, line) in layout.lines.into_iter().enumerate() {
                drawn.line(if i < layout.extensions { LineRole::Extension } else { LineRole::Dimension }, line);
            }
            drawn.arrows(layout.arrows, swapped);
        }
    }
    let Drawn { turn, mut lines, arrows, texts, fonts, why, pending, mut laid, frames, .. } = drawn;
    laid.arrows.clone_from(&arrows);
    let mut marks = Vec::new();
    for ((tip, dir), end) in arrows.iter().zip(&laid.arrow_ends) {
        let (mark, stop) = terminator(end.of(ends), line_mm).place(*tip, *tip - *dir, line_mm).ok()?;
        let back = tip.dist(stop);
        if let (Some(stroke), [line]) = (round_stroke.take(), lines.as_mut_slice()) {
            *line = stroke.into_iter().map(|p| turn.on(p)).collect();
            // The round's stroke stops at a filled arrow's base. Continue to a shorter mark.
            if back < ARROW_LEN_MM - SAME_POINT_MM {
                line.push(stop);
            }
        } else {
            lines.iter_mut().for_each(|line| stop_at_base(line, *tip, *dir, back));
        }
        marks.extend(mark);
    }
    laid.measures = dimension.kind.centre_annotations();
    // Keep an angle's complete arc for inspection and dragging. Break only the printed
    // strokes, including a run-on beyond either arrow, at the final, turned text box.
    let angular_text = match dimension.kind {
        DimensionKind::Angle { .. } | DimensionKind::Cone { .. } => laid.text_boxes.first().copied(),
        _ => None,
    };
    let mut items = Vec::new();
    for ((role, _), line) in laid.lines.iter().zip(lines) {
        let mut paint = |run: Vec<Vec2>| {
            items.extend(stroke(&run, line_mm));
            if *role == LineRole::Dimension {
                laid.painted_dimension_lines.push(run);
            }
        };
        if let Some(rect) = angular_text {
            for run in cad_geom::vec_geom::polyline_outside_rect(&line, rect, GAP_MM + line_mm * 0.5) {
                paint(run);
            }
        } else {
            paint(line);
        }
    }
    items.extend(marks);
    for corners in &frames {
        let path = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| Seg2::Line { a: *a, b: *b }).collect();
        items.push(Item::Stroke { path, closed: true, width_mm: line_mm, pattern: None });
    }
    items.extend(texts.into_iter().map(|mut item| {
        if let Item::Text(run) = &mut item {
            run.compact_clusters();
        }
        item
    }));
    Some(OnPaper { group: Group { object: dimension.id, kind: ObjectKind::Dimension, items }, fonts, why, pending, layout: laid })
}

/// Maps one 3D point in the design's frame onto the view's own 2D axes, applying any view breaks.
fn point_on_view(point: Vec3, frame: &ViewFrame, turn: Turn, breaks: Option<&BreakMap>) -> Option<Vec2> {
    let paper = frame.to_paper(point);
    let shown = match breaks {
        Some(map) => solidcraft_feature_drawing::view_break::paper_point(frame, map, paper).ok()??,
        None => paper,
    };
    Some(turn.back(shown))
}

/// Measurements and text come from the original model. Only their anchors move on paper.
/// A point removed by a cut has no position where an extension line could attach.
fn anchor_points(resolved: &Resolved, frame: &ViewFrame, turn: Turn, breaks: Option<&BreakMap>) -> Option<Vec<Vec2>> {
    resolved.points.iter().map(|p| point_on_view(*p, frame, turn, breaks)).collect()
}

/// Where a flat pattern dimension's extension lines start from: for an end on a bend line, the
/// stretch across the measuring direction through it that the flat's outline spans, so its
/// extension line starts a gap past the outline as an edge's does, never drawn across the flat
/// from the bend line inside it. A hole's or an edge's end starts from its point as before.
fn flat_reach(on: &[Vec2], refs: [&FlatRef; 2], direction: LinearDirection, shape: ViewShape<'_>, turn: Turn) -> [Vec<(Vec2, Vec2)>; 2] {
    let (Some(&a), Some(&b)) = (on.first(), on.get(1)) else { return [Vec::new(), Vec::new()] };
    let Some(coords) = LineCoords::forward(direction, b - a) else { return [Vec::new(), Vec::new()] };
    let lines: Vec<[Vec2; 2]> = Outline::of(shape, turn)
        .lines
        .iter()
        .filter_map(|seg| match seg {
            Seg2::Line { a, b } => Some([*a, *b]),
            _ => None,
        })
        .collect();
    let reach = |r: &FlatRef, p: Vec2| match r {
        FlatRef::Bend { .. } => cad_geom::vec_geom::span_through(&lines, p, coords.normal).map(|[s, e]| (s, e)).into_iter().collect(),
        _ => Vec::new(),
    };
    [reach(refs[0], a), reach(refs[1], b)]
}

/// Maps optional 3D reach segments onto the view's own 2D axes; a segment clipped by a view break
/// is skipped rather than failing the dimension.
fn reach_segments(resolved: &Resolved, frame: &ViewFrame, turn: Turn, breaks: Option<&BreakMap>) -> [Vec<(Vec2, Vec2)>; 2] {
    resolved.reach.each_ref().map(|segs| {
        segs.iter().filter_map(|&[a, b]| Some((point_on_view(a, frame, turn, breaks)?, point_on_view(b, frame, turn, breaks)?))).collect()
    })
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
    let start = text_start(half, cap_mm, centre, dir);
    runs.into_iter().map(move |run| Item::Text(TextRun { origin: in_frame(start, dir, run.origin), angle: dir.angle(), ..run }))
}

/// Where [`placed`] puts the origin of a text's own frame (its first baseline's start): for one line,
/// the first corner of its box ([`text_box`]).
fn text_start(half: Vec2, cap_mm: f64, centre: Vec2, dir: Vec2) -> Vec2 {
    in_frame(centre, dir, Vec2::new(-half.x, half.y - cap_mm))
}

/// Sets a dimension's text at `cap_mm` (the drawing's or the dimension's text height), laying out
/// stacked ISO 129-1 deviations or limits when present on the value's line, with the text's lines
/// above and below it as lines of their own; an exact one's with room each way for the box round it
/// all, so its arrows, its text box and a drag fit round the box as they fit round a text.
pub(crate) fn set_dimension_text(resolved: &Resolved, role: DimensionRole, lettering: &PaperFonts, cap_mm: f64) -> Text {
    #[cfg(test)]
    dimension_texts::count();
    let mut text = set_toleranced_text(resolved, lettering, cap_mm);
    if role == DimensionRole::Exact && !(text.runs.is_empty() && text.marks.is_empty()) {
        let pad = BOX_PAD_MM * cap_mm / TEXT_MM;
        for run in &mut text.runs {
            run.origin.x += pad;
            run.origin.y -= pad;
        }
        text.marks = moved_marks(std::mem::take(&mut text.marks), Vec2::new(pad, -pad));
        text.half += Vec2::new(pad, pad);
    }
    text
}

/// [`set_dimension_text`] before an exact dimension's room for its box.
fn set_toleranced_text(resolved: &Resolved, lettering: &PaperFonts, cap_mm: f64) -> Text {
    if resolved.text.is_none() {
        return Text::set(None, cap_mm, lettering, &TextStyle::default());
    }
    let (before, upper, lower, after, right_align_stack) = match &resolved.tolerance {
        None | Some(ResolvedTolerance::Inline(_)) => return Text::set_marked(resolved.text.as_deref(), cap_mm, lettering),
        Some(ResolvedTolerance::Stacked { before, upper, lower, after }) => (before, upper, lower, after, false),
        Some(ResolvedTolerance::Limits { before, upper, lower, after }) => (before, upper, lower, after, true),
    };
    // Notes above and below the value's line (#32090) are lines of their own: only the value's line
    // stacks its tolerance.
    let (above, before) = before.rsplit_once('\n').map_or((None, before.as_str()), |(above, before)| (Some(above), before));
    let (after, below) = after.split_once('\n').map_or((after.as_str(), None), |(after, below)| (after, Some(below)));
    let line = set_stacked(before, upper, lower, after, right_align_stack, lettering, cap_mm);
    if above.is_none() && below.is_none() {
        return line;
    }
    let note = |text: Option<&str>| text.map(|text| Text::set_marked(Some(text), cap_mm, lettering));
    let (above, below) = (note(above), note(below));
    let parts: Vec<Text> = above.into_iter().chain([line]).chain(below).collect();
    as_lines(parts, resolved.text.as_deref().unwrap_or_default(), lettering, cap_mm)
}

/// `parts`, the lines (or groups of lines) of `text` set at `cap_mm`, one below the other a line's
/// pitch apart, as the text's own lines stand: the space from a line's baseline to the next one's
/// capitals. Its parts were set in these fonts, so its words measure it; a GD&T symbol's mark is no
/// glyph, so it is left out of the measure. Unset when a part waits for a font or can't be set.
fn as_lines(parts: Vec<Text>, text: &str, lettering: &PaperFonts, cap_mm: f64) -> Text {
    let unset = |why, pending| Text::unset(Vec2::new(0.0, cap_mm * 0.5), why, pending);
    if parts.iter().any(|part| part.pending) {
        return unset(None, true);
    }
    if let Some(why) = parts.iter().find_map(|part| part.why.clone()) {
        return unset(Some(why), false);
    }
    let words: String = shown_pieces(text)
        .into_iter()
        .filter_map(|piece| match piece {
            Shown::Words(words) => Some(words),
            Shown::Symbol(_) => None,
        })
        .collect();
    let gap = lettering.lines(&words, cap_mm, None, &TextStyle::default()).map_or(0.0, |lines| (lines.pitch - cap_mm).max(0.0));
    lines_below_each_other(parts, gap)
}

/// `parts`, each set as [`Text::set`] sets a text (its box's top at its capitals' height above its
/// first baseline), one below the other `gap` apart, each starting at 0 along the baseline: one text
/// whose first baseline is the first part's.
fn lines_below_each_other(parts: Vec<Text>, gap: f64) -> Text {
    let (mut runs, mut fonts, mut marks, mut down, mut width) = (Vec::new(), Vec::new(), Vec::new(), 0.0, 0.0_f64);
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            down += gap;
        }
        runs.extend(part.runs.into_iter().map(|mut run| {
            run.origin.y -= down;
            run
        }));
        marks.extend(moved_marks(part.marks, Vec2::new(0.0, -down)));
        fonts.push(part.fonts);
        down += part.half.y * 2.0;
        width = width.max(part.half.x * 2.0);
    }
    Text { runs, fonts: merge_fonts(fonts), half: Vec2::new(width, down) * 0.5, why: None, pending: false, marks }
}

fn set_stacked(before: &str, upper: &str, lower: &str, after: &str, right_align_stack: bool, lettering: &PaperFonts, cap_mm: f64) -> Text {
    // The stacked lines sit one ISO 3098 step below the main text, scaled with its height.
    let tol_mm = TOL_MM * cap_mm / TEXT_MM;
    let stack_h = tol_mm + STACK_GAP_MM + tol_mm;
    let total_h = stack_h.max(cap_mm);
    let empty_part = || Text::unset(Vec2::ZERO, None, false);
    // The words beside the stack may hold a GD&T symbol; the deviations are numbers.
    let before_t = if before.is_empty() { empty_part() } else { Text::set_marked(Some(before), cap_mm, lettering) };
    let upper_t = Text::set(Some(upper), tol_mm, lettering, &TextStyle::default());
    let lower_t = Text::set(Some(lower), tol_mm, lettering, &TextStyle::default());
    let after_t = if after.is_empty() { empty_part() } else { Text::set_marked(Some(after), cap_mm, lettering) };

    if before_t.pending || upper_t.pending || lower_t.pending || after_t.pending {
        return Text::unset(Vec2::new(0.0, total_h * 0.5), None, true);
    }
    if let Some(why) = before_t.why.or(upper_t.why).or(lower_t.why).or(after_t.why) {
        return Text::unset(Vec2::new(0.0, total_h * 0.5), Some(why), false);
    }

    let before_w = if before.is_empty() { 0.0 } else { before_t.half.x * 2.0 };
    let upper_w = upper_t.half.x * 2.0;
    let lower_w = lower_t.half.x * 2.0;
    let stack_w = upper_w.max(lower_w);
    let after_w = if after.is_empty() { 0.0 } else { after_t.half.x * 2.0 };
    let gap_before = if before.is_empty() || before.ends_with(char::is_whitespace) {
        0.0
    } else if right_align_stack {
        LIMIT_PREFIX_GAP_MM
    } else {
        TOL_HORIZ_GAP_MM
    };
    let gap_after = if after.is_empty() || after.starts_with(char::is_whitespace) { 0.0 } else { TOL_HORIZ_GAP_MM };
    let total_w = before_w + gap_before + stack_w + gap_after + after_w;

    let stack_x = before_w + gap_before;
    let upper_x = if right_align_stack { stack_x + (stack_w - upper_w) } else { stack_x };
    let lower_x = if right_align_stack { stack_x + (stack_w - lower_w) } else { stack_x };
    let after_x = stack_x + stack_w + gap_after;

    let lower_y = cap_mm - total_h;
    let upper_y = cap_mm - total_h + tol_mm + STACK_GAP_MM;
    let main_y = -(total_h - cap_mm) * 0.5;

    let mut runs = Vec::with_capacity(before_t.runs.len() + upper_t.runs.len() + lower_t.runs.len() + after_t.runs.len());
    let shift = |part_runs: Vec<TextRun>, dx: f64, dy: f64, out: &mut Vec<TextRun>| {
        for mut run in part_runs {
            run.origin.x += dx;
            run.origin.y += dy;
            out.push(run);
        }
    };
    shift(before_t.runs, 0.0, main_y, &mut runs);
    shift(upper_t.runs, upper_x, upper_y, &mut runs);
    shift(lower_t.runs, lower_x, lower_y, &mut runs);
    shift(after_t.runs, after_x, main_y, &mut runs);
    let mut marks = moved_marks(before_t.marks, Vec2::new(0.0, main_y));
    marks.extend(moved_marks(after_t.marks, Vec2::new(after_x, main_y)));

    let fonts = merge_fonts([before_t.fonts, upper_t.fonts, lower_t.fonts, after_t.fonts]);
    Text { runs, fonts, half: Vec2::new(total_w * 0.5, total_h * 0.5), why: None, pending: false, marks }
}

/// Counts the dimension texts [`set_dimension_text`] sets on this thread, for tests of what a drag
/// sets again.
#[cfg(test)]
pub(crate) mod dimension_texts {
    use std::cell::Cell;

    thread_local! {
        static SET: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn count() {
        SET.with(|set| set.set(set.get() + 1));
    }

    /// The texts set since the last ask.
    pub(crate) fn take() -> usize {
        SET.with(|set| set.replace(0))
    }
}

fn merge_fonts(groups: impl IntoIterator<Item = Vec<Font>>) -> Vec<Font> {
    let mut by_id: BTreeMap<[u8; 32], Font> = BTreeMap::new();
    for fonts in groups {
        for font in fonts {
            match by_id.get_mut(&font.id) {
                Some(existing) => existing.glyphs.extend(font.glyphs),
                None => {
                    by_id.insert(font.id, font);
                }
            }
        }
    }
    by_id.into_values().collect()
}

/// Expands a linear dimension endpoint's `reach` segment along `coords`'s extension-line axis with
/// any straight segment in `segments` (an edge-on circular rim, a corner's incident edge, or a
/// hole's centre mark/centreline) that runs square to `coords.unit` through `anchor`, so extension
/// lines start a gap past the nearest outer end instead of running across the part.
fn extend_reach(anchor: Vec2, coords: LineCoords, segments: &[(Vec2, Vec2)], existing: Option<(Vec2, Vec2)>) -> Option<(Vec2, Vec2)> {
    if segments.is_empty() {
        return existing;
    }
    let ta = coords.across(anchor);
    let mut acc = existing.map(|(r0, r1)| {
        let (t0, t1) = (coords.across(r0), coords.across(r1));
        if t0 <= t1 { (r0, t0, r1, t1) } else { (r1, t1, r0, t0) }
    });
    for &(s0, s1) in segments {
        let len = s0.dist(s1);
        if len <= EPS || coords.along(s1 - s0).abs() > 1e-5 * len || coords.along(anchor - s0).abs() > 1e-3 {
            continue;
        }
        let (t0, t1) = (coords.across(s0), coords.across(s1));
        let (lo_p, lo_t, hi_p, hi_t) = if t0 <= t1 { (s0, t0, s1, t1) } else { (s1, t1, s0, t0) };
        if ta < lo_t - 1e-3 || ta > hi_t + 1e-3 {
            continue;
        }
        acc = Some(match acc {
            Some((a_p, a_t, b_p, b_t)) => {
                let (min_p, min_t) = if lo_t < a_t { (lo_p, lo_t) } else { (a_p, a_t) };
                let (max_p, max_t) = if hi_t > b_t { (hi_p, hi_t) } else { (b_p, b_t) };
                (min_p, min_t, max_p, max_t)
            }
            None => (lo_p, lo_t, hi_p, hi_t),
        });
    }
    acc.map(|(lo, _, hi, _)| (lo, hi))
}

/// What `dimension` lays out, from what it measures on paper (`on`, as [`Resolved::points`] orders
/// them), a member's text set by `set` and its own by `text`, its texts `cap_mm` high (a baseline
/// set's lines stand apart by it). A linear dimension's extension lines reach along a rim seen edge-on
/// or a corner's edge (`reach`) and, from a hole's centre, past its centre mark or line
/// (`centre_strokes`); else along a visible edge of its view in line with them (`edges`), as a length,
/// chain or baseline dimension's do.
#[allow(clippy::too_many_arguments)]
fn pieces(
    dimension: &Dimension,
    resolved: &Resolved,
    on: &[Vec2],
    reach: &[Vec<(Vec2, Vec2)>; 2],
    centre_strokes: &[(Vec2, Vec2)],
    edges: Edges<'_>,
    set: &impl Fn(Option<&str>) -> Text,
    text: &dyn Fn() -> Text,
    cap_mm: f64,
) -> Option<Vec<Piece>> {
    let (offset, place) = (dimension.offset_mm, &dimension.text);
    match (&dimension.kind, on) {
        (DimensionKind::Linear { a: a_ref, b: b_ref, direction, .. }, &[a, b]) => {
            let coords = LineCoords::forward(*direction, b - a)?;
            // A rim seen edge-on or a corner's edge (#31612), past a hole's centre mark, else a
            // visible edge in line (#32542).
            let is_centre = |p: &ModelPoint| matches!(p, ModelPoint::Body(bp) if bp.centre);
            let for_end = |anchor: Vec2, point: &ModelPoint, segs: &[(Vec2, Vec2)]| {
                let r = extend_reach(anchor, coords, segs, None);
                let r = if is_centre(point) { extend_reach(anchor, coords, centre_strokes, r) } else { r };
                r.or_else(|| square_reach(&coords, edges.reach(anchor, coords.normal)))
            };
            let reach = [for_end(a, a_ref, &reach[0]), for_end(b, b_ref, &reach[1])];
            Some(vec![Piece { reach, ..linear(a, b, coords, offset, place, text()) }])
        }
        // A centre annotation's own stroke reaches along the extension line, where it runs square to
        // the measurement direction, so each extension line stays in line with the measured point and
        // starts a gap past its outer end.
        (DimensionKind::Centres { direction, .. }, &[a, b]) => {
            let coords = LineCoords::forward(*direction, b - a)?;
            let square = |&(r0, r1): &(Vec2, Vec2)| {
                let len = r0.dist(r1);
                len > EPS && coords.along(r1 - r0).abs() <= 1e-5 * len
            };
            let reach = [reach[0].iter().copied().find(square), reach[1].iter().copied().find(square)];
            Some(vec![Piece { reach, ..linear(a, b, coords, offset, place, text()) }])
        }
        // A flat's bend line is reached past the flat's outline ([`flat_reach`]).
        (DimensionKind::FlatDistance { direction, .. }, &[a, b]) => {
            let coords = LineCoords::forward(*direction, b - a)?;
            let reach = [reach[0].first().copied(), reach[1].first().copied()];
            Some(vec![Piece { reach, ..linear(a, b, coords, offset, place, text()) }])
        }
        (DimensionKind::Length { direction, .. } | DimensionKind::FlatLength { direction, .. }, &[a, b]) => {
            let coords = LineCoords::forward(*direction, b - a)?;
            let reach = [a, b].map(|p| square_reach(&coords, edges.reach(p, coords.normal)));
            Some(vec![Piece { reach, ..linear(a, b, coords, offset, place, text()) }])
        }
        (DimensionKind::Angle { other_side, .. }, &[a0, a1, b0, b1]) => Some(vec![angular([a0, a1], [b0, b1], *other_side, offset, place, text())?]),
        (DimensionKind::CentreAngle { a, b, other_side, .. }, &[a0, a1, b0, b1]) if at_pitch_centre(a, b) => {
            Some(vec![at_centre([a0, a1], [b0, b1], *other_side, offset, place, text())?])
        }
        (DimensionKind::CentreAngle { other_side, .. }, &[a0, a1, b0, b1]) => {
            Some(vec![angular([a0, a1], [b0, b1], *other_side, offset, place, text())?])
        }
        // As an angle's, between its silhouettes running out from the apex, whatever its size: the
        // larger side when they are more than a right angle apart.
        (DimensionKind::Cone { .. }, &[a0, a1, b0, b1]) => {
            Some(vec![angular([a0, a1], [b0, b1], (a1 - a0).dot(b1 - b0) < 0.0, offset, place, text())?])
        }
        // A diameter shown as a linear dimension: between its circle's two sides along its way.
        (DimensionKind::Radial { linear: Some(way), .. }, &[centre, start, _, _]) => {
            let ([a, b], coords) = linear_diameter(centre, start, *way)?;
            Some(vec![linear(a, b, coords, offset, place, text())])
        }
        (
            DimensionKind::Radial { diameter, .. } | DimensionKind::Pitch { diameter, .. } | DimensionKind::FlatRadial { diameter, .. },
            &[centre, start, mid, end],
        ) => Some(vec![radial(centre, [start, mid, end], *diameter, offset, place, text())?]),
        (DimensionKind::Chain { direction, .. }, points) => chain(points, *direction, offset, resolved, edges, set),
        (DimensionKind::Baseline { direction, .. }, points) => baseline(points, *direction, offset, resolved, edges, set, stack_mm_for(cap_mm)),
        // As a circle's or an arc's, on the arc of its contour it reads on.
        (DimensionKind::Sphere { .. }, &[centre, start, mid, end]) => {
            let diameter = resolved.label == Some(LabelKind::SphericalDiameter);
            Some(vec![radial(centre, [start, mid, end], diameter, offset, place, text())?])
        }
        // The tube's circle on the view, as an arc's radius.
        (DimensionKind::Torus { .. }, &[centre, start, mid, end]) => Some(vec![radial(centre, [start, mid, end], false, offset, place, text())?]),
        (DimensionKind::Cylinder { .. }, &[a0, a1, b0, b1]) => across([a0, a1], [b0, b1], LinearDirection::Aligned, offset, place, text()),
        (DimensionKind::Silhouettes { direction, .. } | DimensionKind::Faces { direction, .. }, &[a0, a1, b0, b1]) => {
            across([a0, a1], [b0, b1], *direction, offset, place, text())
        }
        _ => None,
    }
}

/// A diameter shown as a linear dimension running `way`: the two sides along it of the circle round
/// `centre` through `start` (as its radial form reads it), and the line it runs on. None for a way
/// with no direction or a circle of no size.
fn linear_diameter(centre: Vec2, start: Vec2, way: LinearDirection) -> Option<([Vec2; 2], LineCoords)> {
    // A horizontal, vertical or along way runs as it says, whatever the points it is given.
    let coords = LineCoords::forward(way, Vec2::new(1.0, 0.0))?;
    Some((cad_geom::circle_points::sides_along(centre, start, coords.unit)?, coords))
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

    /// The same drag `by` further on.
    pub(crate) fn moved_by(self, by: Vec2) -> Drag {
        match self {
            Drag::Text(p) => Drag::Text(p + by),
            Drag::Line(p) => Drag::Line(p + by),
        }
    }
}

/// Why a dimension can't be laid out where it is dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NotDragged {
    /// What it measures has no place on its view.
    NoPlace,
    /// A chain's or a set's texts each sit on their own member.
    MemberTexts,
    /// Between the ends of two silhouettes or faces: a line across them runs beyond one of them.
    BetweenEnds,
    /// Between a set's outermost points on its two sides: its lines stand outside what it measures.
    WithinSet,
    /// Its text's size waits for a font to fall back to, and the drag needs it.
    TextWaits,
}

/// [`dragged_with`], its text set in the drawing's `lettering` when the drag needs its size: the form
/// the layout tests drag by.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn dragged(
    dimension: &Dimension,
    resolved: &Resolved,
    frame: &ViewFrame,
    rotation: f64,
    breaks: Option<&BreakMap>,
    text_direction: TextDirection,
    lettering: &PaperFonts,
    shape: ViewShape<'_>,
    drag: Drag,
    text_height_mm: f64,
) -> Result<(f64, TextPlace), NotDragged> {
    // The text's half size, which a linear one's lift above its line depends on: set only when asked.
    let half = || half_of(&set_dimension_text(resolved, dimension.role, lettering, text_height_mm));
    dragged_with(dimension, resolved, frame, rotation, breaks, text_direction, shape, drag, &half)
}

/// `text`'s half size for a drag, or why a drag can't have it yet.
pub(crate) fn half_of(text: &Text) -> Result<Vec2, NotDragged> {
    if text.pending { Err(NotDragged::TextWaits) } else { Ok(text.half) }
}

/// The offset and text place that lay `dimension` out where `drag` puts it ([`pieces`] turned round),
/// read as `resolved` on the view through `frame` (drawn turned by `rotation` degrees, as for
/// [`paper_group`]), its text's half size from `half` when the drag needs it (a linear one's lift
/// above its line depends on it): its text's centre at a [`Drag::Text`] point, its line through a
/// [`Drag::Line`] one. A line drag keeps the text's place, but a radial
/// one's text turns with its leader; an angle's offset keeps its sign. A chain's or a set's texts sit
/// on their members, so only its line is dragged: a baseline set's nearest line, or the end of an
/// ordinate set's leaders, past the outermost point on the point's side (an ordinate's past what its
/// view draws there too, `shape`, as its layout stands off it). Worked out on the view's own axes,
/// as its offset and text place are saved.
#[allow(clippy::too_many_arguments)]
pub(crate) fn dragged_with(
    dimension: &Dimension,
    resolved: &Resolved,
    frame: &ViewFrame,
    rotation: f64,
    breaks: Option<&BreakMap>,
    text_direction: TextDirection,
    shape: ViewShape<'_>,
    drag: Drag,
    half: &dyn Fn() -> Result<Vec2, NotDragged>,
) -> Result<(f64, TextPlace), NotDragged> {
    let sizes = sizes(dimension, text_direction);
    let turn = Turn::of(rotation);
    let on = anchor_points(resolved, frame, turn, breaks).ok_or(NotDragged::NoPlace)?;
    let drag = match drag {
        Drag::Text(p) => Drag::Text(turn.back(p)),
        Drag::Line(p) => Drag::Line(turn.back(p)),
    };
    let (offset, place) = (dimension.offset_mm, dimension.text);
    match (&dimension.kind, on.as_slice(), drag) {
        (
            DimensionKind::Linear { direction, .. }
            | DimensionKind::Length { direction, .. }
            | DimensionKind::Centres { direction, .. }
            | DimensionKind::FlatDistance { direction, .. }
            | DimensionKind::FlatLength { direction, .. },
            &[a, b],
            _,
        ) => {
            let coords = LineCoords::forward(*direction, b - a).ok_or(NotDragged::NoPlace)?;
            linear_dragged(a, b, coords, place, &sizes, drag, half)
        }
        (DimensionKind::Cylinder { .. }, &[a0, a1, b0, b1], _) => {
            across_dragged([a0, a1], [b0, b1], LinearDirection::Aligned, place, &sizes, drag, half)
        }
        (DimensionKind::Silhouettes { direction, .. } | DimensionKind::Faces { direction, .. }, &[a0, a1, b0, b1], _) => {
            across_dragged([a0, a1], [b0, b1], *direction, place, &sizes, drag, half)
        }
        (DimensionKind::Chain { .. } | DimensionKind::Baseline { .. } | DimensionKind::Ordinate { .. }, _, Drag::Text(_)) => {
            Err(NotDragged::MemberTexts)
        }
        // Its members share the line `offset` from the middle of its two ends.
        (DimensionKind::Chain { direction, .. }, points, Drag::Line(p)) => {
            let (Some(first), Some(last)) = (points.first(), points.last()) else { return Err(NotDragged::NoPlace) };
            let coords = LineCoords::forward(*direction, *last - *first).ok_or(NotDragged::NoPlace)?;
            Ok((encode_text(&DimFrame::Linear { p0: *first, p1: *last, dir: coords.unit }, p).y, place))
        }
        // Its arc is the offset's size round the vertex, its text towards its place.
        (DimensionKind::Angle { .. } | DimensionKind::Cone { .. } | DimensionKind::CentreAngle { .. }, &[a0, a1, b0, b1], _) => {
            let vertex = meet([a0, a1], [b0, b1]).ok_or(NotDragged::NoPlace)?;
            Ok(match drag {
                Drag::Text(p) => (p.dist(vertex).copysign(offset), TextPlace::At([p.x, p.y])),
                Drag::Line(p) => (p.dist(vertex).copysign(offset), place),
            })
        }
        (DimensionKind::Radial { linear: Some(way), .. }, &[centre, start, _, _], _) => {
            let ([a, b], coords) = linear_diameter(centre, start, *way).ok_or(NotDragged::NoPlace)?;
            linear_dragged(a, b, coords, place, &sizes, drag, half)
        }
        // Its text is the offset past the rim, towards its place.
        (
            DimensionKind::Radial { .. }
            | DimensionKind::Pitch { .. }
            | DimensionKind::FlatRadial { .. }
            | DimensionKind::Sphere { .. }
            | DimensionKind::Torus { .. },
            &[centre, start, _, _],
            _,
        ) => Ok(match drag {
            Drag::Text(p) => (p.dist(centre) - centre.dist(start), TextPlace::At([p.x, p.y])),
            Drag::Line(p) => (offset, TextPlace::At([p.x, p.y])),
        }),
        // Its nearest line is the offset past the outermost point on the offset's side: on the side
        // whose outermost point gives that sign.
        (DimensionKind::Baseline { direction, .. }, points, Drag::Line(p)) => {
            let coords = set_coords(points, *direction).ok_or(NotDragged::NoPlace)?;
            on_its_side(|side| Ok((coords.across(p) - coords.reach(points, side), place)), NotDragged::WithinSet)
        }
        // Its leaders end the offset past the outermost point or what its view draws on that side, and
        // never nearer than the shortest set its layout draws.
        (DimensionKind::Ordinate { direction, .. }, points, Drag::Line(p)) => {
            let coords = set_coords(points, *direction).ok_or(NotDragged::NoPlace)?;
            let reach = [points, &Outline::of(shape, turn).corners].concat();
            let past = |side: f64| {
                let offset = coords.across(p) - coords.reach(&reach, side);
                Ok((if side_of(offset) == side && offset.abs() < SHORTEST_SET_MM { side * SHORTEST_SET_MM } else { offset }, place))
            };
            on_its_side(past, NotDragged::WithinSet)
        }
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
    let between = |side| {
        let (p, q, coords) = across_ends(a, b, direction, side).ok_or(NotDragged::NoPlace)?;
        linear_dragged(p, q, coords, place, sizes, drag, half)
    };
    on_its_side(between, NotDragged::BetweenEnds)
}

/// A layout turned round ([`dragged`]) on the first side, 1 then -1, whose offset (from `offset_on`
/// that side) is on it by [`side_of`]; `refused` when neither is.
fn on_its_side(offset_on: impl Fn(f64) -> Result<(f64, TextPlace), NotDragged>, refused: NotDragged) -> Result<(f64, TextPlace), NotDragged> {
    for side in [1.0, -1.0] {
        let found = offset_on(side)?;
        if side_of(found.0) == side {
            return Ok(found);
        }
    }
    Err(refused)
}

/// The coordinates of a set's line ([`LineCoords::forward`]), from its origin (the first of `points`)
/// to its last target. None for a set with no target: a single point has no line to run.
fn set_coords(points: &[Vec2], direction: LinearDirection) -> Option<LineCoords> {
    let (origin, targets) = points.split_first()?;
    LineCoords::forward(direction, *targets.last()? - *origin)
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
    let reach = piece.reach.map(|seg| seg.map(|(a, b)| (turn.on(a), turn.on(b))));
    Piece { frame, at, reach, ..piece }
}

/// A view's turn on paper about its centre, as its picture is turned
/// ([`solidcraft_doc::drawing::view::turn_sin_cos`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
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
    /// The turn of a view turned by `degrees` anticlockwise.
    pub fn of(degrees: f64) -> Turn {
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
    pub fn back(self, p: Vec2) -> Vec2 {
        Turn { sin: -self.sin, ..self }.on(p)
    }

    /// A piece of a line on paper, on the view's own axes.
    fn back_seg(self, seg: &Seg2) -> Seg2 {
        if self.sin == 0.0 && self.cos == 1.0 {
            return *seg;
        }
        turned_back(seg, self.sin, self.cos)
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
    Piece { frame: DimFrame::Linear { p0: a, p1: b, dir: coords.unit }, at, reach: [None, None], swapped: coords.along(b - a) < 0.0, text }
}

/// `reach` when it runs square to the line `coords` measures along, so the extension line from a
/// measured point on it stays in line with that point and starts a gap past its outer end
/// ([`dim_layout_sized`]); none when it doesn't, or has no length.
fn square_reach(coords: &LineCoords, reach: Option<(Vec2, Vec2)>) -> Option<(Vec2, Vec2)> {
    reach.filter(|&(r0, r1)| {
        let len = r0.dist(r1);
        len > EPS && coords.along(r1 - r0).abs() <= 1e-5 * len
    })
}

/// A line from `a` to `b` along `coords`, `across` from their middle, with its text in the middle
/// whether it fits there or not: a set's member, whose texts beside each other need a rule of their own.
fn centred(a: Vec2, b: Vec2, coords: LineCoords, across: f64, text: Text) -> Piece {
    let at = DimText::At(Vec2::new(0.0, across));
    Piece { frame: DimFrame::Linear { p0: a, p1: b, dir: coords.unit }, at, reach: [None, None], swapped: coords.along(b - a) < 0.0, text }
}

/// A chain's members, each a line from one point to the next, all on one line `offset` from the
/// middle of the chain's two ends, each member's text set by `set`. Each point's extension line
/// starts past a visible edge in line with it (`edges`), as a linear dimension's does.
fn chain(
    points: &[Vec2],
    direction: LinearDirection,
    offset: f64,
    resolved: &Resolved,
    edges: Edges<'_>,
    set: &impl Fn(Option<&str>) -> Text,
) -> Option<Vec<Piece>> {
    let (first, last) = (*points.first()?, *points.last()?);
    let coords = LineCoords::forward(direction, last - first)?;
    let line = coords.across((first + last) * 0.5) + offset;
    // Each point's once: neighbouring members share the point between them.
    let reach: Vec<Option<(Vec2, Vec2)>> = points.iter().map(|p| square_reach(&coords, edges.reach(*p, coords.normal))).collect();
    let member = |(i, (a, b)): (usize, (&Vec2, &Vec2))| {
        let text = resolved.members.get(i).map(|m| m.text.as_str());
        let ends = [reach.get(i).copied().flatten(), reach.get(i + 1).copied().flatten()];
        Piece { reach: ends, ..centred(*a, *b, coords, line - coords.across((*a + *b) * 0.5), set(text)) }
    };
    Some(points.iter().zip(points.iter().skip(1)).enumerate().map(member).collect())
}

/// A baseline set's members, each a line from the origin (`points`' first) to one target, stacked
/// `stack_mm` apart, nearest target first, from `offset` past the outermost point on its side, so
/// every line clears what it measures. Targets that read the same keep their order. Each point's
/// extension line starts past a visible edge in line with it (`edges`), as a linear dimension's does.
fn baseline(
    points: &[Vec2],
    direction: LinearDirection,
    offset: f64,
    resolved: &Resolved,
    edges: Edges<'_>,
    set: &impl Fn(Option<&str>) -> Text,
    stack_mm: f64,
) -> Option<Vec<Piece>> {
    let (origin, targets) = points.split_first()?;
    let coords = set_coords(points, direction)?;
    let side = side_of(offset);
    let outer = coords.reach(points, side);
    let value = |i: usize| resolved.members.get(i).map_or(0.0, |m| m.measured.value);
    let mut nearest_first: Vec<usize> = (0..targets.len()).collect();
    nearest_first.sort_by(|a, b| value(*a).total_cmp(&value(*b)));
    let reach = |p: Vec2| square_reach(&coords, edges.reach(p, coords.normal));
    // The origin's once: every member starts from it.
    let from_origin = reach(*origin);
    let member = |(k, i): (usize, usize)| {
        let target = *targets.get(i)?;
        let line = outer + offset + side * stack_mm * k as f64;
        let text = resolved.members.get(i).map(|m| m.text.as_str());
        let piece = centred(*origin, target, coords, line - coords.across((*origin + target) * 0.5), set(text));
        Some(Piece { reach: [from_origin, reach(target)], ..piece })
    };
    nearest_first.into_iter().enumerate().map(member).collect()
}

/// An ordinate set: the origin (the first of `points`), shown as 0, and each nonzero target, each with a
/// leader out to one line `offset` past the outermost point on its side, or past its view's
/// `outline` there when that reaches further (at least [`SHORTEST_SET_MM`]: an offset under it, 0
/// included, draws the line there), and its number past the leader's end, reading along it.
/// Each leader starts as an extension line does, a gap off its point ([`solidcraft_sketch::extension_start`]), and on
/// from there until it is a gap clear of the view's lines and runs along none of them ([`clear_start`],
/// ASME Y14.5). Numbers that would overlap along the set's line are moved apart as little as can be
/// ([`spread_along`]); the leader of one that moved runs straight to [`JOG_MM`] short of the line, then
/// on a slant to its number.
///
/// A set drawn so over another view of its sheet or off its paper (`outline`'s neighbours) goes where it
/// keeps off them all: the same distance out on the other side, else nearer its own outline, a
/// [`SET_STEP_MM`] at a time down to the rows' spacing at its text height ([`stack_mm_for`]), on its side and then on the other. Where none
/// does, it stays where it was, and Check Drawing lists it over the view it overlaps or off the paper:
/// a move never takes it off the paper.
fn ordinate(
    points: &[Vec2],
    direction: LinearDirection,
    offset: f64,
    resolved: &Resolved,
    outline: &Outline,
    set: &impl Fn(Option<&str>) -> Text,
    nearest_set_mm: f64,
    out: &mut Drawn,
) -> Option<()> {
    let (origin, targets) = points.split_first()?;
    let coords = set_coords(points, direction)?;
    let mut places = vec![(*origin, set(Some(ORIGIN_TEXT)))];
    // The origin's 0 also covers targets at the same distance along the measured axis; a target on
    // either side of it keeps its own number (#15539).
    places.extend(
        targets
            .iter()
            .zip(&resolved.members)
            .filter(|(_, member)| member.measured.value.abs() > EPS)
            .map(|(&target, member)| (target, set(Some(&member.text)))),
    );
    places.sort_by(|(p, _), (q, _)| coords.along(*p).total_cmp(&coords.along(*q)));
    // Each number's height lies along the set's line: the tallest one's, and a gap, apart.
    let pitch = places.iter().map(|(_, text)| text.half.y * 2.0).fold(0.0, f64::max) + SIZES.gap;
    let ideal: Vec<f64> = places.iter().map(|(p, _)| coords.along(*p)).collect();
    // A set is at most `MAX_SET_TARGETS` targets and its origin, so this refuses nothing a design holds.
    let spread = spread_along(&ideal, pitch).ok()?;
    let reading = LineCoords::forward(LinearDirection::Aligned, coords.normal)?.unit;
    let at = |along: f64, across: f64| coords.unit * along + coords.normal * across;
    let reach = [points, &outline.corners].concat();
    let (positive, negative) = (coords.reach(&reach, 1.0), coords.reach(&reach, -1.0));
    let (positive_starts, negative_starts) = (OnceCell::new(), OnceCell::new());
    let halves: Vec<Vec2> = places.iter().map(|(_, text)| text.half).collect();
    // Even the nearest knee is at least a gap past the outline along the leader. Moving the
    // knee farther out leaves the first clear point in place. Find the starts once per side.
    let lay = |side: f64, distance: f64| {
        let (outer, starts) = if side > 0.0 { (positive, &positive_starts) } else { (negative, &negative_starts) };
        let starts: &Vec<Vec2> = starts.get_or_init(|| {
            let near = outer + side * SHORTEST_SET_MM;
            places
                .iter()
                .zip(ideal.iter().zip(&spread))
                .map(|((p, _), (&want, &got))| {
                    let knee = if (got - want).abs() <= SAME_POINT_MM { near } else { near - side * JOG_MM };
                    clear_start(*p, coords.normal * side, side * (knee - coords.across(*p)), &outline.lines)
                })
                .collect()
        });
        let end = outer + side * distance.max(SHORTEST_SET_MM);
        starts.iter().zip(ideal.iter().zip(&spread)).zip(&halves).map(move |((&start, (&want, &got)), half)| {
            let knee = ((got - want).abs() > SAME_POINT_MM).then(|| at(want, end - side * JOG_MM));
            let tip = if knee.is_some() { got } else { want };
            (start, knee, at(tip, end), at(got, end + side * (SIZES.gap + half.x)))
        })
    };
    // Check one member at a time so a blocked candidate needs no allocated polylines.
    let turn = out.turn;
    let keeps_off = |(side, distance)| {
        lay(side, distance).zip(&halves).all(|((start, knee, end, centre), half)| {
            let (start, end) = (turn.on(start), turn.on(end));
            let knee = knee.map(|p| turn.on(p));
            let number: Aabb2 = text_box(turn.on(centre), turn.reading(reading), *half).into_iter().collect();
            outline.neighbours.iter().all(|other| {
                !shares_area(&number, other)
                    && !crosses_inside(start, knee.unwrap_or(end), other)
                    && !knee.is_some_and(|knee| crosses_inside(knee, end, other))
            })
        })
    };
    let side = side_of(offset);
    let wanted = (side, offset.abs());
    let chosen = if outline.neighbours.is_empty() || keeps_off(wanted) {
        wanted
    } else {
        let nearer = || {
            let steps = (1..).map(|k| offset.abs() - SET_STEP_MM * f64::from(k)).take_while(|d| *d > nearest_set_mm);
            steps.chain((offset.abs() > nearest_set_mm).then_some(nearest_set_mm))
        };
        let mut tries = std::iter::once((-side, offset.abs())).chain(nearer().map(|d| (side, d))).chain(nearer().map(|d| (-side, d)));
        tries.find(|&candidate| keeps_off(candidate)).unwrap_or(wanted)
    };
    let laid: Vec<_> = lay(chosen.0, chosen.1).collect();
    for ((start, knee, end, centre), (_, text)) in laid.into_iter().zip(places) {
        // Each leader projects its point out to the line, as an extension line does.
        let leader = knee.map_or_else(|| vec![start, end], |knee| vec![start, knee, end]);
        out.line(LineRole::Extension, leader);
        out.text(text, centre, reading);
    }
    Some(())
}

/// Whether the piece of line from `a` to `b` passes inside `area`, not only along its edge or through a
/// corner: inside it shrunk by [`EPS`], as Check Drawing tells a dimension drawn over a view.
pub(crate) fn crosses_inside(a: Vec2, b: Vec2, area: &Aabb2) -> bool {
    let inside = area.inflated(-EPS);
    if inside.is_empty() {
        return false;
    }
    // Clipped to the box (Liang-Barsky): what is left of the piece, as a share of it from `a`.
    let d = b - a;
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for (towards, room) in [(-d.x, a.x - inside.min.x), (d.x, inside.max.x - a.x), (-d.y, a.y - inside.min.y), (d.y, inside.max.y - a.y)] {
        if towards == 0.0 {
            if room < 0.0 {
                return false;
            }
        } else if towards < 0.0 {
            from = from.max(room / towards);
        } else {
            to = to.min(room / towards);
        }
    }
    from <= to
}

/// Whether a path of lines lies over `area`: a straight piece of it passes inside ([`crosses_inside`]),
/// or another piece's box shares area with it ([`shares_area`]).
pub(crate) fn path_over(path: &[Seg2], area: &Aabb2) -> bool {
    path.iter().any(|seg| match *seg {
        Seg2::Line { a, b } => crosses_inside(a, b, area),
        _ => shares_area(&seg.bounds(), area),
    })
}

/// Whether two boxes share paper area, as Check Drawing tells two views that overlap: edge and corner
/// contact share none.
pub(crate) fn shares_area(a: &Aabb2, b: &Aabb2) -> bool {
    let shared = a.intersection(b).size();
    shared.x > EPS && shared.y > EPS
}

/// What an ordinate set's view draws ([`ViewShape`]) on the view's own axes: the corners of the box round
/// its solid lines (or of its box, without them) and those lines, and the other views' boxes on paper.
/// Nothing, when the shape isn't known.
#[derive(Default)]
struct Outline {
    corners: Vec<Vec2>,
    lines: Vec<Seg2>,
    /// The other views' boxes on paper, from the view's centre ([`ViewShape::neighbours`]).
    neighbours: Vec<Aabb2>,
}

impl Outline {
    fn of(shape: ViewShape<'_>, turn: Turn) -> Outline {
        let lines: Vec<Seg2> = shape.lines.map_or_else(Vec::new, |group| solid_lines(group).map(|seg| turn.back_seg(seg)).collect());
        // The box round its solid lines on its own axes; else its box on paper, turned back, which for a
        // turned view stands out past them.
        let drawn = lines.iter().fold(Aabb2::EMPTY, |b, seg| b.union(&seg.bounds()));
        let corners_of = |b: Aabb2| [b.min, Vec2::new(b.max.x, b.min.y), b.max, Vec2::new(b.min.x, b.max.y)];
        let known = |b: &Aabb2| !b.is_empty() && b.min.is_finite() && b.max.is_finite();
        let corners = if known(&drawn) {
            corners_of(drawn).to_vec()
        } else {
            shape.boundary.filter(known).map_or_else(Vec::new, |b| corners_of(b).into_iter().map(|p| turn.back(p)).collect())
        };
        let neighbours = shape.neighbours.iter().filter(|b| known(b)).copied().collect();
        Outline { corners, lines, neighbours }
    }
}

/// A view's visible outline: the pieces of its solid strokes, as `group` draws them. Its dashed lines
/// (hidden lines, centre lines) and pictures are left out.
pub(crate) fn solid_lines(group: &Group) -> impl Iterator<Item = &Seg2> {
    group.items.iter().flat_map(|item| match item {
        Item::Stroke { path, pattern: None, .. } => path.as_slice(),
        _ => &[],
    })
}

/// Where an ordinate leader from `p` running along `u` starts, clear of the view's `lines`
/// ([`solidcraft_sketch::clear_start`]).
fn clear_start(p: Vec2, u: Vec2, across: f64, lines: &[Seg2]) -> Vec2 {
    solidcraft_sketch::clear_start(p, u, across, lines, SIZES.gap)
}

/// Extra clearance over the stored midpoint offset, for the negative and positive sides.
pub(crate) fn face_end_clearance(
    dimension: &Dimension,
    resolved: &Resolved,
    frame: &ViewFrame,
    rotation: f64,
    breaks: Option<&BreakMap>,
) -> Option<[f64; 2]> {
    let DimensionKind::Faces { direction, .. } = &dimension.kind else { return None };
    let points = anchor_points(resolved, frame, Turn::of(rotation), breaks)?;
    let &[a0, a1, b0, b1] = points.as_slice() else { return None };
    let extra = |side| {
        let (p, q, coords) = across_ends([a0, a1], [b0, b1], *direction, side)?;
        Some((coords.across(p) - coords.across(q)).abs() * 0.5)
    };
    Some([extra(-1.0)?, extra(1.0)?])
}

/// A line between two silhouettes or faces, each from one end to the other, at the ends on the side `offset`
/// is on, so a positive one clears what it measures. `Aligned` runs straight across them.
fn across(a: [Vec2; 2], b: [Vec2; 2], direction: LinearDirection, offset: f64, place: &TextPlace, text: Text) -> Option<Vec<Piece>> {
    let (p, q, coords) = across_ends(a, b, direction, side_of(offset))?;
    Some(vec![linear(p, q, coords, offset, place, text)])
}

/// The ends a line across two silhouettes or faces (each from one end to the other) runs between: on
/// `side` (1 or -1, [`side_of`]). With the line's coordinates. A cylinder's
/// tangent the view sees end-on is one point on paper, the tangent of its arc: the line is then
/// square to the other's, or runs between the two when both are points.
fn across_ends(a: [Vec2; 2], b: [Vec2; 2], direction: LinearDirection, side: f64) -> Option<(Vec2, Vec2, LineCoords)> {
    let ([a0, a1], [b0, b1]) = (a, b);
    let square = (a1 - a0).normalized().or_else(|| (b1 - b0).normalized()).map_or(b0 - a0, Vec2::perp);
    let coords = LineCoords::forward(direction, square)?;
    let end = |[p, q]: [Vec2; 2]| if (coords.across(p) >= coords.across(q)) == (side > 0.0) { p } else { q };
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
    let sweep = cross.abs().det_atan2(from_a.dot(from_b));
    // A place with no direction from the vertex (on it) gives none: the text goes as an unplaced one.
    let towards = at_of(place).and_then(|at| (at - vertex).normalized());
    let at = towards.map_or(DimText::Across(offset.abs()), |u| DimText::At(u * offset.abs()));
    Some(Piece { frame: DimFrame::Angular { vertex, d0, sweep }, at, reach: [None, None], swapped: cross < 0.0, text })
}

/// The angle at a pitch circle's centre between two of its radii (each from one end to the other):
/// the side the holes are on, as a cone's, or with `reflex` the rest of the turn round the centre,
/// from the other hole's ray on.
fn at_centre(a: [Vec2; 2], b: [Vec2; 2], reflex: bool, offset: f64, place: &TextPlace, text: Text) -> Option<Piece> {
    let piece = angular(a, b, circle_points::run_apart(a, b), offset, place, text)?;
    let DimFrame::Angular { vertex, d0, sweep } = piece.frame else { return Some(piece) };
    if !reflex {
        return Some(piece);
    }
    let ray = |radius: [Vec2; 2]| circle_points::ray_out(vertex, radius);
    let (from_a, from_b) = (ray(a)?, ray(b)?);
    // The holes' sweep starts on one ray and ends on the other: the reflex one starts where it ends.
    let start = if d0.dist(from_a) <= d0.dist(from_b) { from_b } else { from_a };
    Some(Piece { frame: DimFrame::Angular { vertex, d0: start, sweep: TAU - sweep }, ..piece })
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
        reach: [None, None],
        swapped: false,
        text,
    })
}

/// `at`, the place of a text with none of its own on a line or arc of `frame`, near or beyond the end
/// `along` names (#27222). Left and right are as the sheet shows the line once `turn` turns it: an
/// upright line's lower end is its left. An angle's left is its counter-clockwise end, as its arc is
/// seen from its vertex, which a turn keeps. Any other text keeps its place.
fn along_its_line(at: DimText, along: Option<TextAlong>, frame: &DimFrame, turn: Turn) -> DimText {
    let (DimText::Across(h), Some(along)) = (at, along) else { return at };
    let (left, beyond) = match along {
        TextAlong::NearLeft => (true, false),
        TextAlong::NearRight => (false, false),
        TextAlong::BeyondLeft => (true, true),
        TextAlong::BeyondRight => (false, true),
    };
    let left_end = match *frame {
        DimFrame::Linear { dir, .. } => {
            let sheet = turn.on(dir);
            if sheet.x > 1e-9 || (sheet.x.abs() <= 1e-9 && sheet.y > 0.0) { DimEnd::Low } else { DimEnd::High }
        }
        DimFrame::Angular { .. } => DimEnd::High,
        _ => return at,
    };
    let end = if left { left_end } else { left_end.other() };
    if beyond { DimText::Beyond(end, h) } else { DimText::Near(end, h) }
}

/// Point at the round itself, never at an extension of its circle (#33836). Keep a hit at an
/// end even if rounding gave it an extension. Otherwise try straight through the centre, then
/// the middle of the round. Return the printed stroke when it needs its own trimming.
fn point_at_round(frame: DimFrame, layout: &mut DimLayout, half: Vec2, line_mm: f64, drawn: &Drawn) -> Option<Vec<Vec2>> {
    let DimFrame::Radial { center, radius, arc: Some((start, sweep)), .. } = frame else { return None };
    let [(tip, dir)] = layout.arrows.as_mut_slice() else { return None };
    let arc = Seg2::Arc { center, radius, start, sweep };
    let hit = |p| {
        let nearest = arc.point_at(arc.closest_param(p));
        (nearest.dist(p) <= SAME_POINT_MM).then_some(nearest)
    };
    layout.lines.drain(..layout.extensions);
    layout.extensions = 0;
    if hit(*tip).is_some() {
        return None;
    }
    let opposite = sketch::line_meets_circle(center, *dir, center, radius).and_then(|[back, _]| hit(back));
    let target = opposite.unwrap_or_else(|| arc.mid());
    let rect = text_box(layout.text, layout.text_dir, half);
    let text = rect.into_iter().collect::<Aabb2>();
    let mut head = RoundHead::place(target, center, line_mm)?;
    let base = head.base;
    let mut end = layout.lines.first().and_then(|line| line.last()).copied().filter(|p| p.dist(center) > radius + SAME_POINT_MM);
    let mut bend = if radius < ARROW_LEN_MM { base } else { center };
    let clip = |path: &[Vec2], gap| cad_geom::vec_geom::polyline_outside_rect(path, rect, gap);
    let needs_break = |a, b| text.contains(a) || clip(&[a, b], 0.0).len() == 2;
    let gap = text.inflated(GAP_MM);
    // Count a base on the gap boundary only when clipping would leave no visible stroke.
    let at_gap = gap.distance_to(base) <= SAME_POINT_MM;
    // Move the tip if the head covers the text or the straight leader would double back.
    let move_tip = head.covers(&text)
        || match end {
            Some(p) => opposite.is_some() && p.dist(target) <= ARROW_LEN_MM,
            None => gap.contains(base) || (at_gap && bend.dist(base) <= SAME_POINT_MM),
        };
    // A small round turns at the base. Discard the old text end only if the new
    // segment crosses the label.
    let cut_off = if radius < ARROW_LEN_MM && end.is_some_and(|p| needs_break(p, base)) {
        end = None;
        at_gap
    } else {
        at_gap && needs_break(bend, base)
    };
    // If clipping would cut off the arrow, keep its tip and approach from outside.
    if move_tip || cut_off {
        let first = if move_tip { arc.point_at(arc.closest_param(layout.text)) } else { target };
        for at in [first, arc.mid()] {
            if let Some(([_, knee], _)) = cad_geom::circle_points::radial_through(center, at, ARROW_LEN_MM + GAP_MM)
                && let Some(outside) = RoundHead::place(at, knee, line_mm)
                && !outside.covers(&text)
            {
                head = outside;
                bend = knee;
                end = None;
                break;
            }
        }
    }
    let mut line = match end {
        Some(p) => vec![p, bend],
        None => clip(&[layout.text, bend], GAP_MM).pop().unwrap_or_else(|| vec![bend]),
    };
    // With text at the centre the radial leg can already cover the whole incoming stroke.
    if covers(&line, &[bend, head.tip], SAME_POINT_MM) {
        line = vec![bend];
    }
    let at_base = bend.dist(head.base) <= SAME_POINT_MM;
    let cut = !at_base && needs_break(bend, head.base);
    // A lone bend can still print a radial leg, unless it is the base itself.
    let missing = at_base && line.len() == 1;
    let blocked = matches!(line.as_slice(), &[from, _] if head.obstructs(from, bend, line_mm));
    // Even a straight leader with a visible shaft can touch a digit with an open arm.
    let visible = !move_tip && end.is_some_and(|p| p.dist(base) > line_mm * 0.5);
    if !cut && (missing || blocked || (visible && !head.caps_clear(None, &text, line_mm, drawn))) {
        let points = std::iter::once(arc.mid()).chain(opposite).chain([arc.start(), arc.end()]);
        // Prefer a short stroke to a turn through the label only when
        // replacing an obstructed line. A bare head needs a visible shaft.
        let clearance = 2.0 * line_mm;
        let keep_short = blocked && (head.covers(&text) || text.distance_to(head.base) <= GAP_MM + clearance);
        if let Some((next, approach)) = RoundHead::choose(center, points, rect, layout.text, &text, line_mm, keep_short, drawn) {
            head = next;
            bend = head.base;
            line = approach;
        } else if blocked
            && let Some(corner) = round_corner(rect, head.base, head.tip, clearance)
            && let Some(approach) = head.turn(rect, layout.text, corner, line_mm)
        {
            line = approach;
        }
    }
    // Keep a direct hit or its continuation through the centre. If a fallback
    // landed at a tangent point, try the middle, then bisect towards either end.
    // Only switch when the printed head clears the label without adding a turn.
    if !cut && head.tip != target && [arc.start(), arc.end()].contains(&head.tip) {
        let clear = text.inflated(line_mm);
        let inside = [0.5, 0.25, 0.75, 0.125, 0.875, 0.0625, 0.9375].into_iter().map(|t| arc.point_at(t));
        if let Some((next, approach)) = RoundHead::choose(center, inside, rect, layout.text, &clear, line_mm, false, drawn)
            && approach.len() <= line.len()
        {
            head = next;
            bend = head.base;
            line = approach;
        }
    }
    *tip = head.tip;
    *dir = Seg2::Line { a: bend, b: *tip }.start_tangent();
    // Inspection and attached marks need the full path to the tip. When the
    // radial leg crosses the text, print only the run that reaches the base.
    let stroke = if line.last().is_some_and(|p| p.dist(head.base) <= SAME_POINT_MM) {
        Some(line.clone())
    } else if cut {
        Some(clip(&[bend, head.base], GAP_MM).pop().unwrap_or_default())
    } else {
        None
    };
    line.push(*tip);
    layout.lines = vec![line];
    stroke
}

/// The same reference head sets the leader for every end style.
struct RoundHead {
    tip: Vec2,
    base: Vec2,
    back: [Vec2; 2],
}

impl RoundHead {
    fn place(tip: Vec2, from: Vec2, line_mm: f64) -> Option<Self> {
        let (items, base) = ARROW.place(tip, from, line_mm).ok()?;
        let [Item::Fill { region }] = items.as_slice() else { return None };
        let [_, back, _] = region.outer.segs.as_slice() else { return None };
        Some(Self { tip, base, back: [back.start(), back.end()] })
    }

    fn covers(&self, text: &Aabb2) -> bool {
        [self.tip, self.back[0], self.back[1]].into_iter().collect::<Aabb2>().meets(text)
    }

    fn axis(&self) -> Vec2 {
        Seg2::Line { a: self.base, b: self.tip }.start_tangent()
    }

    /// A stroke can enter the triangle from the front or touch either free end
    /// from behind. Two round caps of equal width need one width between their centres.
    fn obstructs(&self, from: Vec2, bend: Vec2, line_mm: f64) -> bool {
        let [left, right] = self.back;
        let crosses = sketch::runs_along(self.base, from, bend, self.tip, EPS)
            && sketch::width_across(bend, from, left) > EPS
            && sketch::width_across(bend, from, right) < -EPS;
        let line = Seg2::Line { a: from, b: bend };
        crosses || (sketch::width_across(bend, self.tip, from).abs() > EPS && self.back.iter().any(|&p| line.distance_to(p) <= line_mm + EPS))
    }

    /// Check the free ends of the open head and, when replacing the leader,
    /// its new start. All three print with round caps.
    fn caps_clear(&self, start: Option<Vec2>, text: &Aabb2, line_mm: f64, drawn: &Drawn) -> bool {
        let radius = line_mm * 0.5 + EPS;
        // Rounded glyphs can extend past the baseline. Within a pen width
        // use their outlines, falling back to the box for unset text.
        let near = if drawn.texts.is_empty() { radius } else { line_mm };
        start.into_iter().chain(self.back).all(|p| text.distance_to(p) > near || drawn.clears_text(p, radius))
    }

    /// At each point try both sides for a straight radius before accepting a turn.
    fn choose(
        center: Vec2,
        points: impl Iterator<Item = Vec2>,
        rect: [Vec2; 4],
        label: Vec2,
        text: &Aabb2,
        line_mm: f64,
        keep_short: bool,
        drawn: &Drawn,
    ) -> Option<(Self, Vec<Vec2>)> {
        let mut short = None;
        for at in points {
            let mut join = None;
            let ([_, outside], _) = cad_geom::circle_points::radial_through(center, at, ARROW_LEN_MM)?;
            for side in [center, outside] {
                let Some(head) = Self::place(at, side, line_mm) else { continue };
                if head.covers(text) {
                    continue;
                }
                let Some((start, straight)) = round_leader_start(rect, label, head.base, head.axis()) else { continue };
                let approach = if straight { Some(vec![start]) } else { head.turn(rect, label, vec![start, head.base], line_mm) };
                let Some(line) = approach else { continue };
                let Some(&from) = line.first() else { continue };
                // Keep a pen width of shaft behind the filled head on a replacement.
                if from.dist(head.base) + EPS < line_mm || !head.caps_clear(Some(from), text, line_mm, drawn) {
                    short.get_or_insert((head, line));
                } else if straight {
                    return Some((head, line));
                } else {
                    join.get_or_insert((head, line));
                }
            }
            if join.is_some() {
                return join;
            }
        }
        short.filter(|_| keep_short)
    }

    /// Move the turn back only if it closes an arm. Allow one width for
    /// the two pen radii and one for clearance, then clip at the new turn.
    fn turn(&self, rect: [Vec2; 4], label: Vec2, line: Vec<Vec2>, line_mm: f64) -> Option<Vec<Vec2>> {
        let [.., start, _] = line.as_slice() else { return None };
        if !self.obstructs(*start, self.base, line_mm) {
            return Some(line);
        }
        let clearance = 2.0 * line_mm;
        let ([_, knee], _) = cad_geom::circle_points::radial_through(self.tip, self.base, clearance)?;
        match round_leader_start(rect, label, knee, self.axis()) {
            Some((start, _)) => Some(vec![start, knee]),
            None => round_corner(rect, knee, self.tip, clearance),
        }
    }
}

/// Start on the radius if it reaches the label behind the head. Otherwise
/// allow one bend at the base, but never approach it through the head.
fn round_leader_start(rect: [Vec2; 4], label: Vec2, base: Vec2, axis: Vec2) -> Option<(Vec2, bool)> {
    let [a, b, c, d] = rect;
    let [past, _] = cad_geom::vec_geom::span_through(&[[a, b], [b, c], [c, d], [d, a]], base, axis)?;
    let straight = past.dist(base) > EPS;
    let in_front = |p| sketch::runs_along(base, p, Vec2::ZERO, axis, EPS);
    let anchor = if straight {
        past
    } else if in_front(label) {
        sketch::extent_along(&rect, axis)?.0
    } else {
        label
    };
    if in_front(anchor) {
        return None;
    }
    // Split a tight gap between white space and a visible length of line.
    let text = rect.into_iter().collect::<Aabb2>();
    let gap = GAP_MM.min(text.distance_to(base) * 0.5);
    let run = cad_geom::vec_geom::polyline_outside_rect(&[anchor, base], rect, gap).pop()?;
    Some((*run.first()?, straight))
}

/// When the entire label is in front of the turn, leave from its widest
/// side and turn halfway across to avoid doubling back at the head.
fn round_corner(rect: [Vec2; 4], turn: Vec2, tip: Vec2, clearance: f64) -> Option<Vec<Vec2>> {
    let across = |p| sketch::width_across(turn, tip, p);
    let anchor = rect.into_iter().max_by(|&a, &b| across(a).abs().total_cmp(&across(b).abs()))?;
    let side = across(anchor);
    let ([_, behind], _) = cad_geom::circle_points::radial_through(tip, turn, GAP_MM)?;
    let offset = (side.abs() * 0.5).max(GAP_MM).max(clearance);
    let (corner, _) = sketch::line_copy(behind, tip, side_of(side) * offset)?;
    let gap = GAP_MM.min(rect.into_iter().collect::<Aabb2>().distance_to(turn) * 0.5);
    cad_geom::vec_geom::polyline_outside_rect(&[anchor, corner, turn], rect, gap).pop()
}

/// A text's place on paper, when it has its own.
fn at_of(place: &TextPlace) -> Option<Vec2> {
    match place {
        TextPlace::At([x, y]) => Some(Vec2::new(*x, *y)),
        TextPlace::Centred => None,
    }
}

/// Ends `line` `back` short of the tip on its end, if it runs into one there: at a closed or filled
/// arrowhead's base or an open circle's rim, so no line shows inside the mark. A `back` of 0 (an open
/// arrowhead, an oblique stroke, a dot, none) leaves it whole. A line running on through a tip, to a
/// tail, stays whole, and so does an extension line that only starts where the arrow is, as its
/// offset is so small.
fn stop_at_base(line: &mut Vec<Vec2>, tip: Vec2, dir: Vec2, back: f64) {
    if back <= 0.0 {
        return;
    }
    let runs_in = |ends: &mut dyn Iterator<Item = &Vec2>| {
        let end = ends.next().is_some_and(|p| p.dist(tip) <= SAME_POINT_MM);
        end && ends.next().and_then(|p| (tip - *p).normalized()).is_some_and(|u| u.dot(dir) > 0.5)
    };
    if runs_in(&mut line.iter().rev()) {
        // An arc's points under the arrowhead go too.
        while line.last().is_some_and(|p| p.dist(tip) < back) {
            line.pop();
        }
        line.push(tip - dir * back);
    } else if runs_in(&mut line.iter()) {
        line.reverse();
        stop_at_base(line, tip, dir, back);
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
