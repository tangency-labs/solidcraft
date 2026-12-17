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
//! - Pieces stand in reading order, left to right. A right-to-left word inside one piece is set in
//!   display order, as plain text is; pieces of different styles are not reordered between them.
//! - Superscript and subscript are set smaller, raised or lowered from the baseline. Underline and
//!   strikethrough come back as strokes beside the runs ([`RichStroke`]).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use solidcraft_geom::paper::text::{Font, TextRun};

use crate::fonts::font_dirs;
use crate::model::{Result, SketchError};
use crate::paper_text::{MAX_PAPER_TEXT_CHARS, PaperLines, measure};
use crate::text::{LINE_SPACING_RANGE, TextAlign, TextStyle, check_height};

/// Most paragraphs one rich text holds.
pub const MAX_RICH_PARAGRAPHS: usize = 256;
/// Most runs one rich text holds, over all its paragraphs.
pub const MAX_RICH_RUNS: usize = 1024;
/// The deepest a paragraph is indented, in steps.
pub const MAX_INDENT: u8 = 8;
/// One indent step, in capital heights of the text.
const INDENT_CAPS: f64 = 2.0;
/// How far a list's text stands from its marker, in capital heights.
const HANG_CAPS: f64 = 1.5;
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

/// A colour, saved as `"#rrggbb"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub [u8; 3]);

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let [r, g, b] = self.0;
        serializer.serialize_str(&format!("#{r:02x}{g:02x}{b:02x}"))
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Rgb::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("a colour is \"#rrggbb\", not {text:?}")))
    }
}

impl Rgb {
    /// `"#rrggbb"`, six hex digits.
    pub fn parse(text: &str) -> Option<Rgb> {
        let hex = text.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |at: usize| hex.get(at..at + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok());
        Some(Rgb([byte(0)?, byte(2)?, byte(4)?]))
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

/// A rich text set on paper: its runs, each with its colour (none: the text's own), the fonts they
/// use (each once, in order of id, holding the glyphs its runs place), and its strokes.
#[derive(Clone, Debug, PartialEq)]
pub struct RichSet {
    pub runs: Vec<TextRun>,
    pub colours: Vec<Option<Rgb>>,
    pub fonts: Vec<Font>,
    pub strokes: Vec<RichStroke>,
}

/// A rich text measured for paper, so [`PaperRichLines::set`] only places it.
#[derive(Clone, Debug)]
pub struct PaperRichLines {
    /// Each line's text (without a list's marker) and its width with the marker and indent (mm), top
    /// to bottom.
    pub lines: Vec<(String, f64)>,
    shape: Shape,
}

#[derive(Clone, Debug)]
enum Shape {
    /// No style anywhere: set as plain text is.
    Plain(PaperLines),
    Styled {
        runs: Vec<((f64, f64), TextRun, Option<Rgb>)>,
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
            Shape::Plain(lines) => {
                Ok(lines.set(at, angle)?.map(|(runs, fonts)| RichSet { colours: vec![None; runs.len()], runs, fonts, strokes: Vec::new() }))
            }
            Shape::Styled { runs, fonts, strokes } => {
                if runs.is_empty() && strokes.is_empty() {
                    return Ok(None);
                }
                let (sin, cos) = angle.det_sin_cos();
                let place = |(along, down): (f64, f64)| at + Vec2::new(along * cos + down * sin, along * sin - down * cos);
                Ok(Some(RichSet {
                    runs: runs.iter().map(|(start, run, _)| TextRun { origin: place(*start), angle, ..run.clone() }).collect(),
                    colours: runs.iter().map(|(_, _, colour)| *colour).collect(),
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
    lay(dirs, rich, family, language, height, wrap, base, true)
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
    lay(dirs, rich, family, language, height, wrap, base, false)
}

/// One line of a paragraph before it is set: its text, and each of its bytes' place in the
/// paragraph (a space put back between two words takes the place of the first space after the first).
struct Line {
    text: String,
    source: Vec<usize>,
}

/// A piece measured alone: its lines (one), runs and fonts, and its pitch.
type Measured = PaperLines;

#[allow(clippy::too_many_arguments)]
fn lay(
    dirs: &[PathBuf],
    rich: &Rich<String>,
    family: Option<&str>,
    language: &str,
    height: f64,
    wrap: Option<f64>,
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
        return Ok(PaperRichLines { lines: lines.lines.clone(), shape: Shape::Plain(lines) });
    }
    let mut pieces: HashMap<(String, StyleKey), Measured> = HashMap::new();
    let mut measure_piece = |text: &str, style: &RunStyle| -> Result<Measured> {
        let key = (text.to_string(), StyleKey::of(style));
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
        let measured = measure(dirs, text, family, language, size, None, &piece_style, wait).map_err(|e| match e {
            SketchError::Invalid(why) => SketchError::Invalid(format!("“{text}”: {why}")),
            other => other,
        })?;
        pieces.insert(key, measured.clone());
        Ok(measured)
    };
    let width_of = |m: &Measured| m.lines.first().map_or(0.0, |(_, w)| *w);
    let mut out_lines = Vec::new();
    let mut runs: Vec<((f64, f64), TextRun, Option<Rgb>)> = Vec::new();
    let mut strokes = Vec::new();
    let mut fonts: BTreeMap<[u8; 32], Font> = BTreeMap::new();
    let mut down: Option<f64> = None;
    let mut number = 0usize;
    let mut previous: Option<(List, u8)> = None;
    let plain_style = RunStyle::default();
    for paragraph in &rich.paragraphs {
        // The style of each byte of the paragraph's text.
        let text: String = paragraph.runs.iter().map(|r| r.content.as_str()).collect();
        let styles: Vec<&RunStyle> = paragraph.runs.iter().flat_map(|r| std::iter::repeat_n(&r.style, r.content.len())).collect();
        let align = paragraph.align.unwrap_or(base.align);
        number = match (paragraph.list, previous) {
            (List::Number | List::Letter, Some((list, indent))) if list == paragraph.list && indent == paragraph.indent => number + 1,
            (List::Number | List::Letter, _) => 1,
            _ => 0,
        };
        previous = Some((paragraph.list, paragraph.indent));
        let lead = f64::from(paragraph.indent) * INDENT_CAPS * height;
        let text_start = lead + if paragraph.list == List::None { 0.0 } else { HANG_CAPS * height };
        let marker = match paragraph.list {
            List::None => None,
            List::Bullet => Some("\u{2022}".to_string()),
            List::Number => Some(format!("{number}.")),
            List::Letter => Some(format!("{}.", letters(number))),
        };
        // The pieces of a line: each longest stretch of it in one style, measured.
        let mut line_pieces = |line: &Line| -> Result<Vec<(RunStyle, Measured)>> {
            let mut out: Vec<(RunStyle, Measured)> = Vec::new();
            let mut start = 0;
            let style_at = |i: usize| line.source.get(i).and_then(|s| styles.get(*s)).copied().unwrap_or(&plain_style);
            for (i, _) in line.text.char_indices().skip(1).chain(std::iter::once((line.text.len(), ' '))) {
                if i < line.text.len() && style_at(i) == style_at(start) {
                    continue;
                }
                let style = *style_at(start);
                let piece = line.text.get(start..i).ok_or_else(|| SketchError::Invalid("a piece is outside its line".into()))?;
                out.push((style, measure_piece(piece, &style)?));
                start = i;
            }
            Ok(out)
        };
        let line_width = |pieces: &[(RunStyle, Measured)]| pieces.iter().map(|(_, m)| width_of(m)).sum::<f64>();
        // The paragraph's lines, as plain text breaks them.
        let mut lines: Vec<(Line, Vec<(RunStyle, Measured)>)> = Vec::new();
        match wrap {
            None => {
                let line = Line { text: text.clone(), source: (0..text.len()).collect() };
                let pieces = line_pieces(&line)?;
                lines.push((line, pieces));
            }
            Some(wrap) => {
                let room = wrap - text_start;
                let mut offset = 0;
                let mut words = text.split(' ').filter_map(|word| {
                    let start = offset;
                    offset += word.len() + 1;
                    (!word.is_empty()).then_some((word, start))
                });
                match words.next() {
                    None => lines.push((Line { text: String::new(), source: Vec::new() }, Vec::new())),
                    Some((first, start)) => {
                        let mut line = Line { text: first.to_string(), source: (start..start + first.len()).collect() };
                        let mut pieces = line_pieces(&line)?;
                        for (word, start) in words {
                            let space = line.source.last().map_or(start, |last| last + 1);
                            let mut longer = Line { text: format!("{} {word}", line.text), source: line.source.clone() };
                            longer.source.push(space);
                            longer.source.extend(start..start + word.len());
                            let wider = line_pieces(&longer)?;
                            if line_width(&wider) <= room {
                                (line, pieces) = (longer, wider);
                            } else {
                                let next = Line { text: word.to_string(), source: (start..start + word.len()).collect() };
                                let next_pieces = line_pieces(&next)?;
                                lines.push((std::mem::replace(&mut line, next), std::mem::replace(&mut pieces, next_pieces)));
                            }
                        }
                        lines.push((line, pieces));
                    }
                }
            }
        }
        for (row, (line, pieces)) in lines.iter().enumerate() {
            // An empty line still takes the text's own pitch.
            let own_pitch = measure_piece("", &plain_style)?.pitch;
            let pitch = pieces.iter().map(|(_, m)| m.pitch).fold(own_pitch, f64::max) * paragraph.line_spacing;
            let here = match down {
                None => 0.0,
                Some(above) => above + pitch,
            };
            down = Some(here);
            let width = line_width(pieces);
            let start = align.start(text_start + width);
            out_lines.push((line.text.clone(), text_start + width));
            if row == 0
                && let Some(marker) = &marker
            {
                let measured = measure_piece(marker, &plain_style)?;
                place(&measured, (start + lead, here), None, &mut runs, &mut fonts);
            }
            let mut along = start + text_start;
            for (style, measured) in pieces {
                let size = run_size(style, height);
                let normal = style.size_mm.unwrap_or(height);
                let shift = match style.baseline {
                    Baseline::Normal => 0.0,
                    Baseline::Super => -SUPER_RISE_CAPS * normal,
                    Baseline::Sub => SUB_DROP_CAPS * normal,
                };
                let piece_down = here + shift;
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
    }
    Ok(PaperRichLines { lines: out_lines, shape: Shape::Styled { runs, fonts: fonts.into_values().collect(), strokes } })
}

/// A run's capital height: its own or the text's, smaller for a superscript or subscript.
fn run_size(style: &RunStyle, height: f64) -> f64 {
    let size = style.size_mm.unwrap_or(height);
    if style.baseline == Baseline::Normal { size } else { size * SCRIPT_SCALE }
}

/// Puts a measured piece's runs at `start` (along, down from the first line's start), in `colour`,
/// and its fonts' glyphs among `fonts`.
fn place(
    measured: &Measured,
    start: (f64, f64),
    colour: Option<Rgb>,
    runs: &mut Vec<((f64, f64), TextRun, Option<Rgb>)>,
    fonts: &mut BTreeMap<[u8; 32], Font>,
) {
    for ((along, down), run) in &measured.runs {
        runs.push(((start.0 + along, start.1 + down), run.clone(), colour));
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
