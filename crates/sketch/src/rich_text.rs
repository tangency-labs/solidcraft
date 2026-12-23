//! Rich text (#19012; notes adopt it in #27221): paragraphs of runs, each run its content in its
//! own style, and one way to set it on paper ([`paper_rich_lines`]).
//!
//! - [`Rich<T>`] is generic over a run's content: a title block cell keeps `Rich<Part>` (text or a
//!   field, `solidcraft_geom::cell::Part`) and resolves it to `Rich<String>` before it is set.
//! - Saved with every default left out: an unstyled run saves as `{"content": …}` alone, a
//!   paragraph with no style of its own as `{"runs": […]}`, a colour as `"#rrggbb"`, a size in mm.
//! - A paragraph holds no line break: a break is the start of the next paragraph.
//! - Set on paper by the same rule as plain text ([`crate::paper_lines`]): a text whose paragraphs
//!   and runs carry no style is set by that rule itself, so every plain text is drawn exactly as
//!   before. Styled text is set a piece at a time, a piece being the longest stretch of a line in
//!   one style, each measured by the same rule and placed after the one before it.
//! - A line wraps between words as plain text does: words are the text between spaces, put back one
//!   space apart, and a word is never cut, even where its style changes inside it.
//! - A line reads as its text does with no styles: the pieces stand in the order the Unicode
//!   bidirectional algorithm gives the whole line, so a bold word in an Arabic line keeps its place,
//!   and each is shaped knowing the text beside it, so letters join across a change of style. A mark
//!   takes the style of the letter it sits on.
//! - A paragraph with an alignment of its own lines up in the text's box: as wide as its wrap, or as
//!   its widest line. A list in a right-to-left paragraph has its markers at the right.
//! - A numbered or lettered list goes on after a list inside it: 1, a, b, 2. Its text stands clear of
//!   its widest marker.
//! - Superscript and subscript are set smaller, raised or lowered from the baseline. Underline and
//!   strikethrough come back as strokes beside the runs ([`RichStroke`]).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde::{Deserialize, Serialize};
pub use solidcraft_geom::paper::Rgb;
use solidcraft_geom::paper::text::{Font, TextRun};

use crate::fonts::font_dirs;
use crate::line_breaks::{Line, break_lines};
use crate::model::{Result, SketchError};
use crate::paper_text::{MAX_PAPER_TEXT_CHARS, PaperLines, measure, measure_beside};
use crate::text::{Beside, LINE_SPACING_RANGE, TextAlign, TextStyle, check_height};

/// Most paragraphs one rich text holds.
pub const MAX_RICH_PARAGRAPHS: usize = 256;
/// Most runs one rich text holds, over all its paragraphs.
pub const MAX_RICH_RUNS: usize = 1024;
/// The deepest a paragraph is indented, in steps.
pub const MAX_INDENT: u8 = 8;
/// One indent step, in capital heights of the text.
const INDENT_CAPS: f64 = 2.0;
/// How far a list's text stands from where its markers start, in capital heights, and at least how far
/// past the widest of them: a list with wide markers ("10.") stands further in.
const HANG_CAPS: f64 = 1.5;
const MARKER_GAP_CAPS: f64 = 0.25;
/// A superscript's or subscript's size against its run's.
const SCRIPT_SCALE: f64 = 0.65;
/// How far a superscript's baseline is raised, in capital heights of its run.
const SUPER_RISE_CAPS: f64 = 0.45;
/// How far a subscript's baseline is lowered, in capital heights of its run.
const SUB_DROP_CAPS: f64 = 0.2;
/// An underline below the baseline, in capital heights of its piece.
const UNDERLINE_DROP_CAPS: f64 = 0.15;
/// A strikethrough above the baseline, in capital heights of its piece.
const STRIKE_RISE_CAPS: f64 = 0.45;
/// An underline's or strikethrough's width, in capital heights of its piece.
const STROKE_CAPS: f64 = 0.08;

/// Paragraphs of styled runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Rich<T> {
    pub paragraphs: Vec<Paragraph<T>>,
}

/// One paragraph: its runs, and how its lines stand.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paragraph<T> {
    pub runs: Vec<Run<T>>,
    /// Its lines' alignment; none: the text's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    #[serde(default, skip_serializing_if = "List::is_none")]
    pub list: List,
    /// Indent steps from the text's start, up to [`MAX_INDENT`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub indent: u8,
    /// The distance between its lines as a multiple of the text's own.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub line_spacing: f64,
}

/// A list a paragraph belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum List {
    #[default]
    None,
    /// Each paragraph starts with a bullet.
    Bullet,
    /// Each paragraph starts with its number, counted over the paragraphs before it that number at
    /// the same indent with nothing else between.
    Number,
    /// Each paragraph starts with its letter (a., b., … z., aa., ab.), counted as a number is.
    Letter,
}

impl List {
    fn is_none(&self) -> bool {
        *self == List::None
    }
}

/// Content in one style.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run<T> {
    pub content: T,
    #[serde(default, skip_serializing_if = "RunStyle::is_plain")]
    pub style: RunStyle,
}

/// How a run is set. Bold and italic add to the text's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunStyle {
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub strike: bool,
    #[serde(default, skip_serializing_if = "Baseline::is_normal")]
    pub baseline: Baseline,
    /// Its colour; none: the text's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<Rgb>,
    /// Its capital height (mm); none: the text's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_mm: Option<f64>,
}

impl RunStyle {
    /// Nothing but the defaults.
    pub fn is_plain(&self) -> bool {
        *self == RunStyle::default()
    }
}

/// Where a run sits against the line's baseline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Baseline {
    #[default]
    Normal,
    /// Smaller and raised.
    Super,
    /// Smaller and lowered.
    Sub,
}

impl Baseline {
    fn is_normal(&self) -> bool {
        *self == Baseline::Normal
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

fn one() -> f64 {
    1.0
}

fn is_one(x: &f64) -> bool {
    *x == 1.0
}

impl<T> Rich<T> {
    /// Checks what any rich text must hold, whatever its content: at most [`MAX_RICH_PARAGRAPHS`]
    /// paragraphs and [`MAX_RICH_RUNS`] runs, indents of at most [`MAX_INDENT`], line spacings in the
    /// range plain text takes, and sizes plain text could be set at.
    pub fn check_shape(&self) -> Result<()> {
        if self.paragraphs.len() > MAX_RICH_PARAGRAPHS {
            return Err(SketchError::Invalid(format!("a rich text holds at most {MAX_RICH_PARAGRAPHS} paragraphs")));
        }
        if self.paragraphs.iter().map(|p| p.runs.len()).sum::<usize>() > MAX_RICH_RUNS {
            return Err(SketchError::Invalid(format!("a rich text holds at most {MAX_RICH_RUNS} runs")));
        }
        for paragraph in &self.paragraphs {
            if paragraph.indent > MAX_INDENT {
                return Err(SketchError::Invalid(format!("a paragraph is indented at most {MAX_INDENT} steps")));
            }
            let (low, high) = LINE_SPACING_RANGE;
            if !(paragraph.line_spacing.is_finite() && (low..=high).contains(&paragraph.line_spacing)) {
                return Err(SketchError::Invalid(format!("a paragraph's line spacing must be between {low} and {high} times the text's")));
            }
            for run in &paragraph.runs {
                if let Some(size) = run.style.size_mm {
                    check_height(size).map_err(|_| SketchError::Invalid("a run's size must be a positive length".into()))?;
                }
            }
        }
        Ok(())
    }

    /// The same paragraphs and styles, each run's content turned by `f`.
    pub fn try_map<U, E>(&self, mut f: impl FnMut(&T) -> std::result::Result<U, E>) -> std::result::Result<Rich<U>, E> {
        let paragraphs = self
            .paragraphs
            .iter()
            .map(|p| {
                let runs = p.runs.iter().map(|r| Ok(Run { content: f(&r.content)?, style: r.style })).collect::<std::result::Result<_, E>>()?;
                Ok(Paragraph { runs, align: p.align, list: p.list, indent: p.indent, line_spacing: p.line_spacing })
            })
            .collect::<std::result::Result<_, E>>()?;
        Ok(Rich { paragraphs })
    }

    /// No paragraph and no run carries a style of its own.
    pub fn is_unstyled(&self) -> bool {
        self.paragraphs
            .iter()
            .all(|p| p.align.is_none() && p.list == List::None && p.indent == 0 && p.line_spacing == 1.0 && p.runs.iter().all(|r| r.style.is_plain()))
    }
}

impl Rich<String> {
    /// How many characters it says, its paragraphs' line breaks not counted.
    pub fn char_count(&self) -> usize {
        self.paragraphs.iter().flat_map(|p| &p.runs).map(|r| r.content.chars().count()).sum()
    }

    /// Its first `kept` characters with their styles, then `end` in the style of the last of them; the
    /// paragraphs past them are left out.
    pub fn cut(&self, kept: usize, end: &str) -> Rich<String> {
        let mut out = Rich { paragraphs: Vec::new() };
        let mut left = kept;
        for paragraph in &self.paragraphs {
            let mut runs = Vec::new();
            for run in &paragraph.runs {
                let here = run.content.chars().count();
                runs.push(Run { content: run.content.chars().take(left).collect(), style: run.style });
                left = left.saturating_sub(here);
                if left == 0 {
                    break;
                }
            }
            out.paragraphs.push(Paragraph { runs, ..paragraph.clone() });
            if left == 0 {
                break;
            }
        }
        if let Some(last) = out.paragraphs.last_mut().and_then(|p| p.runs.last_mut()) {
            last.content.push_str(end);
        }
        out
    }

    /// It with every size of its own `scale` times as big, for a text set smaller as a whole.
    pub fn scaled(&self, scale: f64) -> Rich<String> {
        let mut out = self.clone();
        for run in out.paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
            run.style.size_mm = run.style.size_mm.map(|size| size * scale);
        }
        out
    }
}

impl Rich<String> {
    /// `text` with no style: a paragraph a line, each one run (an empty line, none).
    pub fn plain(text: &str) -> Rich<String> {
        let paragraph = |line: &str| Paragraph {
            runs: (!line.is_empty()).then(|| Run { content: line.to_string(), style: RunStyle::default() }).into_iter().collect(),
            align: None,
            list: List::None,
            indent: 0,
            line_spacing: 1.0,
        };
        Rich { paragraphs: text.split('\n').map(paragraph).collect() }
    }

    /// The text without its styles: the paragraphs a line apart.
    pub fn text(&self) -> String {
        self.paragraphs.iter().map(|p| p.runs.iter().map(|r| r.content.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    /// [`Self::check_shape`], and no run holds a line break (a paragraph is a line's text) and the
    /// whole text holds at most [`MAX_PAPER_TEXT_CHARS`] characters.
    pub fn check(&self) -> Result<()> {
        self.check_shape()?;
        if self.paragraphs.iter().flat_map(|p| &p.runs).any(|r| r.content.contains('\n')) {
            return Err(SketchError::Invalid("a run holds no line break: a break starts the next paragraph".into()));
        }
        if self.text().chars().count() > MAX_PAPER_TEXT_CHARS {
            return Err(SketchError::Invalid(format!("a text on paper is at most {MAX_PAPER_TEXT_CHARS} characters")));
        }
        Ok(())
    }
}

/// An underline or a strikethrough, before the text is placed: from and to as (along, down) from
/// the first line's start (mm), with its width (mm) and its run's colour.
#[derive(Clone, Debug, PartialEq)]
struct Stroke {
    from: (f64, f64),
    to: (f64, f64),
    width: f64,
    colour: Option<Rgb>,
}

/// An underline or a strikethrough on paper: a straight stroke from `a` to `b` (sheet mm), `width`
/// mm wide, in its run's colour (none: the text's own).
#[derive(Clone, Debug, PartialEq)]
pub struct RichStroke {
    pub a: Vec2,
    pub b: Vec2,
    pub width: f64,
    pub colour: Option<Rgb>,
}

/// A rich text set on paper: its runs, each in its colour ([`TextRun::ink`]), the fonts they use
/// (each once, in order of id, holding the glyphs its runs place), and its strokes.
#[derive(Clone, Debug, PartialEq)]
pub struct RichSet {
    pub runs: Vec<TextRun>,
    pub fonts: Vec<Font>,
    pub strokes: Vec<RichStroke>,
}

/// A rich text measured for paper, so [`PaperRichLines::set`] only places it.
#[derive(Clone, Debug)]
pub struct PaperRichLines {
    /// Each line's text (without a list's marker) and its width with the marker and indent (mm), top
    /// to bottom.
    pub lines: Vec<(String, f64)>,
    /// The left and right of the box its paragraphs line up in, along from the anchor (mm), when one
    /// has an alignment that isn't the text's own; else its lines say where it reaches.
    pub span: Option<(f64, f64)>,
    /// How far the first line's capitals reach above its baseline (mm).
    pub first_cap: f64,
    /// From the first line's baseline down to the last one's (mm).
    pub drop: f64,
    shape: Shape,
}

#[derive(Clone, Debug)]
enum Shape {
    /// No style anywhere: set as plain text is.
    Plain(PaperLines),
    Styled {
        runs: Vec<((f64, f64), TextRun)>,
        fonts: Vec<Font>,
        strokes: Vec<Stroke>,
    },
}

impl PaperRichLines {
    /// The text on paper, the first line's baseline starting at `at` (sheet mm) and turned `angle`
    /// radians about it; None when it sets no glyph and draws no stroke.
    pub fn set(&self, at: Vec2, angle: f64) -> Result<Option<RichSet>> {
        if !(angle.is_finite() && at.is_finite()) {
            return Err(SketchError::Invalid("the text's place and angle must be finite".into()));
        }
        match &self.shape {
            Shape::Plain(lines) => Ok(lines.set(at, angle)?.map(|(runs, fonts)| RichSet { runs, fonts, strokes: Vec::new() })),
            Shape::Styled { runs, fonts, strokes } => {
                if runs.is_empty() && strokes.is_empty() {
                    return Ok(None);
                }
                let (sin, cos) = angle.det_sin_cos();
                let place = |(along, down): (f64, f64)| at + Vec2::new(along * cos + down * sin, along * sin - down * cos);
                Ok(Some(RichSet {
                    runs: runs.iter().map(|(start, run)| TextRun { origin: place(*start), angle, ..run.clone() }).collect(),
                    fonts: fonts.clone(),
                    strokes: strokes.iter().map(|s| RichStroke { a: place(s.from), b: place(s.to), width: s.width, colour: s.colour }).collect(),
                }))
            }
        }
    }
}

/// `rich` measured for paper in the font `family` (None or empty: the built-in font), in the
/// drawing's `language`, at a capital height of `height` mm, in `base` (the text's own style: its
/// alignment, spacing, bold and italic), each paragraph wrapped to `wrap` mm as plain text is
/// ([`crate::paper_lines`]). Fonts to fall back to are searched for here.
pub fn paper_rich_lines(
    rich: &Rich<String>,
    family: Option<&str>,
    language: &str,
    height: f64,
    wrap: Option<f64>,
    base: &TextStyle,
) -> Result<PaperRichLines> {
    paper_rich_lines_in(&font_dirs(), rich, family, language, height, wrap, base)
}

/// [`paper_rich_lines`] with the fonts installed in `dirs`.
pub fn paper_rich_lines_in(
    dirs: &[PathBuf],
    rich: &Rich<String>,
    family: Option<&str>,
    language: &str,
    height: f64,
    wrap: Option<f64>,
    base: &TextStyle,
) -> Result<PaperRichLines> {
    lay(dirs, rich, family, language, height, wrap, None, base, true)
}

/// [`paper_rich_lines_in`] for the window's thread: it refuses with [`SketchError::FontPending`]
/// until the search for fonts to fall back to has answered, as [`crate::paper_lines_now`] does.
pub fn paper_rich_lines_now(
    dirs: &[PathBuf],
    rich: &Rich<String>,
    family: Option<&str>,
    language: &str,
    height: f64,
    wrap: Option<f64>,
    base: &TextStyle,
) -> Result<PaperRichLines> {
    lay(dirs, rich, family, language, height, wrap, None, base, false)
}

/// A piece measured alone: its lines (one), runs and fonts, and its pitch.
type Measured = PaperLines;

#[allow(clippy::too_many_arguments)]
pub(crate) fn lay(
    dirs: &[PathBuf],
    rich: &Rich<String>,
    family: Option<&str>,
    language: &str,
    height: f64,
    wrap: Option<f64>,
    box_mm: Option<f64>,
    base: &TextStyle,
    wait: bool,
) -> Result<PaperRichLines> {
    rich.check()?;
    check_height(height)?;
    if wrap.is_some_and(|w| !w.is_finite()) {
        return Err(SketchError::Invalid("a width to wrap text to must be finite".into()));
    }
    if rich.is_unstyled() {
        let lines = measure(dirs, &rich.text(), family, language, height, wrap, base, wait)?;
        let drop = lines.lines.len().saturating_sub(1) as f64 * lines.pitch;
        return Ok(PaperRichLines { lines: lines.lines.clone(), span: None, first_cap: height, drop, shape: Shape::Plain(lines) });
    }
    // The language its Chinese characters are in is the whole text's, not a line's or a piece's.
    let whole = rich.text();
    let mut pieces: HashMap<(String, StyleKey, Beside), Measured> = HashMap::new();
    let mut measure_piece = |text: &str, style: &RunStyle, beside: Beside| -> Result<Measured> {
        let key = (text.to_string(), StyleKey::of(style), beside);
        if let Some(found) = pieces.get(&key) {
            return Ok(found.clone());
        }
        let size = run_size(style, height);
        let piece_style = TextStyle {
            bold: base.bold || style.bold,
            italic: base.italic || style.italic,
            align: TextAlign::Left,
            path: None,
            reverse: false,
            ..base.clone()
        };
        let measured = measure_beside(dirs, text, family, language, size, None, &piece_style, wait, &key.2, Some(&whole)).map_err(|e| match e {
            SketchError::Invalid(why) => SketchError::Invalid(format!("“{text}”: {why}")),
            other => other,
        })?;
        pieces.insert(key, measured.clone());
        Ok(measured)
    };
    let width_of = |m: &Measured| m.lines.first().map_or(0.0, |(_, w)| *w);
    let mut rows: Vec<Row> = Vec::new();
    let mut down: Option<f64> = None;
    let plain_style = RunStyle::default();
    // Each paragraph's marker, and the room each list's markers take: the widest of them decides.
    let mut markers: Vec<Option<(usize, Measured)>> = Vec::new();
    let mut rooms: HashMap<usize, f64> = HashMap::new();
    for (paragraph, place) in rich.paragraphs.iter().zip(numbered(&rich.paragraphs)) {
        let marker = match (paragraph.list, place) {
            (List::None, _) | (_, None) => None,
            (List::Bullet, Some((_, list))) => Some(("\u{2022}".to_string(), list)),
            (List::Number, Some((number, list))) => Some((format!("{number}."), list)),
            (List::Letter, Some((number, list))) => Some((format!("{}.", letters(number)), list)),
        };
        markers.push(match marker {
            None => None,
            Some((marker, list)) => {
                let measured = measure_piece(&marker, &plain_style, Beside::default())?;
                let room = rooms.entry(list).or_insert(HANG_CAPS * height);
                *room = room.max(width_of(&measured) + MARKER_GAP_CAPS * height);
                Some((list, measured))
            }
        });
    }
    for (paragraph, marker) in rich.paragraphs.iter().zip(&markers) {
        // The style of each byte of the paragraph's text.
        let text: String = paragraph.runs.iter().map(|r| r.content.as_str()).collect();
        let styles: Vec<&RunStyle> = paragraph.runs.iter().flat_map(|r| std::iter::repeat_n(&r.style, r.content.len())).collect();
        let rtl = reads_right_to_left(&text);
        // A right-to-left list with no alignment of its own lines up at its markers, on the right.
        let align = match paragraph.align {
            Some(own) => own,
            None if rtl && paragraph.list != List::None && base.align == TextAlign::Left => TextAlign::Right,
            None => base.align,
        };
        let lead = f64::from(paragraph.indent) * INDENT_CAPS * height;
        let room = marker.as_ref().and_then(|(list, _)| rooms.get(list)).copied().unwrap_or(0.0);
        let text_start = lead + room;
        // The pieces of a line from its left to its right, measured: each the longest stretch of it in
        // one style and one direction.
        let mut line_pieces = |line: &Line| -> Result<Vec<(RunStyle, Measured)>> {
            let style_at = |i: usize| line.source.get(i).and_then(|s| styles.get(*s)).copied().unwrap_or(&plain_style);
            let mut stretches: Vec<(std::ops::Range<usize>, RunStyle)> = Vec::new();
            let mut before = None;
            for (i, ch) in line.text.char_indices() {
                let end = i + ch.len_utf8();
                match stretches.last_mut() {
                    Some((range, style)) if one_letter(before, ch) || *style == *style_at(i) => range.end = end,
                    _ => stretches.push((i..end, *style_at(i))),
                }
                before = Some(ch);
            }
            if let [(_, style)] = stretches.as_slice() {
                return Ok(vec![(*style, measure_piece(&line.text, style, Beside::default())?)]);
            }
            let mut out = Vec::new();
            for (run, rtl) in in_display_order(&line.text) {
                let within = |(range, style): &(std::ops::Range<usize>, RunStyle)| {
                    let (start, end) = (range.start.max(run.start), range.end.min(run.end));
                    (start < end).then_some((start..end, *style))
                };
                let mut here: Vec<(std::ops::Range<usize>, RunStyle)> = stretches.iter().filter_map(within).collect();
                if rtl {
                    here.reverse();
                }
                for (range, style) in here {
                    let part = |range: std::ops::Range<usize>| {
                        line.text.get(range).ok_or_else(|| SketchError::Invalid("a piece is outside its line".into()))
                    };
                    let beside = Beside { before: part(0..range.start)?.into(), after: part(range.end..line.text.len())?.into(), rtl: Some(rtl) };
                    out.push((style, measure_piece(part(range)?, &style, beside)?));
                }
            }
            Ok(out)
        };
        let line_width = |pieces: &[(RunStyle, Measured)]| pieces.iter().map(|(_, m)| width_of(m)).sum::<f64>();
        // The paragraph's lines, as plain text breaks them.
        let lines: Vec<(Line, Vec<(RunStyle, Measured)>)> = match wrap {
            None => {
                let line = Line { text: text.clone(), source: (0..text.len()).collect() };
                let pieces = line_pieces(&line)?;
                vec![(line, pieces)]
            }
            Some(wrap) => break_lines(&text, base.breaks, wrap - text_start, |line| {
                let pieces = line_pieces(line)?;
                let width = line_width(&pieces);
                Ok((pieces, width))
            })?,
        };
        for (row, (line, pieces)) in lines.iter().enumerate() {
            // An empty line still takes the text's own pitch.
            let own_pitch = measure_piece("", &plain_style, Beside::default())?.pitch;
            let pitch = pieces.iter().map(|(_, m)| m.pitch).fold(own_pitch, f64::max) * paragraph.line_spacing;
            let here = match down {
                None => 0.0,
                Some(above) => above + pitch,
            };
            down = Some(here);
            let width = line_width(pieces);
            let marker = marker.as_ref().filter(|_| row == 0).map(|(_, marker)| marker.clone());
            rows.push(Row {
                text: line.text.clone(),
                width: text_start + width,
                lead,
                text_start,
                rtl,
                align,
                down: here,
                marker,
                pieces: pieces.clone(),
            });
        }
    }
    // The box the paragraphs line up in, from its left: as wide as the wrap, or as the widest line.
    let widest = rows.iter().map(|row| row.width).fold(0.0, f64::max);
    let box_width = box_mm.or(wrap).map_or(widest, |width| width.max(widest));
    let left = base.align.start(box_width);
    let mut runs: Vec<((f64, f64), TextRun)> = Vec::new();
    let mut strokes = Vec::new();
    let mut fonts: BTreeMap<[u8; 32], Font> = BTreeMap::new();
    for row in &rows {
        let start = match row.align {
            TextAlign::Left => left,
            TextAlign::Center => left + (box_width - row.width) / 2.0,
            TextAlign::Right => left + (box_width - row.width),
        };
        if let Some(marker) = &row.marker {
            // Beside its text on the side the paragraph starts at.
            let at = if row.rtl { start + row.width - row.lead - width_of(marker) } else { start + row.lead };
            place(marker, (at, row.down), None, &mut runs, &mut fonts);
        }
        let mut along = if row.rtl { start } else { start + row.text_start };
        for (style, measured) in &row.pieces {
            let size = run_size(style, height);
            let piece_down = row.down + shift_of(style, height);
            place(measured, (along, piece_down), style.colour, &mut runs, &mut fonts);
            let piece_width = width_of(measured);
            for (on, rise) in [(style.underline, -UNDERLINE_DROP_CAPS), (style.strike, STRIKE_RISE_CAPS)] {
                if on && piece_width > 0.0 {
                    let y = piece_down - rise * size;
                    strokes.push(Stroke { from: (along, y), to: (along + piece_width, y), width: STROKE_CAPS * size, colour: style.colour });
                }
            }
            along += piece_width;
        }
    }
    let caps = |row: &Row| row.pieces.iter().map(|(style, _)| run_size(style, height) - shift_of(style, height)).fold(0.0, f64::max);
    let first_cap = rows.first().map(caps).filter(|cap| *cap > 0.0).unwrap_or(height);
    let drop = rows.last().map_or(0.0, |row| row.down);
    let span = rows.iter().any(|row| row.align != base.align).then_some((left, left + box_width));
    let lines = rows.into_iter().map(|row| (row.text, row.width)).collect();
    Ok(PaperRichLines { lines, span, first_cap, drop, shape: Shape::Styled { runs, fonts: fonts.into_values().collect(), strokes } })
}

/// One line of a styled text, measured and not yet placed.
struct Row {
    text: String,
    /// With its marker's room and its indent (mm).
    width: f64,
    /// Its indent, and where its text starts past the indent and the marker's room (mm).
    lead: f64,
    text_start: f64,
    rtl: bool,
    align: TextAlign,
    /// Its baseline, down from the first line's (mm).
    down: f64,
    marker: Option<Measured>,
    pieces: Vec<(RunStyle, Measured)>,
}

/// Whether a paragraph saying `text` reads right to left: by its first letter, as plain text does.
fn reads_right_to_left(text: &str) -> bool {
    use unicode_bidi::BidiClass::{AL, L, R};
    text.chars().map(unicode_bidi::bidi_class).find(|class| matches!(class, L | R | AL)).is_some_and(|class| class != L)
}

/// The stretches of `line` in one direction, from its left to its right as it reads on paper, each with
/// whether it reads right to left: the order plain text sets them in.
fn in_display_order(line: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    let info = unicode_bidi::BidiInfo::new(line, None);
    let runs = info.paragraphs.iter().flat_map(|paragraph| {
        let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
        runs.into_iter().map(move |run| (run.clone(), levels.get(run.start).is_some_and(|level| level.is_rtl())))
    });
    runs.collect()
}

/// Whether `ch`, after `before`, is part of the same letter on paper: a mark or a vowel sign on it, a
/// joiner, or the consonant a virama binds to the one before it (क्ष). Such a letter is in one style.
pub(crate) fn one_letter(before: Option<char>, ch: char) -> bool {
    use unicode_general_category::GeneralCategory::{EnclosingMark, NonspacingMark, SpacingMark};
    let joiner = |ch: char| matches!(ch, '\u{200c}' | '\u{200d}');
    // The viramas of Devanagari, Bengali, Gurmukhi, Gujarati, Oriya, Telugu, Kannada and Malayalam.
    let virama = |ch: char| matches!(u32::from(ch), 0x094d | 0x09cd | 0x0a4d | 0x0acd | 0x0b4d | 0x0c4d | 0x0ccd | 0x0d4d);
    let mark = matches!(unicode_general_category::get_general_category(ch), EnclosingMark | NonspacingMark | SpacingMark);
    before.is_some_and(|before| mark || joiner(ch) || ((virama(before) || before == '\u{200d}') && ch.is_alphabetic()))
}

/// A run's capital height: its own or the text's, smaller for a superscript or subscript.
fn run_size(style: &RunStyle, height: f64) -> f64 {
    let size = style.size_mm.unwrap_or(height);
    if style.baseline == Baseline::Normal { size } else { size * SCRIPT_SCALE }
}

/// How far below its line's baseline a run stands (mm): above it, less than 0, for a superscript.
fn shift_of(style: &RunStyle, height: f64) -> f64 {
    let normal = style.size_mm.unwrap_or(height);
    match style.baseline {
        Baseline::Normal => 0.0,
        Baseline::Super => -SUPER_RISE_CAPS * normal,
        Baseline::Sub => SUB_DROP_CAPS * normal,
    }
}

/// Puts a measured piece's runs at `start` (along, down from the first line's start), in `colour`,
/// and its fonts' glyphs among `fonts`.
fn place(measured: &Measured, start: (f64, f64), colour: Option<Rgb>, runs: &mut Vec<((f64, f64), TextRun)>, fonts: &mut BTreeMap<[u8; 32], Font>) {
    for ((along, down), run) in &measured.runs {
        runs.push(((start.0 + along, start.1 + down), TextRun { ink: colour, ..run.clone() }));
    }
    for font in &measured.fonts {
        match fonts.get_mut(&font.id) {
            Some(kept) => kept.glyphs.extend(font.glyphs.iter().map(|(id, glyph)| (*id, glyph.clone()))),
            None => {
                fonts.insert(font.id, font.clone());
            }
        }
    }
}

/// A run style as a key: its sizes by their bits.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StyleKey {
    flags: [bool; 4],
    baseline: Baseline,
    colour: Option<Rgb>,
    size: Option<u64>,
}

impl StyleKey {
    fn of(style: &RunStyle) -> StyleKey {
        StyleKey {
            flags: [style.bold, style.italic, style.underline, style.strike],
            baseline: style.baseline,
            colour: style.colour,
            size: style.size_mm.map(f64::to_bits),
        }
    }
}

/// Each paragraph's place in its list: its number from 1 and which list it is in, counted from 0; None
/// for a paragraph in no list. A list goes on past the paragraphs indented deeper than it, a list inside
/// it included. It ends at a paragraph as deep or less deep that is not an item of it.
fn numbered<T>(paragraphs: &[Paragraph<T>]) -> Vec<Option<(usize, usize)>> {
    // The lists still going on, the least indented first: indent, kind, items so far, which list.
    let mut open: Vec<(u8, List, usize, usize)> = Vec::new();
    let mut lists = 0;
    let place = |paragraph: &Paragraph<T>| {
        open.retain(|(indent, list, ..)| *indent < paragraph.indent || (*indent == paragraph.indent && *list == paragraph.list));
        if paragraph.list == List::None {
            return None;
        }
        if let Some((_, _, items, list)) = open.last_mut().filter(|(indent, ..)| *indent == paragraph.indent) {
            *items += 1;
            return Some((*items, *list));
        }
        open.push((paragraph.indent, paragraph.list, 1, lists));
        lists += 1;
        Some((1, lists - 1))
    };
    paragraphs.iter().map(place).collect()
}

/// The letters list item `number` (from 1) is marked with: a to z, then aa, ab and on, as columns are
/// lettered.
fn letters(number: usize) -> String {
    let mut out = Vec::new();
    let mut n = number;
    while n > 0 {
        n -= 1;
        out.push(char::from(b'a' + (n % 26) as u8));
        n /= 26;
    }
    out.iter().rev().collect()
}

#[cfg(test)]
#[path = "rich_text_tests.rs"]
mod tests;
